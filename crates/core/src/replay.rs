//! Loss-recovery helpers for cross-protocol translation.
//!
//! Anthropic extended thinking blocks carry an opaque signature that only the upstream can
//! verify. When an OpenAI-protocol client talks to an Anthropic upstream, the signature has no
//! place in the client protocol and would be lost; on the next turn Anthropic rejects or
//! degrades history without it. We capture signed thinking blocks keyed by the tool-call ids
//! (and assistant text) the client will echo back, then re-inject them when the history
//! returns. Also injects `cache_control` breakpoints on translated Anthropic requests so prompt
//! caching still works when the client does not speak Anthropic.

use crate::ir::*;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Debug, Default)]
pub struct ThinkingCache {
    map: HashMap<String, Vec<(String, String)>>,
    order: VecDeque<String>,
    capacity: usize,
}

impl ThinkingCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(16),
        }
    }

    pub fn put(&mut self, keys: &[String], blocks: &[(String, String)]) {
        if blocks.is_empty() || keys.is_empty() {
            return;
        }
        for key in keys {
            if self.map.contains_key(key) {
                if let Some(pos) = self.order.iter().position(|k| k == key) {
                    self.order.remove(pos);
                }
            }
            self.map.insert(key.clone(), blocks.to_vec());
            self.order.push_back(key.clone());
            while self.order.len() > self.capacity {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&Vec<(String, String)>> {
        self.map.get(key)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn normalize_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cache key for an assistant message's visible text. Whitespace-insensitive so minor
/// reformatting by the client does not break the match.
pub fn text_key(text: &str) -> Option<String> {
    let norm = normalize_text(text);
    if norm.is_empty() {
        None
    } else {
        Some(format!("text:{:016x}", fnv1a(&norm)))
    }
}

/// Keys the client will echo back on its next turn: every tool-call id plus the visible text.
pub fn keys_for_content(content: &[Content]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut text = String::new();
    for c in content {
        match c {
            Content::ToolUse { id, .. } if !id.is_empty() => keys.push(format!("tool:{id}")),
            Content::Text(t) => text.push_str(t),
            _ => {}
        }
    }
    if let Some(k) = text_key(&text) {
        keys.push(k);
    }
    keys
}

/// Cache keys for streamed responses, where content is accumulated as plain text plus tool ids.
pub fn keys_from_parts(text: &str, tool_ids: &[String]) -> Vec<String> {
    let mut keys: Vec<String> = tool_ids
        .iter()
        .filter(|id| !id.is_empty())
        .map(|id| format!("tool:{id}"))
        .collect();
    if let Some(k) = text_key(text) {
        keys.push(k);
    }
    keys
}

/// Signed thinking blocks present in a response (text, signature) pairs.
pub fn capture(content: &[Content]) -> Vec<(String, String)> {
    content
        .iter()
        .filter_map(|c| match c {
            Content::Thinking { text, signature } => signature
                .as_ref()
                .filter(|s| !s.is_empty())
                .map(|s| (text.clone(), s.clone())),
            _ => None,
        })
        .collect()
}

/// Re-inject stored signed thinking blocks into an IR request whose assistant history came from
/// a protocol that cannot carry them. Returns the number of messages repaired.
pub fn replay_request(req: &mut Request, cache: &ThinkingCache) -> usize {
    let mut repaired = 0;
    for msg in req.messages.iter_mut() {
        if msg.role != Role::Assistant {
            continue;
        }
        let has_signed = msg.content.iter().any(|c| {
            matches!(
                c,
                Content::Thinking {
                    signature: Some(s),
                    ..
                } if !s.is_empty()
            )
        });
        if has_signed {
            continue;
        }
        let keys = keys_for_content(&msg.content);
        let found = keys.iter().find_map(|k| cache.get(k)).cloned();
        let Some(blocks) = found else { continue };
        // Drop unsigned reasoning echoed by the client; the signed originals replace it.
        msg.content
            .retain(|c| !matches!(c, Content::Thinking { .. }));
        let mut injected: Vec<Content> = blocks
            .into_iter()
            .map(|(text, signature)| Content::Thinking {
                text,
                signature: Some(signature),
            })
            .collect();
        injected.append(&mut msg.content);
        msg.content = injected;
        repaired += 1;
    }
    repaired
}

/// Add up to four `cache_control: {"type":"ephemeral"}` breakpoints to a rendered Anthropic
/// Messages request that has none: system prompt, last tool definition, and the last message.
pub fn inject_anthropic_cache_control(body: &mut Value) -> usize {
    let Some(obj) = body.as_object_mut() else {
        return 0;
    };
    let mut count = 0;
    if obj.contains_key("cache_control") {
        return 0;
    }
    if obj
        .get("system")
        .and_then(Value::as_array)
        .map(|a| a.iter().any(|b| b.get("cache_control").is_some()))
        .unwrap_or(false)
    {
        return 0;
    }

    // system prompt
    match obj.get("system").cloned() {
        Some(Value::String(s)) if !s.is_empty() => {
            obj.insert(
                "system".into(),
                json!([{"type":"text","text":s,"cache_control":{"type":"ephemeral"}}]),
            );
            count += 1;
        }
        Some(Value::Array(mut blocks)) => {
            if let Some(last) = blocks.iter_mut().rev().find(|b| b.is_object()) {
                last["cache_control"] = json!({"type":"ephemeral"});
                obj.insert("system".into(), Value::Array(blocks));
                count += 1;
            }
        }
        _ => {}
    }

    // last tool
    if let Some(Value::Array(tools)) = obj.get_mut("tools") {
        if let Some(last) = tools.iter_mut().rev().find(|t| t.is_object()) {
            if last.get("cache_control").is_none() {
                last["cache_control"] = json!({"type":"ephemeral"});
                count += 1;
            }
        }
    }

    // last message
    if let Some(Value::Array(messages)) = obj.get_mut("messages") {
        if let Some(last) = messages.iter_mut().rev().find(|m| m.is_object()) {
            match last.get("content").cloned() {
                Some(Value::String(s)) if !s.is_empty() => {
                    last["content"] = json!([{
                        "type":"text",
                        "text": s,
                        "cache_control": {"type":"ephemeral"}
                    }]);
                    count += 1;
                }
                Some(Value::Array(mut blocks)) => {
                    let supported = |b: &Value| {
                        matches!(
                            b.get("type").and_then(Value::as_str),
                            Some("text" | "image" | "document" | "tool_use" | "tool_result")
                        )
                    };
                    if let Some(block) = blocks
                        .iter_mut()
                        .rev()
                        .find(|b| b.is_object() && supported(b))
                    {
                        if block.get("cache_control").is_none() {
                            block["cache_control"] = json!({"type":"ephemeral"});
                            count += 1;
                        }
                    }
                    last["content"] = Value::Array(blocks);
                }
                _ => {}
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant_with_tool(id: &str) -> Content {
        Content::ToolUse {
            id: id.into(),
            name: "read".into(),
            input: json!({"path":"a.txt"}),
        }
    }

    #[test]
    fn thinking_replay_restores_signature_before_tool_use() {
        let mut cache = ThinkingCache::new(32);
        let content = vec![
            Content::Thinking {
                text: "let me look".into(),
                signature: Some("sig_abc".into()),
            },
            Content::Text("reading".into()),
            assistant_with_tool("call_1"),
        ];
        let blocks = capture(&content);
        assert_eq!(blocks.len(), 1);
        let keys = keys_for_content(&content);
        assert!(keys.iter().any(|k| k == "tool:call_1"));
        cache.put(&keys, &blocks);

        // Client echoes history without any thinking (Chat/Responses style).
        let mut req = Request {
            model: "claude".into(),
            messages: vec![
                Message {
                    role: Role::User,
                    content: vec![Content::Text("hi".into())],
                },
                Message {
                    role: Role::Assistant,
                    content: vec![
                        Content::Text("reading".into()),
                        assistant_with_tool("call_1"),
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![Content::ToolResult {
                        tool_use_id: "call_1".into(),
                        content: vec![Content::Text("ok".into())],
                        is_error: false,
                    }],
                },
            ],
            ..Request::default()
        };
        assert_eq!(replay_request(&mut req, &cache), 1);
        let asst = &req.messages[1].content;
        assert!(matches!(
            &asst[0],
            Content::Thinking { text, signature: Some(s) }
                if text == "let me look" && s == "sig_abc"
        ));
        let rendered = crate::protocols::anthropic::render_request(&req);
        let blocks = rendered["messages"][1]["content"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], "thinking");
        assert_eq!(blocks[0]["signature"], "sig_abc");
        assert_eq!(blocks[1]["type"], "text");
        assert_eq!(blocks[2]["type"], "tool_use");
    }

    #[test]
    fn thinking_replay_matches_by_text_and_replaces_unsigned_history() {
        let mut cache = ThinkingCache::new(32);
        let content = vec![
            Content::Thinking {
                text: "hidden reasoning".into(),
                signature: Some("sig_xyz".into()),
            },
            Content::Text("The answer is 4.".into()),
        ];
        cache.put(&keys_for_content(&content), &capture(&content));

        let mut req = Request {
            model: "claude".into(),
            messages: vec![
                Message {
                    role: Role::Assistant,
                    content: vec![
                        Content::Thinking {
                            text: "client copy".into(),
                            signature: None,
                        },
                        Content::Text("The answer   is 4.".into()),
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![Content::Text("thanks".into())],
                },
            ],
            ..Request::default()
        };
        assert_eq!(replay_request(&mut req, &cache), 1);
        let asst = &req.messages[0].content;
        assert_eq!(asst.len(), 2);
        assert!(matches!(&asst[0], Content::Thinking { signature: Some(s), .. } if s == "sig_xyz"));
        assert!(matches!(&asst[1], Content::Text(t) if t == "The answer   is 4."));
    }

    #[test]
    fn thinking_cache_evicts_oldest() {
        let mut cache = ThinkingCache::new(16);
        for i in 0..20 {
            cache.put(&[format!("tool:{i}")], &[("t".into(), "s".into())]);
        }
        assert!(cache.len() <= 16);
        assert!(cache.get("tool:0").is_none());
        assert!(cache.get("tool:19").is_some());
    }

    #[test]
    fn cache_control_is_injected_on_system_tools_and_last_message() {
        let mut body = json!({
            "model": "claude",
            "max_tokens": 1024,
            "system": "You are helpful.",
            "tools": [
                {"name":"a","input_schema":{"type":"object"}},
                {"name":"b","input_schema":{"type":"object"}}
            ],
            "messages": [
                {"role":"user","content":"first"},
                {"role":"assistant","content":[{"type":"text","text":"ok"}]},
                {"role":"user","content":[{"type":"text","text":"go on"},{"type":"image","source":{"type":"url","url":"x"}}]}
            ]
        });
        assert_eq!(inject_anthropic_cache_control(&mut body), 3);
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(body["tools"][1].get("cache_control").is_some());
        assert!(body["tools"][0].get("cache_control").is_none());
        let last = body["messages"][2]["content"].as_array().unwrap();
        assert!(last[1].get("cache_control").is_some());
        assert!(last[0].get("cache_control").is_none());
        // Idempotent: existing breakpoints are respected.
        assert_eq!(inject_anthropic_cache_control(&mut body), 0);
    }

    #[test]
    fn cache_control_converts_string_message_content() {
        let mut body = json!({
            "model": "claude",
            "max_tokens": 1024,
            "messages": [{"role":"user","content":"hello"}]
        });
        assert_eq!(inject_anthropic_cache_control(&mut body), 1);
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[0]["text"], "hello");
        assert_eq!(blocks[0]["cache_control"]["type"], "ephemeral");
    }
}
