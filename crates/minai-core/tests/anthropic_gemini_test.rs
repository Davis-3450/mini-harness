//! Tests for the Anthropic and Gemini adapters against fixtures.

mod fixtures2;

use fixtures2::*;
use minai_core::config::{AuthKind, Config, WireProtocol};
use minai_core::providers::{make_provider, Provider};
use minai_core::sse::SseParser;
use minai_core::types::{Message, StreamEvent, ToolCall, ToolDef};
use serde_json::Value;

fn decode_all(wire: WireProtocol, stream: &str) -> Vec<StreamEvent> {
    let mut p = make_provider(wire);
    let mut parser = SseParser::new();
    let mut evs = Vec::new();
    for piece in stream.as_bytes().chunks(3) {
        for m in parser.feed(piece).unwrap() {
            evs.extend(p.decode_payload(&m.event, &m.data).unwrap());
        }
    }
    evs
}

// ---------- Anthropic ----------

#[test]
fn anthropic_request_shape() {
    let mut c = Config::from_preset("anthropic", Some("claude-x"), Some("sk")).unwrap();
    c.base_url = "https://api.anthropic.com/v1".into();
    let p = make_provider(WireProtocol::Anthropic);
    let msgs = vec![
        Message::system("be brief"),
        Message::user("hello"),
        Message::assistant_with_tool_calls("", vec![ToolCall { id: "t1".into(), name: "calc".into(), arguments: "{\"expr\":\"1\"}".into() }]),
        Message::tool_result("t1", "calc", "1"),
    ];
    let tools = vec![ToolDef {
        name: "calc".into(),
        description: "calc".into(),
        parameters_json: "{\"type\":\"object\",\"properties\":{\"expr\":{\"type\":\"string\"}}}".into(),
    }];
    let req = p.build_request(&c, &msgs, &tools).unwrap();
    assert_eq!(req.url, "https://api.anthropic.com/v1/messages");
    assert!(req.headers.iter().any(|(k, v)| k == "x-api-key" && v == "sk"));
    assert!(req.headers.iter().any(|(k, v)| k == "anthropic-version" && v == "2023-06-01"));

    let v: Value = serde_json::from_str(req.body.as_ref().unwrap()).unwrap();
    assert_eq!(v["system"], "be brief");
    assert_eq!(v["max_tokens"], c.max_tokens);
    // user + (assistant with tool_use) + (user with tool_result): no system inside messages
    for m in v["messages"].as_array().unwrap() {
        assert!(m["role"] != "system");
    }
    assert_eq!(v["messages"][0]["role"], "user");
    assert_eq!(v["messages"][1]["role"], "assistant");
    assert_eq!(v["messages"][1]["content"][0]["type"], "tool_use");
    assert_eq!(v["messages"][2]["role"], "user");
    assert_eq!(v["messages"][2]["content"][0]["type"], "tool_result");
    assert_eq!(v["tools"][0]["input_schema"]["type"], "object");
}

#[test]
fn anthropic_decode_stream() {
    let evs = decode_all(WireProtocol::Anthropic, ANTHROPIC_STREAM_WITH_TOOLS);
    let texts: String = evs.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert_eq!(texts, "Computing");

    let calls: Vec<&ToolCall> = evs.iter().filter_map(|e| match e { StreamEvent::ToolCall(c) => Some(c), _ => None }).collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "toolu_1");
    assert_eq!(calls[0].name, "calc");
    assert_eq!(calls[0].arguments, "{\"expr\":\"2+2\"}");

    assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.input == 25)));
    assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.output == 17)));
    assert!(matches!(evs.last(), Some(StreamEvent::Done)));
}

#[test]
fn anthropic_error_envelope() {
    let p = make_provider(WireProtocol::Anthropic);
    let e = p.parse_error_body(401, ERROR_ANTHROPIC_SHAPE);
    assert!(e.to_string().contains("invalid x-api-key"));
}

// ---------- Gemini ----------

#[test]
fn gemini_request_shape() {
    let mut c = Config::from_preset("gemini", Some("gemini-test"), Some("gkey")).unwrap();
    c.base_url = "https://generativelanguage.googleapis.com/v1beta".into();
    c.auth = AuthKind::XGoogApiKey;
    let p = make_provider(WireProtocol::Gemini);
    let msgs = vec![
        Message::system("sys"),
        Message::user("hello"),
        Message::assistant_with_tool_calls("", vec![ToolCall { id: "ignored".into(), name: "calc".into(), arguments: "{\"expr\":\"9*9\"}".into() }]),
        Message::tool_result("ignored", "calc", "81"),
    ];
    let req = p.build_request(&c, &msgs, &[]).unwrap();
    assert_eq!(
        req.url,
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-test:streamGenerateContent?alt=sse"
    );
    assert!(req.headers.iter().any(|(k, v)| k == "x-goog-api-key" && v == "gkey"));

    let v: Value = serde_json::from_str(req.body.as_ref().unwrap()).unwrap();
    assert_eq!(v["systemInstruction"]["parts"][0]["text"], "sys");
    assert_eq!(v["contents"].as_array().unwrap().len(), 3);
    assert_eq!(v["contents"][1]["role"], "model");
    assert_eq!(v["contents"][1]["parts"][0]["functionCall"]["name"], "calc");
    assert_eq!(v["contents"][2]["role"], "user");
    assert_eq!(v["contents"][2]["parts"][0]["functionResponse"]["name"], "calc");
    assert_eq!(v["contents"][2]["parts"][0]["functionResponse"]["response"]["result"], "81");
}

#[test]
fn gemini_decode_stream() {
    let evs = decode_all(WireProtocol::Gemini, GEMINI_STREAM_WITH_TOOLS);
    let texts: String = evs.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert_eq!(texts, "Computing");

    let calls: Vec<&ToolCall> = evs.iter().filter_map(|e| match e { StreamEvent::ToolCall(c) => Some(c), _ => None }).collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "calc");
    assert_eq!(calls[0].arguments, "{\"expr\":\"2+2\"}");

    assert!(matches!(evs.last(), Some(StreamEvent::Done)));
    assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.input == 11 && u.output == 9)));
}
