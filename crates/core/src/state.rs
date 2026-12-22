use crate::capabilities::{CapabilityProfile, Field, Source};
use crate::store::Store;

#[derive(Clone, Debug)]
pub enum Learning {
    NoThinking,
    ClampLevel(crate::capabilities::Level),
    NoVision,
    ContextWindow(u32),
    NoJsonSchema,
    NoJsonObject,
}

pub struct AppState {
    pub home: std::path::PathBuf,
    pub store: std::sync::Arc<Store>,
    pub config: std::sync::RwLock<crate::config::Config>,
    pub probes: std::sync::RwLock<Vec<crate::store::ModelRec>>,
    pub capabilities: std::sync::RwLock<std::collections::HashMap<String, CapabilityProfile>>,
    pub manual: std::sync::RwLock<std::collections::HashMap<String, crate::store::ManualOverride>>,
    pub judge_retries: std::sync::Mutex<std::collections::VecDeque<(i64, String)>>,
    /// Signed Anthropic thinking blocks captured from translated responses, replayed on later
    /// turns when the client protocol cannot carry signatures (Chat Completions / Responses).
    pub thinking_cache: std::sync::Mutex<crate::replay::ThinkingCache>,
}

pub mod lockutil {
    pub fn read<T>(l: &std::sync::RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
        l.read().unwrap_or_else(|e| e.into_inner())
    }
    pub fn write<T>(l: &std::sync::RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
        l.write().unwrap_or_else(|e| e.into_inner())
    }
}

impl AppState {
    pub fn new(home: std::path::PathBuf, store: Store) -> anyhow::Result<Self> {
        let config = crate::config::load_or_init(&home)?;
        let probes = store.load_probe_results().unwrap_or_default();
        let capabilities = store.load_capabilities().unwrap_or_default();
        let manual = store.load_overrides().unwrap_or_default();
        Ok(Self {
            home,
            store: std::sync::Arc::new(store),
            config: std::sync::RwLock::new(config),
            probes: std::sync::RwLock::new(probes),
            capabilities: std::sync::RwLock::new(capabilities),
            manual: std::sync::RwLock::new(manual),
            judge_retries: std::sync::Mutex::new(std::collections::VecDeque::new()),
            thinking_cache: std::sync::Mutex::new(crate::replay::ThinkingCache::new(512)),
        })
    }

    pub fn reload(&self) {
        if let Ok(cfg) = crate::config::load_or_init(&self.home) {
            *lockutil::write(&self.config) = cfg;
        }
        *lockutil::write(&self.probes) = self.store.load_probe_results().unwrap_or_default();
        *self.capabilities.write().unwrap() = self.store.load_capabilities().unwrap_or_default();
        *self.manual.write().unwrap() = self.store.load_overrides().unwrap_or_default();
    }

    pub fn config(&self) -> crate::config::Config {
        lockutil::read(&self.config).clone()
    }

    pub fn routes(&self) -> Vec<crate::store::ModelRoute> {
        let cfg = lockutil::read(&self.config);
        let probes = lockutil::read(&self.probes);
        crate::store::build_routes(&cfg, &probes)
    }

    pub fn profile_for(&self, model_id: &str, upstream: &str) -> CapabilityProfile {
        let stored = lockutil::read(&self.capabilities).get(model_id).cloned();
        let manual = lockutil::read(&self.manual).get(model_id).cloned();
        crate::store::effective_profile(model_id, upstream, stored.as_ref(), manual.as_ref())
    }

    pub fn set_capability(
        &self,
        model_id: &str,
        profile: &CapabilityProfile,
    ) -> anyhow::Result<()> {
        self.store.save_capability(model_id, profile)?;
        lockutil::write(&self.capabilities).insert(model_id.to_string(), profile.clone());
        Ok(())
    }

    /// Apply a passive-learning event from an upstream error response. Only strengthens false/
    /// unsupported facts; never downgrades a manual override.
    pub fn learn_from_error(
        &self,
        model_id: &str,
        upstream_model: &str,
        status: u16,
        body: &str,
    ) -> Vec<String> {
        let mut changes = Vec::new();
        if status < 400 {
            return changes;
        }
        let lower = body.to_lowercase();
        let is_manual = lockutil::read(&self.manual).contains_key(model_id);
        if is_manual {
            return changes;
        }
        let mut learnings: Vec<(Learning, &str)> = Vec::new();
        if lower.contains("image")
            && (lower.contains("not support")
                || lower.contains("unsupported")
                || lower.contains("invalid content")
                || lower.contains("cannot"))
        {
            learnings.push((Learning::NoVision, "vision=false"));
        }
        if lower.contains("json_schema")
            || (lower.contains("response_format") && lower.contains("not support"))
        {
            if lower.contains("json_schema") {
                learnings.push((Learning::NoJsonSchema, "json_schema=false"));
            } else {
                learnings.push((Learning::NoJsonObject, "json_object=false"));
            }
        }
        if (lower.contains("reasoning_effort")
            || lower.contains("thinking")
            || lower.contains("effort"))
            && (lower.contains("not support")
                || lower.contains("unsupported")
                || lower.contains("invalid")
                || lower.contains("unknown"))
        {
            learnings.push((Learning::NoThinking, "effort unsupported"));
        }
        let mut updated = self.profile_for(model_id, upstream_model);
        let mut dirty = false;
        for (l, desc) in learnings {
            match l {
                Learning::NoVision => {
                    if updated.vision.as_ref().map(|f| f.value) != Some(false) {
                        updated.vision = Some(Field::new(false, Source::Learned, 0.75));
                        dirty = true;
                    }
                }
                Learning::NoJsonSchema => {
                    if updated.json_schema.as_ref().map(|f| f.value) != Some(false) {
                        updated.json_schema = Some(Field::new(false, Source::Learned, 0.7));
                        dirty = true;
                    }
                }
                Learning::NoJsonObject => {
                    if updated.json_object.as_ref().map(|f| f.value) != Some(false) {
                        updated.json_object = Some(Field::new(false, Source::Learned, 0.7));
                        dirty = true;
                    }
                }
                Learning::NoThinking => {
                    let lv = vec![crate::capabilities::Level::Off];
                    if updated.supported_levels() != Some(lv.as_slice()) {
                        updated.levels = Some(Field::new(lv, Source::Learned, 0.6));
                        dirty = true;
                    }
                }
                _ => {}
            }
            let _ = self.store.record_learning(
                model_id,
                desc,
                "learned",
                &format!("status {status}: {}", snippet(body, 160)),
            );
            changes.push(format!("{desc} ({desc})"));
        }
        if dirty {
            let _ = self.set_capability(model_id, &updated);
        }
        changes
    }
}

fn snippet(s: &str, max: usize) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > max {
        format!("{}…", clean.chars().take(max).collect::<String>())
    } else {
        clean
    }
}

impl AppState {
    pub fn probes_snapshot(&self) -> Vec<crate::store::ModelRec> {
        lockutil::read(&self.probes).clone()
    }
    pub fn manual_snapshot(
        &self,
    ) -> std::collections::HashMap<String, crate::store::ManualOverride> {
        lockutil::read(&self.manual).clone()
    }
    pub fn capabilities_snapshot(&self) -> std::collections::HashMap<String, CapabilityProfile> {
        lockutil::read(&self.capabilities).clone()
    }
    pub fn replace_probes(&self, probes: Vec<crate::store::ModelRec>) {
        *lockutil::write(&self.probes) = probes;
    }
    pub fn set_manual(
        &self,
        model_id: &str,
        ov: Option<crate::store::ManualOverride>,
    ) -> anyhow::Result<()> {
        match ov {
            Some(o) if !o.is_empty() => {
                self.store.save_override(model_id, &o)?;
                lockutil::write(&self.manual).insert(model_id.to_string(), o);
            }
            _ => {
                self.store.delete_override(model_id)?;
                lockutil::write(&self.manual).remove(model_id);
            }
        }
        Ok(())
    }
    pub fn update_config<F: FnOnce(&mut crate::config::Config)>(&self, f: F) -> anyhow::Result<()> {
        let mut cfg = self.config();
        f(&mut cfg);
        crate::config::write_config(&self.home, &cfg)?;
        *lockutil::write(&self.config) = cfg;
        Ok(())
    }
}
