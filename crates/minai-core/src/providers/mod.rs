//! Provider trait + factory. Each adapter translates the canonical model
//! into its wire format and accumulates partial deltas before emitting events.

use crate::config::{Config, WireProtocol};
use crate::http::HttpRequest;
use crate::types::{Message, StreamEvent, ToolDef};
use crate::{Error, Result};

pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_responses;

pub trait Provider: Send {
    /// Builds the full HTTP request for one streaming chat turn.
    fn build_request(&self, cfg: &Config, messages: &[Message], tools: &[ToolDef]) -> Result<HttpRequest>;

    /// Interprets an already-split SSE payload (`data:`). Internal state accumulates deltas.
    fn decode_payload(&mut self, event: &str, data: &str) -> Result<Vec<StreamEvent>>;

    /// Converts an HTTP error body (non-200 response) into a readable Error.
    fn parse_error_body(&self, status: u16, body: &str) -> Error;
}

/// Factory by wire protocol.
pub fn make_provider(wire: WireProtocol) -> Box<dyn Provider> {
    match wire {
        WireProtocol::OpenAiChat => Box::new(openai_chat::OpenAiChatProvider::new()),
        WireProtocol::OpenAiResponses => openai_responses::openai_responses_provider(),
        WireProtocol::Anthropic => anthropic::anthropic_provider(),
        WireProtocol::Gemini => gemini::gemini_provider(),
    }
}

/// Extracts `message` from known error envelopes:
/// OpenAI `{"error":{"message"}}`, Zen/Anthropic `{"type":"error","error":{"message"}}`,
/// Gemini `{"error":{"message"}}`. Fallback: truncated raw body.
pub(crate) fn extract_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        let msg = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .or_else(|| v.get("message").and_then(|m| m.as_str()));
        if let Some(m) = msg {
            return m.to_string();
        }
    }
    body.chars().take(300).collect()
}
