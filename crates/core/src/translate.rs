use crate::config::Protocol;
use crate::ir::*;
use crate::protocols::{anthropic, chat, responses};

pub fn parse_request(proto: Protocol, body: &serde_json::Value) -> Result<Request, String> {
    match proto {
        Protocol::AnthropicMessages => anthropic::parse_request(body),
        Protocol::OpenaiChatCompletions => chat::parse_request(body),
        Protocol::OpenaiResponses => responses::parse_request(body),
    }
}

pub fn render_request(proto: Protocol, req: &Request) -> serde_json::Value {
    match proto {
        Protocol::AnthropicMessages => anthropic::render_request(req),
        Protocol::OpenaiChatCompletions => chat::render_request(req),
        Protocol::OpenaiResponses => responses::render_request(req),
    }
}

pub fn parse_response(proto: Protocol, body: &serde_json::Value) -> Result<Response, String> {
    match proto {
        Protocol::AnthropicMessages => anthropic::parse_response(body),
        Protocol::OpenaiChatCompletions => chat::parse_response(body),
        Protocol::OpenaiResponses => responses::parse_response(body),
    }
}

pub fn render_response(proto: Protocol, resp: &Response) -> serde_json::Value {
    match proto {
        Protocol::AnthropicMessages => anthropic::render_response(resp),
        Protocol::OpenaiChatCompletions => chat::render_response(resp),
        Protocol::OpenaiResponses => responses::render_response(resp),
    }
}

/// Incremental SSE parser that emits IR StreamEvents from any source protocol.
pub enum StreamParser {
    Anthropic(anthropic::AnthropicSseParser),
    Chat(chat::ChatStreamParser),
    Responses(responses::ResponsesStreamParser),
}

impl StreamParser {
    pub fn new(proto: Protocol) -> Self {
        match proto {
            Protocol::AnthropicMessages => {
                StreamParser::Anthropic(anthropic::AnthropicSseParser::new())
            }
            Protocol::OpenaiChatCompletions => StreamParser::Chat(chat::ChatStreamParser::new()),
            Protocol::OpenaiResponses => {
                StreamParser::Responses(responses::ResponsesStreamParser::new())
            }
        }
    }
    pub fn push_line(&mut self, line: &str) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        match self {
            StreamParser::Anthropic(p) => p.on_line(line, &mut out),
            StreamParser::Chat(p) => p.on_line(line, &mut out),
            StreamParser::Responses(p) => p.on_line(line, &mut out),
        }
        out
    }
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if let StreamParser::Chat(p) = self {
            p.finish(&mut out);
        }
        out
    }
}

/// SSE formatter that renders IR StreamEvents into any target protocol.
pub enum SseWriter {
    Anthropic(anthropic::AnthropicSse),
    Chat(chat::ChatSse),
    Responses(responses::ResponsesSse),
}

impl SseWriter {
    pub fn new(proto: Protocol) -> Self {
        match proto {
            Protocol::AnthropicMessages => SseWriter::Anthropic(anthropic::AnthropicSse::new()),
            Protocol::OpenaiChatCompletions => SseWriter::Chat(chat::ChatSse::new()),
            Protocol::OpenaiResponses => SseWriter::Responses(responses::ResponsesSse::new()),
        }
    }
    pub fn stream_event(&mut self, ev: StreamEvent, out: &mut String) {
        match self {
            SseWriter::Anthropic(w) => {
                if let StreamEvent::Error(msg) = ev {
                    // Let callers decide whether to surface as an SSE error or HTTP error.
                    w.on_event(StreamEvent::Error(msg), out);
                } else {
                    w.on_event(ev, out);
                }
            }
            SseWriter::Chat(w) => w.on_event(ev, out),
            SseWriter::Responses(w) => w.on_event(ev, out),
        }
    }
    pub fn finish(&mut self, out: &mut String) {
        match self {
            SseWriter::Anthropic(w) => w.finish(out),
            SseWriter::Chat(w) => w.finish(out),
            SseWriter::Responses(w) => w.finish(out),
        }
    }
}

/// Extract a human-readable error message from an upstream error body. Also used by passive
/// learning and the error translator.
pub fn extract_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let candidates = [
            "/error/message",
            "/error/error/message",
            "/message",
            "/error",
            "/detail",
        ];
        for ptr in candidates {
            if let Some(s) = v.pointer(ptr).and_then(|x| x.as_str()) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
        }
        // Some providers return {"error":{"type":"1310","message":"..."}} handled above.
    }
    let clean: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        "upstream error".into()
    } else if clean.chars().count() > 400 {
        format!("{}…", clean.chars().take(400).collect::<String>())
    } else {
        clean
    }
}

/// Translate an upstream error into an actionable message. Handles context overflow hints.
pub fn translate_error(status: u16, body: &str) -> String {
    let raw = extract_error_message(body);
    let lower = raw.to_lowercase();
    if lower.contains("maximum context length")
        || lower.contains("context length exceeded")
        || lower.contains("context_length_exceeded")
        || lower.contains("prompt is too long")
        || lower.contains("too many tokens")
    {
        let hint = extract_context_limit(&lower);
        return match hint {
            Some(n) => format!(
                "context window exceeded: this request needs ~{} tokens but the model accepts {}. \
                 Shorten the conversation or switch to a model with a larger context. (upstream: {})",
                extract_requested(&lower).map(|r| r.to_string()).unwrap_or_else(|| "more".into()),
                n,
                raw
            ),
            None => format!(
                "context window exceeded: the request is larger than this model allows. \
                 Shorten the conversation or switch to a model with a larger context. (upstream: {})",
                raw
            ),
        };
    }
    if status == 401 || status == 403 {
        return format!(
            "upstream denied the request (check the provider API key/permissions): {raw}"
        );
    }
    if status == 404 {
        return format!("upstream endpoint or model not found: {raw}");
    }
    if status == 429 {
        return format!("upstream rate-limited or quota exceeded: {raw}");
    }
    raw
}

fn extract_context_limit(lower: &str) -> Option<u64> {
    // Patterns: "maximum context length is 128000 tokens", "limit: 200000", "allows 1048576"
    let patterns = [
        "context length is ",
        "context window is ",
        "maximum context length: ",
        "limit is ",
        "limit: ",
        "allows ",
        "up to ",
    ];
    for p in patterns {
        if let Some(idx) = lower.find(p) {
            let rest = &lower[idx + p.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<u64>() {
                return Some(n);
            }
        }
    }
    None
}

fn extract_requested(lower: &str) -> Option<u64> {
    for pat in [
        "resulted in ",
        "requested ",
        "you requested ",
        "this model's maximum context length is ",
    ] {
        if let Some(idx) = lower.find(pat) {
            let rest = &lower[idx + pat.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<u64>() {
                return Some(n);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::Level;
    use serde_json::json;

    fn sample_request() -> Request {
        Request {
            model: "m".into(),
            system: Some("be brief".into()),
            messages: vec![
                Message {
                    role: Role::User,
                    content: vec![
                        Content::Text("hello".into()),
                        Content::Image(ImageSource::Url("https://x/y.png".into())),
                    ],
                },
                Message {
                    role: Role::Assistant,
                    content: vec![Content::ToolUse {
                        id: "call_1".into(),
                        name: "get_weather".into(),
                        input: json!({"city":"Paris"}),
                    }],
                },
                Message {
                    role: Role::User,
                    content: vec![Content::ToolResult {
                        tool_use_id: "call_1".into(),
                        content: vec![Content::Text("sunny".into())],
                        is_error: false,
                    }],
                },
            ],
            tools: vec![Tool {
                name: "get_weather".into(),
                description: Some("weather".into()),
                parameters: json!({"type":"object","properties":{"city":{"type":"string"}}}),
            }],
            effort: Some(Level::High),
            max_tokens: Some(100),
            stream: true,
            ..Default::default()
        }
    }

    #[test]
    fn roundtrip_chat_keeps_tools_images_and_effort() {
        let req = sample_request();
        let rendered = chat::render_request(&req);
        assert_eq!(rendered["reasoning_effort"], "high");
        assert_eq!(rendered["tools"][0]["function"]["name"], "get_weather");
        let parsed = chat::parse_request(&rendered).unwrap();
        assert_eq!(parsed.system.as_deref(), Some("be brief"));
        assert_eq!(parsed.effort, Some(Level::High));
        assert_eq!(parsed.tools.len(), 1);
        let has_image = parsed
            .messages
            .iter()
            .any(|m| m.content.iter().any(|c| matches!(c, Content::Image(_))));
        assert!(has_image, "image must survive chat roundtrip");
        let has_tool_use = parsed.messages.iter().any(|m| {
            m.content
                .iter()
                .any(|c| matches!(c, Content::ToolUse { .. }))
        });
        let has_tool_result = parsed.messages.iter().any(|m| {
            m.content
                .iter()
                .any(|c| matches!(c, Content::ToolResult { .. }))
        });
        assert!(has_tool_use && has_tool_result);
    }

    #[test]
    fn roundtrip_responses_keeps_tools_and_reasoning() {
        let req = sample_request();
        let rendered = responses::render_request(&req);
        assert_eq!(rendered["reasoning"]["effort"], "high");
        assert_eq!(rendered["tools"][0]["name"], "get_weather");
        let parsed = responses::parse_request(&rendered).unwrap();
        assert_eq!(parsed.effort, Some(Level::High));
        assert_eq!(parsed.tools.len(), 1);
        assert!(parsed.messages.iter().any(|m| m
            .content
            .iter()
            .any(|c| matches!(c, Content::ToolUse { .. }))));
        assert!(parsed.messages.iter().any(|m| m
            .content
            .iter()
            .any(|c| matches!(c, Content::ToolResult { .. }))));
    }

    #[test]
    fn anthropic_request_parse_and_render() {
        let body = json!({
            "model": "m", "max_tokens": 64, "stream": true,
            "system": [{"type":"text","text":"sys"}],
            "output_config": {"effort":"xhigh"},
            "tools": [{"name":"t","description":"d","input_schema":{"type":"object"}}],
            "messages": [
                {"role":"user","content":[{"type":"text","text":"hi"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAA"}}]},
                {"role":"assistant","content":[{"type":"tool_use","id":"tu_1","name":"t","input":{"a":1}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":"ok"}]}
            ]
        });
        let req = anthropic::parse_request(&body).unwrap();
        assert_eq!(req.effort, Some(Level::XHigh));
        assert_eq!(req.tools.len(), 1);
        let rendered = anthropic::render_request(&req);
        assert_eq!(rendered["output_config"]["effort"], "xhigh");
        assert_eq!(rendered["tools"][0]["name"], "t");
        assert_eq!(rendered["messages"][1]["content"][0]["type"], "tool_use");
    }

    #[test]
    fn chat_stream_translates_to_anthropic_sse() {
        let chunks = [
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"think"},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"content":"Hello "},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"content":"world"},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_9","type":"function","function":{"name":"fn","arguments":"{\"x\""}}]},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":5}}"#,
            "data: [DONE]",
        ];
        let mut parser = StreamParser::new(Protocol::OpenaiChatCompletions);
        let mut writer = SseWriter::new(Protocol::AnthropicMessages);
        let mut out = String::new();
        for line in chunks {
            for ev in parser.push_line(line) {
                writer.stream_event(ev, &mut out);
            }
        }
        for ev in parser.finish() {
            writer.stream_event(ev, &mut out);
        }
        writer.finish(&mut out);
        assert!(out.contains("event: message_start"));
        assert!(out.contains("\"thinking_delta\""));
        assert!(out.contains("\"text\":\"Hello \"") && out.contains("text_delta"));
        assert!(
            out.contains("\"tool_use\"")
                && out.contains("\"id\":\"call_9\"")
                && out.contains("\"name\":\"fn\"")
        );
        assert!(out.contains("input_json_delta"));
        assert!(out.contains("\\\"x\\\":1"));
        assert!(out.contains("\"stop_reason\":\"tool_use\""));
        assert!(out.contains("event: message_stop"));

        // The emitted Anthropic SSE must itself parse back into equivalent content.
        let mut p2 = StreamParser::new(Protocol::AnthropicMessages);
        let mut events = Vec::new();
        for line in out.lines() {
            events.extend(p2.push_line(line));
        }
        let mut text = String::new();
        let mut tool_args = String::new();
        for e in events {
            match e {
                StreamEvent::TextDelta(t) => text.push_str(&t),
                StreamEvent::ToolArgs { delta, .. } => tool_args.push_str(&delta),
                _ => {}
            }
        }
        assert_eq!(text, "Hello world");
        assert_eq!(tool_args, "{\"x\":1}");
    }

    #[test]
    fn anthropic_stream_to_chat_sse() {
        let lines = [
            r#"data: {"type":"message_start","message":{"id":"msg_1","model":"up","usage":{"input_tokens":10}}}"#,
            r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}"#,
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"tu_1","name":"f","input":{}}}"#,
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#,
            r#"data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}"#,
            r#"data: {"type":"message_stop"}"#,
        ];
        let mut parser = StreamParser::new(Protocol::AnthropicMessages);
        let mut writer = SseWriter::new(Protocol::OpenaiChatCompletions);
        let mut out = String::new();
        for line in lines {
            for ev in parser.push_line(line) {
                writer.stream_event(ev, &mut out);
            }
        }
        writer.finish(&mut out);
        assert!(out.contains("\"content\":\"Hi\""));
        assert!(out.contains("\"tool_calls\""));
        assert!(out.contains("\"finish_reason\":\"tool_calls\""));
        assert!(out.contains("data: [DONE]"));
    }

    #[test]
    fn responses_stream_to_anthropic_sse() {
        let lines = [
            r#"data: {"type":"response.created","response":{"id":"resp_1","model":"up"}}"#,
            r#"data: {"type":"response.output_text.delta","delta":"Yo"}"#,
            r#"data: {"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","call_id":"call_2","name":"g"}}"#,
            r#"data: {"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"a\":2}"}"#,
            r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":7,"output_tokens":4}}}"#,
        ];
        let mut parser = StreamParser::new(Protocol::OpenaiResponses);
        let mut writer = SseWriter::new(Protocol::AnthropicMessages);
        let mut out = String::new();
        for line in lines {
            for ev in parser.push_line(line) {
                writer.stream_event(ev, &mut out);
            }
        }
        writer.finish(&mut out);
        assert!(out.contains("\"text\":\"Yo\"") && out.contains("text_delta"));
        assert!(
            out.contains("\"tool_use\"")
                && out.contains("\"id\":\"call_2\"")
                && out.contains("\"name\":\"g\"")
        );
        assert!(out.contains("{\\\"a\\\":2}"));
        assert!(out.contains("\"stop_reason\":\"tool_use\""));
    }

    #[test]
    fn chat_stream_to_responses_sse() {
        let chunks = [
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{"content":"Hey"},"finish_reason":null}]}"#,
            r#"data: {"id":"c1","model":"up","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#,
            "data: [DONE]",
        ];
        let mut parser = StreamParser::new(Protocol::OpenaiChatCompletions);
        let mut writer = SseWriter::new(Protocol::OpenaiResponses);
        let mut out = String::new();
        for line in chunks {
            for ev in parser.push_line(line) {
                writer.stream_event(ev, &mut out);
            }
        }
        for ev in parser.finish() {
            writer.stream_event(ev, &mut out);
        }
        writer.finish(&mut out);
        assert!(out.contains("event: response.output_text.delta"));
        assert!(out.contains("\"delta\":\"Hey\""));
        assert!(out.contains("event: response.completed"));
        assert!(out.contains("\"input_tokens\":3"));
    }

    #[test]
    fn error_translation_context() {
        let msg = translate_error(
            400,
            r#"{"error":{"message":"This model's maximum context length is 128000 tokens. However, you requested 150000 tokens"}}"#,
        );
        assert!(msg.contains("context window exceeded"));
        assert!(msg.contains("128000"));
    }
}
