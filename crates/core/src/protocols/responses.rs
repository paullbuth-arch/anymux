use crate::capabilities::Level;
use crate::ir::*;
use serde_json::{json, Value};

fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn parse_parts(v: &Value, warnings: &mut Vec<String>) -> Vec<Content> {
    let mut out = Vec::new();
    match v {
        Value::String(s) => out.push(Content::Text(s.clone())),
        Value::Array(items) => {
            for it in items {
                match it.get("type").and_then(Value::as_str).unwrap_or("") {
                    "input_text" | "output_text" | "text" => {
                        if let Some(t) = it.get("text").and_then(Value::as_str) {
                            out.push(Content::Text(t.to_string()));
                        }
                    }
                    "refusal" => {
                        if let Some(t) = it.get("refusal").and_then(Value::as_str) {
                            out.push(Content::Text(t.to_string()));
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
                    "input_file" => {
                        let data = it.get("file_data").and_then(Value::as_str).unwrap_or("");
                        let name = it.get("filename").and_then(Value::as_str).map(String::from);
                        if let Some(file_id) = it.get("file_id").and_then(Value::as_str) {
                            warnings.push(format!(
                                "input_file via file_id ({file_id}) cannot be forwarded cross-provider"
                            ));
                        } else if let ImageSource::Base64 { media_type, data } =
                            parse_data_url(data)
                        {
                            out.push(Content::Document {
                                media_type,
                                data,
                                name,
                            });
                        }
                    }
                    "reasoning" | "item_reference" => {}
                    other => warnings.push(format!("dropped unsupported input part: {other}")),
                }
            }
        }
        _ => {}
    }
    out
}

/// Parse an OpenAI Responses request body into IR.
pub fn parse_request(body: &Value) -> Result<Request, String> {
    let mut warnings = Vec::new();
    let mut req = Request {
        model: str_field(body, "model"),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        max_tokens: body
            .get("max_output_tokens")
            .and_then(Value::as_u64)
            .map(|v| v as u32),
        temperature: body.get("temperature").and_then(Value::as_f64),
        top_p: body.get("top_p").and_then(Value::as_f64),
        ..Request::default()
    };
    if let Some(ins) = body.get("instructions").and_then(Value::as_str) {
        if !ins.is_empty() {
            req.system = Some(ins.to_string());
        }
    }
    if let Some(e) = body.pointer("/reasoning/effort").and_then(Value::as_str) {
        req.effort = Level::parse(e);
    }
    if let Some(fmt) = body.pointer("/text/format") {
        match fmt.get("type").and_then(Value::as_str).unwrap_or("text") {
            "json_object" => req.response_format = Some(ResponseFormat::JsonObject),
            "json_schema" => {
                let name = fmt
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("response")
                    .to_string();
                let schema = fmt
                    .get("schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object"}));
                let strict = fmt.get("strict").and_then(Value::as_bool);
                req.response_format = Some(ResponseFormat::JsonSchema {
                    name,
                    schema,
                    strict,
                });
            }
            _ => {}
        }
    }

    match body.get("input") {
        Some(Value::String(s)) => req.messages.push(Message {
            role: Role::User,
            content: vec![Content::Text(s.clone())],
        }),
        Some(Value::Array(items)) => {
            for it in items {
                let ty = it.get("type").and_then(Value::as_str).unwrap_or("");
                match ty {
                    "function_call" => {
                        let raw = it.get("arguments").and_then(Value::as_str).unwrap_or("{}");
                        let input =
                            serde_json::from_str(raw).unwrap_or_else(|_| json!({"_raw": raw}));
                        let call = Content::ToolUse {
                            id: it
                                .get("call_id")
                                .and_then(Value::as_str)
                                .or_else(|| it.get("id").and_then(Value::as_str))
                                .unwrap_or("")
                                .to_string(),
                            name: str_field(it, "name"),
                            input,
                        };
                        push_assistant(&mut req.messages, call);
                    }
                    "function_call_output" => {
                        let out = match it.get("output") {
                            Some(Value::String(s)) => vec![Content::Text(s.clone())],
                            Some(other) => parse_parts(other, &mut warnings),
                            None => Vec::new(),
                        };
                        let tr = Content::ToolResult {
                            tool_use_id: str_field(it, "call_id"),
                            content: out,
                            is_error: false,
                        };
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
                    "reasoning" => {}
                    _ => {
                        // Message item: {role, content}
                        let role = match it.get("role").and_then(Value::as_str) {
                            Some("assistant") => Role::Assistant,
                            _ => Role::User,
                        };
                        let content = it
                            .get("content")
                            .map(|c| parse_parts(c, &mut warnings))
                            .unwrap_or_default();
                        if content.is_empty() {
                            continue;
                        }
                        if role == Role::User {
                            req.messages.push(Message { role, content });
                        } else {
                            for c in content {
                                push_assistant(&mut req.messages, c);
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }

    for t in body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let ty = t.get("type").and_then(Value::as_str).unwrap_or("function");
        if ty != "function" && t.get("name").is_none() {
            // built-in tools (web_search, file_search, ...) have no cross-provider equivalent
            warnings.push(format!("dropped built-in tool: {ty}"));
            continue;
        }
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
            .get("name")
            .and_then(Value::as_str)
            .map(|n| ToolChoice::Specific(n.to_string())),
        _ => None,
    };

    req.warnings = warnings;
    if req.messages.is_empty() {
        return Err("input: field required".into());
    }
    Ok(req)
}

fn push_assistant(messages: &mut Vec<Message>, c: Content) {
    if let Some(last) = messages.last_mut() {
        if last.role == Role::Assistant {
            last.content.push(c);
            return;
        }
    }
    messages.push(Message {
        role: Role::Assistant,
        content: vec![c],
    });
}

pub fn render_request(req: &Request) -> Value {
    let mut input: Vec<Value> = Vec::new();
    for m in &req.messages {
        match m.role {
            Role::User => {
                let mut parts: Vec<Value> = Vec::new();
                let flush = |parts: &mut Vec<Value>, input: &mut Vec<Value>| {
                    if parts.is_empty() {
                        return;
                    }
                    let all_text = parts
                        .iter()
                        .all(|p| p.get("type").and_then(Value::as_str) == Some("input_text"));
                    if all_text {
                        let text = parts
                            .iter()
                            .filter_map(|p| p.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n");
                        input.push(json!({"role":"user","content":text}));
                    } else {
                        input.push(json!({"role":"user","content": parts.clone()}));
                    }
                    parts.clear();
                };
                for c in &m.content {
                    match c {
                        Content::ToolResult {
                            tool_use_id,
                            content,
                            ..
                        } => {
                            flush(&mut parts, &mut input);
                            let text = content
                                .iter()
                                .filter_map(|x| match x {
                                    Content::Text(t) => Some(t.as_str()),
                                    _ => None,
                                })
                                .collect::<Vec<_>>()
                                .join("\n");
                            input.push(json!({
                                "type":"function_call_output",
                                "call_id": tool_use_id,
                                "output": text
                            }));
                        }
                        Content::Text(t) => {
                            parts.push(json!({"type":"input_text","text":t}));
                        }
                        Content::Image(src) => {
                            parts.push(json!({"type":"input_image","image_url": data_url(src)}));
                        }
                        Content::Document {
                            media_type,
                            data,
                            name,
                        } => {
                            let fname = name.clone().unwrap_or_else(|| "document".into());
                            parts.push(json!({
                                "type":"input_file",
                                "filename": fname,
                                "file_data": format!("data:{media_type};base64,{data}")
                            }));
                        }
                        _ => {}
                    }
                }
                flush(&mut parts, &mut input);
            }
            Role::Assistant => {
                let mut text = String::new();
                let flush_text = |text: &mut String, input: &mut Vec<Value>| {
                    if !text.is_empty() {
                        input.push(json!({"role":"assistant","content": std::mem::take(text)}));
                    }
                };
                for c in &m.content {
                    match c {
                        Content::Text(t) => text.push_str(t),
                        Content::ToolUse {
                            id,
                            name,
                            input: args,
                        } => {
                            flush_text(&mut text, &mut input);
                            input.push(json!({
                                "type":"function_call",
                                "call_id": id,
                                "name": name,
                                "arguments": args.to_string()
                            }));
                        }
                        _ => {}
                    }
                }
                flush_text(&mut text, &mut input);
            }
        }
    }

    let mut out = serde_json::Map::new();
    out.insert("model".into(), json!(req.model));
    if let Some(sys) = &req.system {
        if !sys.is_empty() {
            out.insert("instructions".into(), json!(sys));
        }
    }
    out.insert("input".into(), Value::Array(input));
    if let Some(m) = req.max_tokens {
        out.insert("max_output_tokens".into(), json!(m));
    }
    if let Some(t) = req.temperature {
        out.insert("temperature".into(), json!(t));
    }
    if let Some(p) = req.top_p {
        out.insert("top_p".into(), json!(p));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters
                })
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
            out.insert("tool_choice".into(), json!({"type":"function","name":n}));
        }
        None => {}
    }
    if let Some(level) = req.effort {
        let effort = match level {
            Level::Off => "none",
            other => other.as_str(),
        };
        out.insert("reasoning".into(), json!({"effort": effort}));
    }
    match &req.response_format {
        Some(ResponseFormat::JsonObject) => {
            out.insert("text".into(), json!({"format":{"type":"json_object"}}));
        }
        Some(ResponseFormat::JsonSchema {
            name,
            schema,
            strict,
        }) => {
            out.insert(
                "text".into(),
                json!({"format":{
                    "type":"json_schema","name":name,"schema":schema,"strict":strict.unwrap_or(false)
                }}),
            );
        }
        None => {}
    }
    if req.stream {
        out.insert("stream".into(), json!(true));
    }
    Value::Object(out)
}

fn responses_usage(u: &Value) -> Usage {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
    Usage {
        input_tokens: n("input_tokens"),
        output_tokens: n("output_tokens"),
        cache_read_tokens: u
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        cache_creation_tokens: 0,
    }
}

/// Parse a non-streaming Responses body into IR.
pub fn parse_response(body: &Value) -> Result<Response, String> {
    let mut content = Vec::new();
    let mut saw_tool = false;
    for item in body
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match item.get("type").and_then(Value::as_str).unwrap_or("") {
            "message" => {
                for part in item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        content.push(Content::Text(t.to_string()));
                    }
                }
            }
            "reasoning" => {
                let mut text = String::new();
                for s in item
                    .get("summary")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(t) = s.get("text").and_then(Value::as_str) {
                        text.push_str(t);
                    }
                }
                if text.is_empty() {
                    for s in item
                        .get("content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(t) = s.get("text").and_then(Value::as_str) {
                            text.push_str(t);
                        }
                    }
                }
                if !text.is_empty() {
                    content.push(Content::Thinking {
                        text,
                        signature: None,
                    });
                }
            }
            "function_call" => {
                saw_tool = true;
                let raw = item
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let input = serde_json::from_str(raw).unwrap_or_else(|_| json!({"_raw": raw}));
                content.push(Content::ToolUse {
                    id: item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("id").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string(),
                    name: str_field(item, "name"),
                    input,
                });
            }
            _ => {}
        }
    }
    let stop = if saw_tool {
        Some(StopReason::ToolUse)
    } else {
        body.get("status").and_then(Value::as_str).map(|s| match s {
            "incomplete" => StopReason::MaxTokens,
            _ => StopReason::EndTurn,
        })
    };
    Ok(Response {
        id: str_field(body, "id"),
        model: str_field(body, "model"),
        content,
        stop_reason: stop,
        usage: body.get("usage").map(responses_usage).unwrap_or_default(),
    })
}

pub fn render_response(resp: &Response) -> Value {
    let mut output: Vec<Value> = Vec::new();
    let mut saw_tool = false;
    for c in &resp.content {
        match c {
            Content::Text(t) => {
                // Coalesce consecutive text into a single message item.
                if let Some(last) = output.last_mut() {
                    if last.get("type").and_then(Value::as_str) == Some("message") {
                        if let Some(arr) =
                            last.pointer_mut("/content").and_then(Value::as_array_mut)
                        {
                            arr.push(json!({"type":"output_text","text":t,"annotations":[]}));
                            continue;
                        }
                    }
                }
                output.push(json!({
                    "type":"message","id":new_id("msg_"),"role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":t,"annotations":[]}]
                }));
            }
            Content::Thinking { text, .. } => {
                output.push(json!({
                    "type":"reasoning","id":new_id("rs_"),"status":"completed",
                    "summary":[{"type":"summary_text","text":text}]
                }));
            }
            Content::ToolUse { id, name, input } => {
                saw_tool = true;
                output.push(json!({
                    "type":"function_call","id":new_id("fc_"),
                    "call_id": id, "name": name, "arguments": input.to_string(),
                    "status":"completed"
                }));
            }
            _ => {}
        }
    }
    let status = match resp.stop_reason {
        Some(StopReason::MaxTokens) => "incomplete",
        _ => "completed",
    };
    let _ = saw_tool;
    json!({
        "id": resp.id,
        "object": "response",
        "created_at": chrono::Utc::now().timestamp(),
        "status": status,
        "model": resp.model,
        "output": output,
        "usage": {
            "input_tokens": resp.usage.input_tokens,
            "output_tokens": resp.usage.output_tokens,
            "total_tokens": resp.usage.input_tokens + resp.usage.output_tokens,
            "input_tokens_details": {"cached_tokens": resp.usage.cache_read_tokens},
            "output_tokens_details": {"reasoning_tokens": 0}
        }
    })
}

/// Incremental parser for Responses SSE events into IR.
pub struct ResponsesStreamParser {
    started: bool,
    tool_index: std::collections::HashMap<u64, usize>,
    next_tool: usize,
    saw_tool: bool,
}

impl ResponsesStreamParser {
    pub fn new() -> Self {
        Self {
            started: false,
            tool_index: std::collections::HashMap::new(),
            next_tool: 0,
            saw_tool: false,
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
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "response.created" | "response.in_progress" => {
                let resp = v.get("response").cloned().unwrap_or(Value::Null);
                if !self.started {
                    self.started = true;
                    out.push(StreamEvent::Start {
                        id: str_field(&resp, "id"),
                        model: str_field(&resp, "model"),
                        usage: None,
                    });
                }
            }
            "response.output_item.added" => {
                let item = v.get("item").cloned().unwrap_or(Value::Null);
                if item.get("type").and_then(Value::as_str) == Some("function_call") {
                    let oi = v.get("output_index").and_then(Value::as_u64).unwrap_or(0);
                    let ord = self.next_tool;
                    self.next_tool += 1;
                    self.tool_index.insert(oi, ord);
                    self.saw_tool = true;
                    out.push(StreamEvent::ToolStart {
                        index: ord,
                        id: item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .or_else(|| item.get("id").and_then(Value::as_str))
                            .unwrap_or("")
                            .to_string(),
                        name: str_field(&item, "name"),
                    });
                }
            }
            "response.output_text.delta" => {
                if let Some(d) = v.get("delta").and_then(Value::as_str) {
                    if !d.is_empty() {
                        out.push(StreamEvent::TextDelta(d.to_string()));
                    }
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(d) = v.get("delta").and_then(Value::as_str) {
                    if !d.is_empty() {
                        out.push(StreamEvent::ThinkingDelta(d.to_string()));
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let oi = v.get("output_index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(&ord) = self.tool_index.get(&oi) {
                    if let Some(d) = v.get("delta").and_then(Value::as_str) {
                        if !d.is_empty() {
                            out.push(StreamEvent::ToolArgs {
                                index: ord,
                                delta: d.to_string(),
                            });
                        }
                    }
                }
            }
            "response.completed" | "response.incomplete" => {
                let resp = v.get("response").cloned().unwrap_or(Value::Null);
                if let Some(u) = resp.get("usage").filter(|u| u.is_object()) {
                    out.push(StreamEvent::Usage(responses_usage(u)));
                }
                let stop = if self.saw_tool {
                    StopReason::ToolUse
                } else if ty == "response.incomplete" {
                    StopReason::MaxTokens
                } else {
                    StopReason::EndTurn
                };
                out.push(StreamEvent::Stop(stop));
            }
            "response.failed" => {
                let msg = v
                    .pointer("/response/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("upstream response failed");
                out.push(StreamEvent::Error(msg.to_string()));
            }
            "error" => {
                let msg = v
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("upstream error");
                out.push(StreamEvent::Error(msg.to_string()));
            }
            _ => {}
        }
    }
}

/// Streaming formatter: IR events -> Responses SSE events. Buffers tool calls until finish so
/// complete function_call items can be reported with full arguments.
pub struct ResponsesSse {
    id: String,
    model: String,
    created_at: i64,
    started: bool,
    seq: u64,
    text_item: Option<(u32, String, String)>, // output_index, item_id, accumulated text
    reasoning_item: Option<(u32, String, String)>,
    tools: Vec<(String, String, String)>, // call_id, name, args
    next_output_index: u32,
    stop: Option<StopReason>,
    usage: Usage,
}

impl ResponsesSse {
    pub fn new() -> Self {
        Self {
            id: new_id("resp_"),
            model: String::new(),
            created_at: chrono::Utc::now().timestamp(),
            started: false,
            seq: 0,
            text_item: None,
            reasoning_item: None,
            tools: Vec::new(),
            next_output_index: 0,
            stop: None,
            usage: Usage::default(),
        }
    }

    fn emit(out: &mut String, ty: &str, mut payload: Value, seq: &mut u64) {
        payload["type"] = json!(ty);
        payload["sequence_number"] = json!(*seq);
        *seq += 1;
        out.push_str(&format!("event: {ty}\ndata: {payload}\n\n"));
    }

    fn skeleton(&self, status: &str) -> Value {
        json!({
            "id": self.id, "object": "response", "created_at": self.created_at,
            "status": status, "model": self.model, "output": [],
            "usage": null
        })
    }

    fn ensure_started(&mut self, out: &mut String) {
        if self.started {
            return;
        }
        self.started = true;
        Self::emit(
            out,
            "response.created",
            json!({"response": self.skeleton("in_progress")}),
            &mut self.seq,
        );
        Self::emit(
            out,
            "response.in_progress",
            json!({"response": self.skeleton("in_progress")}),
            &mut self.seq,
        );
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
            StreamEvent::TextDelta(delta) => {
                self.ensure_started(out);
                if self.text_item.is_none() {
                    let oi = self.next_output_index;
                    self.next_output_index += 1;
                    let item_id = new_id("msg_");
                    let item = json!({
                        "type":"message","id":item_id,"role":"assistant","status":"in_progress","content":[]
                    });
                    Self::emit(
                        out,
                        "response.output_item.added",
                        json!({"output_index": oi, "item": item}),
                        &mut self.seq,
                    );
                    Self::emit(
                        out,
                        "response.content_part.added",
                        json!({"item_id":item_id,"output_index":oi,"content_index":0,
                               "part":{"type":"output_text","text":"","annotations":[]}}),
                        &mut self.seq,
                    );
                    self.text_item = Some((oi, item_id, String::new()));
                }
                if let Some((oi, item_id, acc)) = self.text_item.as_mut() {
                    acc.push_str(&delta);
                    Self::emit(
                        out,
                        "response.output_text.delta",
                        json!({"item_id":item_id,"output_index":*oi,"content_index":0,"delta":delta}),
                        &mut self.seq,
                    );
                }
            }
            StreamEvent::ThinkingDelta(delta) => {
                self.ensure_started(out);
                if self.reasoning_item.is_none() {
                    let oi = self.next_output_index;
                    self.next_output_index += 1;
                    let item_id = new_id("rs_");
                    let item = json!({
                        "type":"reasoning","id":item_id,"status":"in_progress","summary":[]
                    });
                    Self::emit(
                        out,
                        "response.output_item.added",
                        json!({"output_index": oi, "item": item}),
                        &mut self.seq,
                    );
                    self.reasoning_item = Some((oi, item_id, String::new()));
                }
                if let Some((oi, item_id, acc)) = self.reasoning_item.as_mut() {
                    acc.push_str(&delta);
                    Self::emit(
                        out,
                        "response.reasoning_summary_text.delta",
                        json!({"item_id":item_id,"output_index":*oi,"summary_index":0,"delta":delta}),
                        &mut self.seq,
                    );
                }
            }
            StreamEvent::SignatureDelta(_) => {}
            StreamEvent::ToolStart { index, id, name } => {
                while self.tools.len() <= index {
                    self.tools
                        .push((new_id("call_"), String::new(), String::new()));
                }
                self.tools[index] = (id, name, String::new());
            }
            StreamEvent::ToolArgs { index, delta } => {
                while self.tools.len() <= index {
                    self.tools
                        .push((new_id("call_"), String::new(), String::new()));
                }
                self.tools[index].2.push_str(&delta);
            }
            StreamEvent::Usage(u) => {
                self.usage = u;
            }
            StreamEvent::Stop(r) => {
                self.stop = Some(r);
            }
            StreamEvent::Error(msg) => {
                Self::emit(
                    out,
                    "error",
                    json!({"message": msg, "code": "upstream_error"}),
                    &mut self.seq,
                );
            }
        }
    }

    pub fn finish(&mut self, out: &mut String) {
        self.ensure_started(out);
        let mut output: Vec<Value> = Vec::new();
        let mut by_index: Vec<(u32, Value)> = Vec::new();
        if let Some((oi, item_id, text)) = self.reasoning_item.take() {
            let done = json!({
                "type":"reasoning","id":item_id,"status":"completed",
                "summary":[{"type":"summary_text","text":text}]
            });
            Self::emit(
                out,
                "response.reasoning_summary_text.done",
                json!({"item_id":item_id,"output_index":oi,"summary_index":0,"text":text}),
                &mut self.seq,
            );
            Self::emit(
                out,
                "response.output_item.done",
                json!({"output_index":oi,"item":done}),
                &mut self.seq,
            );
            by_index.push((oi, done));
        }
        if let Some((oi, item_id, text)) = self.text_item.take() {
            let done = json!({
                "type":"message","id":item_id,"role":"assistant","status":"completed",
                "content":[{"type":"output_text","text":text,"annotations":[]}]
            });
            Self::emit(
                out,
                "response.output_text.done",
                json!({"item_id":item_id,"output_index":oi,"content_index":0,"text":text}),
                &mut self.seq,
            );
            Self::emit(
                out,
                "response.content_part.done",
                json!({"item_id":item_id,"output_index":oi,"content_index":0,
                       "part":{"type":"output_text","text":text,"annotations":[]}}),
                &mut self.seq,
            );
            Self::emit(
                out,
                "response.output_item.done",
                json!({"output_index":oi,"item":done}),
                &mut self.seq,
            );
            by_index.push((oi, done));
        }
        let tools = std::mem::take(&mut self.tools);
        for (call_id, name, args) in tools {
            let oi = self.next_output_index;
            self.next_output_index += 1;
            let item_id = new_id("fc_");
            let added = json!({
                "type":"function_call","id":item_id,"call_id":call_id,"name":name,
                "arguments":"","status":"in_progress"
            });
            Self::emit(
                out,
                "response.output_item.added",
                json!({"output_index":oi,"item":added}),
                &mut self.seq,
            );
            if !args.is_empty() {
                Self::emit(
                    out,
                    "response.function_call_arguments.delta",
                    json!({"item_id":item_id,"output_index":oi,"delta":args}),
                    &mut self.seq,
                );
            }
            Self::emit(
                out,
                "response.function_call_arguments.done",
                json!({"item_id":item_id,"output_index":oi,"arguments":args}),
                &mut self.seq,
            );
            let done = json!({
                "type":"function_call","id":item_id,"call_id":call_id,"name":name,
                "arguments":args,"status":"completed"
            });
            Self::emit(
                out,
                "response.output_item.done",
                json!({"output_index":oi,"item":done}),
                &mut self.seq,
            );
            by_index.push((oi, done));
        }
        by_index.sort_by_key(|(oi, _)| *oi);
        for (_, v) in by_index {
            output.push(v);
        }
        let mut stop = self.stop.unwrap_or(StopReason::EndTurn);
        if !output.is_empty()
            && output.iter().any(|v| v["type"] == "function_call")
            && stop == StopReason::EndTurn
        {
            stop = StopReason::ToolUse;
        }
        let status = if stop == StopReason::MaxTokens {
            "incomplete"
        } else {
            "completed"
        };
        let response = json!({
            "id": self.id, "object": "response", "created_at": self.created_at,
            "status": status, "model": self.model, "output": output,
            "usage": {
                "input_tokens": self.usage.input_tokens,
                "output_tokens": self.usage.output_tokens,
                "total_tokens": self.usage.input_tokens + self.usage.output_tokens,
                "input_tokens_details": {"cached_tokens": self.usage.cache_read_tokens},
                "output_tokens_details": {"reasoning_tokens": 0}
            }
        });
        Self::emit(
            out,
            "response.completed",
            json!({"response": response}),
            &mut self.seq,
        );
    }
}

impl Default for ResponsesStreamParser {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for ResponsesSse {
    fn default() -> Self {
        Self::new()
    }
}
