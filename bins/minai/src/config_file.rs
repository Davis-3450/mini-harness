//! JSON config files: user (~/.config/<name>/config.json or %APPDATA%) and
//! project (.<name>/config.json). Precedence: CLI flags > project > user > preset/env.

use minai_core::config::{ApprovalMode, Config, WireProtocol};
use minai_core::{Error, Result};
use serde_json::Value;
use std::path::PathBuf;

pub struct Overrides {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub wire: Option<WireProtocol>,
    pub approval: Option<ApprovalMode>,
    pub max_tokens: Option<u32>,
    pub budget: Option<usize>,
    pub spin: Option<bool>,
    pub no_color: Option<bool>,
}

fn user_config_path() -> Option<PathBuf> {
    // env override: <NAME>_CONFIG (derived from the package name)
    let env_key = format!("{}_CONFIG", crate::NAME.to_uppercase());
    if let Ok(x) = std::env::var(&env_key) {
        return Some(PathBuf::from(x));
    }
    dirs_config().map(|d| d.join(crate::NAME).join("config.json"))
}

#[cfg(windows)]
fn dirs_config() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(PathBuf::from)
}

#[cfg(not(windows))]
fn dirs_config() -> Option<PathBuf> {
    std::env::var("XDG_CONFIG_HOME").ok().map(PathBuf::from).or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")))
}

/// Applies config files (user then project) on top of the base overrides.
pub fn load_overrides(cli: Overrides) -> Result<(Overrides, Vec<String>)> {
    let mut o = cli;
    let mut notes = Vec::new();
    let project_path = PathBuf::from(format!("./{}/config.json", crate::NAME));
    for (label, path) in [
        ("user", user_config_path()),
        ("project", Some(project_path)),
    ] {
        let Some(p) = path else { continue };
        let Ok(txt) = std::fs::read_to_string(&p) else { continue };
        let v: Value = serde_json::from_str(&txt)
            .map_err(|e| Error::Config(format!("{label} config {}: {e}", p.display())))?;
        notes.push(format!("{} config: {}", label, p.display()));
        apply_json(&mut o, &v)?;
    }
    Ok((o, notes))
}

fn get_str(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn apply_json(o: &mut Overrides, v: &Value) -> Result<()> {
    if let Some(s) = get_str(v, "provider") {
        o.provider = Some(s);
    }
    if let Some(s) = get_str(v, "model") {
        o.model = Some(s);
    }
    if let Some(s) = get_str(v, "base_url") {
        o.base_url = Some(s);
    }
    if let Some(s) = get_str(v, "api_key") {
        o.api_key = Some(s);
    }
    if let Some(s) = get_str(v, "wire") {
        o.wire = Some(WireProtocol::parse(&s)?);
    }
    if let Some(s) = get_str(v, "approval") {
        o.approval = Some(ApprovalMode::parse(&s)?);
    }
    if let Some(n) = v.get("max_tokens").and_then(|x| x.as_u64()) {
        o.max_tokens = Some(n as u32);
    }
    if let Some(n) = v.get("budget").and_then(|x| x.as_u64()) {
        o.budget = Some(n as usize);
    }
    if let Some(b) = v.get("spin").and_then(|x| x.as_bool()) {
        o.spin = Some(b);
    }
    if let Some(b) = v.get("no_color").and_then(|x| x.as_bool()) {
        o.no_color = Some(b);
    }
    Ok(())
}

/// Builds the final Config combining preset + overrides.
pub fn build_config(o: &Overrides) -> Result<Config> {
    let provider = o.provider.clone().unwrap_or_else(|| "ollama".into());
    let mut cfg = Config::from_preset(&provider, o.model.as_deref(), o.api_key.as_deref())?;
    if let Some(u) = &o.base_url {
        cfg.base_url = u.trim_end_matches('/').to_string();
    }
    if provider == "custom" && cfg.base_url.is_empty() {
        return Err(Error::Config("custom provider requires --base-url or 'base_url' in config".into()));
    }
    if cfg.base_url.is_empty() {
        return Err(Error::Config("empty base_url: configure --base-url".into()));
    }
    if let Some(w) = o.wire {
        cfg.wire = w;
    }
    if let Some(a) = o.approval {
        cfg.approval = a;
    }
    if let Some(m) = o.max_tokens {
        cfg.max_tokens = m;
    }
    if let Some(b) = o.budget {
        cfg.history_budget_bytes = b;
    }
    if let Some(s) = o.spin {
        cfg.spin = s;
    }
    if let Some(nc) = o.no_color {
        cfg.no_color = nc;
    }
    Ok(cfg)
}
