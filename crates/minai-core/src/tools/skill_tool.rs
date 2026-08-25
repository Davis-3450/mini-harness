//! Tool `load_skill`: progressive disclosure — the model only sees name+description
//! in the system prompt and loads the full body when needed.

use super::{Tool, ToolCtx};
use crate::skills::{expand_args, SkillStore};
use crate::types::ToolDef;
use crate::Result;
use std::sync::OnceLock;

pub struct LoadSkill;

impl Tool for LoadSkill {
    fn def(&self) -> &ToolDef {
        static DEF: OnceLock<ToolDef> = OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "load_skill".into(),
            description: "Loads the full body of a skill by name. Use the exact name from the skills list in the context.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"name\":{\"type\":\"string\"}},\"required\":[\"name\"]}".into(),
        })
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let store = ctx.skills.ok_or_else(|| {
            crate::Error::Tool { name: "load_skill".into(), message: "no skills available".into() }
        })?;
        let name = serde_json::from_str::<serde_json::Value>(args_json)
            .ok()
            .and_then(|v| v.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
            .ok_or_else(|| crate::Error::Tool { name: "load_skill".into(), message: "missing 'name'".into() })?;
        store.load(&name).ok_or_else(|| crate::Error::Tool {
            name: "load_skill".into(),
            message: format!("skill '{name}' not found"),
        })
    }
}

/// Registers the tool and returns the system prompt block with summaries.
pub fn register_with_prompt(reg: &mut super::ToolRegistry, store: &dyn SkillStore) -> String {
    reg.register(Box::new(LoadSkill));
    let list = store.list();
    if list.is_empty() {
        return String::new();
    }
    let mut s = String::from("\nAvailable skills (use load_skill to load one):\n");
    for m in &list {
        s.push_str(&format!("- {}: {}\n", m.name, m.description));
    }
    s
}

/// Expands args and returns the body ready for injection into the history.
pub fn expand_for_injection(store: &dyn SkillStore, name: &str, args: &str) -> Option<String> {
    store.load(name).map(|body| expand_args(&body, args))
}
