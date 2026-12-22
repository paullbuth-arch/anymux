use crate::capabilities::Level;
use crate::ir::*;
use serde_json::{json, Value};

/// Parse an Anthropic Messages request body into IR.
pub fn parse_request(body: &Value) -> Result<Request, String> {
    let mut req = Request {
        model: str_field(body, "model"),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        max_tokens: body
            .get("max_tokens")
            .and_then(Value::as_u64)
            .map(|v| v as u32),
        temperature: body.get("temperature").and_then(Value::as_f64),
        top_p: body.get("top_p").and_then(Value::as_f64),
        ..Request::default()
    };

    match body.get("system") {
        Some(Value::String(s)) => req.system = Some(s.clone()),
        Some(Value::Array(blocks)) => {
            let mut parts = Vec::new();
            for b in blocks {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    parts.push(t.to_string());
                }
            }
            if !parts.is_empty() {
                req.system = Some(parts.join("\n"));
            }
        }
        _ => {}
    }

    if let Some(stop) = body.get("stop_sequences") {
        if let Some(arr) = stop.as_array() {
            req.stop = arr
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
        }
    }

    for m in body
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let role = match m.get("role").and_then(Value::as_str) {
            Some("assistant") => Role::Assistant,
            _ => Role::User,
        };
        let mut content = Vec::new();
        match m.get("content") {
            Some(Value::String(s)) => content.push(Content::Text(s.clone())),
            Some(Value::Array(blocks)) => {
                for b in blocks {
                    let ty = b.get("type").and_then(Value::as_str).unwrap_or("");
                    match ty {
                        "text" => {
                            if let Some(t) = b.get("text").and_then(Value::as_str) {
                                content.push(Content::Text(t.to_string()));
                            }
                        }
                        "thinking" => {
                            let t = b
                                .get("thinking")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let sig = b.get("signature").and_then(Value::as_str).map(String::from);
                            content.push(Content::Thinking {
                                text: t,
                                signature: sig,
                            });
                        }
                        "image" => {
                            if let Some(src) = b.get("source") {
                                match src.get("type").and_then(Value::as_str) {
                                    Some("base64") => {
                                        content.push(Content::Image(ImageSource::Base64 {
                                            media_type: str_field(src, "media_type"),
                                            data: str_field(src, "data"),
                                        }))
                                    }
                                    Some("url") => content.push(Content::Image(ImageSource::Url(
                                        str_field(src, "url"),
                                    ))),
                                    _ => {
                                        req.warnings.push("dropped unsupported image source".into())
                                    }
                                }
                            }
                        }
                        "document" => {
                            if let Some(src) = b.get("source") {
                                if src.get("type").and_then(Value::as_str) == Some("base64") {
                                    content.push(Content::Document {
                                        media_type: str_field(src, "media_type"),
                                        data: str_field(src, "data"),
                                        name: None,
                                    });
                                } else {
                                    req.warnings.push(
                                        "document block with non-base64 source dropped".into(),
                                    );
                                }
                            }
                        }
                        "tool_use" => {
                            content.push(Content::ToolUse {
                                id: str_field(b, "id"),
                                name: str_field(b, "name"),
                                input: b.get("input").cloned().unwrap_or_else(|| json!({})),
                            });
                        }
                        "tool_result" => {
                            let mut inner = Vec::new();
                            match b.get("content") {
                                Some(Value::String(s)) => inner.push(Content::Text(s.clone())),
                                Some(Value::Array(items)) => {
                                    for it in items {
                                        match it.get("type").and_then(Value::as_str) {
                                            Some("text") => {
                                                if let Some(t) =
                                                    it.get("text").and_then(Value::as_str)
                                                {
                                                    inner.push(Content::Text(t.to_string()));
                                                }
                                            }
                                            Some("image") => {
                                                if let Some(src) = it.get("source") {
                                                    if src.get("type").and_then(Value::as_str)
                                                        == Some("base64")
                                                    {
                                                        inner.push(Content::Image(
                                                            ImageSource::Base64 {
                                                                media_type: str_field(
                                                                    src,
                                                                    "media_type",
                                                                ),
                                                                data: str_field(src, "data"),
                                                            },
                                                        ));
                                                    }
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                _ => {}
                            }
                            content.push(Content::ToolResult {
                                tool_use_id: str_field(b, "tool_use_id"),
                                content: inner,
                                is_error: b
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            });
                        }
                        "redacted_thinking" => {}
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        req.messages.push(Message { role, content });
    }

    for t in body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = str_field(t, "name");
        if name.is_empty() {
            continue;
        }
        req.tools.push(Tool {
            name,
            description: t
                .get("description")
                .and_then(Value::as_str)
                .map(String::from),
            parameters: t
                .get("input_schema")
                .cloned()
                .unwrap_or_else(|| json!({"type":"object","properties":{}})),
        });
    }

    if let Some(tc) = body.get("tool_choice") {
        let ty = tc.get("type").and_then(Value::as_str).unwrap_or("auto");
        req.tool_choice = Some(match ty {
            "none" => ToolChoice::None,
            "any" => ToolChoice::Required,
            "tool" => ToolChoice::Specific(str_field(tc, "name")),
            _ => ToolChoice::Auto,
        });
    }

    if let Some(oc) = body.get("output_config") {
        if let Some(e) = oc.get("effort").and_then(Value::as_str) {
            req.effort = Level::parse(e);
        }
    }
    if let Some(t) = body.get("thinking") {
        if t.get("type").and_then(Value::as_str) == Some("enabled") {
            req.thinking_budget = t
                .get("budget_tokens")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
        }
    }

    if req.messages.is_empty() {
        return Err("messages: field required".into());
    }
    Ok(req)
}

pub fn map_stop_reason(s: &str) -> StopReason {
    stop_reason_from_str(s)
}

pub fn stop_reason_str(s: StopReason) -> &'static str {
    match s {
        StopReason::EndTurn => "end_turn",
        StopReason::MaxTokens => "max_tokens",
        StopReason::ToolUse => "tool_use",
        StopReason::StopSequence => "stop_sequence",
        StopReason::Other => "end_turn",
    }
}

pub fn render_response(resp: &Response) -> Value {
    let content: Vec<Value> = resp
        .content
        .iter()
        .filter_map(|c| match c {
            Content::Text(t) => Some(json!({"type":"text","text":t})),
            Content::Thinking { text, signature } => Some(json!({
                "type":"thinking",
                "thinking": text,
                "signature": signature.as_deref().unwrap_or("")
            })),
            Content::ToolUse { id, name, input } => Some(json!({
                "type":"tool_use","id":id,"name":name,"input":input
            })),
            _ => None,
        })
        .collect();
    json!({
        "id": resp.id,
        "type": "message",
        "role": "assistant",
        "model": resp.model,
        "content": content,
        "stop_reason": resp.stop_reason.map(stop_reason_str),
        "stop_sequence": null,
        "usage": {
            "input_tokens": resp.usage.input_tokens,
            "output_tokens": resp.usage.output_tokens,
            "cache_read_input_tokens": resp.usage.cache_read_tokens,
            "cache_creation_input_tokens": resp.usage.cache_creation_tokens
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum OpenBlock {
    None,
    Text,
    Thinking,
}

struct ToolBuf {
    id: String,
    name: String,
    args: String,
}

/// Streaming formatter: turns IR StreamEvents into Anthropic SSE frames.
/// Text and thinking stream incrementally; tool calls are buffered and emitted as complete
/// sequential blocks at finish, because Anthropic SSE requires strictly sequential blocks and
/// OpenAI-style streams can interleave tool-call deltas across indices.
pub struct AnthropicSse {
    started: bool,
    block_index: i32,
    open: OpenBlock,
    tools: Vec<ToolBuf>,
    stop_reason: Option<StopReason>,
    input_tokens: u32,
    output_tokens: u32,
    cache_read: u32,
    cache_create: u32,
}

impl AnthropicSse {
    pub fn new() -> Self {
        Self {
            started: false,
            block_index: -1,
            open: OpenBlock::None,
            tools: Vec::new(),
            stop_reason: None,
            input_tokens: 0,
            output_tokens: 0,
            cache_read: 0,
            cache_create: 0,
        }
    }

    fn emit(out: &mut String, event: &str, data: &Value) {
        out.push_str(&format!("event: {event}\ndata: {data}\n\n"));
    }

    fn ensure_started(&mut self, out: &mut String) {
        if !self.started {
            self.on_event(
                StreamEvent::Start {
                    id: new_id("msg_"),
                    model: String::new(),
                    usage: None,
                },
                out,
            );
        }
    }

    fn close_open(&mut self, out: &mut String) {
        if self.open != OpenBlock::None {
            Self::emit(
                out,
                "content_block_stop",
                &json!({"type":"content_block_stop","index": self.block_index}),
            );
            self.open = OpenBlock::None;
        }
    }

    fn next_index(&mut self) -> i32 {
        self.block_index += 1;
        self.block_index
    }

    pub fn on_event(&mut self, ev: StreamEvent, out: &mut String) {
        match ev {
            StreamEvent::Start { id, model, usage } => {
                if let Some(u) = usage {
                    self.input_tokens = u.input_tokens;
                    self.output_tokens = u.output_tokens;
                    self.cache_read = u.cache_read_tokens;
                    self.cache_create = u.cache_creation_tokens;
                }
                if self.started {
                    return;
                }
                self.started = true;
                Self::emit(
                    out,
                    "message_start",
                    &json!({
                        "type":"message_start",
                        "message": {
                            "id": id,
                            "type": "message",
                            "role": "assistant",
                            "model": model,
                            "content": [],
                            "stop_reason": null,
                            "stop_sequence": null,
                            "usage": {
                                "input_tokens": self.input_tokens,
                                "output_tokens": self.output_tokens,
                                "cache_read_input_tokens": self.cache_read,
                                "cache_creation_input_tokens": self.cache_create,
                            }
                        }
                    }),
                );
            }
            StreamEvent::TextDelta(text) => {
                self.ensure_started(out);
                if self.open != OpenBlock::Text {
                    self.close_open(out);
                    let idx = self.next_index();
                    self.open = OpenBlock::Text;
                    Self::emit(
                        out,
                        "content_block_start",
                        &json!({"type":"content_block_start","index":idx,"content_block":{"type":"text","text":""}}),
                    );
                }
                Self::emit(
                    out,
                    "content_block_delta",
                    &json!({"type":"content_block_delta","index":self.block_index,"delta":{"type":"text_delta","text":text}}),
                );
            }
            StreamEvent::ThinkingDelta(text) => {
                self.ensure_started(out);
                if self.open != OpenBlock::Thinking {
                    self.close_open(out);
                    let idx = self.next_index();
                    self.open = OpenBlock::Thinking;
                    Self::emit(
                        out,
                        "content_block_start",
                        &json!({"type":"content_block_start","index":idx,"content_block":{"type":"thinking","thinking":""}}),
                    );
                }
                Self::emit(
                    out,
                    "content_block_delta",
                    &json!({"type":"content_block_delta","index":self.block_index,"delta":{"type":"thinking_delta","thinking":text}}),
                );
            }
            StreamEvent::SignatureDelta(sig) => {
                self.ensure_started(out);
                if self.open == OpenBlock::Thinking {
                    Self::emit(
                        out,
                        "content_block_delta",
                        &json!({"type":"content_block_delta","index":self.block_index,"delta":{"type":"signature_delta","signature":sig}}),
                    );
                }
            }
            StreamEvent::ToolStart { index, id, name } => {
                while self.tools.len() <= index {
                    self.tools.push(ToolBuf {
                        id: new_id("toolu_"),
                        name: String::new(),
                        args: String::new(),
                    });
                }
                self.tools[index].id = id;
                self.tools[index].name = name;
            }
            StreamEvent::ToolArgs { index, delta } => {
                while self.tools.len() <= index {
                    self.tools.push(ToolBuf {
                        id: new_id("toolu_"),
                        name: String::new(),
                        args: String::new(),
                    });
                }
                self.tools[index].args.push_str(&delta);
            }
            StreamEvent::Usage(u) => {
                self.input_tokens = self.input_tokens.max(u.input_tokens);
                self.output_tokens = self.output_tokens.max(u.output_tokens);
                self.cache_read = self.cache_read.max(u.cache_read_tokens);
                self.cache_create = self.cache_create.max(u.cache_creation_tokens);
            }
            StreamEvent::Stop(r) => {
                self.stop_reason = Some(r);
            }
            StreamEvent::Error(msg) => {
                Self::emit(
                    out,
                    "error",
                    &json!({"type":"error","error":{"type":"api_error","message":msg}}),
                );
            }
        }
    }

    pub fn finish(&mut self, out: &mut String) {
        self.ensure_started(out);
        self.close_open(out);
        let mut tools = std::mem::take(&mut self.tools);
        for t in tools.drain(..) {
            let idx = self.next_index();
            Self::emit(
                out,
                "content_block_start",
                &json!({"type":"content_block_start","index":idx,"content_block":{"type":"tool_use","id":t.id,"name":t.name,"input":{}}}),
            );
            let args = if t.args.trim().is_empty() {
                "{}".to_string()
            } else {
                t.args.clone()
            };
            Self::emit(
                out,
                "content_block_delta",
                &json!({"type":"content_block_delta","index":idx,"delta":{"type":"input_json_delta","partial_json":args}}),
            );
            Self::emit(
                out,
                "content_block_stop",
                &json!({"type":"content_block_stop","index":idx}),
            );
        }
        if self.stop_reason == Some(StopReason::ToolUse) && self.block_index >= 0 {
            // tools were emitted; nothing else to do
        }
        Self::emit(
            out,
            "message_delta",
            &json!({
                "type":"message_delta",
                "delta":{"stop_reason": stop_reason_str(self.stop_reason.unwrap_or(StopReason::EndTurn)), "stop_sequence": null},
                "usage": {
                    "input_tokens": self.input_tokens,
                    "output_tokens": self.output_tokens,
                    "cache_read_input_tokens": self.cache_read,
                    "cache_creation_input_tokens": self.cache_create,
                }
            }),
        );
        Self::emit(out, "message_stop", &json!({"type":"message_stop"}));
    }
}

/// Parse Anthropic SSE into IR events (used for observing native passthrough streams and tests).
pub struct AnthropicSseParser {
    started: bool,
    tool_count: usize,
    block_to_tool: std::collections::HashMap<u64, usize>,
}

impl AnthropicSseParser {
    pub fn new() -> Self {
        Self {
            started: false,
            tool_count: 0,
            block_to_tool: std::collections::HashMap::new(),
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
        self.on_event(&v, out);
    }

    pub fn on_event(&mut self, v: &Value, out: &mut Vec<StreamEvent>) {
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                let msg = v.get("message").cloned().unwrap_or(Value::Null);
                if !self.started {
                    self.started = true;
                    out.push(StreamEvent::Start {
                        id: str_field(&msg, "id"),
                        model: str_field(&msg, "model"),
                        usage: msg.get("usage").map(parse_usage),
                    });
                }
            }
            "content_block_start" => {
                let cb = v.get("content_block").cloned().unwrap_or(Value::Null);
                if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                    let block = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let ord = self.tool_count;
                    self.tool_count += 1;
                    self.block_to_tool.insert(block, ord);
                    out.push(StreamEvent::ToolStart {
                        index: ord,
                        id: str_field(&cb, "id"),
                        name: str_field(&cb, "name"),
                    });
                }
            }
            "content_block_delta" => {
                let d = v.get("delta").cloned().unwrap_or(Value::Null);
                match d.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text_delta" => {
                        if let Some(t) = d.get("text").and_then(Value::as_str) {
                            out.push(StreamEvent::TextDelta(t.to_string()));
                        }
                    }
                    "thinking_delta" => {
                        if let Some(t) = d.get("thinking").and_then(Value::as_str) {
                            out.push(StreamEvent::ThinkingDelta(t.to_string()));
                        }
                    }
                    "signature_delta" => {
                        if let Some(t) = d.get("signature").and_then(Value::as_str) {
                            if !t.is_empty() {
                                out.push(StreamEvent::SignatureDelta(t.to_string()));
                            }
                        }
                    }
                    "input_json_delta" => {
                        if let Some(t) = d.get("partial_json").and_then(Value::as_str) {
                            let block = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                            if let Some(&ord) = self.block_to_tool.get(&block) {
                                out.push(StreamEvent::ToolArgs {
                                    index: ord,
                                    delta: t.to_string(),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(u) = v.get("usage") {
                    out.push(StreamEvent::Usage(parse_usage(u)));
                }
                if let Some(r) = v
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    out.push(StreamEvent::Stop(map_stop_reason(r)));
                }
            }
            "error" => {
                let msg = v
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("upstream error");
                out.push(StreamEvent::Error(msg.to_string()));
            }
            _ => {}
        }
    }
}

pub fn parse_usage(u: &Value) -> Usage {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
    Usage {
        input_tokens: n("input_tokens"),
        output_tokens: n("output_tokens"),
        cache_read_tokens: n("cache_read_input_tokens"),
        cache_creation_tokens: n("cache_creation_input_tokens"),
    }
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Render an IR request as an Anthropic Messages body.
pub fn render_request(req: &Request) -> Value {
    let mut messages: Vec<Value> = Vec::new();
    for m in &req.messages {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        let mut blocks: Vec<Value> = Vec::new();
        let mut only_text = true;
        for c in &m.content {
            match c {
                Content::Text(t) => blocks.push(json!({"type":"text","text":t})),
                Content::Thinking { text, signature } => {
                    only_text = false;
                    match signature {
                        Some(s) if !s.is_empty() => {
                            blocks.push(json!({"type":"thinking","thinking":text,"signature":s}))
                        }
                        _ => {
                            // Anthropic rejects thinking blocks without a signature; downgrade
                            // to a short text note for converted history.
                            blocks.push(json!({"type":"text","text":text}));
                        }
                    }
                }
                Content::Image(src) => {
                    only_text = false;
                    match src {
                        ImageSource::Base64 { media_type, data } => blocks.push(
                            json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}}),
                        ),
                        ImageSource::Url(u) => {
                            blocks.push(json!({"type":"image","source":{"type":"url","url":u}}))
                        }
                    }
                }
                Content::Document {
                    media_type, data, ..
                } => {
                    only_text = false;
                    blocks.push(json!({
                        "type":"document",
                        "source":{"type":"base64","media_type":media_type,"data":data}
                    }));
                }
                Content::ToolUse { id, name, input } => {
                    only_text = false;
                    blocks.push(json!({"type":"tool_use","id":id,"name":name,"input":input}));
                }
                Content::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => {
                    only_text = false;
                    let inner: Vec<Value> = content
                        .iter()
                        .filter_map(|ic| match ic {
                            Content::Text(t) => Some(json!({"type":"text","text":t})),
                            Content::Image(ImageSource::Base64 { media_type, data }) => Some(
                                json!({"type":"image","source":{"type":"base64","media_type":media_type,"data":data}}),
                            ),
                            _ => None,
                        })
                        .collect();
                    let mut block = json!({
                        "type":"tool_result","tool_use_id":tool_use_id,"content":inner
                    });
                    if *is_error {
                        block["is_error"] = json!(true);
                    }
                    blocks.push(block);
                }
            }
        }
        if role == "user" && only_text {
            let text = blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            messages.push(json!({"role":role,"content":text}));
        } else {
            messages.push(json!({"role":role,"content":blocks}));
        }
    }
    let mut out = serde_json::Map::new();
    out.insert("model".into(), json!(req.model));
    out.insert("max_tokens".into(), json!(req.max_tokens.unwrap_or(4096)));
    if let Some(sys) = &req.system {
        if !sys.is_empty() {
            out.insert("system".into(), json!(sys));
        }
    }
    out.insert("messages".into(), Value::Array(messages));
    if let Some(t) = req.temperature {
        out.insert("temperature".into(), json!(t));
    }
    if let Some(p) = req.top_p {
        out.insert("top_p".into(), json!(p));
    }
    if !req.stop.is_empty() {
        out.insert("stop_sequences".into(), json!(req.stop));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                let mut v = json!({"name":t.name,"input_schema":t.parameters});
                if let Some(d) = &t.description {
                    v["description"] = json!(d);
                }
                v
            })
            .collect();
        out.insert("tools".into(), Value::Array(tools));
    }
    match &req.tool_choice {
        Some(ToolChoice::Auto) => {
            out.insert("tool_choice".into(), json!({"type":"auto"}));
        }
        Some(ToolChoice::None) => {
            out.insert("tool_choice".into(), json!({"type":"none"}));
        }
        Some(ToolChoice::Required) => {
            out.insert("tool_choice".into(), json!({"type":"any"}));
        }
        Some(ToolChoice::Specific(n)) => {
            out.insert("tool_choice".into(), json!({"type":"tool","name":n}));
        }
        None => {}
    }
    if let Some(level) = req.effort {
        out.insert("output_config".into(), json!({"effort": level.as_str()}));
    }
    if req.stream {
        out.insert("stream".into(), json!(true));
    }
    Value::Object(out)
}

/// Parse a non-streaming Anthropic Messages response body into IR.
pub fn parse_response(body: &Value) -> Result<Response, String> {
    if let Some(err) = body.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("upstream error");
        return Err(msg.to_string());
    }
    let mut content = Vec::new();
    for b in body
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match b.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    content.push(Content::Text(t.to_string()));
                }
            }
            "thinking" => {
                content.push(Content::Thinking {
                    text: b
                        .get("thinking")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    signature: b.get("signature").and_then(Value::as_str).map(String::from),
                });
            }
            "tool_use" => {
                content.push(Content::ToolUse {
                    id: str_field(b, "id"),
                    name: str_field(b, "name"),
                    input: b.get("input").cloned().unwrap_or_else(|| json!({})),
                });
            }
            _ => {}
        }
    }
    Ok(Response {
        id: str_field(body, "id"),
        model: str_field(body, "model"),
        content,
        stop_reason: body
            .get("stop_reason")
            .and_then(Value::as_str)
            .map(map_stop_reason),
        usage: body.get("usage").map(parse_usage).unwrap_or_default(),
    })
}

impl Default for AnthropicSse {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for AnthropicSseParser {
    fn default() -> Self {
        Self::new()
    }
}
