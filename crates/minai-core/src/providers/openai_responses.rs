//! OpenAI Responses API adapter (/responses): input items, response.* events,
//! function_call_output for results. Covers GPT-5.x direct and via Zen/Go.

use super::{extract_error_message, Provider};
use crate::config::{AuthKind, Config};
use crate::http::HttpRequest;
use crate::types::{Message, Role, StreamEvent, ToolCall, TokenUsage};
use crate::{Error, Result};
use serde_json::{json, Value};

pub struct OpenAiResponsesProvider {
    /// in-flight call: (item_id, call_id, name, accumulated args)
    pending: Vec<(String, String, String, String)>,
}

pub fn openai_responses_provider() -> Box<dyn Provider> {
    Box::new(OpenAiResponsesProvider { pending: Vec::new() })
}

fn auth_header(cfg: &Config) -> Vec<(String, String)> {
    match cfg.auth {
        AuthKind::Bearer => cfg
            .api_key
            .as_ref()
            .map(|k| vec![("Authorization".to_string(), format!("Bearer {k}"))])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn encode_input(messages: &[Message]) -> (Option<String>, Vec<Value>) {
    let mut instructions = String::new();
    let mut input: Vec<Value> = Vec::new();
    for m in messages {
        match m.role {
            Role::System => {
                if !m.content.is_empty() {
                    if !instructions.is_empty() {
                        instructions.push_str("\n\n");
                    }
                    instructions.push_str(&m.content);
                }
            }
            Role::User => {
                input.push(json!({"role": "user", "content": [{"type": "input_text", "text": m.content}]}));
            }
            Role::Assistant => {
                if !m.content.is_empty() {
                    input.push(json!({"role": "assistant", "content": [{"type": "output_text", "text": m.content}]}));
                }
                for tc in &m.tool_calls {
                    input.push(json!({"type": "function_call", "call_id": tc.id, "name": tc.name, "arguments": tc.arguments}));
                }
            }
            Role::Tool => {
                input.push(json!({"type": "function_call_output", "call_id": m.tool_call_id.clone().unwrap_or_default(), "output": m.content}));
            }
        }
    }
    (if instructions.is_empty() { None } else { Some(instructions) }, input)
}

impl Provider for OpenAiResponsesProvider {
    fn build_request(&self, cfg: &Config, messages: &[Message], tools: &[crate::types::ToolDef]) -> Result<HttpRequest> {
        let (instructions, input) = encode_input(messages);
        let mut body = json!({
            "model": cfg.model,
            "input": input,
            "stream": true,
        });
        if let Some(i) = instructions {
            body["instructions"] = json!(i);
        }
        if !tools.is_empty() {
            body["tools"] = Value::Array(
                tools.iter().map(|t| {
                    let params: Value = serde_json::from_str(&t.parameters_json).unwrap_or_else(|_| json!({"type": "object"}));
                    json!({"type": "function", "name": t.name, "description": t.description, "parameters": params})
                }).collect(),
            );
        }
        body["max_output_tokens"] = json!(cfg.max_tokens);

        let url = if cfg.base_url.ends_with("/responses") {
            cfg.base_url.clone()
        } else {
            format!("{}/responses", cfg.base_url.trim_end_matches('/'))
        };
        let mut req = HttpRequest::post(url).json_body(body.to_string());
        for (k, v) in auth_header(cfg) {
            req = req.header(&k, &v);
        }
        req = req.header("Accept", "text/event-stream");
        Ok(req)
    }

    fn decode_payload(&mut self, event: &str, data: &str) -> Result<Vec<StreamEvent>> {
        if data.trim() == "[DONE]" {
            return Ok(vec![StreamEvent::Done]);
        }
        let v: Value = serde_json::from_str(data).map_err(|e| Error::Sse(format!("non-JSON payload: {e}")))?;
        if v.get("error").is_some() {
            return Err(Error::Http { status: 200, body: extract_error_message(data) });
        }

        // the event name comes in `event:`; fall back to the payload's "type"
        let ev = if event.is_empty() {
            v.get("type").and_then(|x| x.as_str()).unwrap_or("")
        } else {
            event
        };

        let mut out = Vec::new();
        match ev {
            "response.output_text.delta" => {
                if let Some(d) = v.get("delta").and_then(|x| x.as_str()) {
                    out.push(StreamEvent::Text(d.to_string()));
                }
            }
            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                if let Some(d) = v.get("delta").and_then(|x| x.as_str()) {
                    out.push(StreamEvent::Reasoning(d.to_string()));
                }
            }
            "response.output_item.added" => {
                if let Some(item) = v.get("item").filter(|i| i.get("type").and_then(|x| x.as_str()) == Some("function_call")) {
                    let call_id = item.get("call_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let name = item.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let item_id = item.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    self.pending.push((item_id, call_id, name, String::new()));
                }
            }
            "response.function_call_arguments.delta" => {
                let item_id = v.get("item_id").and_then(|x| x.as_str()).unwrap_or("");
                if let Some(s) = v.get("delta").and_then(|x| x.as_str()) {
                    if let Some(slot) = self.pending.iter_mut().find(|p| p.0 == item_id) {
                        slot.3.push_str(s);
                    }
                }
            }
            "response.function_call_arguments.done" => {
                let item_id = v.get("item_id").and_then(|x| x.as_str()).unwrap_or("");
                let args_done = v.get("arguments").and_then(|x| x.as_str()).map(|s| s.to_string());
                if let Some(pos) = self.pending.iter().position(|p| p.0 == item_id) {
                    let (_, call_id, name, mut args) = self.pending.remove(pos);
                    if let Some(a) = args_done {
                        args = a;
                    }
                    if args.is_empty() {
                        args = "{}".into();
                    }
                    out.push(StreamEvent::ToolCall(ToolCall { id: call_id, name, arguments: args }));
                }
            }
            "response.completed" | "response.incomplete" => {
                if let Some(u) = v.pointer("/response/usage") {
                    let i = u.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    let o = u.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    if i > 0 || o > 0 {
                        out.push(StreamEvent::Usage(TokenUsage { input: i, output: o }));
                    }
                }
                // tool calls without an explicit arguments.done → emit pending ones
                for (_, call_id, name, mut args) in std::mem::take(&mut self.pending) {
                    if args.is_empty() {
                        args = "{}".into();
                    }
                    out.push(StreamEvent::ToolCall(ToolCall { id: call_id, name, arguments: args }));
                }
                out.push(StreamEvent::Done);
            }
            "response.failed" => {
                let msg = v.pointer("/response/error/message").and_then(|x| x.as_str()).unwrap_or("response failed");
                return Err(Error::Http { status: 200, body: msg.to_string() });
            }
            "error" => {
                let msg = v.get("message").and_then(|x| x.as_str()).unwrap_or("stream error");
                return Err(Error::Http { status: 200, body: msg.to_string() });
            }
            _ => {}
        }
        Ok(out)
    }

    fn parse_error_body(&self, status: u16, body: &str) -> Error {
        Error::Http { status, body: extract_error_message(body) }
    }
}
