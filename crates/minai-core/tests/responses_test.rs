//! Tests for the OpenAI Responses API adapter.

use minai_core::config::{Config, WireProtocol};
use minai_core::providers::{make_provider, Provider};
use minai_core::sse::SseParser;
use minai_core::types::{Message, StreamEvent, ToolCall, ToolDef};
use serde_json::Value;

fn decode_all(stream: &str) -> Vec<StreamEvent> {
    let mut p = make_provider(WireProtocol::OpenAiResponses);
    let mut parser = SseParser::new();
    let mut evs = Vec::new();
    for piece in stream.as_bytes().chunks(5) {
        for m in parser.feed(piece).unwrap() {
            evs.extend(p.decode_payload(&m.event, &m.data).unwrap());
        }
    }
    evs
}

const STREAM_WITH_TOOL: &str = concat!(
    "event: response.created\ndata: {\"type\":\"response.created\"}\n\n",
    "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_abc\",\"name\":\"calc\",\"arguments\":\"\"}}\n\n",
    "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{\\\"expr\\\"\"}\n\n",
    "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\":\\\"3*3\\\"}\"}\n\n",
    "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"item_id\":\"fc_1\",\"arguments\":\"{\\\"expr\\\":\\\"3*3\\\"}\"}\n\n",
    "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":14,\"output_tokens\":8}}}\n\n"
);

const STREAM_TEXT: &str = concat!(
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hello \"}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"world\"}\n\n",
    "event: response.reasoning_text.delta\ndata: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"thinking\"}\n\n",
    "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":4,\"output_tokens\":2}}}\n\n"
);

#[test]
fn request_shape_with_items_and_tools() {
    let mut c = Config::from_preset("zen", Some("gpt-5.4"), Some("sk")).unwrap();
    c.wire = WireProtocol::OpenAiResponses;
    let p = make_provider(WireProtocol::OpenAiResponses);
    let msgs = vec![
        Message::system("instructions"),
        Message::user("hello"),
        Message::assistant_with_tool_calls("", vec![ToolCall { id: "c1".into(), name: "calc".into(), arguments: "{}".into() }]),
        Message::tool_result("c1", "calc", "9"),
        Message::user("and now?"),
    ];
    let tools = vec![ToolDef {
        name: "calc".into(),
        description: "d".into(),
        parameters_json: "{\"type\":\"object\"}".into(),
    }];
    let req = p.build_request(&c, &msgs, &tools).unwrap();
    assert_eq!(req.url, "https://opencode.ai/zen/v1/responses");
    assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v == "Bearer sk"));

    let v: Value = serde_json::from_str(req.body.as_ref().unwrap()).unwrap();
    assert_eq!(v["instructions"], "instructions");
    // [user, function_call(c1), function_call_output, user] — assistant with no text emits no item
    assert_eq!(v["input"].as_array().unwrap().len(), 4);
    assert_eq!(v["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(v["input"][1]["type"], "function_call");
    assert_eq!(v["input"][1]["call_id"], "c1");
    assert_eq!(v["input"][2]["type"], "function_call_output");
    assert_eq!(v["tools"][0]["type"], "function");
    assert_eq!(v["stream"], true);
}

#[test]
fn decode_tool_call_stream() {
    let evs = decode_all(STREAM_WITH_TOOL);
    let calls: Vec<&ToolCall> =
        evs.iter().filter_map(|e| match e { StreamEvent::ToolCall(c) => Some(c), _ => None }).collect();
    // arguments.done emits one; completed must not duplicate (pending drained)
    assert_eq!(calls.len(), 1, "evs: {evs:?}");
    assert_eq!(calls[0].id, "call_abc");
    assert_eq!(calls[0].name, "calc");
    assert_eq!(calls[0].arguments, "{\"expr\":\"3*3\"}");
    assert!(matches!(evs.last(), Some(StreamEvent::Done)));
}

#[test]
fn decode_text_stream() {
    let evs = decode_all(STREAM_TEXT);
    let texts: String =
        evs.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert_eq!(texts, "hello world");
    assert!(evs.iter().any(|e| matches!(e, StreamEvent::Reasoning(_))));
    assert!(evs.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.input == 4 && u.output == 2)));
}

#[test]
fn error_event_is_err() {
    let mut p = make_provider(WireProtocol::OpenAiResponses);
    let r = p.decode_payload("error", "{\"type\":\"error\",\"message\":\"model not found\"}");
    assert!(r.is_err());
}
