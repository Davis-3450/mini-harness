//! OpenAI Chat Completions adapter: covers openai, zen, go, ollama and any
//! compatible endpoint. Accumulates tool_call deltas and emits complete calls.

use super::{extract_error_message, Provider};
use crate::config::{AuthKind, Config};
use crate::http::HttpRequest;
use crate::types::{Message, Role, StreamEvent, ToolCall, ToolDef};
use crate::{Error, Result};
use serde_json::{json, Value};

#[derive(Default)]
pub struct OpenAiChatProvider {
    pending: Vec<Option<(String, String, String)>>,
}

impl OpenAiChatProvider {
    pub fn new() -> Self {
        Self::default()
    }

    fn flush_pending(&mut self) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        for slot in self.pending.drain(..) {
            if let Some((id, name, mut args)) = slot {
                if args.is_empty() {
                    args = "{}".into();
                }
                out.push(StreamEvent::ToolCall(ToolCall { id, name, arguments: args }));
            }
        }
        out
    }
}

fn auth_header(cfg: &Config) -> Vec<(String, String)> {
    match cfg.auth {
        AuthKind::Bearer => cfg
            .api_key
            .as_ref()
            .map(|k| vec![("Authorization".to_string(), format!("Bearer {k}"))])
            .unwrap_or_default(),
        _ => Vec::new(), // other presets use their own adapters
    }
}

fn message_to_wire(m: &Message) -> Value {
    match m.role {
        Role::System => json!({"role": "system", "content": m.content}),
        Role::User => json!({"role": "user", "content": m.content}),
        Role::Assistant => {
            let mut v = json!({"role": "assistant", "content": m.content});
            if !m.tool_calls.is_empty() {
                v["tool_calls"] = Value::Array(
                    m.tool_calls.iter().map(|tc| {
                        json!({
                            "id": tc.id,
                            "type": "function",
                            "function": {"name": tc.name, "arguments": tc.arguments}
                        })
                    }).collect(),
                );
            }
            v
        }
        Role::Tool => {
            let mut v = json!({"role": "tool", "content": m.content, "tool_call_id": m.tool_call_id.clone().unwrap_or_default()});
            if let Some(n) = &m.name {
                v["name"] = json!(n);
            }
            v
        }
    }
}

fn tools_to_wire(tools: &[ToolDef]) -> Option<Value> {
    if tools.is_empty() {
        return None;
    }
    Some(Value::Array(
        tools.iter().map(|t| {
            let params: Value = serde_json::from_str(&t.parameters_json)
                .unwrap_or_else(|_| json!({"type": "object"}));
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": params
                }
            })
        }).collect(),
    ))
}

pub(crate) fn chat_completions_url(base_url: &str) -> String {
    if base_url.ends_with("/chat/completions") {
        base_url.to_string()
    } else {
        format!("{}/chat/completions", base_url.trim_end_matches('/'))
    }
}

impl Provider for OpenAiChatProvider {
    fn build_request(&self, cfg: &Config, messages: &[Message], tools: &[ToolDef]) -> Result<HttpRequest> {
        let mut body = json!({
            "model": cfg.model,
            "messages": messages.iter().map(message_to_wire).collect::<Vec<_>>(),
            "stream": true,
        });
        if let Some(t) = tools_to_wire(tools) {
            body["tools"] = t;
        }
        body["max_tokens"] = json!(cfg.max_tokens);

        let mut req = HttpRequest::post(chat_completions_url(&cfg.base_url)).json_body(body.to_string());
        for (k, v) in auth_header(cfg) {
            req = req.header(&k, &v);
        }
        req = req.header("Accept", "text/event-stream");
        Ok(req)
    }

    fn decode_payload(&mut self, _event: &str, data: &str) -> Result<Vec<StreamEvent>> {
        if data.trim() == "[DONE]" {
            let mut out = self.flush_pending();
            out.push(StreamEvent::Done);
            return Ok(out);
        }
        let v: Value = serde_json::from_str(data).map_err(|e| Error::Sse(format!("non-JSON payload: {e}")))?;

        if v.get("error").is_some() {
            return Err(Error::Http { status: 200, body: extract_error_message(data) });
        }

        let mut out = Vec::new();

        if let Some(u) = v.get("usage").filter(|u| u.is_object()) {
            out.push(StreamEvent::Usage(crate::types::TokenUsage {
                input: u.get("prompt_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
                output: u.get("completion_tokens").and_then(|x| x.as_u64()).unwrap_or(0),
            }));
        }

        let choice = v.get("choices").and_then(|c| c.get(0));
        if let Some(delta) = choice.and_then(|c| c.get("delta")) {
            if let Some(txt) = delta.get("content").and_then(|t| t.as_str()) {
                if !txt.is_empty() {
                    out.push(StreamEvent::Text(txt.to_string()));
                }
            }
            // reasoning_content (DeepSeek/others), reasoning (Zen/other gateways)
            for key in ["reasoning_content", "reasoning"] {
                if let Some(r) = delta.get(key).and_then(|t| t.as_str()) {
                    if !r.is_empty() {
                        out.push(StreamEvent::Reasoning(r.to_string()));
                        break;
                    }
                }
            }
            if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                for tc in tcs {
                    let idx = tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                    while self.pending.len() <= idx {
                        self.pending.push(None);
                    }
                    let slot = &mut self.pending[idx];
                    if slot.is_none() {
                        *slot = Some((String::new(), String::new(), String::new()));
                    }
                    if let Some((id, name, args)) = slot.as_mut() {
                        if let Some(i) = tc.get("id").and_then(|x| x.as_str()) {
                            id.push_str(i);
                        }
                        if let Some(f) = tc.get("function") {
                            if let Some(n) = f.get("name").and_then(|x| x.as_str()) {
                                name.push_str(n);
                            }
                            if let Some(a) = f.get("arguments").and_then(|x| x.as_str()) {
                                args.push_str(a);
                            }
                        }
                    }
                }
            }
        }

        let finish = choice.and_then(|c| c.get("finish_reason")).and_then(|f| f.as_str());
        if matches!(finish, Some("tool_calls") | Some("function_call")) {
            out.extend(self.flush_pending());
        }

        Ok(out)
    }

    fn parse_error_body(&self, status: u16, body: &str) -> Error {
        Error::Http { status, body: extract_error_message(body) }
    }
}
