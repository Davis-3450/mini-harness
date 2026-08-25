//! Tests for the OpenAI Chat Completions adapter against SSE fixtures.
//! Streams are fed byte-by-byte to reproduce the worst network case.

mod fixtures;

use fixtures::*;
use minai_core::config::{Config, WireProtocol};
use minai_core::providers::{make_provider, Provider};
use minai_core::sse::SseParser;
use minai_core::types::{Message, StreamEvent, ToolCall, ToolDef};
use serde_json::Value;

fn decode_chunked(stream: &str, chunk: usize) -> Vec<StreamEvent> {
    let mut p = make_provider(WireProtocol::OpenAiChat);
    let mut parser = SseParser::new();
    let mut events = Vec::new();
    for piece in stream.as_bytes().chunks(chunk.max(1)) {
        for m in parser.feed(piece).unwrap() {
            events.extend(p.decode_payload(&m.event, &m.data).unwrap());
        }
    }
    events
}

#[test]
fn request_shape_with_tools_and_history() {
    let p = make_provider(WireProtocol::OpenAiChat);
    let c = Config::from_preset("ollama", None, None).unwrap();
    let msgs = vec![
        Message::system("sys"),
        Message::user("hello"),
        Message::assistant_with_tool_calls(
            "",
            vec![ToolCall { id: "1".into(), name: "calc".into(), arguments: "{}".into() }],
        ),
        Message::tool_result("1", "calc", "3"),
    ];
    let tools = vec![ToolDef {
        name: "calc".into(),
        description: "d".into(),
        parameters_json: "{\"type\":\"object\",\"properties\":{\"expr\":{\"type\":\"string\"}}}".into(),
    }];
    let req = p.build_request(&c, &msgs, &tools).unwrap();
    assert_eq!(req.url, "http://localhost:11434/v1/chat/completions");
    let v: Value = serde_json::from_str(req.body.as_ref().unwrap()).unwrap();
    assert_eq!(v["model"], "qwen3:4b");
    assert_eq!(v["stream"], true);
    assert_eq!(v["messages"].as_array().unwrap().len(), 4);
    assert_eq!(v["messages"][2]["tool_calls"][0]["function"]["name"], "calc");
    assert_eq!(v["messages"][3]["role"], "tool");
    assert_eq!(v["tools"][0]["type"], "function");
    assert_eq!(v["tools"][0]["function"]["parameters"]["type"], "object");
}

#[test]
fn url_already_full_is_respected() {
    let mut c = Config::from_preset("ollama", None, None).unwrap();
    c.base_url = "http://x/v1/chat/completions".into();
    let p = make_provider(WireProtocol::OpenAiChat);
    let req = p.build_request(&c, &[Message::user("a")], &[]).unwrap();
    assert_eq!(req.url, "http://x/v1/chat/completions");
}

#[test]
fn bearer_auth_header_when_key_present() {
    let c = Config::from_preset("zen", None, Some("sk-test")).unwrap();
    let p = make_provider(WireProtocol::OpenAiChat);
    let req = p.build_request(&c, &[Message::user("a")], &[]).unwrap();
    assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v == "Bearer sk-test"));
}

#[test]
fn decode_stream_byte_by_byte_matches_big_chunks() {
    let one = decode_chunked(OPENAI_STREAM_WITH_TOOLS, 1);
    let big = decode_chunked(OPENAI_STREAM_WITH_TOOLS, 4096);

    for evs in [&one, &big] {
        let texts: String =
            evs.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
        assert_eq!(texts, "Hello world");

        let calls: Vec<&ToolCall> =
            evs.iter().filter_map(|e| match e { StreamEvent::ToolCall(c) => Some(c), _ => None }).collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "calc");
        assert_eq!(calls[0].arguments, "{\"expr\":\"1+2\"}");

        assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.input == 10 && u.output == 5)));
        assert!(matches!(evs.last(), Some(StreamEvent::Done)));
    }
}

#[test]
fn plain_text_only_stream() {
    let evs = decode_chunked(OPENAI_STREAM_PLAIN, 7);
    assert!(!evs.iter().any(|e| matches!(e, StreamEvent::ToolCall(_))));
    let texts: String =
        evs.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert_eq!(texts, "one two");
}

#[test]
fn error_envelopes_both_shapes() {
    let p = make_provider(WireProtocol::OpenAiChat);
    let e1 = p.parse_error_body(401, ERROR_OPENAI_SHAPE);
    assert!(e1.to_string().contains("bad key"));
    let e2 = p.parse_error_body(400, ERROR_ZEN_SHAPE);
    assert!(e2.to_string().contains("zen says no"));
    let e3 = p.parse_error_body(500, "not json at all");
    assert!(e3.to_string().contains("not json"));
}

#[test]
fn in_stream_error_is_err() {
    let mut p = make_provider(WireProtocol::OpenAiChat);
    let r = p.decode_payload("", "{\"error\":{\"message\":\"model not found\"}}");
    assert!(r.is_err());
}

#[test]
fn reasoning_delta_recognized_both_keys() {
    let mut p = make_provider(WireProtocol::OpenAiChat);
    let evs = p.decode_payload(
        "",
        "{\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking...\"}}]}",
    ).unwrap();
    assert!(matches!(&evs[0], StreamEvent::Reasoning(r) if r == "thinking..."));

    let evs = p.decode_payload("", "{\"choices\":[{\"delta\":{\"reasoning\":\"alt\"}}]}").unwrap();
    assert!(matches!(&evs[0], StreamEvent::Reasoning(_)));
}
