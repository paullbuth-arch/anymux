use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Off,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Level {
    pub const ALL: [Level; 6] = [
        Level::Off,
        Level::Low,
        Level::Medium,
        Level::High,
        Level::XHigh,
        Level::Max,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Low => "low",
            Level::Medium => "medium",
            Level::High => "high",
            Level::XHigh => "xhigh",
            Level::Max => "max",
        }
    }

    pub fn parse(s: &str) -> Option<Level> {
        match s.trim().to_lowercase().as_str() {
            "off" | "none" | "disabled" | "0" => Some(Level::Off),
            "low" | "minimal" => Some(Level::Low),
            "medium" | "med" | "default" => Some(Level::Medium),
            "high" => Some(Level::High),
            "xhigh" | "x-high" => Some(Level::XHigh),
            "max" => Some(Level::Max),
            _ => None,
        }
    }

    pub fn rank(&self) -> u8 {
        match self {
            Level::Off => 0,
            Level::Low => 1,
            Level::Medium => 2,
            Level::High => 3,
            Level::XHigh => 4,
            Level::Max => 5,
        }
    }

    pub fn from_rank(r: u8) -> Level {
        match r {
            0 => Level::Off,
            1 => Level::Low,
            2 => Level::Medium,
            3 => Level::High,
            4 => Level::XHigh,
            _ => Level::Max,
        }
    }

    /// Nearest supported level. Ties prefer the lower level (avoids surprise cost/latency).
    pub fn clamp_to(&self, supported: &[Level]) -> Level {
        if supported.contains(self) {
            return *self;
        }
        let target = self.rank() as i32;
        let mut best = supported[0];
        let mut best_dist = i32::MAX;
        for l in supported {
            let d = ((l.rank() as i32) - target).abs();
            if d < best_dist || (d == best_dist && l.rank() < best.rank()) {
                best = *l;
                best_dist = d;
            }
        }
        best
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Catalog,
    Upstream,
    Probe,
    Learned,
    Manual,
}

impl Source {
    pub fn label(&self) -> &'static str {
        match self {
            Source::Catalog => "catalog",
            Source::Upstream => "upstream",
            Source::Probe => "probe",
            Source::Learned => "learned",
            Source::Manual => "manual",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Field<T> {
    pub value: T,
    pub source: Source,
    #[serde(default)]
    pub at: String,
    #[serde(default = "default_confidence")]
    pub confidence: f32,
}

fn default_confidence() -> f32 {
    0.6
}

impl<T> Field<T> {
    pub fn new(value: T, source: Source, confidence: f32) -> Self {
        Self {
            value,
            source,
            at: now_iso(),
            confidence,
        }
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CapabilityProfile {
    /// Supported reasoning effort levels. None = unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<Field<Vec<Level>>>,
    /// Level used when a client does not specify one, and as the default for the UI/model picker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_level: Option<Field<Level>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<Field<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<Field<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<Field<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf: Option<Field<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_schema: Option<Field<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_object: Option<Field<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Field<bool>>,
    /// Canonical Claude model id the picker should present this model as ("behavesAs").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behaves_as: Option<Field<String>>,
}

impl CapabilityProfile {
    pub fn supported_levels(&self) -> Option<&[Level]> {
        self.levels.as_ref().map(|f| f.value.as_slice())
    }

    /// Merge `other` over self: a field in other replaces self's only when other is present
    /// and its source has at least the same precedence (Manual always wins; Learned never
    /// overrides Manual or Probe).
    pub fn merge_over(&mut self, other: &CapabilityProfile) {
        macro_rules! merge {
            ($f:ident) => {
                if let Some(o) = &other.$f {
                    let take = match &self.$f {
                        None => true,
                        Some(cur) => precedence(o.source) >= precedence(cur.source),
                    };
                    if take {
                        self.$f = Some(o.clone());
                    }
                }
            };
        }
        merge!(levels);
        merge!(default_level);
        merge!(context_window);
        merge!(max_output);
        merge!(vision);
        merge!(pdf);
        merge!(json_schema);
        merge!(json_object);
        merge!(tools);
        if let Some(o) = &other.behaves_as {
            let take = match &self.behaves_as {
                None => true,
                Some(cur) => precedence(o.source) >= precedence(cur.source),
            };
            if take {
                self.behaves_as = Some(o.clone());
            }
        }
    }
}

fn precedence(s: Source) -> u8 {
    match s {
        Source::Catalog => 1,
        Source::Upstream => 2,
        Source::Probe => 3,
        Source::Learned => 2,
        Source::Manual => 4,
    }
}

pub struct EffortBaseline {
    pub levels: Vec<Level>,
    pub default_level: Level,
}

/// Built-in family baseline. Ported from the old project's measured results.
pub fn family_baseline(model: &str) -> EffortBaseline {
    let m = model.to_lowercase();
    let all = vec![
        Level::Off,
        Level::Low,
        Level::Medium,
        Level::High,
        Level::XHigh,
        Level::Max,
    ];
    let has = |s: &str| m.contains(s);
    let (levels, default) = if has("claude-haiku-3-5") || has("claude-haiku-4-5") {
        (vec![Level::Off], Level::Off)
    } else if has("claude-fable")
        || has("claude-opus")
        || has("claude-sonnet")
        || has("claude-haiku")
        || has("k3.1")
    {
        (all.clone(), Level::XHigh)
    } else if has("kimi") || has("moonshot") {
        (
            vec![Level::Off, Level::Low, Level::Medium, Level::High],
            Level::High,
        )
    } else if has("deepseek-v4.1-flash") {
        (
            vec![Level::Off, Level::Low, Level::High, Level::Max],
            Level::High,
        )
    } else if has("deepseek") {
        (
            vec![Level::Off, Level::Low, Level::Medium, Level::High],
            Level::High,
        )
    } else if has("qwen3.8") || has("qwen-3.8") {
        (
            vec![Level::Low, Level::Medium, Level::High, Level::XHigh],
            Level::High,
        )
    } else if has("qwen") {
        (vec![Level::Low, Level::Medium, Level::High], Level::Medium)
    } else if has("glm-5") || has("glm-4.7") {
        (all.clone(), Level::High)
    } else if has("glm") {
        (
            vec![Level::Off, Level::Low, Level::Medium, Level::High],
            Level::Medium,
        )
    } else if has("minimax-m4") {
        (
            vec![
                Level::Low,
                Level::Medium,
                Level::High,
                Level::XHigh,
                Level::Max,
            ],
            Level::High,
        )
    } else if has("grok-4") {
        (
            vec![Level::Low, Level::Medium, Level::High, Level::XHigh],
            Level::High,
        )
    } else if has("gemini") {
        (vec![Level::Low, Level::Medium, Level::High], Level::Medium)
    } else if has("gpt-6") || has("gpt-5") || has("o1") || has("o3") || has("o4") {
        (all.clone(), Level::Medium)
    } else {
        (
            vec![Level::Off, Level::Low, Level::Medium, Level::High],
            Level::Medium,
        )
    };
    EffortBaseline {
        levels,
        default_level: default,
    }
}

/// Assemble the effective profile for a model from the built-in baseline plus overrides.
pub fn baseline_profile(model: &str) -> CapabilityProfile {
    let b = family_baseline(model);
    CapabilityProfile {
        levels: Some(Field::new(b.levels, Source::Catalog, 0.5)),
        default_level: Some(Field::new(b.default_level, Source::Catalog, 0.5)),
        ..Default::default()
    }
}

impl CapabilityProfile {
    /// Claude Code `behavesAs` mapping: models without effort capability must map to a
    /// model Claude Code knows has no effort, otherwise selected effort levels are never sent.
    pub fn behaves_as_for(&self, model: &str) -> String {
        if let Some(b) = &self.behaves_as {
            return b.value.clone();
        }
        let effort_capable = self
            .supported_levels()
            .map(|l| l.iter().any(|x| *x != Level::Off))
            .unwrap_or(false);
        let bare_lower = model.to_lowercase();
        if !model.contains('/')
            && (bare_lower.starts_with("claude-fable")
                || bare_lower.starts_with("claude-opus")
                || bare_lower.starts_with("claude-sonnet")
                || bare_lower.starts_with("claude-haiku"))
        {
            return model.to_string();
        }
        if !effort_capable {
            "claude-haiku-4-5".into()
        } else {
            "claude-sonnet-5".into()
        }
    }

    /// Whether the model accepts a reasoning/effort parameter at all.
    pub fn supports_effort(&self) -> bool {
        self.supported_levels()
            .map(|l| l.iter().any(|x| *x != Level::Off))
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_picks_nearest() {
        let levels = [Level::Low, Level::High];
        assert_eq!(Level::Max.clamp_to(&levels), Level::High);
        assert_eq!(Level::Off.clamp_to(&levels), Level::Low);
        assert_eq!(Level::Medium.clamp_to(&levels), Level::Low);
    }

    #[test]
    fn baseline_rules() {
        assert_eq!(family_baseline("qwen3.8-flash").default_level, Level::High);
        assert!(family_baseline("qwen3.8-flash")
            .levels
            .contains(&Level::High));
        assert!(!family_baseline("MiniMax/MiniMax-M4")
            .levels
            .contains(&Level::Off));
        assert_eq!(family_baseline("gpt-6-luna").default_level, Level::Medium);
    }
}
