use crate::capabilities::Level;
use serde_json::Value;

#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cache_read_tokens: u32,
    pub cache_creation_tokens: u32,
}

impl Usage {
    pub fn merge_max(&mut self, other: &Usage) {
        self.input_tokens = self.input_tokens.max(other.input_tokens);
        self.output_tokens = self.output_tokens.max(other.output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.max(other.cache_read_tokens);
        self.cache_creation_tokens = self.cache_creation_tokens.max(other.cache_creation_tokens);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug)]
pub enum ImageSource {
    Base64 { media_type: String, data: String },
    Url(String),
}

#[derive(Clone, Debug)]
pub enum Content {
    Text(String),
    Thinking {
        text: String,
        signature: Option<String>,
    },
    Image(ImageSource),
    Document {
        media_type: String,
        data: String,
        name: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: Vec<Content>,
        is_error: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Content>,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: String,
    pub description: Option<String>,
    pub parameters: Value,
}

#[derive(Clone, Debug)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Specific(String),
}

#[derive(Clone, Debug)]
pub enum ResponseFormat {
    JsonObject,
    JsonSchema {
        name: String,
        schema: Value,
        strict: Option<bool>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub tool_choice: Option<ToolChoice>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub stop: Vec<String>,
    pub stream: bool,
    pub effort: Option<Level>,
    pub response_format: Option<ResponseFormat>,
    /// Anthropic-style thinking budget requested by the client (informational).
    pub thinking_budget: Option<u32>,
    pub warnings: Vec<String>,
}

impl Request {
    pub fn user_text(&self) -> String {
        let mut out = String::new();
        for m in &self.messages {
            for c in &m.content {
                if let Content::Text(t) = c {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(t);
                }
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    ToolUse,
    StopSequence,
    Other,
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub id: String,
    pub model: String,
    pub content: Vec<Content>,
    pub stop_reason: Option<StopReason>,
    pub usage: Usage,
}

#[derive(Clone, Debug)]
pub enum StreamEvent {
    Start {
        id: String,
        model: String,
        usage: Option<Usage>,
    },
    TextDelta(String),
    ThinkingDelta(String),
    /// Anthropic-only: opaque signature for the current thinking block. Other protocols have no
    /// equivalent; writers ignore it and the proxy caches it for replay on the next turn.
    SignatureDelta(String),
    /// Tool call begins. `index` is the 0-based tool call index in appearance order.
    ToolStart {
        index: usize,
        id: String,
        name: String,
    },
    ToolArgs {
        index: usize,
        delta: String,
    },
    Usage(Usage),
    Stop(StopReason),
    Error(String),
}

pub fn as_text(content: &[Content]) -> String {
    let mut out = String::new();
    for c in content {
        if let Content::Text(t) = c {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(t);
        }
    }
    out
}

pub fn data_url(src: &ImageSource) -> String {
    match src {
        ImageSource::Base64 { media_type, data } => format!("data:{media_type};base64,{data}"),
        ImageSource::Url(u) => u.clone(),
    }
}

pub fn parse_data_url(url: &str) -> ImageSource {
    if let Some(rest) = url.strip_prefix("data:") {
        if let Some((meta, data)) = rest.split_once(',') {
            let media_type = meta.split(';').next().unwrap_or("image/png").to_string();
            return ImageSource::Base64 {
                media_type,
                data: data.to_string(),
            };
        }
    }
    ImageSource::Url(url.to_string())
}

pub fn stop_reason_from_str(s: &str) -> StopReason {
    match s {
        "end_turn" | "stop" | "stop_sequence" | "completed" => {
            if s == "stop_sequence" {
                StopReason::StopSequence
            } else {
                StopReason::EndTurn
            }
        }
        "max_tokens" | "length" | "max_output_tokens" => StopReason::MaxTokens,
        "tool_use" | "tool_calls" | "function_call" => StopReason::ToolUse,
        _ => StopReason::EndTurn,
    }
}

pub fn level_to_chat(level: Level) -> &'static str {
    match level {
        Level::Off => "none",
        Level::Low => "low",
        Level::Medium => "medium",
        Level::High => "high",
        Level::XHigh => "high",
        Level::Max => "high",
    }
}

pub fn new_id(prefix: &str) -> String {
    let u = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}{}", &u[..24])
}
