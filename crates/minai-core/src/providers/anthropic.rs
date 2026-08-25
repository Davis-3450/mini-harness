//! Anthropic Messages API adapter: top-level system, content blocks,
//! accumulated input_json_delta, tool_result as a user message.

use super::{extract_error_message, Provider};
use crate::config::{AuthKind, Config};
use crate::http::HttpRequest;
use crate::types::{Message, Role, StreamEvent, ToolCall, TokenUsage, ToolDef};
use crate::{Error, Result};
use serde_json::{json, Value};

pub struct AnthropicProvider {
    /// In-flight blocks by index: (kind, id, name, accumulated args)
    blocks: Vec<Block>,
}

#[derive(Default, Clone)]
struct Block {
    kind: String,
    id: String,
    name: String,
    args: String,
}

pub fn anthropic_provider() -> Box<dyn Provider> {
    Box::new(AnthropicProvider { blocks: Vec::new() })
}

fn headers(cfg: &Config) -> Result<Vec<(String, String)>> {
    let mut h = vec![
        ("anthropic-version".into(), "2023-06-01".into()),
        ("Accept".into(), "text/event-stream".into()),
    ];
    match cfg.auth {
        AuthKind::XApiKey | AuthKind::Bearer => {
            let k = cfg.api_key.clone().ok_or_else(|| Error::Config("anthropic requires an api key".into()))?;
            if cfg.auth == AuthKind::XApiKey {
                h.push(("x-api-key".into(), k));
            } else {
                h.push(("Authorization".into(), format!("Bearer {k}")));
            }
        }
        _ => {}
    }
    Ok(h)
}

/// Encodes the canonical history into Anthropic messages.
/// System goes out-of-band (return.0); tool results become user messages with
/// a tool_result block; consecutive same-role turns are merged.
fn encode_messages(messages: &[Message]) -> (Option<String>, Vec<Value>) {
    let mut system = String::new();
    let mut raw: Vec<(&str, Value)> = Vec::new();

    for m in messages {
        match m.role {
            Role::System => {
                if !m.content.is_empty() {
                    if !system.is_empty() {
                        system.push_str("\n\n");
                    }
                    system.push_str(&m.content);
                }
            }
            Role::User => {
                raw.push(("user", json!({"type": "text", "text": m.content})));
            }
            Role::Assistant => {
                if !m.content.is_empty() {
                    raw.push(("assistant", json!({"type": "text", "text": m.content})));
                }
                for tc in &m.tool_calls {
                    let input: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                    raw.push(("assistant", json!({"type": "tool_use", "id": tc.id, "name": tc.name, "input": input})));
                }
            }
            Role::Tool => {
                raw.push((
                    "user",
                    json!({"type": "tool_result", "tool_use_id": m.tool_call_id.clone().unwrap_or_default(), "content": m.content}),
                ));
            }
        }
    }

    // merge content blocks of consecutive same-role turns
    let mut out: Vec<Value> = Vec::new();
    for (role, block) in raw {
        if let Some(last) = out.last_mut() {
            if last["role"] == json!(role) {
                last["content"].as_array_mut().unwrap().push(block);
                continue;
            }
        }
        out.push(json!({"role": role, "content": [block]}));
    }
    (if system.is_empty() { None } else { Some(system) }, out)
}

impl Provider for AnthropicProvider {
    fn build_request(&self, cfg: &Config, messages: &[Message], tools: &[ToolDef]) -> Result<HttpRequest> {
        let (system, msgs) = encode_messages(messages);
        let mut body = json!({
            "model": cfg.model,
            "max_tokens": cfg.max_tokens,
            "messages": msgs,
            "stream": true,
        });
        if let Some(s) = system {
            body["system"] = json!(s);
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(
                tools.iter().map(|t| {
                    let schema: Value = serde_json::from_str(&t.parameters_json).unwrap_or_else(|_| json!({"type": "object"}));
                    json!({"name": t.name, "description": t.description, "input_schema": schema})
                }).collect(),
            );
        }
        let url = format!("{}/messages", cfg.base_url.trim_end_matches('/'));
        let mut req = HttpRequest::post(url).json_body(body.to_string());
        for (k, v) in headers(cfg)? {
            req = req.header(&k, &v);
        }
        Ok(req)
    }

    fn decode_payload(&mut self, _event: &str, data: &str) -> Result<Vec<StreamEvent>> {
        let v: Value = serde_json::from_str(data).map_err(|e| Error::Sse(format!("non-JSON payload: {e}")))?;
        if v.get("error").is_some() {
            return Err(Error::Http { status: 200, body: extract_error_message(data) });
        }
        let t = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let mut out = Vec::new();
        match t {
            "message_start" => {
                let input = v.pointer("/message/usage/input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                if input > 0 {
                    out.push(StreamEvent::Usage(TokenUsage { input, output: 0 }));
                }
            }
            "content_block_start" => {
                let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                while self.blocks.len() <= idx {
                    self.blocks.push(Block::default());
                }
                let b = v.get("content_block");
                let blk = &mut self.blocks[idx];
                blk.kind = b.and_then(|b| b.get("type")).and_then(|x| x.as_str()).unwrap_or("text").to_string();
                blk.id = b.and_then(|b| b.get("id")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                blk.name = b.and_then(|b| b.get("name")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                blk.args.clear();
            }
            "content_block_delta" => {
                let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                let delta = v.get("delta");
                let dt = delta.and_then(|d| d.get("type")).and_then(|x| x.as_str()).unwrap_or("");
                match dt {
                    "text_delta" => {
                        if let Some(s) = delta.and_then(|d| d.get("text")).and_then(|x| x.as_str()) {
                            if !s.is_empty() {
                                out.push(StreamEvent::Text(s.to_string()));
                            }
                        }
                    }
                    "thinking_delta" => {
                        if let Some(s) = delta.and_then(|d| d.get("thinking")).and_then(|x| x.as_str()) {
                            out.push(StreamEvent::Reasoning(s.to_string()));
                        }
                    }
                    "input_json_delta" => {
                        if let Some(s) = delta.and_then(|d| d.get("partial_json")).and_then(|x| x.as_str()) {
                            if idx < self.blocks.len() {
                                self.blocks[idx].args.push_str(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                if let Some(b) = self.blocks.get(idx) {
                    if b.kind == "tool_use" {
                        let args = if b.args.is_empty() { "{}".to_string() } else { b.args.clone() };
                        out.push(StreamEvent::ToolCall(ToolCall { id: b.id.clone(), name: b.name.clone(), arguments: args }));
                    }
                }
            }
            "message_delta" => {
                let o = v.pointer("/usage/output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                if o > 0 {
                    out.push(StreamEvent::Usage(TokenUsage { input: 0, output: o }));
                }
            }
            "message_stop" => out.push(StreamEvent::Done),
            "error" | "ping" => {}
            _ => {}
        }
        Ok(out)
    }

    fn parse_error_body(&self, status: u16, body: &str) -> Error {
        Error::Http { status, body: extract_error_message(body) }
    }
}
