use crate::capabilities::{CapabilityProfile, Level};
use crate::config::Protocol;
use crate::ir::*;

#[derive(Clone, Debug, Default)]
pub struct NormalizeReport {
    pub rewritten: bool,
    pub warnings: Vec<String>,
    pub effort_requested: Option<Level>,
    pub effort_applied: Option<Level>,
    pub effort_injected: bool,
    pub est_input_tokens: u32,
}

#[derive(Debug)]
pub enum NormalizeError {
    /// Clear, user-facing message when the request cannot be served at all.
    Rejected(String),
}

/// Apply the model capability profile to an IR request before rendering for the target protocol.
pub fn normalize(
    req: &mut Request,
    profile: &CapabilityProfile,
    target: &Protocol,
) -> Result<NormalizeReport, NormalizeError> {
    let mut report = NormalizeReport {
        effort_requested: req.effort,
        ..Default::default()
    };
    report.warnings.extend(req.warnings.clone());

    // --- effort -------------------------------------------------------------------------
    let supports_effort = profile.supports_effort();
    let has_levels = profile.supported_levels().is_some();
    let mut target_effort: Option<Level> = None;
    if has_levels && !supports_effort {
        if req.effort.is_some() {
            report
                .warnings
                .push("model reports no reasoning-effort support; effort stripped".into());
            report.rewritten = true;
        }
        req.effort = None;
    } else if has_levels {
        let levels = profile.supported_levels().unwrap();
        // Levels usable as a positive effort value.
        let positive: Vec<Level> = levels
            .iter()
            .copied()
            .filter(|l| *l != Level::Off)
            .collect();
        match req.effort {
            Some(req_level) => {
                let clamped = req_level.clamp_to(levels);
                if clamped != req_level {
                    report.warnings.push(format!(
                        "effort {} not supported by model; clamped to {}",
                        req_level.as_str(),
                        clamped.as_str()
                    ));
                    report.rewritten = true;
                }
                if clamped == Level::Off {
                    // Off means "no reasoning parameter"; still explicit for Anthropic budget.
                    target_effort = Some(Level::Off);
                } else {
                    target_effort = Some(clamped);
                }
            }
            None => {
                if let Some(def) = profile.default_level.as_ref().map(|f| f.value) {
                    let clamped = def.clamp_to(levels);
                    if clamped != Level::Off {
                        report.effort_injected = true;
                        report.rewritten = true;
                        target_effort = Some(clamped);
                    }
                } else if !positive.is_empty() {
                    target_effort = Some(positive[0]);
                }
            }
        }
        req.effort = target_effort;
        report.effort_applied = target_effort;
    } else {
        // Unknown capability: leave whatever the client sent untouched.
        report.effort_applied = req.effort;
    }

    // Anthropic target cannot express effort as a header/param in Messages API; only newer
    // output_config. For native passthrough we don't reach here. For converted requests we keep
    // effort in IR (used by target renderers for chat/responses). Anthropic conversion target
    // gets no effort param (best-effort).
    let _ = target;

    // --- max_tokens / max_output ---------------------------------------------------------
    if let Some(mo) = profile.max_output.as_ref().map(|f| f.value) {
        if let Some(mt) = req.max_tokens {
            if mt > mo {
                report.warnings.push(format!(
                    "max_tokens {} exceeds model max_output {}; clamped",
                    mt, mo
                ));
                req.max_tokens = Some(mo);
                report.rewritten = true;
            }
        }
    }

    // --- context window ------------------------------------------------------------------
    let est = estimate_input_tokens(req);
    report.est_input_tokens = est;
    if let Some(cw) = profile.context_window.as_ref().map(|f| f.value) {
        if est > cw {
            report.warnings.push(format!(
                "estimated input ~{} tokens exceeds model context window {}; upstream may reject",
                est, cw
            ));
        }
    }

    // --- multimodal precheck -------------------------------------------------------------
    let has_image = req.messages.iter().any(|m| {
        m.content
            .iter()
            .any(|c| matches!(c, Content::Image(_)) || matches!(c, Content::Document { .. }))
    });
    if has_image {
        if let Some(f) = profile.vision.as_ref().filter(|f| !f.value) {
            return Err(NormalizeError::Rejected(format!(
                "model {} does not support image input (vision=false, source={}); \
                 remove the image content or switch to a vision-capable model",
                req.model,
                f.source.label()
            )));
        }
    }

    // --- structured output ---------------------------------------------------------------
    if let Some(rf) = req.response_format.clone() {
        match rf {
            ResponseFormat::JsonSchema {
                name,
                schema,
                strict,
            } => {
                let schema_supported = profile.json_schema.as_ref().map(|f| f.value);
                if schema_supported == Some(false) {
                    let obj_supported = profile.json_object.as_ref().map(|f| f.value);
                    if obj_supported != Some(false) {
                        report.warnings.push(format!(
                            "model does not support json_schema; downgraded to json_object \
                             (schema '{name}' dropped)"
                        ));
                        let _ = (schema, strict);
                        req.response_format = Some(ResponseFormat::JsonObject);
                    } else {
                        report.warnings.push(format!(
                            "model supports neither json_schema nor json_object; response_format dropped ('{name}')"
                        ));
                        req.response_format = None;
                    }
                    report.rewritten = true;
                }
            }
            ResponseFormat::JsonObject => {
                if profile.json_object.as_ref().map(|f| f.value) == Some(false) {
                    report
                        .warnings
                        .push("model does not support json_object; response_format dropped".into());
                    req.response_format = None;
                    report.rewritten = true;
                }
            }
        }
    }

    Ok(report)
}

/// Conservative token estimate (chars / 3.5), matching the previous gateway's heuristic.
pub fn estimate_input_tokens(req: &Request) -> u32 {
    let mut chars: usize = 0;
    if let Some(s) = &req.system {
        chars += s.len();
    }
    for m in &req.messages {
        for c in &m.content {
            match c {
                Content::Text(t) => chars += t.len(),
                Content::Thinking { text, .. } => chars += text.len(),
                Content::Image(_) => chars += 5600, // ~1600 tokens * 3.5
                Content::Document { data, .. } => chars += (data.len() / 4).min(5600),
                Content::ToolUse { name, input, .. } => {
                    chars += name.len() + input.to_string().len()
                }
                Content::ToolResult { content, .. } => {
                    for inner in content {
                        match inner {
                            Content::Text(t) => chars += t.len(),
                            Content::Image(_) => chars += 5600,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    for t in &req.tools {
        chars += t.name.len()
            + t.description.as_deref().unwrap_or("").len()
            + t.parameters.to_string().len();
    }
    ((chars as f64 / 3.5).ceil() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{baseline_profile, Field, Source};

    fn req_with_effort(e: Option<Level>) -> Request {
        Request {
            model: "m".into(),
            messages: vec![Message {
                role: Role::User,
                content: vec![Content::Text("hi".into())],
            }],
            effort: e,
            ..Default::default()
        }
    }

    #[test]
    fn injects_default_effort_when_missing() {
        let profile = baseline_profile("qwen3.8-flash");
        let mut req = req_with_effort(None);
        let r = normalize(&mut req, &profile, &Protocol::OpenaiChatCompletions).unwrap();
        assert!(r.effort_injected);
        assert_eq!(req.effort, Some(Level::High));
        assert!(r.rewritten);
    }

    #[test]
    fn clamps_unsupported_effort() {
        let profile = baseline_profile("grok-4.7");
        let mut req = req_with_effort(Some(Level::Max));
        let r = normalize(&mut req, &profile, &Protocol::OpenaiChatCompletions).unwrap();
        assert_eq!(req.effort, Some(Level::XHigh));
        assert!(r.warnings.iter().any(|w| w.contains("clamped")));
    }

    #[test]
    fn strips_effort_for_non_reasoning_model() {
        let profile = baseline_profile("claude-haiku-4-5");
        let mut req = req_with_effort(Some(Level::High));
        normalize(&mut req, &profile, &Protocol::AnthropicMessages).unwrap();
        assert_eq!(req.effort, None);
    }

    #[test]
    fn rejects_images_for_text_only_model() {
        let mut profile = baseline_profile("deepseek-v4-pro");
        profile.vision = Some(Field::new(false, Source::Learned, 0.8));
        let mut req = req_with_effort(None);
        req.messages[0]
            .content
            .push(Content::Image(ImageSource::Url("https://x/y.png".into())));
        assert!(matches!(
            normalize(&mut req, &profile, &Protocol::OpenaiChatCompletions),
            Err(NormalizeError::Rejected(_))
        ));
    }

    #[test]
    fn downgrades_json_schema() {
        let mut profile = baseline_profile("glm-5.3");
        profile.json_schema = Some(Field::new(false, Source::Probe, 0.9));
        profile.json_object = Some(Field::new(true, Source::Probe, 0.9));
        let mut req = req_with_effort(None);
        req.response_format = Some(ResponseFormat::JsonSchema {
            name: "x".into(),
            schema: serde_json::json!({"type":"object"}),
            strict: Some(true),
        });
        let r = normalize(&mut req, &profile, &Protocol::OpenaiChatCompletions).unwrap();
        assert!(matches!(
            req.response_format,
            Some(ResponseFormat::JsonObject)
        ));
        assert!(r.warnings.iter().any(|w| w.contains("downgraded")));
    }
}
