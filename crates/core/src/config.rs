use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_PORT: u16 = 3500;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ServerConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub lang: String,
}

fn default_host() -> String {
    "127.0.0.1".into()
}
fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: DEFAULT_PORT,
            token: String::new(),
            lang: "zh".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    AnthropicMessages,
    OpenaiChatCompletions,
    OpenaiResponses,
}

impl Protocol {
    pub fn as_str(&self) -> &'static str {
        match self {
            Protocol::AnthropicMessages => "anthropic_messages",
            Protocol::OpenaiChatCompletions => "openai_chat_completions",
            Protocol::OpenaiResponses => "openai_responses",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "anthropic_messages" | "anthropic" | "messages" => Some(Protocol::AnthropicMessages),
            "openai_chat_completions" | "chat" | "openai_chat" => {
                Some(Protocol::OpenaiChatCompletions)
            }
            "openai_responses" | "responses" => Some(Protocol::OpenaiResponses),
            _ => None,
        }
    }
    pub fn suffix(&self) -> char {
        match self {
            Protocol::AnthropicMessages => 'a',
            Protocol::OpenaiChatCompletions => 'c',
            Protocol::OpenaiResponses => 'r',
        }
    }
    pub fn from_suffix(c: char) -> Option<Self> {
        match c {
            'a' => Some(Protocol::AnthropicMessages),
            'c' => Some(Protocol::OpenaiChatCompletions),
            'r' => Some(Protocol::OpenaiResponses),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Protocol::AnthropicMessages => "Anthropic Messages",
            Protocol::OpenaiChatCompletions => "OpenAI Chat",
            Protocol::OpenaiResponses => "OpenAI Responses",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ProviderConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub api_key: String,
    /// "auto" (default: x-api-key for anthropic, bearer for openai) | "bearer" | "x-api-key"
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub anthropic_url: Option<String>,
    #[serde(default)]
    pub chat_url: Option<String>,
    #[serde(default)]
    pub responses_url: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    /// When true, `models` is an allow-list: only listed models are discovered/routed/probed.
    #[serde(default)]
    pub models_whitelist: bool,
    #[serde(default)]
    pub protocol_order: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
}

fn default_true() -> bool {
    true
}

impl ProviderConfig {
    pub fn prefix(&self) -> String {
        if !self.prefix.is_empty() {
            return self.prefix.clone();
        }
        let s: String = self
            .id
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect();
        if s.is_empty() {
            "p".into()
        } else {
            s
        }
    }

    pub fn resolved_key(&self) -> Option<String> {
        let raw = self.api_key.trim();
        if raw.is_empty() {
            return None;
        }
        if let Some(var) = raw.strip_prefix("env:") {
            return std::env::var(var).ok().filter(|v| !v.trim().is_empty());
        }
        Some(raw.to_string())
    }

    fn trim_base(&self) -> String {
        self.base_url.trim().trim_end_matches('/').to_string()
    }

    pub fn anthropic_endpoint(&self) -> String {
        if let Some(u) = self.anthropic_url.as_deref().filter(|s| !s.is_empty()) {
            return join_endpoint(u, "/v1/messages");
        }
        let base = self.trim_base();
        if base.ends_with("/anthropic") {
            return format!("{base}/v1/messages");
        }
        let root = base.strip_suffix("/v1").unwrap_or(&base);
        format!("{root}/v1/messages")
    }

    pub fn chat_endpoint(&self) -> String {
        if let Some(u) = self.chat_url.as_deref().filter(|s| !s.is_empty()) {
            return join_endpoint(u, "/chat/completions");
        }
        openai_root(&self.trim_base()) + "/v1/chat/completions"
    }

    pub fn responses_endpoint(&self) -> String {
        if let Some(u) = self.responses_url.as_deref().filter(|s| !s.is_empty()) {
            return join_endpoint(u, "/responses");
        }
        openai_root(&self.trim_base()) + "/v1/responses"
    }

    pub fn endpoint_for(&self, p: &Protocol) -> String {
        match p {
            Protocol::AnthropicMessages => self.anthropic_endpoint(),
            Protocol::OpenaiChatCompletions => self.chat_endpoint(),
            Protocol::OpenaiResponses => self.responses_endpoint(),
        }
    }

    pub fn models_endpoint(&self) -> String {
        let base = self.trim_base();
        let root = base
            .strip_suffix("/anthropic")
            .unwrap_or(&base)
            .trim_end_matches("/v1");
        format!("{root}/v1/models")
    }

    /// Headers to attach for a target protocol.
    pub fn auth_headers(&self, p: &Protocol) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mode = if self.auth.is_empty() || self.auth == "auto" {
            match p {
                Protocol::AnthropicMessages => "x-api-key",
                _ => "bearer",
            }
        } else {
            self.auth.as_str()
        };
        if let Some(key) = self.resolved_key() {
            match mode {
                "x-api-key" | "apikey" | "apiKey" => out.push(("x-api-key".into(), key)),
                "bearer" => out.push(("authorization".into(), format!("Bearer {key}"))),
                // auto: Anthropic-style gateways differ on which header they accept, so send
                // both forms (a superset that every common gateway tolerates).
                _ => {
                    out.push(("x-api-key".into(), key.clone()));
                    out.push(("authorization".into(), format!("Bearer {key}")));
                }
            }
        }
        for (k, v) in &self.headers {
            out.push((k.clone(), v.clone()));
        }
        out
    }
}

fn openai_root(base: &str) -> String {
    let base = base.strip_suffix("/anthropic").unwrap_or(base);
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        base.strip_suffix("/v1").unwrap_or(base).to_string()
    } else {
        base.to_string()
    }
}

fn join_endpoint(base: &str, suffix: &str) -> String {
    let b = base.trim_end_matches('/');
    if b.ends_with(suffix) {
        b.to_string()
    } else {
        format!("{b}{suffix}")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RoutingConfig {
    #[serde(default)]
    pub default_model: Option<String>,
    /// Inject Anthropic `cache_control` breakpoints on translated requests (None = enabled).
    #[serde(default)]
    pub auto_cache_control: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    #[serde(default)]
    pub routing: RoutingConfig,
}

pub fn home_dir() -> PathBuf {
    if let Ok(v) = std::env::var("ANYMUX_HOME") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Some(cfg) = dirs::config_dir() {
        return cfg.join("anymux");
    }
    PathBuf::from(".anymux")
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join("config.toml")
}
pub fn state_path(home: &Path) -> PathBuf {
    home.join("state.json")
}
pub fn db_path(home: &Path) -> PathBuf {
    home.join("anymux.db")
}

fn random_token() -> String {
    let mut bytes = [0u8; 24];
    // uuid v4 twice gives 32 hex chars of decent entropy without extra deps
    for chunk in bytes.chunks_mut(16) {
        let u = uuid::Uuid::new_v4();
        chunk.copy_from_slice(&u.as_bytes()[..chunk.len()]);
    }
    format!("amx_{}", hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub fn load_or_init(home: &Path) -> Result<Config> {
    std::fs::create_dir_all(home).with_context(|| format!("create {}", home.display()))?;
    let path = config_path(home);
    if path.exists() {
        let text = std::fs::read_to_string(&path)?;
        let mut cfg: Config =
            toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        let mut dirty = false;
        if cfg.server.token.is_empty() {
            cfg.server.token = random_token();
            dirty = true;
        }
        if dirty {
            write_config(home, &cfg)?;
        }
        Ok(cfg)
    } else {
        let cfg = Config {
            server: ServerConfig {
                token: random_token(),
                ..Default::default()
            },
            ..Default::default()
        };
        write_config(home, &cfg)?;
        Ok(cfg)
    }
}

pub fn write_config(home: &Path, cfg: &Config) -> Result<()> {
    let text = toml::to_string_pretty(cfg).context("serialize config")?;
    write_atomic(&config_path(home), &text)
}

pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("json")
    ));
    std::fs::write(&tmp, text)?;
    // Windows: target may be briefly locked; retry then fall back to direct write.
    for _ in 0..5 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(60)),
        }
    }
    std::fs::write(path, text)?;
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}
