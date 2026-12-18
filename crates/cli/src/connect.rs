use anyhow::Result;
use anymux_core::capabilities::Level;
use anymux_core::state::AppState;
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn claude_settings(app: &AppState, port: u16) -> Result<Value> {
    let cfg = app.config();
    let routes = app.routes();
    let token = cfg.server.token.clone();
    let base = format!("http://127.0.0.1:{port}");
    let mut options = Vec::new();
    let mut model_settings = serde_json::Map::new();
    let mut default_model: Option<String> = None;
    for r in &routes {
        let profile = app.profile_for(&r.model_id, &r.upstream_model);
        let effort_capable = profile.supports_effort();
        let behaves_as = profile.behaves_as_for(&r.upstream_model);
        let ctx = profile.context_window.as_ref().map(|f| f.value).or(r.ctx);
        let ctx_label = match ctx {
            Some(c) if c >= 1_000_000 => "1M ctx".to_string(),
            Some(c) => format!("{}k ctx", (c + 500) / 1000),
            None => "ctx unknown".to_string(),
        };
        let proto_label = if r.native_protocol == anymux_core::config::Protocol::AnthropicMessages {
            "Anthropic".to_string()
        } else {
            format!("{} → converted", r.native_protocol.label())
        };
        let provider_name = cfg
            .providers
            .iter()
            .find(|p| p.id == r.provider_id)
            .map(|p| {
                if p.name.is_empty() {
                    p.id.clone()
                } else {
                    p.name.clone()
                }
            })
            .unwrap_or_else(|| r.provider_id.clone());
        options.push(json!({
            "model": r.model_id,
            "label": format!("{} · {}", r.upstream_model, provider_name),
            "description": format!("{proto_label} · {ctx_label}"),
            "behavesAs": behaves_as,
        }));
        if effort_capable {
            if let Some(def) = profile.default_level.as_ref().map(|f| f.value) {
                let level = if def == Level::Max { Level::XHigh } else { def };
                if level != Level::Off {
                    let max_level = profile
                        .supported_levels()
                        .and_then(|lv| lv.iter().max_by_key(|l| l.rank()).copied())
                        .unwrap_or(level);
                    let mut ms = serde_json::Map::new();
                    ms.insert("effortLevel".into(), json!(level.as_str()));
                    if max_level != level && max_level != Level::Off {
                        ms.insert("maxEffortLevel".into(), json!(max_level.as_str()));
                    }
                    model_settings.insert(r.model_id.clone(), Value::Object(ms));
                }
            }
        }
        if default_model.is_none() {
            default_model = Some(r.model_id.clone());
        }
    }
    let dm = default_model.unwrap_or_default();
    let mut settings = json!({
        "env": {
            "ANTHROPIC_BASE_URL": base,
            "ANTHROPIC_AUTH_TOKEN": token,
            "ANTHROPIC_DEFAULT_HAIKU_MODEL": dm,
            "ANTHROPIC_DEFAULT_SONNET_MODEL": dm,
            "ANTHROPIC_DEFAULT_OPUS_MODEL": dm,
            "CLAUDE_CODE_SUBAGENT_MODEL": dm
        },
        "modelPicker": {
            "replaceBuiltInOptions": true,
            "options": options
        }
    });
    if !model_settings.is_empty() {
        settings["modelSettings"] = Value::Object(model_settings);
    }
    Ok(settings)
}

fn claude_settings_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("settings.anymux.json")
}

/// Merge managed keys into ~/.claude/settings.json with a backup, keeping hooks/plugins etc.
pub fn apply_claude_global(settings: &Value) -> Result<crate::server::ApplyOutcome> {
    let path = dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("settings.json");
    let existing_text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut current: Value = if existing_text.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&existing_text).unwrap_or_else(|_| json!({}))
    };
    let old_base = current
        .pointer("/env/ANTHROPIC_BASE_URL")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let new_base = settings
        .pointer("/env/ANTHROPIC_BASE_URL")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    // Only touch the global file if it is empty or already points at anymux (or another local gateway).
    let is_localish =
        old_base.is_empty() || old_base.contains("127.0.0.1") || old_base.contains("localhost");
    if !is_localish {
        return Ok(crate::server::ApplyOutcome {
            applied: false,
            path: path.display().to_string(),
            backup: None,
            note: format!("existing ANTHROPIC_BASE_URL={old_base} is not local; left untouched. Use `claude --settings {}` instead.", claude_settings_path().display()),
        });
    }
    let mut backup = None;
    if !existing_text.trim().is_empty() {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let bpath = path.with_file_name(format!("settings.json.anymux-{stamp}.bak"));
        std::fs::write(&bpath, &existing_text)?;
        backup = Some(bpath.display().to_string());
    }
    let obj = current.as_object_mut().unwrap();
    // managed env keys only
    let env_new = settings.get("env").cloned().unwrap_or(json!({}));
    let env = obj.entry("env").or_insert_with(|| json!({}));
    if let (Some(dst), Some(src)) = (env.as_object_mut(), env_new.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
        dst.remove("CLAUDE_CODE_EFFORT_LEVEL");
    }
    obj.insert("modelPicker".into(), settings["modelPicker"].clone());
    if let Some(ms) = settings.get("modelSettings") {
        let dst = obj.entry("modelSettings").or_insert_with(|| json!({}));
        if let (Some(d), Some(s)) = (dst.as_object_mut(), ms.as_object()) {
            for (k, v) in s {
                d.insert(k.clone(), v.clone());
            }
        }
    }
    let allowed: std::collections::HashSet<String> = settings["modelPicker"]["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| o.get("model").and_then(Value::as_str).map(String::from))
        .collect();
    if let Some(m) = obj.get("model").and_then(Value::as_str) {
        if !allowed.contains(m) {
            obj.remove("model");
        }
    }
    let drop_model = obj
        .get("env")
        .and_then(|e| e.get("ANTHROPIC_MODEL"))
        .and_then(Value::as_str)
        .map(|m| !allowed.contains(m))
        .unwrap_or(false);
    if drop_model {
        if let Some(e) = obj.get_mut("env").and_then(Value::as_object_mut) {
            e.remove("ANTHROPIC_MODEL");
        }
    }
    let _ = new_base;
    anymux_core::config::write_atomic(&path, &serde_json::to_string_pretty(&current)?)?;
    Ok(crate::server::ApplyOutcome {
        applied: true,
        path: path.display().to_string(),
        backup,
        note: "merged managed keys; hooks/plugins and other settings preserved".into(),
    })
}

pub fn write_claude_settings_file(settings: &Value) -> Result<PathBuf> {
    let path = claude_settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    anymux_core::config::write_atomic(&path, &serde_json::to_string_pretty(settings)?)?;
    Ok(path)
}

pub fn connect(app: &AppState, tool: &str, port: u16, print: bool) -> Result<String> {
    let cfg = app.config();
    let base = format!("http://127.0.0.1:{port}");
    let token = cfg.server.token.clone();
    let routes = app.routes();
    match tool.to_lowercase().as_str() {
        "claude" | "claude-code" => {
            let settings = claude_settings(app, port)?;
            let text = serde_json::to_string_pretty(&settings)?;
            if print {
                return Ok(text);
            }
            let path = write_claude_settings_file(&settings)?;
            let outcome = apply_claude_global(&settings)?;
            let mut out = format!(
                "wrote {}\nglobal settings: {}\n  path: {}\n  {}",
                path.display(),
                if outcome.applied {
                    "updated"
                } else {
                    "skipped"
                },
                outcome.path,
                outcome.note
            );
            if let Some(b) = outcome.backup {
                out.push_str(&format!("\n  backup: {b}"));
            }
            out.push_str(&format!(
                "\n\nLaunch with: claude --settings \"{}\"",
                path.display()
            ));
            Ok(out)
        }
        "codex" => {
            let default = routes
                .first()
                .map(|r| r.model_id.clone())
                .unwrap_or_default();
            let snippet = format!(
                r#"# ~/.codex/config.toml (add or replace model_provider="anymux")
model_provider = "anymux"
model = "{default}"

[model_providers.anymux]
name = "anymux"
base_url = "{base}/v1"
wire_api = "responses"
env_key = "ANYMUX_TOKEN"
"#
            );
            Ok(format!("{snippet}\n# set env: ANYMUX_TOKEN={token}\n"))
        }
        "cursor" | "openai" | "generic-openai" => {
            let default = routes
                .first()
                .map(|r| r.model_id.clone())
                .unwrap_or_default();
            Ok(format!(
                r#"{{
  "name": "anymux",
  "type": "openai",
  "baseUrl": "{base}/v1",
  "apiKey": "{token}",
  "models": ["{default}"]
}}
// Or any OpenAI-compatible tool: base URL {base}/v1 (also /v1/chat/completions, /v1/responses), API key {token}
"#
            ))
        }
        "anthropic" | "claude-generic" => Ok(format!(
            r#"ANTHROPIC_BASE_URL={base}
ANTHROPIC_AUTH_TOKEN={token}
ANTHROPIC_MODEL={}
"#,
            routes
                .first()
                .map(|r| r.model_id.clone())
                .unwrap_or_default()
        )),
        other => anyhow::bail!("unknown tool: {other} (use claude | codex | cursor | anthropic)"),
    }
}

pub fn apply_tool(app: &AppState, tool: &str, port: u16) -> Result<Value> {
    match tool.to_lowercase().as_str() {
        "claude" | "claude-code" => {
            let settings = claude_settings(app, port)?;
            let file = write_claude_settings_file(&settings)?;
            let outcome = apply_claude_global(&settings)?;
            Ok(json!({
                "ok": outcome.applied,
                "settings_file": file.display().to_string(),
                "global_path": outcome.path,
                "backup": outcome.backup,
                "note": outcome.note
            }))
        }
        other => {
            let text = connect(app, other, port, true)?;
            Ok(
                json!({"ok": false, "snippet": text, "note": "this tool has no automatic writer; copy the snippet"}),
            )
        }
    }
}
