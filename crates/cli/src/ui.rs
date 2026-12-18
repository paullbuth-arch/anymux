use anymux_core::capabilities::Source;
use anymux_core::config::{Protocol, ProviderConfig};
use anymux_core::probe::ProbeClient;
use anymux_core::state::AppState;
use anymux_core::store::ManualOverride;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::proxy::is_gateway_token_ok;
use crate::server;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct Assets;

fn ui_token(app: &AppState, headers: &HeaderMap) -> String {
    if is_gateway_token_ok(app, headers) {
        app.config().server.token
    } else {
        String::new()
    }
}

fn authorized_ui(app: &AppState, headers: &HeaderMap) -> bool {
    is_gateway_token_ok(app, headers)
}

fn server_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({"ok": false, "error": msg}))).into_response()
}

pub async fn serve_index() -> Response {
    match Assets::get("index.html") {
        Some(content) => {
            let mut resp = Response::new(axum::body::Body::from(content.data.into_owned()));
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        None => (
            StatusCode::OK,
            axum::response::Html(
                "<!doctype html><meta charset=utf-8><title>anymux</title><body style=\"font-family:system-ui;padding:40px\"><h1>anymux</h1><p>UI assets are not bundled in this build. Run <code>npm run build</code> in <code>ui/</code> and rebuild, or use the CLI.</p></body>",
            ),
        )
            .into_response(),
    }
}

pub async fn serve_asset(Path(path): Path<String>) -> Response {
    let path = path.trim_start_matches('/');
    let candidates = [path.to_string(), format!("assets/{path}")];
    for cand in candidates {
        if let Some(content) = Assets::get(&cand) {
            let mime = mime_guess::from_path(&cand).first_or_octet_stream();
            let mut resp = Response::new(axum::body::Body::from(content.data.into_owned()));
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(mime.as_ref())
                    .unwrap_or(HeaderValue::from_static("application/octet-stream")),
            );
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            return resp;
        }
    }
    server_error(StatusCode::NOT_FOUND, "asset not found")
}

/// The console page is only served to loopback clients and carries the local token so the
/// same-origin UI can call the control API. Remote LAN clients never reach this.
fn is_loopback(headers: &HeaderMap, connect_info: Option<std::net::SocketAddr>) -> bool {
    if let Some(addr) = connect_info {
        if !addr.ip().is_loopback() {
            return false;
        }
    }
    let host = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let host_only = host.split(':').next().unwrap_or("");
    host_only == "127.0.0.1" || host_only == "localhost" || host_only == "[::1]"
}

pub async fn api_bootstrap(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
) -> Response {
    if !is_loopback(&headers, Some(addr)) {
        return server_error(StatusCode::FORBIDDEN, "console is local-only");
    }
    let cfg = app.config();
    Json(json!({
        "token": cfg.server.token,
        "version": env!("CARGO_PKG_VERSION"),
        "port": cfg.server.port,
    }))
    .into_response()
}

pub async fn api_status(State(app): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let cfg = app.config();
    let routes = app.routes();
    let probes = app.probes_snapshot();
    let ok = probes.iter().filter(|r| r.ok).count();
    let running = server::is_running(&app.home);
    let token = ui_token(&app, &headers);
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "running": running,
        "port": cfg.server.port,
        "host": cfg.server.host,
        "ui_token": token,
        "token_hint": format!("{}…", cfg.server.token.chars().take(10).collect::<String>()),
        "providers": cfg.providers.len(),
        "providers_enabled": cfg.providers.iter().filter(|p| p.enabled).count(),
        "models_routed": routes.len(),
        "probe_ok": ok,
        "probe_total": probes.len(),
        "requests_logged": app.store.count_requests(),
        "job": server::job_snapshot(),
        "data_dir": app.home.display().to_string(),
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct ModelQuery {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    provider: Option<String>,
}

pub async fn api_models(State(app): State<Arc<AppState>>, Query(q): Query<ModelQuery>) -> Response {
    let mut rows = server::model_rows(&app);
    if let Some(q) =
        q.q.as_deref()
            .map(|s| s.to_lowercase())
            .filter(|s| !s.is_empty())
    {
        rows.retain(|r| {
            let id = r["model_id"].as_str().unwrap_or("").to_lowercase();
            let up = r["upstream_model"].as_str().unwrap_or("").to_lowercase();
            let pv = r["provider_name"].as_str().unwrap_or("").to_lowercase();
            id.contains(&q) || up.contains(&q) || pv.contains(&q)
        });
    }
    if let Some(p) = q.provider.as_deref().filter(|s| !s.is_empty()) {
        rows.retain(|r| r["provider_id"].as_str() == Some(p));
    }
    Json(json!({"models": rows, "job": server::job_snapshot()})).into_response()
}

pub async fn api_model_profile(
    State(app): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(model_id) = q.get("model_id") else {
        return server_error(StatusCode::BAD_REQUEST, "model_id required");
    };
    let routes = app.routes();
    let Some(route) = routes.iter().find(|r| r.model_id == *model_id) else {
        return server_error(StatusCode::NOT_FOUND, "unknown model");
    };
    let profile = app.profile_for(&route.model_id, &route.upstream_model);
    let manual = app.manual_snapshot().get(model_id).cloned();
    let stored = app.capabilities_snapshot().get(model_id).cloned();
    let baseline = anymux_core::capabilities::baseline_profile(&route.upstream_model);
    let tried = app
        .probes_snapshot()
        .into_iter()
        .find(|p| p.provider_id == route.provider_id && p.model == route.upstream_model)
        .map(|p| p.tried)
        .unwrap_or_default();
    let learnings: Vec<Value> = app
        .store
        .load_learnings()
        .unwrap_or_default()
        .into_iter()
        .filter(|(m, _, _, _, _)| m == model_id)
        .map(|(m, kind, value, detail, at)| json!({"model_id": m, "kind": kind, "value": value, "detail": detail, "at": at}))
        .collect();
    Json(json!({
        "model_id": model_id,
        "upstream_model": route.upstream_model,
        "provider_id": route.provider_id,
        "native_protocol": route.native_protocol.as_str(),
        "baseline": baseline,
        "tried": tried,
        "stored": stored,
        "manual": manual,
        "effective": profile,
        "learnings": learnings,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct OverrideBody {
    model_id: String,
    /// Raw manual override object; omitted fields mean "not manually set".
    #[serde(default)]
    manual: Option<ManualOverride>,
    #[serde(default)]
    reset: bool,
}

pub async fn api_model_override(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OverrideBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if body.reset {
        if let Err(e) = app.set_manual(&body.model_id, None) {
            return server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
        }
    } else if let Some(m) = body.manual.clone() {
        if let Err(e) = app.set_manual(&body.model_id, Some(m)) {
            return server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
        }
    }
    let routes = app.routes();
    let route = routes.iter().find(|r| r.model_id == body.model_id).cloned();
    let effective = route
        .as_ref()
        .map(|r| app.profile_for(&r.model_id, &r.upstream_model));
    Json(json!({"ok": true, "effective": effective})).into_response()
}

#[derive(Deserialize)]
pub struct ProbeOptionsBody {
    model_id: String,
    /// which groups to probe: effort, vision, json
    #[serde(default)]
    options: Vec<String>,
}

pub async fn api_model_probe_options(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ProbeOptionsBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let routes = app.routes();
    let Some(route) = routes.iter().find(|r| r.model_id == body.model_id).cloned() else {
        return server_error(StatusCode::NOT_FOUND, "unknown model");
    };
    let cfg = app.config();
    let Some(provider) = cfg
        .providers
        .iter()
        .find(|p| p.id == route.provider_id)
        .cloned()
    else {
        return server_error(StatusCode::NOT_FOUND, "provider missing");
    };
    let client = ProbeClient::new(Duration::from_secs(30));
    let mut profile = app.profile_for(&route.model_id, &route.upstream_model);
    let mut summary = serde_json::Map::new();
    for opt in &body.options {
        match opt.as_str() {
            "effort" => {
                let baseline = anymux_core::capabilities::family_baseline(&route.upstream_model);
                let (levels, default) = anymux_core::probe::probe_effort_levels(
                    &client,
                    &provider,
                    &route.native_protocol,
                    &route.upstream_model,
                    &baseline.levels,
                )
                .await;
                if !levels.is_empty() {
                    profile.levels = Some(anymux_core::capabilities::Field::new(
                        levels.clone(),
                        Source::Probe,
                        0.85,
                    ));
                    if let Some(d) = default {
                        profile.default_level =
                            Some(anymux_core::capabilities::Field::new(d, Source::Probe, 0.8));
                    }
                }
                summary.insert("effort".into(), json!({"levels": levels.iter().map(|l| l.as_str()).collect::<Vec<_>>(), "default": default.map(|l| l.as_str())}));
            }
            "vision" | "json" => {
                let caps = anymux_core::probe::probe_capabilities(
                    &client,
                    &provider,
                    &route.native_protocol,
                    &route.upstream_model,
                )
                .await;
                if opt == "vision" {
                    if let Some(ok) = caps.pointer("/vision/ok").and_then(Value::as_bool) {
                        profile.vision = Some(anymux_core::capabilities::Field::new(
                            ok,
                            Source::Probe,
                            0.8,
                        ));
                    }
                    summary.insert("vision".into(), caps["vision"].clone());
                } else {
                    if let Some(ok) = caps.pointer("/json_object/ok").and_then(Value::as_bool) {
                        profile.json_object = Some(anymux_core::capabilities::Field::new(
                            ok,
                            Source::Probe,
                            0.8,
                        ));
                    }
                    if let Some(ok) = caps.pointer("/json_schema/ok").and_then(Value::as_bool) {
                        profile.json_schema = Some(anymux_core::capabilities::Field::new(
                            ok,
                            Source::Probe,
                            0.8,
                        ));
                    }
                    summary.insert("json_object".into(), caps["json_object"].clone());
                    summary.insert("json_schema".into(), caps["json_schema"].clone());
                }
            }
            _ => {}
        }
    }
    if let Err(e) = app.set_capability(&route.model_id, &profile) {
        return server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }
    Json(json!({"ok": true, "summary": summary, "effective": profile})).into_response()
}

#[derive(Deserialize)]
pub struct ProviderBody {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    base_url: String,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    auth: Option<String>,
    #[serde(default)]
    models: Option<Vec<String>>,
    /// true: only models in `models` are routed (unchecked models are hidden).
    #[serde(default)]
    models_whitelist: Option<bool>,
    #[serde(default)]
    protocol_order: Option<Vec<String>>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    note: Option<String>,
}

pub async fn api_providers(State(app): State<Arc<AppState>>) -> Response {
    let cfg = app.config();
    let probes = app.probes_snapshot();
    let rows: Vec<Value> = cfg
        .providers
        .iter()
        .map(|p| {
            let discovered: Vec<String> = probes
                .iter()
                .filter(|r| r.provider_id == p.id)
                .map(|r| r.model.clone())
                .collect();
            json!({
                "discovered": discovered,
                "id": p.id,
                "name": p.name,
                "base_url": p.base_url,
                "prefix": p.prefix(),
                "models": p.models,
                "models_whitelist": p.models_whitelist,
                "protocol_order": p.protocol_order,
                "enabled": p.enabled,
                "note": p.note,
                "auth": p.auth,
                "has_key": p.resolved_key().is_some(),
            })
        })
        .collect();
    Json(json!({
        "providers": rows,
        "models": server::model_rows(&app),
        "job": server::job_snapshot(),
    }))
    .into_response()
}

pub async fn api_provider_upsert(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ProviderBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let base_url = body.base_url.trim().trim_end_matches('/').to_string();
    if base_url.is_empty() {
        return server_error(StatusCode::BAD_REQUEST, "base_url is required");
    }
    let id = body
        .id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let slug: String = body
                .name
                .clone()
                .unwrap_or_else(|| "provider".into())
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if slug.is_empty() {
                "provider".into()
            } else {
                slug
            }
        });
    let models_provided = body.models.is_some();
    let models: Vec<String> = body
        .models
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let protocol_order_provided = body.protocol_order.is_some();
    let protocol_order: Vec<String> = body
        .protocol_order
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| Protocol::parse(p).is_some())
        .collect();
    let result = app.update_config(|cfg| {
        if let Some(existing) = cfg.providers.iter_mut().find(|p| p.id == id) {
            existing.name = body.name.clone().unwrap_or_else(|| existing.name.clone());
            existing.base_url = base_url.clone();
            if let Some(p) = body.prefix.clone() {
                existing.prefix = p;
            }
            if let Some(k) = body.api_key.clone() {
                // empty api_key from UI means "keep existing"
                if !k.trim().is_empty() {
                    existing.api_key = k;
                }
            }
            if let Some(a) = body.auth.clone() {
                existing.auth = a;
            }
            if models_provided {
                existing.models = models.clone();
            }
            if let Some(w) = body.models_whitelist {
                existing.models_whitelist = w;
            }
            if protocol_order_provided {
                existing.protocol_order = protocol_order.clone();
            }
            if let Some(e) = body.enabled {
                existing.enabled = e;
            }
            if let Some(n) = body.note.clone() {
                existing.note = n;
            }
        } else {
            cfg.providers.push(ProviderConfig {
                id: id.clone(),
                name: body.name.clone().unwrap_or_else(|| id.clone()),
                base_url: base_url.clone(),
                prefix: body.prefix.clone().unwrap_or_default(),
                api_key: body.api_key.clone().unwrap_or_default(),
                auth: body.auth.clone().unwrap_or_default(),
                headers: Default::default(),
                anthropic_url: None,
                chat_url: None,
                responses_url: None,
                models: models.clone(),
                models_whitelist: body.models_whitelist.unwrap_or(false),
                protocol_order: protocol_order.clone(),
                enabled: body.enabled.unwrap_or(true),
                note: body.note.clone().unwrap_or_default(),
            });
        }
    });
    match result {
        Ok(()) => {
            app.reload();
            Json(json!({"ok": true, "id": id})).into_response()
        }
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct DiscoverBody {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    auth: Option<String>,
}

/// Fetch the model list from an upstream `/v1/models` without saving the provider.
pub async fn api_provider_discover(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<DiscoverBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let existing = body
        .id
        .as_deref()
        .and_then(|id| app.config().providers.into_iter().find(|p| p.id == id));
    let base_url = body
        .base_url
        .clone()
        .or_else(|| existing.as_ref().map(|p| p.base_url.clone()))
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/')
        .to_string();
    if base_url.is_empty() {
        return server_error(StatusCode::BAD_REQUEST, "base_url is required");
    }
    let mut provider = existing.unwrap_or_else(|| ProviderConfig {
        id: "discover".into(),
        name: "discover".into(),
        base_url: String::new(),
        prefix: String::new(),
        api_key: String::new(),
        auth: "auto".into(),
        headers: Default::default(),
        anthropic_url: None,
        chat_url: None,
        responses_url: None,
        models: Vec::new(),
        models_whitelist: false,
        protocol_order: Vec::new(),
        enabled: true,
        note: String::new(),
    });
    provider.base_url = base_url;
    if let Some(k) = body.api_key.as_deref().filter(|s| !s.trim().is_empty()) {
        provider.api_key = k.trim().to_string();
    }
    if let Some(a) = body.auth.as_deref().filter(|s| !s.trim().is_empty()) {
        provider.auth = a.to_string();
    }
    let client = ProbeClient::new(Duration::from_secs(20));
    let live = tokio::time::timeout(Duration::from_secs(20), client.fetch_models(&provider))
        .await
        .ok()
        .flatten();
    match live {
        Some(list) => {
            let models: Vec<Value> = list
                .into_iter()
                .map(|(name, ctx, hints)| json!({"id": name, "ctx": ctx, "hints": hints}))
                .collect();
            Json(json!({"ok": true, "live": true, "models": models})).into_response()
        }
        None => Json(json!({"ok": true, "live": false, "models": []})).into_response(),
    }
}

pub async fn api_provider_delete(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let res = app.update_config(|cfg| {
        cfg.providers.retain(|p| p.id != id);
    });
    match res {
        Ok(()) => {
            app.reload();
            let _ = app.store.replace_probe_results(&id, &[]);
            app.reload();
            Json(json!({"ok": true})).into_response()
        }
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct ProbeBody {
    #[serde(default)]
    providers: Option<Vec<String>>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    effort: bool,
    #[serde(default)]
    caps: bool,
}

pub async fn api_probe(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ProbeBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let job = server::job_snapshot();
    if job["running"].as_bool().unwrap_or(false) {
        return Json(json!({"ok": true, "started": false, "job": job})).into_response();
    }
    let cfg = app.config();
    let ids: Vec<String> = match body.providers {
        Some(list) if !list.is_empty() => list,
        _ => cfg
            .providers
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.id.clone())
            .collect(),
    };
    server::spawn_probe(app.clone(), ids, body.force, body.effort, body.caps);
    Json(json!({"ok": true, "started": true})).into_response()
}

#[derive(Deserialize)]
pub struct LogsQuery {
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

pub async fn api_logs(State(app): State<Arc<AppState>>, Query(q): Query<LogsQuery>) -> Response {
    let limit = q.limit.unwrap_or(200).min(2000);
    match app
        .store
        .query_requests(limit, q.model.as_deref(), q.status.as_deref())
    {
        Ok(rows) => Json(json!({"requests": rows})).into_response(),
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub async fn api_stats(State(app): State<Arc<AppState>>) -> Response {
    match app.store.request_stats() {
        Ok(v) => Json(v).into_response(),
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub async fn api_doctor(State(app): State<Arc<AppState>>) -> Response {
    Json(server::doctor(&app)).into_response()
}

#[derive(Deserialize)]
pub struct ConnectQuery {
    #[serde(default)]
    tool: Option<String>,
}

pub async fn api_connect_info(
    State(app): State<Arc<AppState>>,
    Query(q): Query<ConnectQuery>,
) -> Response {
    let cfg = app.config();
    let port = cfg.server.port;
    let tool = q.tool.unwrap_or_else(|| "claude".into());
    let snippet =
        crate::connect::connect(&app, &tool, port, true).unwrap_or_else(|e| format!("error: {e}"));
    let claude_path = dirs::home_dir()
        .unwrap_or_default()
        .join(".claude")
        .join("settings.json");
    let claude_global_exists = claude_path.exists();
    let global_base = std::fs::read_to_string(&claude_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.pointer("/env/ANTHROPIC_BASE_URL")
                .and_then(Value::as_str)
                .map(String::from)
        });
    let tools = vec![
        json!({"id": "claude", "name": "Claude Code", "writable": true, "detected": claude_global_exists, "current_base": global_base}),
        json!({"id": "codex", "name": "Codex CLI", "writable": false, "detected": dirs::home_dir().map(|h| h.join(".codex").join("config.toml").exists()).unwrap_or(false)}),
        json!({"id": "cursor", "name": "Cursor / OpenAI-compatible", "writable": false, "detected": false}),
        json!({"id": "anthropic", "name": "Generic Anthropic client", "writable": false, "detected": false}),
    ];
    Json(json!({
        "port": port,
        "base_url_anthropic": format!("http://127.0.0.1:{port}"),
        "base_url_openai": format!("http://127.0.0.1:{port}/v1"),
        "snippet": snippet,
        "tools": tools,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct ApplyBody {
    tool: String,
}

pub async fn api_connect_apply(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ApplyBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let port = app.config().server.port;
    match crate::connect::apply_tool(&app, &body.tool, port) {
        Ok(v) => Json(v).into_response(),
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct PlaygroundBody {
    model: String,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    max_tokens: Option<u32>,
    #[serde(default)]
    stream: bool,
}

/// Playground goes through the exact same proxy path (loopback self-call) so it exercises
/// normalization, translation and logging like any real client.
pub async fn api_playground(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<PlaygroundBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let cfg = app.config();
    let port = cfg.server.port;
    let proto = body
        .protocol
        .as_deref()
        .and_then(Protocol::parse)
        .unwrap_or(Protocol::AnthropicMessages);
    let client = reqwest::Client::new();
    let url = format!(
        "http://127.0.0.1:{port}{}",
        match proto {
            Protocol::AnthropicMessages => "/v1/messages",
            Protocol::OpenaiChatCompletions => "/v1/chat/completions",
            Protocol::OpenaiResponses => "/v1/responses",
        }
    );
    let default_max = body.max_tokens.unwrap_or(512);
    let req_body = match proto {
        Protocol::AnthropicMessages => {
            let mut v = json!({
                "model": body.model,
                "max_tokens": default_max,
                "stream": body.stream,
                "messages": [{"role":"user","content": body.prompt}]
            });
            if let Some(s) = &body.system {
                if !s.is_empty() {
                    v["system"] = json!(s);
                }
            }
            if let Some(e) = &body.effort {
                if !e.is_empty() && e != "default" {
                    v["output_config"] = json!({"effort": e});
                }
            }
            v
        }
        Protocol::OpenaiChatCompletions => {
            let mut v = json!({
                "model": body.model,
                "max_tokens": default_max,
                "stream": body.stream,
                "messages": build_chat_messages(&body.system, &body.prompt)
            });
            if let Some(e) = &body.effort {
                if !e.is_empty() && e != "default" {
                    v["reasoning_effort"] = json!(if e == "off" { "none" } else { e.as_str() });
                }
            }
            v
        }
        Protocol::OpenaiResponses => {
            let mut v = json!({
                "model": body.model,
                "max_output_tokens": default_max,
                "stream": body.stream,
                "input": body.prompt,
            });
            if let Some(s) = &body.system {
                if !s.is_empty() {
                    v["instructions"] = json!(s);
                }
            }
            if let Some(e) = &body.effort {
                if !e.is_empty() && e != "default" {
                    v["reasoning"] =
                        json!({"effort": if e == "off" { "none" } else { e.as_str() }});
                }
            }
            v
        }
    };
    let mut req = client
        .post(&url)
        .header("authorization", format!("Bearer {}", cfg.server.token))
        .header("content-type", "application/json")
        .json(&req_body);
    if proto == Protocol::AnthropicMessages {
        req = req.header("anthropic-version", "2023-06-01");
    }
    let started = std::time::Instant::now();
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let ms = started.elapsed().as_millis() as u64;
            // Return raw text; the frontend extracts text from JSON or SSE itself.
            Json(json!({"ok": status < 400, "status": status, "ms": ms, "body": text}))
                .into_response()
        }
        Err(e) => server_error(StatusCode::BAD_GATEWAY, &e.to_string()),
    }
}

fn build_chat_messages(system: &Option<String>, prompt: &str) -> Vec<Value> {
    let mut msgs = Vec::new();
    if let Some(s) = system {
        if !s.is_empty() {
            msgs.push(json!({"role":"system","content": s}));
        }
    }
    msgs.push(json!({"role":"user","content": prompt}));
    msgs
}

#[derive(Deserialize)]
pub struct SettingsBody {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
}

pub async fn api_settings(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SettingsBody>,
) -> Response {
    if !authorized_ui(&app, &headers) {
        return server_error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if let Some(h) = &body.host {
        if h != "127.0.0.1" && h != "0.0.0.0" && h != "::1" {
            return server_error(StatusCode::BAD_REQUEST, "host must be 127.0.0.1 or 0.0.0.0");
        }
    }
    let res = app.update_config(|cfg| {
        if let Some(h) = body.host.clone() {
            cfg.server.host = h;
        }
        if let Some(p) = body.port {
            cfg.server.port = p;
        }
    });
    match res {
        Ok(()) => Json(
            json!({"ok": true, "note": "restart the gateway for host/port changes to take effect"}),
        )
        .into_response(),
        Err(e) => server_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

pub async fn api_learnings(State(app): State<Arc<AppState>>) -> Response {
    let rows: Vec<Value> = app
        .store
        .load_learnings()
        .unwrap_or_default()
        .into_iter()
        .map(|(model_id, kind, value, detail, at)| json!({"model_id": model_id, "kind": kind, "value": value, "detail": detail, "at": at}))
        .collect();
    Json(json!({"learnings": rows})).into_response()
}
