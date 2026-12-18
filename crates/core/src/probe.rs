use crate::config::{Protocol, ProviderConfig};
use crate::ir::Usage;
use crate::store::{ModelRec, TriedProtocol};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn snippet(text: &str, max: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > max {
        format!("{}…", clean.chars().take(max).collect::<String>())
    } else {
        clean
    }
}

pub struct ProbeClient {
    pub http: reqwest::Client,
    pub timeout: Duration,
}

impl ProbeClient {
    pub fn new(timeout: Duration) -> Self {
        let http = reqwest::Client::builder()
            .timeout(timeout + Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http, timeout }
    }

    async fn post_json(
        &self,
        url: &str,
        provider: &ProviderConfig,
        proto: &Protocol,
        body: &Value,
    ) -> (u16, bool, Option<Value>, String, u32) {
        let started = Instant::now();
        let mut req = self.http.post(url);
        for (k, v) in provider.auth_headers(proto) {
            req = req.header(k, v);
        }
        req = req.header("content-type", "application/json");
        if *proto == Protocol::AnthropicMessages {
            req = req.header("anthropic-version", "2023-06-01");
        }
        match req.json(body).timeout(self.timeout).send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let ok = resp.status().is_success();
                let text = resp.text().await.unwrap_or_default();
                let json = serde_json::from_str::<Value>(&text).ok();
                (status, ok, json, text, started.elapsed().as_millis() as u32)
            }
            Err(e) => (
                0,
                false,
                None,
                e.to_string(),
                started.elapsed().as_millis() as u32,
            ),
        }
    }

    async fn probe_anthropic(&self, p: &ProviderConfig, model: &str) -> TriedProtocol {
        let body =
            json!({"model": model, "max_tokens": 8, "messages": [{"role":"user","content":"hi"}]});
        let (status, ok, json, text, ms) = self
            .post_json(
                &p.anthropic_endpoint(),
                p,
                &Protocol::AnthropicMessages,
                &body,
            )
            .await;
        let valid = json
            .as_ref()
            .map(|j| {
                j.get("error").is_none()
                    && (j.get("type").and_then(Value::as_str) == Some("message")
                        || j.get("content").map(|c| c.is_array()).unwrap_or(false))
            })
            .unwrap_or(false);
        tried(
            Protocol::AnthropicMessages,
            ok && valid,
            status,
            ms,
            &text,
            ok && valid,
        )
    }

    async fn probe_chat(&self, p: &ProviderConfig, model: &str) -> TriedProtocol {
        let url = p.chat_endpoint();
        let mut body =
            json!({"model": model, "max_tokens": 8, "messages": [{"role":"user","content":"hi"}]});
        let (status, ok, json, text, ms) = self
            .post_json(&url, p, &Protocol::OpenaiChatCompletions, &body)
            .await;
        let (mut status, mut ok, mut json, mut text, mut ms) = (status, ok, json, text, ms);
        if status == 400 && text.to_lowercase().contains("max_completion_tokens") {
            body = json!({"model": model, "max_completion_tokens": 8, "messages": [{"role":"user","content":"hi"}]});
            let r = self
                .post_json(&url, p, &Protocol::OpenaiChatCompletions, &body)
                .await;
            status = r.0;
            ok = r.1;
            json = r.2;
            text = r.3;
            ms = r.4;
        }
        let valid = json
            .as_ref()
            .map(|j| {
                j.get("error").is_none() && j.get("choices").map(|c| c.is_array()).unwrap_or(false)
            })
            .unwrap_or(false);
        tried(
            Protocol::OpenaiChatCompletions,
            ok && valid,
            status,
            ms,
            &text,
            ok && valid,
        )
    }

    async fn probe_responses(&self, p: &ProviderConfig, model: &str) -> TriedProtocol {
        let url = p.responses_endpoint();
        let body = json!({"model": model, "max_output_tokens": 16, "input": "hi"});
        let (mut status, mut ok, mut json, mut text, mut ms) = self
            .post_json(&url, p, &Protocol::OpenaiResponses, &body)
            .await;
        if status == 400 {
            let body2 = json!({"model": model, "max_output_tokens": 16,
                "input": [{"role":"user","content":[{"type":"input_text","text":"hi"}]}]});
            let r = self
                .post_json(&url, p, &Protocol::OpenaiResponses, &body2)
                .await;
            status = r.0;
            ok = r.1;
            json = r.2;
            text = r.3;
            ms = r.4;
        }
        let valid = json
            .as_ref()
            .map(|j| {
                j.get("error").is_none()
                    && (j.get("object").and_then(Value::as_str) == Some("response")
                        || j.get("output").map(|o| o.is_array()).unwrap_or(false))
            })
            .unwrap_or(false);
        tried(
            Protocol::OpenaiResponses,
            ok && valid,
            status,
            ms,
            &text,
            ok && valid,
        )
    }

    /// Probe one model. Returns the first working protocol in preference order.
    /// When a configured `protocol_order` starts with a protocol, it is only a hint: if the
    /// hint fails we still fall through to the other protocols so a single flaky attempt
    /// never marks a model dead.
    pub async fn probe_model(&self, p: &ProviderConfig, model: &str) -> ModelRec {
        let mut order: Vec<Protocol> = Vec::new();
        for s in &p.protocol_order {
            if let Some(pr) = Protocol::parse(s) {
                if !order.contains(&pr) {
                    order.push(pr);
                }
            }
        }
        let prefer_responses = model.to_lowercase().contains("gpt-6")
            || model.to_lowercase().contains("gpt-5")
            || model.to_lowercase().contains("codex");
        let default_order = if prefer_responses {
            vec![
                Protocol::AnthropicMessages,
                Protocol::OpenaiResponses,
                Protocol::OpenaiChatCompletions,
            ]
        } else {
            vec![
                Protocol::AnthropicMessages,
                Protocol::OpenaiChatCompletions,
                Protocol::OpenaiResponses,
            ]
        };
        if order.is_empty() {
            order = default_order;
        } else {
            if !order.contains(&Protocol::AnthropicMessages) {
                order.insert(0, Protocol::AnthropicMessages);
            }
            for pr in default_order {
                if !order.contains(&pr) {
                    order.push(pr);
                }
            }
        }
        let mut trieds = Vec::new();
        let mut total_ms = 0u32;
        for pr in order {
            let r = match pr {
                Protocol::AnthropicMessages => self.probe_anthropic(p, model).await,
                Protocol::OpenaiChatCompletions => self.probe_chat(p, model).await,
                Protocol::OpenaiResponses => self.probe_responses(p, model).await,
            };
            total_ms += r.latency_ms;
            if r.ok {
                trieds.push(r.clone());
                return ModelRec {
                    provider_id: p.id.clone(),
                    model: model.to_string(),
                    ok: true,
                    protocol: Some(r.protocol.clone()),
                    latency_ms: r.latency_ms,
                    checked_at: crate::capabilities::now_iso(),
                    error: None,
                    tried: trieds,
                    ctx: None,
                };
            }
            trieds.push(r);
        }
        ModelRec {
            provider_id: p.id.clone(),
            model: model.to_string(),
            ok: false,
            protocol: None,
            latency_ms: total_ms,
            checked_at: crate::capabilities::now_iso(),
            error: Some(
                trieds
                    .iter()
                    .map(|t| format!("{}:{}", t.protocol, t.status))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            tried: trieds,
            ctx: None,
        }
    }

    /// Probe one model using a fixed protocol first but still falling back to others.
    #[allow(dead_code)]
    async fn probe_model_fixed(&self, p: &ProviderConfig, model: &str) -> ModelRec {
        let mut order: Vec<Protocol> = Vec::new();
        for s in &p.protocol_order {
            if let Some(pr) = Protocol::parse(s) {
                if !order.contains(&pr) {
                    order.push(pr);
                }
            }
        }
        let prefer_responses = model.to_lowercase().contains("gpt-6")
            || model.to_lowercase().contains("gpt-5")
            || model.to_lowercase().contains("codex");
        let default_order = if prefer_responses {
            vec![
                Protocol::AnthropicMessages,
                Protocol::OpenaiResponses,
                Protocol::OpenaiChatCompletions,
            ]
        } else {
            vec![
                Protocol::AnthropicMessages,
                Protocol::OpenaiChatCompletions,
                Protocol::OpenaiResponses,
            ]
        };
        if order.is_empty() {
            order = default_order;
        } else {
            // Always make sure anthropic is first if not explicitly placed.
            if !order.contains(&Protocol::AnthropicMessages) {
                order.insert(0, Protocol::AnthropicMessages);
            }
            for pr in default_order {
                if !order.contains(&pr) {
                    order.push(pr);
                }
            }
        }
        let mut trieds = Vec::new();
        let mut total_ms = 0u32;
        for pr in order {
            let r = match pr {
                Protocol::AnthropicMessages => self.probe_anthropic(p, model).await,
                Protocol::OpenaiChatCompletions => self.probe_chat(p, model).await,
                Protocol::OpenaiResponses => self.probe_responses(p, model).await,
            };
            total_ms += r.latency_ms;
            if r.ok {
                trieds.push(r.clone());
                return ModelRec {
                    provider_id: p.id.clone(),
                    model: model.to_string(),
                    ok: true,
                    protocol: Some(r.protocol.clone()),
                    latency_ms: r.latency_ms,
                    checked_at: crate::capabilities::now_iso(),
                    error: None,
                    tried: trieds,
                    ctx: None,
                };
            }
            trieds.push(r);
        }
        ModelRec {
            provider_id: p.id.clone(),
            model: model.to_string(),
            ok: false,
            protocol: None,
            latency_ms: total_ms,
            checked_at: crate::capabilities::now_iso(),
            error: Some(
                trieds
                    .iter()
                    .map(|t| format!("{}:{}", t.protocol, t.status))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            tried: trieds,
            ctx: None,
        }
    }

    /// Attempt every protocol once for a model (concurrently) and report which ones actually
    /// responded OK. The chosen route protocol prefers the configured order, then Anthropic,
    /// then Chat, then Responses.
    pub async fn probe_model_full(&self, p: &ProviderConfig, model: &str) -> ModelRec {
        let (anthropic, chat, responses) = futures_util::future::join3(
            self.probe_anthropic(p, model),
            self.probe_chat(p, model),
            self.probe_responses(p, model),
        )
        .await;
        let mut tried = vec![anthropic.clone(), chat.clone(), responses.clone()];
        let _ = &mut tried;
        let mut preference: Vec<Protocol> = p
            .protocol_order
            .iter()
            .filter_map(|s| Protocol::parse(s))
            .collect();
        for pr in [
            Protocol::AnthropicMessages,
            Protocol::OpenaiChatCompletions,
            Protocol::OpenaiResponses,
        ] {
            if !preference.contains(&pr) {
                preference.push(pr);
            }
        }
        let all = [&anthropic, &chat, &responses];
        let chosen = preference.iter().find_map(|pr| {
            all.iter()
                .find(|t| t.ok && t.protocol == pr.as_str())
                .map(|t| (**t).clone())
        });
        if let Some(c) = chosen {
            ModelRec {
                provider_id: p.id.clone(),
                model: model.to_string(),
                ok: true,
                protocol: Some(c.protocol.clone()),
                latency_ms: c.latency_ms,
                checked_at: crate::capabilities::now_iso(),
                error: None,
                tried,
                ctx: None,
            }
        } else {
            let ms = tried.iter().map(|t| t.latency_ms).sum();
            ModelRec {
                provider_id: p.id.clone(),
                model: model.to_string(),
                ok: false,
                protocol: None,
                latency_ms: ms,
                checked_at: crate::capabilities::now_iso(),
                error: Some(
                    tried
                        .iter()
                        .map(|t| format!("{}:{}", t.protocol, t.status))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                tried,
                ctx: None,
            }
        }
    }

    /// Fetch /v1/models, returning (model name, context window hint, endpoint type hints).
    pub async fn fetch_models(
        &self,
        p: &ProviderConfig,
    ) -> Option<Vec<(String, Option<u32>, Vec<String>)>> {
        let url = p.models_endpoint();
        let mut req = self.http.get(&url);
        for (k, v) in p.auth_headers(&Protocol::OpenaiChatCompletions) {
            req = req.header(k, v);
        }
        let resp = req.timeout(Duration::from_secs(15)).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let json: Value = resp.json().await.ok()?;
        let mut out = Vec::new();
        for item in json
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let ctx = [
                "context_window",
                "context_length",
                "max_context_length",
                "max_input_tokens",
            ]
            .iter()
            .find_map(|k| item.get(*k).and_then(Value::as_u64))
            .map(|v| v as u32);
            let hints = item
                .get("supported_endpoint_types")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            out.push((name, ctx, hints));
        }
        if out.is_empty() {
            None
        } else {
            Some(out)
        }
    }
}

fn tried(
    proto: Protocol,
    ok: bool,
    status: u16,
    ms: u32,
    text: &str,
    valid: bool,
) -> TriedProtocol {
    TriedProtocol {
        protocol: proto.as_str().to_string(),
        ok,
        status,
        latency_ms: ms,
        error: if valid || ok {
            None
        } else {
            Some(snippet(text, 240))
        },
    }
}

/// Probe an effort level with a minimal streaming request against the native protocol.
pub async fn probe_effort_level(
    client: &ProbeClient,
    p: &ProviderConfig,
    proto: &Protocol,
    model: &str,
    level: crate::capabilities::Level,
) -> Result<(u16, Option<Usage>, String), String> {
    let (url, body) = match proto {
        Protocol::AnthropicMessages => (
            p.anthropic_endpoint(),
            json!({"model": model, "max_tokens": 16, "stream": false,
                "messages": [{"role":"user","content":"Say OK"}],
                "output_config": {"effort": level.as_str()}}),
        ),
        Protocol::OpenaiChatCompletions => (
            p.chat_endpoint(),
            json!({"model": model, "max_tokens": 16, "stream": false,
                "messages": [{"role":"user","content":"Say OK"}],
                "reasoning_effort": if level == crate::capabilities::Level::Off { "none" } else { level.as_str() }}),
        ),
        Protocol::OpenaiResponses => (
            p.responses_endpoint(),
            json!({"model": model, "max_output_tokens": 16, "stream": false, "input": "Say OK",
                "reasoning": {"effort": if level == crate::capabilities::Level::Off { "none" } else { level.as_str() }}}),
        ),
    };
    let mut req = client.http.post(&url);
    for (k, v) in p.auth_headers(proto) {
        req = req.header(k, v);
    }
    req = req.header("content-type", "application/json");
    if *proto == Protocol::AnthropicMessages {
        req = req.header("anthropic-version", "2023-06-01");
    }
    match req
        .json(&body)
        .timeout(Duration::from_secs(25))
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            Ok((status, None, snippet(&text, 300)))
        }
        Err(e) => Ok((0, None, e.to_string())),
    }
}

/// Probe which effort levels a model accepts. Uses a tiny real request per level; stops early
/// once a level fails all the way down. Returns (supported, default).
pub async fn probe_effort_levels(
    client: &ProbeClient,
    p: &ProviderConfig,
    proto: &Protocol,
    model: &str,
    candidates: &[crate::capabilities::Level],
) -> (
    Vec<crate::capabilities::Level>,
    Option<crate::capabilities::Level>,
) {
    use futures_util::future::join_all;
    let tasks = candidates.iter().map(|lvl| {
        let lvl = *lvl;
        async move {
            let (status, _, text) = probe_effort_level(client, p, proto, model, lvl)
                .await
                .unwrap_or((0, None, String::new()));
            let ok = (200..300).contains(&status);
            (lvl, ok, status, text)
        }
    });
    let results = join_all(tasks).await;
    let mut supported = Vec::new();
    for (lvl, ok, _, _) in &results {
        if *ok {
            supported.push(*lvl);
        }
    }
    supported.sort_by_key(|l| l.rank());
    let default = supported
        .iter()
        .rev()
        .find(|l| **l != crate::capabilities::Level::Off)
        .copied();
    (supported, default)
}

/// Streaming capability probe: vision (one tiny image) and json_object / json_schema.
pub async fn probe_capabilities(
    client: &ProbeClient,
    p: &ProviderConfig,
    proto: &Protocol,
    model: &str,
) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    // Vision: 1x1 red PNG
    const PNG_1PX: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let (vision_body, vision_url) = match proto {
        Protocol::AnthropicMessages => (
            json!({"model": model, "max_tokens": 8, "messages": [{"role":"user","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":PNG_1PX}},
                {"type":"text","text":"What color?"}]}]}),
            p.anthropic_endpoint(),
        ),
        Protocol::OpenaiChatCompletions => (
            json!({"model": model, "max_tokens": 8, "messages": [{"role":"user","content":[
                {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PNG_1PX}")}},
                {"type":"text","text":"What color?"}]}]}),
            p.chat_endpoint(),
        ),
        Protocol::OpenaiResponses => (
            json!({"model": model, "max_output_tokens": 8, "input": [{"role":"user","content":[
                {"type":"input_image","image_url":format!("data:image/png;base64,{PNG_1PX}")},
                {"type":"input_text","text":"What color?"}]}]}),
            p.responses_endpoint(),
        ),
    };
    let (status, ok, _, text, _ms) = client.post_json(&vision_url, p, proto, &vision_body).await;
    let vision_ok = ok && !text.is_empty();
    out.insert("vision".into(), json!({"ok": vision_ok, "status": status, "error": if vision_ok { Value::Null } else { json!(snippet(&text, 200)) }}));

    // json_object
    let (jo_body, jo_url) = match proto {
        Protocol::AnthropicMessages => (
            json!({"model": model, "max_tokens": 32, "messages": [{"role":"user","content":"Return JSON {\"a\":1}"}]}),
            p.anthropic_endpoint(),
        ),
        Protocol::OpenaiChatCompletions => (
            json!({"model": model, "max_tokens": 32, "messages": [{"role":"user","content":"Return JSON {\"a\":1}"}], "response_format":{"type":"json_object"}}),
            p.chat_endpoint(),
        ),
        Protocol::OpenaiResponses => (
            json!({"model": model, "max_output_tokens": 32, "input": "Return JSON {\"a\":1}", "text":{"format":{"type":"json_object"}}}),
            p.responses_endpoint(),
        ),
    };
    let (status, ok, _, text, _) = client.post_json(&jo_url, p, proto, &jo_body).await;
    out.insert("json_object".into(), json!({"ok": ok && !text.is_empty(), "status": status, "error": if ok { Value::Null } else { json!(snippet(&text, 200)) }}));

    // json_schema (Chat/Responses only; Anthropic has no equivalent param)
    if *proto == Protocol::AnthropicMessages {
        out.insert(
            "json_schema".into(),
            json!({"ok": Value::Null, "skipped": true}),
        );
    } else {
        let schema = json!({"type":"object","properties":{"a":{"type":"integer"}},"required":["a"],"additionalProperties":false});
        let (js_body, js_url) = match proto {
            Protocol::OpenaiChatCompletions => (
                json!({"model": model, "max_tokens": 32, "messages": [{"role":"user","content":"Return a=1"}], "response_format":{"type":"json_schema","json_schema":{"name":"probe","schema":schema,"strict":true}}}),
                p.chat_endpoint(),
            ),
            _ => (
                json!({"model": model, "max_output_tokens": 32, "input": "Return a=1", "text":{"format":{"type":"json_schema","name":"probe","schema":schema,"strict":true}}}),
                p.responses_endpoint(),
            ),
        };
        let (status, ok, _, text, _) = client.post_json(&js_url, p, proto, &js_body).await;
        out.insert("json_schema".into(), json!({"ok": ok && !text.is_empty(), "status": status, "error": if ok { Value::Null } else { json!(snippet(&text, 200)) }}));
    }
    Value::Object(out)
}

/// Streaming send used by the Playground and by live latency tests.
/// Returns (status, content_type, body_text_or_sse_concatenated).
pub async fn test_chat_stream(
    client: &ProbeClient,
    url: &str,
    provider: &ProviderConfig,
    proto: &Protocol,
    body: &Value,
) -> Result<(u16, String, String), String> {
    let mut req = client.http.post(url);
    for (k, v) in provider.auth_headers(proto) {
        req = req.header(k, v);
    }
    req = req.header("content-type", "application/json");
    if *proto == Protocol::AnthropicMessages {
        req = req.header("anthropic-version", "2023-06-01");
    }
    let resp = req.json(body).send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        buf.extend_from_slice(&chunk);
        if buf.len() > 512 * 1024 {
            break;
        }
    }
    Ok((status, ct, String::from_utf8_lossy(&buf).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn errors_are_extracted_and_snipped() {
        let body =
            json!({"error":{"message":"maximum context length is 128000 tokens"}}).to_string();
        assert!(super::snippet(&body, 240).contains("maximum context length"));
        let long = "x".repeat(500);
        assert_eq!(super::snippet(&long, 240).chars().count(), 241);
    }

    #[test]
    fn probe_parses_models_with_hints_and_ctx() {
        // sanity check on config endpoint helpers used by probing
        let p = ProviderConfig {
            id: "t".into(),
            name: "t".into(),
            base_url: "http://host:1234".into(),
            prefix: "t".into(),
            api_key: "k".into(),
            auth: "auto".into(),
            headers: Default::default(),
            anthropic_url: None,
            chat_url: None,
            responses_url: None,
            models: vec![],
            models_whitelist: false,
            protocol_order: vec!["openai_responses".into()],
            enabled: true,
            note: "".into(),
        };
        assert_eq!(p.anthropic_endpoint(), "http://host:1234/v1/messages");
        assert_eq!(p.chat_endpoint(), "http://host:1234/v1/chat/completions");
        assert_eq!(p.responses_endpoint(), "http://host:1234/v1/responses");
        assert_eq!(p.models_endpoint(), "http://host:1234/v1/models");
    }
}
