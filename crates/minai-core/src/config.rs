//! Configuration: provider presets, env/flag resolution, approval modes.

use crate::{Error, Result};

/// Wire protocol spoken by the adapter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WireProtocol {
    OpenAiChat,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

impl WireProtocol {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "openai_chat" | "chat" => Ok(Self::OpenAiChat),
            "openai_responses" | "responses" => Ok(Self::OpenAiResponses),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            other => Err(Error::Config(format!("unknown wire protocol: {other} (use openai_chat|openai_responses|anthropic|gemini)"))),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAiChat => "openai_chat",
            Self::OpenAiResponses => "openai_responses",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
}

/// How the preset authenticates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AuthKind {
    /// `Authorization: Bearer <key>` header
    Bearer,
    /// `x-api-key: <key>` header (Anthropic)
    XApiKey,
    /// `x-goog-api-key: <key>` header (Gemini)
    XGoogApiKey,
    /// No auth (LAN Ollama, etc.)
    None,
}

/// Static provider preset.
pub struct Preset {
    pub name: &'static str,
    pub wire: WireProtocol,
    pub base_url: &'static str,
    pub auth: AuthKind,
    /// Environment variable where the API key is looked up.
    pub env_key: Option<&'static str>,
    /// Sensible default model.
    pub default_model: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset { name: "openai", wire: WireProtocol::OpenAiChat, base_url: "https://api.openai.com/v1", auth: AuthKind::Bearer, env_key: Some("OPENAI_API_KEY"), default_model: "gpt-4.1-mini" },
    Preset { name: "zen", wire: WireProtocol::OpenAiChat, base_url: "https://opencode.ai/zen/v1", auth: AuthKind::Bearer, env_key: Some("OPENCODE_API_KEY"), default_model: "big-pickle" },
    Preset { name: "go", wire: WireProtocol::OpenAiChat, base_url: "https://opencode.ai/zen/go/v1", auth: AuthKind::Bearer, env_key: Some("OPENCODE_API_KEY"), default_model: "nemotron-3-ultra-free" },
    Preset { name: "ollama", wire: WireProtocol::OpenAiChat, base_url: "http://localhost:11434/v1", auth: AuthKind::None, env_key: None, default_model: "qwen3:4b" },
    Preset { name: "anthropic", wire: WireProtocol::Anthropic, base_url: "https://api.anthropic.com/v1", auth: AuthKind::XApiKey, env_key: Some("ANTHROPIC_API_KEY"), default_model: "claude-sonnet-4-5" },
    Preset { name: "gemini", wire: WireProtocol::Gemini, base_url: "https://generativelanguage.googleapis.com/v1beta", auth: AuthKind::XGoogApiKey, env_key: Some("GEMINI_API_KEY"), default_model: "gemini-2.0-flash" },
    // custom requires --base-url (and optionally --wire/--api-key); no values of its own
    Preset { name: "custom", wire: WireProtocol::OpenAiChat, base_url: "", auth: AuthKind::Bearer, env_key: None, default_model: "" },
];

pub fn find_preset(name: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.name == name)
}

/// Codex-style approval mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ApprovalMode {
    /// Confirm every tool with side effects.
    ReadOnly,
    /// Confirm only shell (write_file stays sandboxed to the workdir).
    Auto,
    /// Never confirm.
    Full,
}

impl ApprovalMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "read-only" | "readonly" | "ro" => Ok(Self::ReadOnly),
            "auto" => Ok(Self::Auto),
            "full" => Ok(Self::Full),
            other => Err(Error::Config(format!("invalid approval mode: {other} (use read-only|auto|full)"))),
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Auto => "auto",
            Self::Full => "full",
        }
    }
}

/// Strict timeouts: v1 cannot cancel mid-stream, so a bounded idle-read is critical.
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub connect_secs: u64,
    pub idle_read_secs: u64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self { connect_secs: 30, idle_read_secs: 120 }
    }
}

/// Effective harness configuration.
#[derive(Clone, Debug)]
pub struct Config {
    pub provider: String,
    pub base_url: String,
    pub wire: WireProtocol,
    pub auth: AuthKind,
    pub api_key: Option<String>,
    pub model: String,
    pub max_tokens: u32,
    pub history_budget_bytes: usize,
    pub approval: ApprovalMode,
    pub allow_shell: bool,
    pub spin: bool,
    pub no_color: bool,
    pub timeouts: Timeouts,
}

impl Config {
    /// Builds config from preset name + overrides.
    /// API key priority: explicit > env > None (error only if the preset needs auth for cloud).
    pub fn from_preset(provider_name: &str, model_override: Option<&str>, api_key_override: Option<&str>) -> Result<Self> {
        let p = find_preset(provider_name).ok_or_else(|| {
            let names: Vec<&str> = PRESETS.iter().map(|p| p.name).collect();
            Error::Config(format!("unknown provider: {provider_name} (available: {})", names.join(", ")))
        })?;
        let api_key = api_key_override
            .map(|s| s.to_string())
            .or_else(|| p.env_key.and_then(|k| std::env::var(k).ok()));
        let custom = provider_name == "custom";
        if !custom && api_key.is_none() && p.auth != AuthKind::None && p.base_url.starts_with("https://") {
            return Err(Error::Config(format!(
                "no API key for '{provider_name}': set {} or pass --api-key",
                p.env_key.unwrap_or("<ENV_VAR>")
            )));
        }
        Ok(Self {
            provider: p.name.to_string(),
            base_url: p.base_url.trim_end_matches('/').to_string(),
            wire: p.wire,
            auth: p.auth,
            api_key,
            model: model_override.unwrap_or(p.default_model).to_string(),
            max_tokens: 4096,
            history_budget_bytes: 16 * 1024,
            approval: ApprovalMode::Auto,
            allow_shell: false,
            spin: true,
            no_color: std::env::var("NO_COLOR").is_ok(),
            timeouts: Timeouts::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_resolve() {
        let c = Config::from_preset("ollama", None, None).unwrap();
        assert_eq!(c.wire, WireProtocol::OpenAiChat);
        assert_eq!(c.model, "qwen3:4b");
        assert!(c.api_key.is_none());
    }

    #[test]
    fn unknown_provider_errors_with_list() {
        let err = Config::from_preset("nope", None, None).unwrap_err();
        assert!(err.to_string().contains("zen"));
    }

    #[test]
    fn zen_without_key_fails_cleanly() {
        // We don't set OPENCODE_API_KEY in the test environment.
        std::env::remove_var("OPENCODE_API_KEY");
        let err = Config::from_preset("zen", None, None).unwrap_err();
        assert!(err.to_string().contains("OPENCODE_API_KEY"));
    }

    #[test]
    fn custom_preset_exists_and_needs_base_url() {
        let c = Config::from_preset("custom", Some("m"), Some("k")).unwrap();
        assert_eq!(c.base_url, "");
        assert_eq!(c.model, "m");
    }

    #[test]
    fn approval_parse() {
        assert_eq!(ApprovalMode::parse("ro").unwrap(), ApprovalMode::ReadOnly);
        assert_eq!(ApprovalMode::parse("auto").unwrap(), ApprovalMode::Auto);
        assert!(ApprovalMode::parse("x").is_err());
    }

    #[test]
    fn wire_parse() {
        assert_eq!(WireProtocol::parse("responses").unwrap(), WireProtocol::OpenAiResponses);
    }
}
