use crate::capabilities::Level;
use crate::ir::*;
use serde_json::{json, Map, Value};

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn parse_content_parts(v: Option<&Value>, req_warn: &mut Vec<String>) -> Vec<Content> {
    let mut out = Vec::new();
    match v {
        Some(Value::String(s)) => out.push(Content::Text(s.clone())),
        Some(Value::Array(items)) => {
            for it in items {
                match it.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text" | "input_text" | "output_text" => {
                        if let Some(t) = it.get("text").and_then(Value::as_str) {
                            out.push(Content::Text(t.to_string()));
                        }
                    }
                    "image_url" => {
                        let url = it
                            .get("image_url")
                            .and_then(|iu| iu.get("url"))
                            .and_then(Value::as_str)
                            .or_else(|| it.get("image_url").and_then(Value::as_str));
                        if let Some(u) = url {
                            out.push(Content::Image(parse_data_url(u)));
                        }
                    }
                    "input_image" => {
                        let url = it
                            .get("image_url")
                            .and_then(Value::as_str)
                            .or_else(|| it.get("url").and_then(Value::as_str));
                        if let Some(u) = url {
                            out.push(Content::Image(parse_data_url(u)));
                        }
                    }
                    "file" => {
                        let data = it
                            .get("file")
                            .and_then(|f| f.get("file_data"))
                            .and_then(Value::as_str);
                        if let Some(d) = data {
                            let fname = it
                                .get("file")
                                .and_then(|f| f.get("filename"))
                                .and_then(Value::as_str)
                                .map(String::from);
                            if let ImageSource::Base64 { media_type, data } = parse_data_url(d) {
                                out.push(Content::Document {
                                    media_type,
                                    data,
                                    name: fname,
                                });
                            }
                        }
                    }
                    "input_file" => {
                        let data = it.get("file_data").and_then(Value::as_str).unwrap_or("");
                        let name = it.get("filename").and_then(Value::as_str).map(String::from);
                        if let ImageSource::Base64 { media_type, data } = parse_data_url(data) {
                            out.push(Content::Document {
                                media_type,
                                data,
                                name,
                            });
                        }
                    }
                    other => {
                        if !other.is_empty() {
                            req_warn.push(format!("dropped unsupported content part: {other}"));
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Parse an OpenAI Chat Completions request body into IR.
pub fn parse_request(body: &Value) -> Result<Request, String> {
    let mut warnings = Vec::new();
    let mut req = Request {
        model: str_field(body, "model"),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        max_tokens: body
            .get("max_completion_tokens")
            .or_else(|| body.get("max_tokens"))
            .and_then(Value::as_u64)
            .map(|v| v as u32),
        temperature: body.get("temperature").and_then(Value::as_f64),
        top_p: body.get("top_p").and_then(Value::as_f64),
        ..Request::default()
    };

    match body.get("stop") {
        Some(Value::String(s)) => req.stop.push(s.clone()),
        Some(Value::Array(a)) => {
            for s in a {
                if let Some(s) = s.as_str() {
                    req.stop.push(s.to_string());
                }
            }
        }
        _ => {}
    }

    if let Some(rf) = body.get("response_format") {
        match rf.get("type").and_then(Value::as_str).unwrap_or("text") {
            "json_object" => req.response_format = Some(ResponseFormat::JsonObject),
            "json_schema" => {
                let js = rf.get("json_schema").cloned().unwrap_or(Value::Null);
                let name = js
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("response")
                    .to_string();
                let schema = js
                    .get("schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object"}));
                let strict = js.get("strict").and_then(Value::as_bool);
                req.response_format = Some(ResponseFormat::JsonSchema {
                    name,
                    schema,
                    strict,
                });
            }
            _ => {}
        }
    }

    if let Some(e) = body
        .get("reasoning_effort")
        .or_else(|| body.pointer("/reasoning/effort"))
        .and_then(Value::as_str)
    {
        req.effort = Level::parse(e);
    }

    for m in body
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
        match role {
            "system" | "developer" => {
                let text = match m.get("content") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Array(a)) => a
                        .iter()
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                match &mut req.system {
                    Some(s) => {
                        s.push('\n');
                        s.push_str(&text);
                    }
                    None => req.system = Some(text),
                }
            }
            "assistant" => {
                let mut content = Vec::new();
                if let Some(rc) = m.get("reasoning_content").and_then(Value::as_str) {
                    if !rc.is_empty() {
                        content.push(Content::Thinking {
                            text: rc.to_string(),
                            signature: None,
                        });
                    }
                }
                if let Some(c) = m.get("content") {
                    content.extend(parse_content_parts(Some(c), &mut warnings));
                }
                if let Some(tcs) = m.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        let f = tc.get("function").cloned().unwrap_or(Value::Null);
                        let args_raw = f.get("arguments").and_then(Value::as_str).unwrap_or("{}");
                        let input = serde_json::from_str::<Value>(args_raw)
                            .unwrap_or_else(|_| json!({"_raw": args_raw}));
                        content.push(Content::ToolUse {
                            id: str_field(tc, "id"),
                            name: str_field(&f, "name"),
                            input,
                        });
                    }
                }
                req.messages.push(Message {
                    role: Role::Assistant,
                    content,
                });
            }
            "tool" => {
                let text: Vec<Content> = match m.get("content") {
                    Some(Value::String(s)) => vec![Content::Text(s.clone())],
                    Some(Value::Array(a)) => {
                        parse_content_parts(Some(&Value::Array(a.clone())), &mut warnings)
                    }
                    _ => Vec::new(),
                };
                let tr = Content::ToolResult {
                    tool_use_id: str_field(m, "tool_call_id"),
                    content: text,
                    is_error: false,
                };
                // Merge consecutive tool results into one user message.
                if let Some(last) = req.messages.last_mut() {
                    if last.role == Role::User
                        && last
                            .content
                            .iter()
                            .all(|c| matches!(c, Content::ToolResult { .. }))
                    {
                        last.content.push(tr);
                        continue;
                    }
                }
                req.messages.push(Message {
                    role: Role::User,
                    content: vec![tr],
                });
            }
            _ => {
                let content = parse_content_parts(m.get("content"), &mut warnings);
                if !content.is_empty() {
                    req.messages.push(Message {
                        role: Role::User,
                        content,
                    });
                }
            }
        }
    }

    for t in body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let f = t.get("function").cloned().unwrap_or(Value::Null);
        let name = f
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| t.get("name").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        req.tools.push(Tool {
            name,
            description: f
                .get("description")
                .and_then(Value::as_str)
                .map(String::from),
            parameters: f
                .get("parameters")
                .cloned()
                .unwrap_or_else(|| json!({"type":"object","properties":{}})),
        });
    }

    req.tool_choice = match body.get("tool_choice") {
        Some(Value::String(s)) => match s.as_str() {
            "none" => Some(ToolChoice::None),
            "required" => Some(ToolChoice::Required),
            _ => Some(ToolChoice::Auto),
        },
        Some(Value::Object(o)) => o
            .get("function")
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .map(|n| ToolChoice::Specific(n.to_string())),
        _ => None,
    };

    req.warnings = warnings;
    if req.messages.is_empty() {
        return Err("messages: field required".into());
    }
    Ok(req)
}

pub fn render_request(req: &Request) -> Value {
    let mut messages = Vec::new();
    if let Some(sys) = &req.system {
        if !sys.is_empty() {
            messages.push(json!({"role":"system","content":sys}));
        }
    }
    for m in &req.messages {
        match m.role {
            Role::User => {
                let mut parts: Vec<Value> = Vec::new();
                let mut has_image = false;
                for c in &m.content {
                    match c {
                        Content::ToolResult {
                            tool_use_id,
                            content,
                            is_error: _,
                        } => {
                            if !parts.is_empty() {
                                messages.push(json!({"role":"user","content": take_parts(&mut parts, &mut has_image)}));
                            }
                            let text = tool_result_text(content);
                            messages.push(json!({
                                "role":"tool","tool_call_id":tool_use_id,"content":text
                            }));
                        }
                        Content::Text(t) => parts.push(json!({"type":"text","text":t})),
                        Content::Image(src) => {
                            has_image = true;
                            parts.push(
                                json!({"type":"image_url","image_url":{"url": data_url(src)}}),
                            );
                        }
                        Content::Document {
                            media_type, data, ..
                        } => {
                            // non-image docs are sent as text notice; images readable by vision path
                            if media_type.starts_with("image/") {
                                has_image = true;
                                parts.push(json!({"type":"image_url","image_url":{"url":format!("data:{media_type};base64,{data}")}}));
                            } else {
                                parts.push(json!({"type":"text","text":"[document omitted: PDF/other files are not supported by this upstream]"}));
                            }
                        }
                        _ => {}
                    }
                }
                if !parts.is_empty() {
                    messages.push(
                        json!({"role":"user","content": take_parts(&mut parts, &mut has_image)}),
                    );
                }
            }
            Role::Assistant => {
                let mut text = String::new();
                let mut reasoning = String::new();
                let mut tool_calls = Vec::new();
                for c in &m.content {
                    match c {
                        Content::Text(t) => text.push_str(t),
                        Content::Thinking { text: t, .. } => reasoning.push_str(t),
                        Content::ToolUse { id, name, input } => {
                            tool_calls.push(json!({
                                "id": id,
                                "type": "function",
                                "function": {"name": name, "arguments": input.to_string()}
                            }));
                        }
                        _ => {}
                    }
                }
                let mut msg = Map::new();
                msg.insert("role".into(), json!("assistant"));
                if tool_calls.is_empty() {
                    msg.insert("content".into(), json!(text));
                } else {
                    msg.insert(
                        "content".into(),
                        if text.is_empty() {
                            Value::Null
                        } else {
                            json!(text)
                        },
                    );
                    msg.insert("tool_calls".into(), Value::Array(tool_calls));
                }
                if !reasoning.is_empty() {
                    msg.insert("reasoning_content".into(), json!(reasoning));
                }
                messages.push(Value::Object(msg));
            }
        }
    }

    let mut out = Map::new();
    out.insert("model".into(), json!(req.model));
    out.insert("messages".into(), Value::Array(messages));
    if let Some(m) = req.max_tokens {
        out.insert("max_tokens".into(), json!(m));
    }
    if let Some(t) = req.temperature {
        out.insert("temperature".into(), json!(t));
    }
    if let Some(p) = req.top_p {
        out.insert("top_p".into(), json!(p));
    }
    if !req.stop.is_empty() {
        out.insert("stop".into(), json!(req.stop));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({"type":"function","function":{
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters
                }})
            })
            .collect();
        out.insert("tools".into(), Value::Array(tools));
    }
    match &req.tool_choice {
        Some(ToolChoice::Auto) => {
            out.insert("tool_choice".into(), json!("auto"));
        }
        Some(ToolChoice::None) => {
            out.insert("tool_choice".into(), json!("none"));
        }
        Some(ToolChoice::Required) => {
            out.insert("tool_choice".into(), json!("required"));
        }
        Some(ToolChoice::Specific(n)) => {
            out.insert(
                "tool_choice".into(),
                json!({"type":"function","function":{"name":n}}),
            );
        }
        None => {}
    }
    if let Some(level) = req.effort {
        if level != Level::Off {
            out.insert("reasoning_effort".into(), json!(level_to_chat(level)));
        }
    }
    match &req.response_format {
        Some(ResponseFormat::JsonObject) => {
            out.insert("response_format".into(), json!({"type":"json_object"}));
        }
        Some(ResponseFormat::JsonSchema {
            name,
            schema,
            strict,
        }) => {
            out.insert(
                "response_format".into(),
                json!({"type":"json_schema","json_schema":{
                    "name": name, "schema": schema, "strict": strict.unwrap_or(false)
                }}),
            );
        }
        None => {}
    }
    if req.stream {
        out.insert("stream".into(), json!(true));
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Value::Object(out)
}

fn take_parts(parts: &mut Vec<Value>, has_image: &mut bool) -> Value {
    let all_text = parts
        .iter()
        .all(|p| p.get("type").and_then(Value::as_str) == Some("text"));
    if all_text && !*has_image {
        let joined = parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        parts.clear();
        *has_image = false;
        Value::String(joined)
    } else {
        *has_image = false;
        Value::Array(std::mem::take(parts))
    }
}

fn tool_result_text(content: &[Content]) -> String {
    let mut out = String::new();
    for c in content {
        if let Content::Text(t) = c {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(t);
        } else if let Content::Image(_) = c {
            out.push_str("[image]");
        }
    }
    out
}

pub fn stop_reason_to_chat(s: StopReason) -> &'static str {
    match s {
        StopReason::EndTurn => "stop",
        StopReason::MaxTokens => "length",
        StopReason::ToolUse => "tool_calls",
        StopReason::StopSequence => "stop",
        StopReason::Other => "stop",
    }
}

fn chat_stop_reason(s: &str) -> StopReason {
    match s {
        "stop" => StopReason::EndTurn,
        "length" => StopReason::MaxTokens,
        "tool_calls" | "function_call" => StopReason::ToolUse,
        "stop_sequence" => StopReason::StopSequence,
        _ => StopReason::EndTurn,
    }
}

fn chat_usage(u: &Value) -> Usage {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
    Usage {
        input_tokens: n("prompt_tokens"),
        output_tokens: n("completion_tokens"),
        cache_read_tokens: u
            .pointer("/prompt_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        cache_creation_tokens: 0,
    }
}

pub fn render_response(resp: &Response) -> Value {
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut tool_calls = Vec::new();
    for c in &resp.content {
        match c {
            Content::Text(t) => text.push_str(t),
            Content::Thinking { text: t, .. } => reasoning.push_str(t),
            Content::ToolUse { id, name, input } => tool_calls.push(json!({
                "id": id, "type":"function",
                "function": {"name": name, "arguments": input.to_string()}
            })),
            _ => {}
        }
    }
    let mut msg = Map::new();
    msg.insert("role".into(), json!("assistant"));
    msg.insert(
        "content".into(),
        if text.is_empty() && !tool_calls.is_empty() {
            Value::Null
        } else {
            json!(text)
        },
    );
    if !tool_calls.is_empty() {
        msg.insert("tool_calls".into(), Value::Array(tool_calls));
    }
    if !reasoning.is_empty() {
        msg.insert("reasoning_content".into(), json!(reasoning));
    }
    json!({
        "id": resp.id,
        "object": "chat.completion",
        "created": chrono::Utc::now().timestamp(),
        "model": resp.model,
        "choices": [{
            "index": 0,
            "message": msg,
            "finish_reason": resp.stop_reason.map(stop_reason_to_chat)
        }],
        "usage": {
            "prompt_tokens": resp.usage.input_tokens,
            "completion_tokens": resp.usage.output_tokens,
            "total_tokens": resp.usage.input_tokens + resp.usage.output_tokens
        }
    })
}

/// Parse a non-streaming Chat Completions response body into IR.
pub fn parse_response(body: &Value) -> Result<Response, String> {
    let choice = body
        .get("choices")
        .and_then(|c| c.get(0))
        .ok_or_else(|| "upstream response has no choices".to_string())?;
    let msg = choice.get("message").cloned().unwrap_or(Value::Null);
    let mut content = Vec::new();
    if let Some(rc) = msg.get("reasoning_content").and_then(Value::as_str) {
        if !rc.is_empty() {
            content.push(Content::Thinking {
                text: rc.to_string(),
                signature: None,
            });
        }
    }
    if let Some(t) = msg.get("content").and_then(Value::as_str) {
        if !t.is_empty() {
            content.push(Content::Text(t.to_string()));
        }
    }
    if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
        for tc in tcs {
            let f = tc.get("function").cloned().unwrap_or(Value::Null);
            let raw = f.get("arguments").and_then(Value::as_str).unwrap_or("{}");
            let input = serde_json::from_str(raw).unwrap_or_else(|_| json!({"_raw": raw}));
            content.push(Content::ToolUse {
                id: str_field(tc, "id"),
                name: str_field(&f, "name"),
                input,
            });
        }
    }
    let stop = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .map(chat_stop_reason);
    Ok(Response {
        id: str_field(body, "id"),
        model: str_field(body, "model"),
        content,
        stop_reason: stop,
        usage: body.get("usage").map(chat_usage).unwrap_or_default(),
    })
}

/// Incremental parser for OpenAI Chat Completions SSE chunks.
pub struct ChatStreamParser {
    started: bool,
    tool_ids: Vec<String>,
    stop: Option<StopReason>,
    usage: Usage,
}

impl ChatStreamParser {
    pub fn new() -> Self {
        Self {
            started: false,
            tool_ids: Vec::new(),
            stop: None,
            usage: Usage::default(),
        }
    }

    pub fn on_line(&mut self, line: &str, out: &mut Vec<StreamEvent>) {
        let Some(payload) = line.strip_prefix("data:") else {
            return;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        self.on_chunk(&v, out);
    }

    pub fn on_chunk(&mut self, v: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("upstream stream error");
            out.push(StreamEvent::Error(msg.to_string()));
            return;
        }
        if !self.started {
            self.started = true;
            out.push(StreamEvent::Start {
                id: str_field(v, "id"),
                model: str_field(v, "model"),
                usage: None,
            });
        }
        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            let parsed = chat_usage(u);
            self.usage = parsed.clone();
            out.push(StreamEvent::Usage(parsed));
        }
        let Some(choices) = v.get("choices").and_then(Value::as_array) else {
            return;
        };
        for ch in choices {
            let delta = ch.get("delta").cloned().unwrap_or(Value::Null);
            if let Some(rc) = delta.get("reasoning_content").and_then(Value::as_str) {
                if !rc.is_empty() {
                    out.push(StreamEvent::ThinkingDelta(rc.to_string()));
                }
            }
            if let Some(t) = delta.get("content").and_then(Value::as_str) {
                if !t.is_empty() {
                    out.push(StreamEvent::TextDelta(t.to_string()));
                }
            }
            if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                for tc in tcs {
                    let index = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let id = tc
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = tc
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if self.tool_ids.len() <= index {
                        while self.tool_ids.len() <= index {
                            self.tool_ids.push(String::new());
                        }
                        self.tool_ids[index] = if id.is_empty() {
                            new_id("call_")
                        } else {
                            id.clone()
                        };
                        out.push(StreamEvent::ToolStart {
                            index,
                            id: self.tool_ids[index].clone(),
                            name: name.clone(),
                        });
                    } else if !id.is_empty() && self.tool_ids[index].is_empty() {
                        self.tool_ids[index] = id.clone();
                    }
                    if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str) {
                        if !args.is_empty() {
                            out.push(StreamEvent::ToolArgs {
                                index,
                                delta: args.to_string(),
                            });
                        }
                    }
                }
            }
            if let Some(fr) = ch.get("finish_reason").and_then(Value::as_str) {
                self.stop = Some(chat_stop_reason(fr));
            }
        }
    }

    pub fn finish(&mut self, out: &mut Vec<StreamEvent>) {
        if let Some(s) = self.stop.take() {
            out.push(StreamEvent::Stop(s));
        }
    }
}

/// Streaming formatter: IR events -> OpenAI Chat Completions SSE chunks.
pub struct ChatSse {
    id: String,
    model: String,
    created: i64,
    started: bool,
    tool_indices: std::collections::HashMap<usize, usize>,
    next_tool: usize,
    saw_tool: bool,
    stop: Option<StopReason>,
    usage: Usage,
}

impl ChatSse {
    pub fn new() -> Self {
        Self {
            id: new_id("chatcmpl-"),
            model: String::new(),
            created: chrono::Utc::now().timestamp(),
            started: false,
            tool_indices: std::collections::HashMap::new(),
            next_tool: 0,
            saw_tool: false,
            stop: None,
            usage: Usage::default(),
        }
    }

    fn chunk(&self, delta: Value, finish: Option<&str>) -> String {
        let v = json!({
            "id": self.id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [{"index":0,"delta":delta,"finish_reason":finish}]
        });
        format!("data: {v}\n\n")
    }

    fn ensure_started(&mut self, out: &mut String) {
        if !self.started {
            self.started = true;
            out.push_str(&self.chunk(json!({"role":"assistant","content":""}), None));
        }
    }

    pub fn on_event(&mut self, ev: StreamEvent, out: &mut String) {
        match ev {
            StreamEvent::Start { id, model, usage } => {
                if !id.is_empty() {
                    self.id = id;
                }
                if !model.is_empty() {
                    self.model = model;
                }
                if let Some(u) = usage {
                    self.usage = u;
                }
                self.ensure_started(out);
            }
            StreamEvent::TextDelta(t) => {
                self.ensure_started(out);
                out.push_str(&self.chunk(json!({"content": t}), None));
            }
            StreamEvent::ThinkingDelta(t) => {
                self.ensure_started(out);
                out.push_str(&self.chunk(json!({"reasoning_content": t}), None));
            }
            StreamEvent::SignatureDelta(_) => {}
            StreamEvent::ToolStart { index, id, name } => {
                self.ensure_started(out);
                self.saw_tool = true;
                let ord = if let Some(&i) = self.tool_indices.get(&index) {
                    i
                } else {
                    let i = self.next_tool;
                    self.next_tool += 1;
                    self.tool_indices.insert(index, i);
                    i
                };
                out.push_str(&self.chunk(
                    json!({"tool_calls":[{"index":ord,"id":id,"type":"function","function":{"name":name,"arguments":""}}]}),
                    None,
                ));
            }
            StreamEvent::ToolArgs { index, delta } => {
                self.ensure_started(out);
                self.saw_tool = true;
                let ord = if let Some(&i) = self.tool_indices.get(&index) {
                    i
                } else {
                    let i = self.next_tool;
                    self.next_tool += 1;
                    self.tool_indices.insert(index, i);
                    i
                };
                out.push_str(&self.chunk(
                    json!({"tool_calls":[{"index":ord,"function":{"arguments":delta}}]}),
                    None,
                ));
            }
            StreamEvent::Usage(u) => {
                self.usage = u;
            }
            StreamEvent::Stop(r) => {
                self.stop = Some(r);
            }
            StreamEvent::Error(msg) => {
                out.push_str(&format!(
                    "data: {}\n\n",
                    json!({"error":{"message":msg,"type":"upstream_error"}})
                ));
            }
        }
    }

    pub fn finish(&mut self, out: &mut String) {
        self.ensure_started(out);
        let mut stop = self.stop.unwrap_or(StopReason::EndTurn);
        if self.saw_tool && stop == StopReason::EndTurn {
            stop = StopReason::ToolUse;
        }
        out.push_str(&self.chunk(json!({}), Some(stop_reason_to_chat(stop))));
        let usage = json!({
            "id": self.id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [],
            "usage": {
                "prompt_tokens": self.usage.input_tokens,
                "completion_tokens": self.usage.output_tokens,
                "total_tokens": self.usage.input_tokens + self.usage.output_tokens
            }
        });
        out.push_str(&format!("data: {usage}\n\n"));
        out.push_str("data: [DONE]\n\n");
    }
}

impl Default for ChatStreamParser {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for ChatSse {
    fn default() -> Self {
        Self::new()
    }
}
