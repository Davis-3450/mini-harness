//! Session persistence: history + minimal config as JSON.

use crate::config::{ApprovalMode, Config, WireProtocol};
use crate::history::History;
use crate::types::Message;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
pub struct SessionConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub wire: String,
    pub max_tokens: u32,
    pub history_budget_bytes: usize,
    pub approval: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SessionData {
    pub version: u32,
    pub config: SessionConfig,
    pub messages: Vec<Message>,
}

pub fn to_data(cfg: &Config, history: &History) -> SessionData {
    SessionData {
        version: 1,
        config: SessionConfig {
            provider: cfg.provider.clone(),
            model: cfg.model.clone(),
            base_url: cfg.base_url.clone(),
            wire: cfg.wire.as_str().to_string(),
            max_tokens: cfg.max_tokens,
            history_budget_bytes: cfg.history_budget_bytes,
            approval: cfg.approval.as_str().to_string(),
        },
        messages: history.messages().to_vec(),
    }
}

pub fn from_data(data: &SessionData) -> crate::Result<(Config, History)> {
    let mut cfg = Config::from_preset(&data.config.provider, Some(&data.config.model), None)
        .or_else(|_| Config::from_preset("custom", Some(&data.config.model), None))?;
    if !data.config.base_url.is_empty() {
        cfg.base_url = data.config.base_url.clone();
    }
    if let Ok(w) = WireProtocol::parse(&data.config.wire) {
        cfg.wire = w;
    }
    cfg.max_tokens = data.config.max_tokens;
    cfg.history_budget_bytes = data.config.history_budget_bytes;
    if let Ok(a) = ApprovalMode::parse(&data.config.approval) {
        cfg.approval = a;
    }
    let mut h = History::new(cfg.history_budget_bytes);
    for m in &data.messages {
        h.push(m.clone());
    }
    Ok((cfg, h))
}

pub fn save(path: &std::path::Path, cfg: &Config, history: &History) -> crate::Result<()> {
    let data = to_data(cfg, history);
    let json = serde_json::to_string_pretty(&data).map_err(|e| crate::Error::Json(e.to_string()))?;
    std::fs::write(path, json)?;
    Ok(())
}

pub fn load(path: &std::path::Path) -> crate::Result<(Config, History)> {
    let json = std::fs::read_to_string(path)?;
    let data: SessionData = serde_json::from_str(&json).map_err(|e| crate::Error::Json(e.to_string()))?;
    from_data(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ToolCall;

    #[test]
    fn roundtrip_preserves_messages_and_config() {
        let mut cfg = Config::from_preset("ollama", None, None).unwrap();
        cfg.approval = ApprovalMode::Full;
        let mut h = History::new(4096);
        h.push(Message::system("sys"));
        h.push(Message::user("question"));
        h.push(Message::assistant_with_tool_calls(
            "",
            vec![ToolCall { id: "1".into(), name: "calc".into(), arguments: "{}".into() }],
        ));
        h.push(Message::tool_result("1", "calc", "42"));

        let dir = std::env::temp_dir();
        let path = dir.join(format!("harness-test-{}.json", std::process::id()));
        save(&path, &cfg, &h).unwrap();
        let (cfg2, h2) = load(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(cfg2.provider, "ollama");
        assert_eq!(cfg2.approval, ApprovalMode::Full);
        assert_eq!(h2.len(), h.len());
        assert_eq!(h2.messages()[3].content, "42");
    }
}
