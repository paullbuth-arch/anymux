use anymux_core::config::Protocol;
use anymux_core::ir::*;
use anymux_core::state::AppState;
use anymux_core::store::RequestLog;
use anymux_core::translate as tr;
use anymux_core::{capabilities::now_iso, normalize};
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

fn client_token(headers: &HeaderMap) -> String {
    if let Some(v) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    if let Some(v) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        let v = v.trim();
        if let Some(rest) = v
            .strip_prefix("Bearer ")
            .or_else(|| v.strip_prefix("bearer "))
        {
            return rest.trim().to_string();
        }
    }
    headers
        .get("x-anymux-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_string()
}

pub fn is_gateway_token_ok(app: &AppState, headers: &HeaderMap) -> bool {
    let supplied = client_token(headers);
    let expected = app.config().server.token;
    !expected.is_empty() && supplied == expected
}

pub fn error_response(inbound: Option<Protocol>, status: StatusCode, message: &str) -> Response {
    let body = match inbound.unwrap_or(Protocol::AnthropicMessages) {
        Protocol::AnthropicMessages => json!({
            "type":"error",
            "error":{"type":"invalid_request_error","message": message}
        }),
        Protocol::OpenaiChatCompletions => json!({
            "error":{"message": message, "type":"invalid_request_error", "code": status.as_u16()}
        }),
        Protocol::OpenaiResponses => json!({
            "error":{"message": message, "type":"invalid_request_error", "code": status.as_u16()}
        }),
    };
    (status, axum::Json(body)).into_response()
}

pub async fn handle_messages(
    State(app): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Response {
    handle_proxy(app, method, headers, uri, body, Protocol::AnthropicMessages).await
}

pub async fn handle_chat(
    State(app): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Response {
    handle_proxy(
        app,
        method,
        headers,
        uri,
        body,
        Protocol::OpenaiChatCompletions,
    )
    .await
}

pub async fn handle_responses(
    State(app): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Response {
    handle_proxy(app, method, headers, uri, body, Protocol::OpenaiResponses).await
}

async fn handle_proxy(
    app: Arc<AppState>,
    _method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
    inbound: Protocol,
) -> Response {
    if !is_gateway_token_ok(&app, &headers) {
        return error_response(
            Some(inbound),
            StatusCode::UNAUTHORIZED,
            "invalid or missing gateway token",
        );
    }
    let path = uri.path().to_string();
    let query = uri.query().unwrap_or("").to_string();

    // count_tokens is Anthropic-specific; estimate locally (upstreams generally do not implement it)
    if path.ends_with("/count_tokens") {
        let parsed: Result<Value, _> = serde_json::from_slice(&body);
        let est = parsed
            .ok()
            .and_then(|v| tr::parse_request(inbound, &v).ok())
            .map(|r| normalize::estimate_input_tokens(&r))
            .unwrap_or(1);
        return axum::Json(json!({"input_tokens": est})).into_response();
    }

    let started = Instant::now();
    let ts = now_iso();
    let raw: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return error_response(
                Some(inbound),
                StatusCode::BAD_REQUEST,
                &format!("invalid JSON body: {e}"),
            )
        }
    };
    let requested_model = raw
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let cfg = app.config();
    let probes = app.probes_snapshot();
    let routes = anymux_core::store::build_routes(&cfg, &probes);
    let (route, native_proto) =
        match anymux_core::store::resolve_model(&requested_model, &cfg, &routes, &probes) {
            Ok(r) => r,
            Err(e) => {
                log_simple(&app, ts, &path, 404, started, Some(requested_model), None);
                return error_response(Some(inbound), StatusCode::NOT_FOUND, &e);
            }
        };
    let Some(provider) = cfg
        .providers
        .iter()
        .find(|p| p.id == route.provider_id)
        .cloned()
    else {
        return error_response(
            Some(inbound),
            StatusCode::INTERNAL_SERVER_ERROR,
            "provider missing from config",
        );
    };

    let profile = app.profile_for(&route.model_id, &route.upstream_model);
    let outbound = native_proto;
    let passthrough = inbound == outbound;
    let mut warnings: Vec<String> = Vec::new();
    let mut effort_requested: Option<String> = None;
    let effort_applied: Option<String>;

    let (upstream_url, upstream_body, stream_flag) = if passthrough {
        if let Some(oc) = raw.pointer("/output_config/effort").and_then(Value::as_str) {
            effort_requested = Some(oc.to_string());
        } else if let Some(e) = raw.get("reasoning_effort").and_then(Value::as_str) {
            effort_requested = Some(e.to_string());
        } else if let Some(e) = raw.pointer("/reasoning/effort").and_then(Value::as_str) {
            effort_requested = Some(e.to_string());
        }
        effort_applied = effort_requested.clone();
        let mut v = raw.clone();
        // Only rewrite model; everything else stays byte-for-byte identical in structure.
        if let Some(obj) = v.as_object_mut() {
            obj.insert("model".into(), json!(route.upstream_model));
        }
        let stream = v.get("stream").and_then(Value::as_bool).unwrap_or(false);
        (provider.endpoint_for(&outbound), v, stream)
    } else {
        let mut req = match tr::parse_request(inbound, &raw) {
            Ok(r) => r,
            Err(e) => {
                log_simple(&app, ts, &path, 400, started, Some(requested_model), None);
                return error_response(Some(inbound), StatusCode::BAD_REQUEST, &e);
            }
        };
        req.model = route.upstream_model.clone();
        let before_effort = req.effort;
        // Restore Anthropic signed thinking blocks that the client protocol could not echo back
        // (Chat Completions / Responses). Only meaningful when the upstream is Anthropic.
        let mut repaired = 0usize;
        if outbound == Protocol::AnthropicMessages && inbound != Protocol::AnthropicMessages {
            if let Ok(cache) = app.thinking_cache.lock() {
                repaired = anymux_core::replay::replay_request(&mut req, &cache);
            }
        }
        let report = match normalize::normalize(&mut req, &profile, &outbound) {
            Ok(r) => r,
            Err(normalize::NormalizeError::Rejected(msg)) => {
                let mut log = RequestLog {
                    ts: ts.clone(),
                    path: path.clone(),
                    status: 422,
                    ms: started.elapsed().as_millis() as u64,
                    model: Some(requested_model.clone()),
                    model_id: Some(route.model_id.clone()),
                    provider_id: Some(route.provider_id.clone()),
                    upstream_model: Some(route.upstream_model.clone()),
                    inbound: Some(inbound.as_str().to_string()),
                    outbound: Some(outbound.as_str().to_string()),
                    passthrough: false,
                    stream: false,
                    error: Some(msg.clone()),
                    ..Default::default()
                };
                log.warnings = vec![];
                app.store.insert_request(&log);
                return error_response(Some(inbound), StatusCode::UNPROCESSABLE_ENTITY, &msg);
            }
        };
        warnings = report.warnings.clone();
        if repaired > 0 {
            warnings.push(format!(
                "replayed signed thinking history for {repaired} assistant message(s)"
            ));
        }
        effort_requested = report
            .effort_requested
            .or(before_effort)
            .map(|l| l.as_str().to_string());
        effort_applied = report.effort_applied.map(|l| l.as_str().to_string());
        let mut rendered = tr::render_request(outbound, &req);
        let stream = req.stream;
        if outbound == Protocol::AnthropicMessages && cfg.routing.auto_cache_control != Some(false)
        {
            let added = anymux_core::replay::inject_anthropic_cache_control(&mut rendered);
            if added > 0 {
                warnings.push(format!(
                    "injected {added} cache_control breakpoint(s) for Anthropic prompt caching"
                ));
            }
        }
        (provider.endpoint_for(&outbound), rendered, stream)
    };

    let mut log = RequestLog {
        ts: ts.clone(),
        path: path.clone(),
        status: 0,
        ms: 0,
        model: Some(requested_model.clone()),
        model_id: Some(route.model_id.clone()),
        provider_id: Some(route.provider_id.clone()),
        upstream_model: Some(route.upstream_model.clone()),
        inbound: Some(inbound.as_str().to_string()),
        outbound: Some(outbound.as_str().to_string()),
        passthrough,
        stream: stream_flag,
        effort_requested: effort_requested.clone(),
        effort_applied: effort_applied.clone(),
        warnings: warnings.clone(),
        ..Default::default()
    };

    let http = reqwest::Client::new();
    let mut target_url = upstream_url.clone();
    if !query.is_empty() {
        let sep = if target_url.contains('?') { '&' } else { '?' };
        target_url = format!("{target_url}{sep}{query}");
    }
    let mut up_req = http.post(&target_url).json(&upstream_body);
    for (k, v) in provider.auth_headers(&outbound) {
        up_req = up_req.header(k, v);
    }
    if outbound == Protocol::AnthropicMessages {
        let ver = headers
            .get("anthropic-version")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("2023-06-01");
        up_req = up_req.header("anthropic-version", ver);
        if let Some(beta) = headers.get("anthropic-beta").and_then(|v| v.to_str().ok()) {
            up_req = up_req.header("anthropic-beta", beta);
        }
    }

    let up = match up_req.send().await {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("upstream connection failed: {e}");
            log.status = 502;
            log.ms = started.elapsed().as_millis() as u64;
            log.error = Some(msg.clone());
            app.store.insert_request(&log);
            return error_response(Some(inbound), StatusCode::BAD_GATEWAY, &msg);
        }
    };
    let up_status = up.status().as_u16();

    if !(200..300).contains(&up_status) {
        let text = up.text().await.unwrap_or_default();
        let learned =
            app.learn_from_error(&route.model_id, &route.upstream_model, up_status, &text);
        let translated = tr::translate_error(up_status, &text);
        log.status = up_status;
        log.ms = started.elapsed().as_millis() as u64;
        log.error = Some(translated.clone());
        log.warnings.extend(learned);
        app.store.insert_request(&log);
        let code = StatusCode::from_u16(up_status).unwrap_or(StatusCode::BAD_GATEWAY);
        return error_response(Some(inbound), code, &translated);
    }

    log.status = up_status;
    let content_type = up
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let is_sse = content_type.contains("text/event-stream") && stream_flag;

    if !stream_flag || !is_sse {
        // Non-streaming (or upstream ignored stream=true and returned JSON)
        let text: String = match up.text().await {
            Ok(t) => t,
            Err(e) => {
                log.status = 502;
                log.ms = started.elapsed().as_millis() as u64;
                log.error = Some(e.to_string());
                app.store.insert_request(&log);
                return error_response(
                    Some(inbound),
                    StatusCode::BAD_GATEWAY,
                    "failed reading upstream response",
                );
            }
        };
        log.ms = started.elapsed().as_millis() as u64;
        if passthrough {
            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                fill_usage_from_json(&mut log, &v, inbound);
            }
            app.store.insert_request(&log);
            let mut resp = Response::new(Body::from(text));
            resp.headers_mut().insert(
                "content-type",
                axum::http::HeaderValue::from_str(&content_type)
                    .unwrap_or_else(|_| axum::http::HeaderValue::from_static("application/json")),
            );
            return resp;
        }
        let parsed = serde_json::from_str::<Value>(&text);
        let out_body: String = match parsed {
            Ok(v) => match tr::parse_response(outbound, &v) {
                Ok(r) => {
                    log.input_tokens = r.usage.input_tokens;
                    log.output_tokens = r.usage.output_tokens;
                    log.cache_read_tokens = r.usage.cache_read_tokens;
                    log.cache_creation_tokens = r.usage.cache_creation_tokens;
                    if outbound == Protocol::AnthropicMessages
                        && inbound != Protocol::AnthropicMessages
                    {
                        use anymux_core::replay;
                        let blocks = replay::capture(&r.content);
                        if !blocks.is_empty() {
                            let keys = replay::keys_for_content(&r.content);
                            if let Ok(mut cache) = app.thinking_cache.lock() {
                                cache.put(&keys, &blocks);
                            }
                        }
                    }
                    let mut rendered = tr::render_response(inbound, &r);
                    if let Some(obj) = rendered.as_object_mut() {
                        obj.insert("model".into(), json!(requested_model));
                    }
                    rendered.to_string()
                }
                Err(e) => {
                    let msg = format!("cannot parse upstream response: {e}");
                    log.error = Some(msg.clone());
                    let fallback = error_response(Some(inbound), StatusCode::BAD_GATEWAY, &msg);
                    app.store.insert_request(&log);
                    return fallback;
                }
            },
            Err(_) => text,
        };
        app.store.insert_request(&log);
        let mut resp = Response::new(Body::from(out_body));
        resp.headers_mut().insert(
            "content-type",
            axum::http::HeaderValue::from_static("application/json"),
        );
        return resp;
    }

    // ---- streaming ---------------------------------------------------------------------------
    let mut byte_stream = up.bytes_stream();
    let is_passthrough_stream = passthrough && inbound == outbound;
    let started_for_stream = started;
    let app_for_stream = app.clone();

    if is_passthrough_stream {
        // Native stream: forward bytes untouched while observing for usage/ttft in parallel.
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(32);
        tokio::spawn(async move {
            let mut parser = tr::StreamParser::new(inbound);
            let mut pending = String::new();
            let mut ttfb: Option<u64> = None;
            let mut ttft: Option<u64> = None;
            let mut usage = Usage::default();
            while let Some(chunk) = byte_stream.next().await {
                match chunk {
                    Ok(bytes) => {
                        let now = started_for_stream.elapsed().as_millis() as u64;
                        if ttfb.is_none() {
                            ttfb = Some(now);
                        }
                        let text = String::from_utf8_lossy(&bytes);
                        pending.push_str(&text);
                        while let Some(pos) = pending.find('\n') {
                            let line: String = pending.drain(..=pos).collect();
                            for ev in parser.push_line(line.trim_end_matches(['\r', '\n'])) {
                                match ev {
                                    StreamEvent::TextDelta(_)
                                    | StreamEvent::ThinkingDelta(_)
                                    | StreamEvent::ToolArgs { .. } => {
                                        if ttft.is_none() {
                                            ttft = Some(now);
                                        }
                                    }
                                    StreamEvent::Usage(u) => usage.merge_max(&u),
                                    StreamEvent::Start { usage: Some(u), .. } => {
                                        usage.merge_max(&u)
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if tx.send(Ok(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                        break;
                    }
                }
            }
            for ev in parser.finish() {
                if let StreamEvent::Usage(u) = ev {
                    usage.merge_max(&u);
                }
            }
            log.ms = started_for_stream.elapsed().as_millis() as u64;
            log.ttfb_ms = ttfb;
            log.ttft_ms = ttft.or(ttfb);
            log.input_tokens = usage.input_tokens;
            log.output_tokens = usage.output_tokens;
            log.cache_read_tokens = usage.cache_read_tokens;
            log.cache_creation_tokens = usage.cache_creation_tokens;
            let denom = log
                .ms
                .saturating_sub(log.ttft_ms.or(log.ttfb_ms).unwrap_or(0));
            let denom = if denom > 300 { denom } else { log.ms };
            if usage.output_tokens > 0 && denom > 20 {
                log.tokens_per_sec = Some(
                    ((usage.output_tokens as f64 / (denom as f64 / 1000.0)) * 10.0).round() / 10.0,
                );
            }
            app_for_stream.store.insert_request(&log);
        });
        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        let mut resp = Response::new(Body::from_stream(stream));
        resp.headers_mut().insert(
            "content-type",
            axum::http::HeaderValue::from_static("text/event-stream"),
        );
        resp.headers_mut().insert(
            "cache-control",
            axum::http::HeaderValue::from_static("no-cache"),
        );
        return resp;
    }

    // Translated stream: parse upstream SSE -> IR -> write target SSE.
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    let outbound_clone = outbound;
    let inbound_clone = inbound;
    tokio::spawn(async move {
        let mut parser = tr::StreamParser::new(outbound_clone);
        let mut writer = tr::SseWriter::new(inbound_clone);
        let mut pending = String::new();
        let mut ttfb: Option<u64> = None;
        let mut ttft: Option<u64> = None;
        let mut usage = Usage::default();
        let mut model_name = String::new();
        let mut buf = String::new();
        // Signed thinking capture for later replay (Anthropic upstream + non-Anthropic client).
        let capture_thinking = outbound_clone == Protocol::AnthropicMessages
            && inbound_clone != Protocol::AnthropicMessages;
        let mut cap_text = String::new();
        let mut cap_tool_ids: Vec<String> = Vec::new();
        let mut cap_think_text = String::new();
        let mut cap_blocks: Vec<(String, String)> = Vec::new();
        let mut handle = |ev: StreamEvent,
                          writer: &mut tr::SseWriter,
                          buf: &mut String,
                          ttft: &mut Option<u64>,
                          usage: &mut Usage,
                          model_name: &mut String| {
            match &ev {
                StreamEvent::TextDelta(_)
                | StreamEvent::ThinkingDelta(_)
                | StreamEvent::ToolArgs { .. }
                | StreamEvent::ToolStart { .. } => {
                    if ttft.is_none() {
                        *ttft = Some(started_for_stream.elapsed().as_millis() as u64);
                    }
                }
                StreamEvent::Start { model, .. } => {
                    if model_name.is_empty() {
                        model_name.push_str(model);
                    }
                }
                StreamEvent::Usage(u) => usage.merge_max(u),
                _ => {}
            }
            if capture_thinking {
                match &ev {
                    StreamEvent::TextDelta(t) => cap_text.push_str(t),
                    StreamEvent::ToolStart { id, .. } if !id.is_empty() => {
                        if !cap_tool_ids.contains(id) {
                            cap_tool_ids.push(id.clone());
                        }
                    }
                    StreamEvent::ThinkingDelta(t) => cap_think_text.push_str(t),
                    StreamEvent::SignatureDelta(sig) => {
                        cap_blocks.push((std::mem::take(&mut cap_think_text), sig.clone()));
                    }
                    _ => {}
                }
            }
            writer.stream_event(ev, buf);
        };
        while let Some(chunk) = byte_stream.next().await {
            match chunk {
                Ok(bytes) => {
                    let now = started_for_stream.elapsed().as_millis() as u64;
                    if ttfb.is_none() {
                        ttfb = Some(now);
                    }
                    pending.push_str(&String::from_utf8_lossy(&bytes));
                    while let Some(pos) = pending.find('\n') {
                        let line: String = pending.drain(..=pos).collect();
                        let line = line.trim_end_matches(['\r', '\n']);
                        for ev in parser.push_line(line) {
                            handle(
                                ev,
                                &mut writer,
                                &mut buf,
                                &mut ttft,
                                &mut usage,
                                &mut model_name,
                            );
                        }
                        if !buf.is_empty()
                            && tx
                                .send(Ok(Bytes::from(std::mem::take(&mut buf))))
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                    break;
                }
            }
        }
        for ev in parser.finish() {
            handle(
                ev,
                &mut writer,
                &mut buf,
                &mut ttft,
                &mut usage,
                &mut model_name,
            );
        }
        writer.finish(&mut buf);
        if !buf.is_empty() {
            let _ = tx.send(Ok(Bytes::from(std::mem::take(&mut buf)))).await;
        }
        if capture_thinking && !cap_blocks.is_empty() {
            use anymux_core::replay;
            let keys = replay::keys_from_parts(&cap_text, &cap_tool_ids);
            if let Ok(mut cache) = app_for_stream.thinking_cache.lock() {
                cache.put(&keys, &cap_blocks);
            }
        }
        log.ms = started_for_stream.elapsed().as_millis() as u64;
        log.ttfb_ms = ttfb;
        log.ttft_ms = ttft.or(ttfb);
        log.input_tokens = usage.input_tokens;
        log.output_tokens = usage.output_tokens;
        log.cache_read_tokens = usage.cache_read_tokens;
        log.cache_creation_tokens = usage.cache_creation_tokens;
        let denom = log
            .ms
            .saturating_sub(log.ttft_ms.or(log.ttfb_ms).unwrap_or(0));
        let denom = if denom > 300 { denom } else { log.ms };
        if usage.output_tokens > 0 && denom > 20 {
            log.tokens_per_sec = Some(
                ((usage.output_tokens as f64 / (denom as f64 / 1000.0)) * 10.0).round() / 10.0,
            );
        }
        app_for_stream.store.insert_request(&log);
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let mut resp = Response::new(Body::from_stream(stream));
    resp.headers_mut().insert(
        "content-type",
        axum::http::HeaderValue::from_static("text/event-stream"),
    );
    resp.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-cache"),
    );
    resp
}

fn fill_usage_from_json(log: &mut RequestLog, v: &Value, inbound: Protocol) {
    match inbound {
        Protocol::AnthropicMessages => {
            if let Some(u) = v.get("usage") {
                log.input_tokens =
                    u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                log.output_tokens =
                    u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                log.cache_read_tokens = u
                    .get("cache_read_input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                log.cache_creation_tokens = u
                    .get("cache_creation_input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
            }
        }
        Protocol::OpenaiChatCompletions => {
            if let Some(u) = v.get("usage") {
                log.input_tokens =
                    u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                log.output_tokens = u
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                log.cache_read_tokens = u
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
            }
        }
        Protocol::OpenaiResponses => {
            if let Some(u) = v.get("usage") {
                log.input_tokens =
                    u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                log.output_tokens =
                    u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0) as u32;
                log.cache_read_tokens = u
                    .pointer("/input_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
            }
        }
    }
}

fn log_simple(
    app: &AppState,
    ts: String,
    path: &str,
    status: u16,
    started: Instant,
    model: Option<String>,
    error: Option<String>,
) {
    app.store.insert_request(&RequestLog {
        ts,
        path: path.to_string(),
        status,
        ms: started.elapsed().as_millis() as u64,
        model,
        error,
        ..Default::default()
    });
}
