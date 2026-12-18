use crate::capabilities::{baseline_profile, CapabilityProfile, Field, Source};
use crate::config::{Config, Protocol};
use crate::ir::Usage;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

pub struct Store {
    conn: Mutex<Connection>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModelRec {
    pub provider_id: String,
    pub model: String,
    pub ok: bool,
    pub protocol: Option<String>,
    pub latency_ms: u32,
    pub checked_at: String,
    pub error: Option<String>,
    pub tried: Vec<TriedProtocol>,
    pub ctx: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TriedProtocol {
    pub protocol: String,
    pub ok: bool,
    pub status: u16,
    pub latency_ms: u32,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RequestLog {
    pub ts: String,
    pub path: String,
    pub status: u16,
    pub ms: u64,
    pub model: Option<String>,
    pub model_id: Option<String>,
    pub provider_id: Option<String>,
    pub upstream_model: Option<String>,
    pub inbound: Option<String>,
    pub outbound: Option<String>,
    pub passthrough: bool,
    pub stream: bool,
    pub ttfb_ms: Option<u64>,
    pub ttft_ms: Option<u64>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cache_read_tokens: u32,
    pub cache_creation_tokens: u32,
    pub tokens_per_sec: Option<f64>,
    pub effort_requested: Option<String>,
    pub effort_applied: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManualOverride {
    pub levels: Option<Vec<String>>,
    pub default_level: Option<String>,
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
    pub vision: Option<bool>,
    pub pdf: Option<bool>,
    pub json_schema: Option<bool>,
    pub json_object: Option<bool>,
    pub tools: Option<bool>,
    pub behaves_as: Option<String>,
}

impl ManualOverride {
    pub fn is_empty(&self) -> bool {
        self.levels.is_none()
            && self.default_level.is_none()
            && self.context_window.is_none()
            && self.max_output.is_none()
            && self.vision.is_none()
            && self.pdf.is_none()
            && self.json_schema.is_none()
            && self.json_object.is_none()
            && self.tools.is_none()
            && self.behaves_as.is_none()
    }

    pub fn to_profile(&self) -> CapabilityProfile {
        use crate::capabilities::Level;
        let mut p = CapabilityProfile::default();
        if let Some(levels) = &self.levels {
            let lv: Vec<Level> = levels.iter().filter_map(|s| Level::parse(s)).collect();
            if !lv.is_empty() {
                p.levels = Some(Field::new(lv, Source::Manual, 1.0));
            }
        }
        if let Some(d) = &self.default_level {
            if let Some(l) = Level::parse(d) {
                p.default_level = Some(Field::new(l, Source::Manual, 1.0));
            }
        }
        if let Some(v) = self.context_window {
            p.context_window = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.max_output {
            p.max_output = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.vision {
            p.vision = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.pdf {
            p.pdf = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.json_schema {
            p.json_schema = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.json_object {
            p.json_object = Some(Field::new(v, Source::Manual, 1.0));
        }
        if let Some(v) = self.tools {
            p.tools = Some(Field::new(v, Source::Manual, 1.0));
        }
        p.behaves_as = self
            .behaves_as
            .clone()
            .map(|v| Field::new(v, Source::Manual, 1.0));
        p
    }
}

pub type LearningRow = (String, String, String, String, String);

impl Store {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS probe_results (
                provider_id TEXT NOT NULL,
                model TEXT NOT NULL,
                ok INTEGER NOT NULL,
                protocol TEXT,
                latency_ms INTEGER NOT NULL DEFAULT 0,
                checked_at TEXT NOT NULL,
                error TEXT,
                tried TEXT NOT NULL DEFAULT '[]',
                ctx INTEGER,
                PRIMARY KEY (provider_id, model)
            );
            CREATE TABLE IF NOT EXISTS capabilities (
                model_id TEXT PRIMARY KEY,
                profile TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS manual_overrides (
                model_id TEXT PRIMARY KEY,
                data TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                path TEXT NOT NULL,
                status INTEGER NOT NULL,
                ms INTEGER NOT NULL,
                model TEXT,
                model_id TEXT,
                provider_id TEXT,
                upstream_model TEXT,
                inbound TEXT,
                outbound TEXT,
                passthrough INTEGER NOT NULL DEFAULT 0,
                stream INTEGER NOT NULL DEFAULT 0,
                ttfb_ms INTEGER,
                ttft_ms INTEGER,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                tokens_per_sec REAL,
                effort_requested TEXT,
                effort_applied TEXT,
                warnings TEXT NOT NULL DEFAULT '[]',
                error TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_requests_ts ON requests(ts);
            CREATE INDEX IF NOT EXISTS idx_requests_model ON requests(model_id);
            CREATE TABLE IF NOT EXISTS learned_capabilities (
                model_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                value TEXT NOT NULL,
                detail TEXT,
                at TEXT NOT NULL,
                PRIMARY KEY (model_id, kind)
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    // ---- probe results ----
    pub fn save_probe_results(&self, provider_id: &str, recs: &[ModelRec]) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for r in recs {
            tx.execute(
                "INSERT INTO probe_results (provider_id, model, ok, protocol, latency_ms, checked_at, error, tried, ctx)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
                 ON CONFLICT(provider_id, model) DO UPDATE SET
                   ok=excluded.ok, protocol=excluded.protocol, latency_ms=excluded.latency_ms,
                   checked_at=excluded.checked_at, error=excluded.error, tried=excluded.tried, ctx=excluded.ctx",
                params![
                    provider_id,
                    r.model,
                    r.ok as i32,
                    r.protocol,
                    r.latency_ms,
                    r.checked_at,
                    r.error,
                    serde_json::to_string(&r.tried).unwrap_or_else(|_| "[]".into()),
                    r.ctx,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn replace_probe_results(
        &self,
        provider_id: &str,
        recs: &[ModelRec],
    ) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM probe_results WHERE provider_id=?1",
            params![provider_id],
        )?;
        for r in recs {
            tx.execute(
                "INSERT INTO probe_results (provider_id, model, ok, protocol, latency_ms, checked_at, error, tried, ctx)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    provider_id,
                    r.model,
                    r.ok as i32,
                    r.protocol,
                    r.latency_ms,
                    r.checked_at,
                    r.error,
                    serde_json::to_string(&r.tried).unwrap_or_else(|_| "[]".into()),
                    r.ctx,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_probe_results(&self) -> anyhow::Result<Vec<ModelRec>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT provider_id, model, ok, protocol, latency_ms, checked_at, error, tried, ctx FROM probe_results",
        )?;
        let rows = stmt.query_map([], |row| {
            let tried_json: String = row.get(7)?;
            Ok(ModelRec {
                provider_id: row.get(0)?,
                model: row.get(1)?,
                ok: row.get::<_, i32>(2)? != 0,
                protocol: row.get(3)?,
                latency_ms: row.get::<_, i64>(4)? as u32,
                checked_at: row.get(5)?,
                error: row.get(6)?,
                tried: serde_json::from_str(&tried_json).unwrap_or_default(),
                ctx: row.get::<_, Option<i64>>(8)?.map(|v| v as u32),
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // ---- capability profiles ----
    pub fn load_capabilities(
        &self,
    ) -> anyhow::Result<std::collections::HashMap<String, CapabilityProfile>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT model_id, profile FROM capabilities")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for r in rows {
            let (id, json) = r?;
            if let Ok(p) = serde_json::from_str::<CapabilityProfile>(&json) {
                out.insert(id, p);
            }
        }
        Ok(out)
    }

    pub fn save_capability(
        &self,
        model_id: &str,
        profile: &CapabilityProfile,
    ) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        let json = serde_json::to_string(profile)?;
        conn.execute(
            "INSERT INTO capabilities (model_id, profile, updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(model_id) DO UPDATE SET profile=excluded.profile, updated_at=excluded.updated_at",
            params![model_id, json, crate::capabilities::now_iso()],
        )?;
        Ok(())
    }

    pub fn delete_capability(&self, model_id: &str) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM capabilities WHERE model_id=?1",
            params![model_id],
        )?;
        Ok(())
    }

    pub fn load_overrides(
        &self,
    ) -> anyhow::Result<std::collections::HashMap<String, ManualOverride>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT model_id, data FROM manual_overrides")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for r in rows {
            let (id, json) = r?;
            if let Ok(o) = serde_json::from_str::<ManualOverride>(&json) {
                out.insert(id, o);
            }
        }
        Ok(out)
    }

    pub fn save_override(&self, model_id: &str, data: &ManualOverride) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        let json = serde_json::to_string(data)?;
        conn.execute(
            "INSERT INTO manual_overrides (model_id, data, updated_at) VALUES (?1,?2,?3)
             ON CONFLICT(model_id) DO UPDATE SET data=excluded.data, updated_at=excluded.updated_at",
            params![model_id, json, crate::capabilities::now_iso()],
        )?;
        Ok(())
    }

    pub fn delete_override(&self, model_id: &str) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM manual_overrides WHERE model_id=?1",
            params![model_id],
        )?;
        Ok(())
    }

    // ---- passive learning ----
    pub fn record_learning(
        &self,
        model_id: &str,
        kind: &str,
        value: &str,
        detail: &str,
    ) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO learned_capabilities (model_id, kind, value, detail, at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(model_id, kind) DO UPDATE SET value=excluded.value, detail=excluded.detail, at=excluded.at",
            params![model_id, kind, value, detail, crate::capabilities::now_iso()],
        )?;
        Ok(())
    }

    pub fn load_learnings(&self) -> anyhow::Result<Vec<LearningRow>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT model_id, kind, value, detail, at FROM learned_capabilities ORDER BY at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // ---- requests ----
    pub fn insert_request(&self, log: &RequestLog) {
        let Ok(conn) = self.conn.lock() else { return };
        let _ = conn.execute(
            "INSERT INTO requests (ts,path,status,ms,model,model_id,provider_id,upstream_model,inbound,outbound,
                passthrough,stream,ttfb_ms,ttft_ms,input_tokens,output_tokens,cache_read_tokens,cache_creation_tokens,
                tokens_per_sec,effort_requested,effort_applied,warnings,error)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
            params![
                log.ts,
                log.path,
                log.status,
                log.ms as i64,
                log.model,
                log.model_id,
                log.provider_id,
                log.upstream_model,
                log.inbound,
                log.outbound,
                log.passthrough as i32,
                log.stream as i32,
                log.ttfb_ms.map(|v| v as i64),
                log.ttft_ms.map(|v| v as i64),
                log.input_tokens,
                log.output_tokens,
                log.cache_read_tokens,
                log.cache_creation_tokens,
                log.tokens_per_sec,
                log.effort_requested,
                log.effort_applied,
                serde_json::to_string(&log.warnings).unwrap_or_else(|_| "[]".into()),
                log.error,
            ],
        );
    }

    pub fn query_requests(
        &self,
        limit: u32,
        model: Option<&str>,
        status: Option<&str>,
    ) -> anyhow::Result<Vec<RequestLog>> {
        let conn = self.conn.lock().unwrap();
        let mut sql = String::from(
            "SELECT ts,path,status,ms,model,model_id,provider_id,upstream_model,inbound,outbound,passthrough,
                    stream,ttfb_ms,ttft_ms,input_tokens,output_tokens,cache_read_tokens,cache_creation_tokens,
                    tokens_per_sec,effort_requested,effort_applied,warnings,error
             FROM requests WHERE 1=1",
        );
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(m) = model {
            sql.push_str(" AND model_id = ?");
            args.push(Box::new(m.to_string()));
        }
        if let Some(s) = status {
            match s {
                "ok" => sql.push_str(" AND status >= 200 AND status < 400"),
                "error" => sql.push_str(" AND status >= 400"),
                _ => {}
            }
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        args.push(Box::new(limit as i64));
        let mut stmt = conn.prepare(&sql)?;
        let params_ref: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let rows = stmt.query_map(params_ref.as_slice(), |row| {
            let warnings_json: String = row.get(21)?;
            Ok(RequestLog {
                ts: row.get(0)?,
                path: row.get(1)?,
                status: row.get::<_, i64>(2)? as u16,
                ms: row.get::<_, i64>(3)? as u64,
                model: row.get(4)?,
                model_id: row.get(5)?,
                provider_id: row.get(6)?,
                upstream_model: row.get(7)?,
                inbound: row.get(8)?,
                outbound: row.get(9)?,
                passthrough: row.get::<_, i32>(10)? != 0,
                stream: row.get::<_, i32>(11)? != 0,
                ttfb_ms: row.get::<_, Option<i64>>(12)?.map(|v| v as u64),
                ttft_ms: row.get::<_, Option<i64>>(13)?.map(|v| v as u64),
                input_tokens: row.get::<_, i64>(14)? as u32,
                output_tokens: row.get::<_, i64>(15)? as u32,
                cache_read_tokens: row.get::<_, i64>(16)? as u32,
                cache_creation_tokens: row.get::<_, i64>(17)? as u32,
                tokens_per_sec: row.get(18)?,
                effort_requested: row.get(19)?,
                effort_applied: row.get(20)?,
                warnings: serde_json::from_str(&warnings_json).unwrap_or_default(),
                error: row.get(22)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn request_stats(&self) -> anyhow::Result<serde_json::Value> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT model_id, COUNT(*) as n,
                    SUM(CASE WHEN status >= 200 AND status < 400 THEN 1 ELSE 0 END) as ok,
                    AVG(CASE WHEN status >= 200 AND status < 400 THEN ttft_ms END) as avg_ttft,
                    AVG(CASE WHEN status >= 200 AND status < 400 THEN tokens_per_sec END) as avg_tps,
                    SUM(output_tokens) as out_tok, SUM(input_tokens) as in_tok
             FROM requests WHERE model_id IS NOT NULL GROUP BY model_id ORDER BY n DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(serde_json::json!({
                "model_id": r.get::<_, String>(0)?,
                "requests": r.get::<_, i64>(1)?,
                "ok": r.get::<_, i64>(2)?,
                "avg_ttft_ms": r.get::<_, Option<f64>>(3)?,
                "avg_tokens_per_sec": r.get::<_, Option<f64>>(4)?,
                "output_tokens": r.get::<_, i64>(5)?,
                "input_tokens": r.get::<_, i64>(6)?,
            }))
        })?;
        let mut models = Vec::new();
        for r in rows {
            models.push(r?);
        }
        let totals: serde_json::Value = conn.query_row(
            "SELECT COUNT(*), SUM(CASE WHEN status >= 200 AND status < 400 THEN 1 ELSE 0 END),
                    AVG(CASE WHEN status >= 200 AND status < 400 THEN ttft_ms END),
                    AVG(CASE WHEN status >= 200 AND status < 400 THEN tokens_per_sec END)
             FROM requests",
            [],
            |r| {
                Ok(serde_json::json!({
                    "requests": r.get::<_, i64>(0)?,
                    "ok": r.get::<_, i64>(1)?,
                    "avg_ttft_ms": r.get::<_, Option<f64>>(2)?,
                    "avg_tokens_per_sec": r.get::<_, Option<f64>>(3)?,
                }))
            },
        )?;
        Ok(serde_json::json!({"totals": totals, "models": models}))
    }

    pub fn prune_requests(&self, keep: u32) -> anyhow::Result<usize> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "DELETE FROM requests WHERE id NOT IN (SELECT id FROM requests ORDER BY id DESC LIMIT ?1)",
            params![keep as i64],
        )?;
        Ok(n)
    }

    pub fn count_requests(&self) -> i64 {
        let Ok(conn) = self.conn.lock() else { return 0 };
        conn.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get(0))
            .unwrap_or(0)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> anyhow::Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT value FROM settings WHERE key=?1",
            params![key],
            |r| r.get(0),
        )
        .ok()
    }
}

/// Compute the effective profile for a model: baseline <- stored profile <- manual override.
pub fn effective_profile(
    model_id: &str,
    upstream_model: &str,
    stored: Option<&CapabilityProfile>,
    manual: Option<&ManualOverride>,
) -> CapabilityProfile {
    let mut p = baseline_profile(upstream_model);
    if let Some(s) = stored {
        p.merge_over(s);
    }
    if let Some(m) = manual {
        p.merge_over(&m.to_profile());
    }
    let _ = model_id;
    p
}

/// All models exposed by the active config: model id is `<prefix><suffix>/<upstream model>`,
/// where suffix is the discovered native protocol (a/c/r). Also returns bare alias routes.
#[derive(Clone, Debug)]
pub struct ModelRoute {
    pub model_id: String,
    pub provider_id: String,
    pub prefix: String,
    pub upstream_model: String,
    pub native_protocol: Protocol,
    pub ctx: Option<u32>,
    pub ok: bool,
    pub latency_ms: u32,
    pub checked_at: String,
    pub error: Option<String>,
}

pub fn build_routes(cfg: &Config, probes: &[ModelRec]) -> Vec<ModelRoute> {
    let mut out = Vec::new();
    for p in &cfg.providers {
        if !p.enabled {
            continue;
        }
        let prefix = p.prefix();
        let mut seen = std::collections::HashSet::new();
        for rec in probes.iter().filter(|r| r.provider_id == p.id && r.ok) {
            if p.models_whitelist && !p.models.iter().any(|m| m == &rec.model) {
                continue;
            }
            let Some(proto) = rec.protocol.as_deref().and_then(Protocol::parse) else {
                continue;
            };
            if !seen.insert(rec.model.clone()) {
                continue;
            }
            out.push(ModelRoute {
                model_id: format!("{prefix}{}/{}", proto.suffix(), rec.model),
                provider_id: p.id.clone(),
                prefix: prefix.clone(),
                upstream_model: rec.model.clone(),
                native_protocol: proto,
                ctx: rec.ctx,
                ok: rec.ok,
                latency_ms: rec.latency_ms,
                checked_at: rec.checked_at.clone(),
                error: rec.error.clone(),
            });
        }
    }
    out
}

/// Resolve a client-supplied model name to a route.
/// Accepts: the full model id (`190a/qwen4-max`), `<prefix>/<model>` (any protocol),
/// `prefix+model` without slash, or the bare upstream model name.
pub fn resolve_model(
    name: &str,
    cfg: &Config,
    routes: &[ModelRoute],
    probes: &[ModelRec],
) -> Result<(ModelRoute, Protocol), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("model is required".into());
    }
    if let Some(r) = routes.iter().find(|r| r.model_id == name) {
        return Ok((r.clone(), r.native_protocol));
    }
    // prefix/model
    if let Some((p, m)) = name.split_once('/') {
        let p_low = p.to_lowercase();
        for r in routes {
            if r.prefix.eq_ignore_ascii_case(&p_low) && r.upstream_model == m {
                return Ok((r.clone(), r.native_protocol));
            }
        }
        // provider id instead of prefix
        for r in routes {
            if r.provider_id.eq_ignore_ascii_case(&p_low) && r.upstream_model == m {
                return Ok((r.clone(), r.native_protocol));
            }
        }
    }
    // bare upstream model name
    if let Some(r) = routes.iter().find(|r| r.upstream_model == name) {
        return Ok((r.clone(), r.native_protocol));
    }
    // prefix glued directly: e.g. "190a/deepseek..." handled above; try prefix + model with no slash
    for r in routes {
        if format!("{}{}", r.prefix, r.upstream_model) == name {
            return Ok((r.clone(), r.native_protocol));
        }
    }
    // unprobed but configured model: find provider by config model list and use its first preferred protocol
    for p in &cfg.providers {
        if !p.enabled {
            continue;
        }
        let listed = p.models.iter().any(|m| m == name)
            || name
                .strip_prefix(&p.prefix())
                .map(|m| {
                    let m = m.trim_start_matches(['a', 'c', 'r']);
                    p.models.iter().any(|x| x == m.trim_start_matches('/'))
                })
                .unwrap_or(false);
        if listed || p.models.iter().any(|m| name.ends_with(&format!("/{m}"))) {
            let upstream = p
                .models
                .iter()
                .find(|m| name == *m || name.ends_with(&format!("/{m}")))
                .cloned()
                .unwrap_or_else(|| name.to_string());
            let proto = p
                .protocol_order
                .first()
                .and_then(|s| Protocol::parse(s))
                .unwrap_or(Protocol::OpenaiChatCompletions);
            return Ok((
                ModelRoute {
                    model_id: format!("{}{}/{}", p.prefix(), proto.suffix(), upstream),
                    provider_id: p.id.clone(),
                    prefix: p.prefix(),
                    upstream_model: upstream,
                    native_protocol: proto,
                    ctx: None,
                    ok: false,
                    latency_ms: 0,
                    checked_at: String::new(),
                    error: None,
                },
                proto,
            ));
        }
    }
    let _ = probes;
    Err(format!("unknown model: {name}"))
}

#[allow(clippy::too_many_arguments)]
pub fn log_from_parts(
    ts: String,
    path: String,
    status: u16,
    ms: u64,
    usage: &Usage,
    passthrough: bool,
    stream: bool,
    ttfb_ms: Option<u64>,
    ttft_ms: Option<u64>,
) -> RequestLog {
    let generation_start = ttft_ms.or(ttfb_ms).unwrap_or(0);
    let generation_ms = ms.saturating_sub(generation_start);
    let denom = if generation_ms > 300 {
        generation_ms
    } else {
        ms
    };
    let tps = if usage.output_tokens > 0 && denom > 20 {
        Some((usage.output_tokens as f64 / (denom as f64 / 1000.0) * 10.0).round() / 10.0)
    } else {
        None
    };
    RequestLog {
        ts,
        path,
        status,
        ms,
        stream,
        passthrough,
        ttfb_ms,
        ttft_ms,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_creation_tokens: usage.cache_creation_tokens,
        tokens_per_sec: tps,
        ..Default::default()
    }
}
