//! Gemini generateContent adapter (streamGenerateContent?alt=sse).
//! functionCall arrives with complete args; functionResponse goes as a user part.

use super::{extract_error_message, Provider};
use crate::config::{AuthKind, Config};
use crate::http::HttpRequest;
use crate::types::{Message, Role, StreamEvent, ToolCall, TokenUsage};
use crate::{Error, Result};
use serde_json::{json, Value};

pub struct GeminiProvider;

pub fn gemini_provider() -> Box<dyn Provider> {
    Box::new(GeminiProvider)
}

fn encode_contents(messages: &[Message]) -> (Option<Value>, Vec<Value>) {
    let mut system: Option<String> = None;
    let mut contents: Vec<Value> = Vec::new();

    for m in messages {
        match m.role {
            Role::System => {
                if !m.content.is_empty() {
                    system = Some(match system {
                        Some(s) => format!("{s}\n\n{}", m.content),
                        None => m.content.clone(),
                    });
                }
            }
            Role::User => {
                contents.push(json!({"role": "user", "parts": [{"text": m.content}]}));
            }
            Role::Assistant => {
                let mut parts = Vec::new();
                if !m.content.is_empty() {
                    parts.push(json!({"text": m.content}));
                }
                for tc in &m.tool_calls {
                    let args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));
                    parts.push(json!({"functionCall": {"name": tc.name, "args": args}}));
                }
                if parts.is_empty() {
                    parts.push(json!({"text": ""}));
                }
                contents.push(json!({"role": "model", "parts": parts}));
            }
            Role::Tool => {
                // Gemini expects the result in a user turn with functionResponse
                let name = m.name.clone().unwrap_or_default();
                contents.push(json!({
                    "role": "user",
                    "parts": [{"functionResponse": {"name": name, "response": {"result": m.content}}}]
                }));
            }
        }
    }
    (
        system.map(|s| json!({"parts": [{"text": s}]})),
        contents,
    )
}

impl Provider for GeminiProvider {
    fn build_request(&self, cfg: &Config, messages: &[Message], tools: &[crate::types::ToolDef]) -> Result<HttpRequest> {
        let (system, contents) = encode_contents(messages);
        let mut body = json!({"contents": contents});
        if let Some(si) = system {
            body["systemInstruction"] = si;
        }
        if !tools.is_empty() {
            body["tools"] = json!([{"functionDeclarations": tools.iter().map(|t| {
                let params: Value = serde_json::from_str(&t.parameters_json).unwrap_or_else(|_| json!({"type": "object"}));
                json!({"name": t.name, "description": t.description, "parameters": params})
            }).collect::<Vec<_>>()}]);
        }
        body["generationConfig"] = json!({"maxOutputTokens": cfg.max_tokens});

        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            cfg.base_url.trim_end_matches('/'),
            cfg.model
        );
        let mut req = HttpRequest::post(url).json_body(body.to_string());
        req = req.header("Accept", "text/event-stream");
        match cfg.auth {
            AuthKind::XGoogApiKey => {
                let k = cfg.api_key.clone().ok_or_else(|| Error::Config("gemini requires an api key".into()))?;
                req = req.header("x-goog-api-key", &k);
            }
            AuthKind::Bearer => {
                let k = cfg.api_key.clone().unwrap_or_default();
                req = req.header("Authorization", &format!("Bearer {k}"));
            }
            _ => {}
        }
        Ok(req)
    }

    fn decode_payload(&mut self, _event: &str, data: &str) -> Result<Vec<StreamEvent>> {
        let v: Value = serde_json::from_str(data).map_err(|e| Error::Sse(format!("non-JSON payload: {e}")))?;
        if v.get("error").is_some() {
            return Err(Error::Http { status: 200, body: extract_error_message(data) });
        }
        let mut out = Vec::new();

        if let Some(u) = v.get("usageMetadata") {
            let input = u.get("promptTokenCount").and_then(|x| x.as_u64()).unwrap_or(0);
            let output = u.get("candidatesTokenCount").and_then(|x| x.as_u64()).unwrap_or(0);
            if input > 0 || output > 0 {
                out.push(StreamEvent::Usage(TokenUsage { input, output }));
            }
        }

        let cand = v.get("candidates").and_then(|c| c.get(0));
        if let Some(parts) = cand.and_then(|c| c.pointer("/content/parts")).and_then(|p| p.as_array()) {
            for p in parts {
                if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                    if !t.is_empty() {
                        out.push(StreamEvent::Text(t.to_string()));
                    }
                }
                if let Some(fc) = p.get("functionCall") {
                    let name = fc.get("name").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                    let args_v = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    out.push(StreamEvent::ToolCall(ToolCall {
                        id: format!("gemini-{name}"),
                        name,
                        arguments: args_v.to_string(),
                    }));
                }
            }
        }
        if let Some(fr) = cand.and_then(|c| c.get("finishReason")).and_then(|x| x.as_str()) {
            if !fr.is_empty() && fr != "FINISH_REASON_UNSPECIFIED" {
                out.push(StreamEvent::Done);
            }
        }
        Ok(out)
    }

    fn parse_error_body(&self, status: u16, body: &str) -> Error {
        Error::Http { status, body: extract_error_message(body) }
    }
}
