//! Canonical types of the harness: provider- and platform-independent.

use serde::{Deserialize, Serialize};

/// Role of a message in the conversation.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

/// Tool call emitted by the model (arguments as a JSON string).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Canonical message. `tool_calls` only on Assistant; `tool_call_id`/`name` only on Tool.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub name: Option<String>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into(), tool_calls: Vec::new(), tool_call_id: None, name: None }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into(), tool_calls: Vec::new(), tool_call_id: None, name: None }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into(), tool_calls: Vec::new(), tool_call_id: None, name: None }
    }
    pub fn assistant_with_tool_calls(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self { role: Role::Assistant, content: content.into(), tool_calls, tool_call_id: None, name: None }
    }
    pub fn tool_result(tool_call_id: impl Into<String>, name: impl Into<String>, content: impl Into<String>) -> Self {
        Self { role: Role::Tool, content: content.into(), tool_calls: Vec::new(), tool_call_id: Some(tool_call_id.into()), name: Some(name.into()) }
    }

    /// Approximate size in bytes for the history budget.
    pub fn approx_len(&self) -> usize {
        let mut n = self.content.len() + 16;
        for tc in &self.tool_calls {
            n += tc.id.len() + tc.name.len() + tc.arguments.len() + 24;
        }
        if let Some(id) = &self.tool_call_id { n += id.len() + 8; }
        n
    }
}

/// Tool definition exposed to the model (JSON Schema in `parameters_json`).
#[derive(Clone, Debug)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    /// Parameter JSON Schema serialized as a string.
    pub parameters_json: String,
}

/// Token usage reported by the provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
}

/// Canonical stream event. Adapters accumulate partial deltas
/// and emit each ToolCall already complete.
#[derive(Clone, Debug, PartialEq)]
pub enum StreamEvent {
    Text(String),
    Reasoning(String),
    ToolCall(ToolCall),
    Usage(TokenUsage),
    Done,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_str() {
        assert_eq!(Role::System.as_str(), "system");
        assert_eq!(Role::Tool.as_str(), "tool");
    }

    #[test]
    fn approx_len_counts_tool_calls() {
        let m = Message::assistant_with_tool_calls(
            "hello",
            vec![ToolCall { id: "1".into(), name: "calc".into(), arguments: "{\"expr\":\"1+1\"}".into() }],
        );
        assert!(m.approx_len() > "{\"expr\":\"1+1\"}".len());
    }
}
