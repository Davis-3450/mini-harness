//! Milestone: end-to-end round-trip against a real mock server (std TcpListener).
//! Verifies: provider request → TCP → chunked streaming response →
//! incremental SSE parsing → canonical events.
//! The server waits for a "release" before each chunk after the first,
//! to test incrementality without races.

mod fixtures;

use fixtures::*;
use minai_core::config::{Config, Timeouts, WireProtocol};
use minai_core::http::HttpBackend;
use minai_core::http_tcp::TcpBackend;
use minai_core::providers::make_provider;
use minai_core::sse::SseParser;
use minai_core::types::{Message, StreamEvent};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Serves ONE chunked connection. After each part it notifies via `notify`
/// and waits for a tick on `release` (except before the first one).
type MockHandle = (u16, mpsc::Receiver<()>, mpsc::Sender<()>);

fn spawn_mock(parts: Vec<Vec<u8>>) -> MockHandle {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (ntx, nrx) = mpsc::channel();
    let (rtx, rrx) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 8192];
        let mut acc: Vec<u8> = Vec::new();
        loop {
            let n = match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => break,
            };
            acc.extend_from_slice(&buf[..n]);
            if let Some(hs) = find_head_end(&acc) {
                let head = String::from_utf8_lossy(&acc[..hs]).to_ascii_lowercase();
                let cl: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                if acc.len() >= hs + 4 + cl {
                    break;
                }
            }
        }
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                if rrx.recv().is_err() {
                    break;
                }
            }
            sock.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
            sock.write_all(&part).unwrap();
            sock.write_all(b"\r\n").unwrap();
            sock.flush().unwrap();
            ntx.send(()).unwrap();
        }
        let _ = rrx.recv();
        sock.write_all(b"0\r\n\r\n").unwrap();
        let _ = sock.flush();
    });
    (port, nrx, rtx)
}

#[test]
fn end_to_end_streaming_roundtrip_incremental() {
    let sse = OPENAI_STREAM_WITH_TOOLS.as_bytes().to_vec();
    // split between two complete SSE events
    let split_at = sse.windows(2).rposition(|w| w == b"\n\n").unwrap();
    let p1 = sse[..split_at].to_vec();
    let p2 = sse[split_at..].to_vec();

    let (port, notify, release) = spawn_mock(vec![p1, p2]);

    let mut cfg = Config::from_preset("ollama", Some("test-model"), None).unwrap();
    cfg.base_url = format!("http://127.0.0.1:{port}/v1");
    cfg.timeouts = Timeouts { connect_secs: 5, idle_read_secs: 5 };

    let backend = TcpBackend::new(5, 5);
    let prov_req = make_provider(WireProtocol::OpenAiChat);
    let req = prov_req.build_request(&cfg, &[Message::user("hello")], &[]).unwrap();

    let resp = backend.send(&req).unwrap();
    assert_eq!(resp.status, 200);

    // first chunk is already available on the socket
    notify.recv_timeout(Duration::from_secs(5)).unwrap();

    let mut parser = SseParser::new();
    let mut prov = make_provider(WireProtocol::OpenAiChat);
    let mut reader = resp.reader;
    let mut events = Vec::new();
    let mut buf = [0u8; 512];

    // read only until the first text event shows up (without releasing the rest)
    'outer: loop {
        let n = reader.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        for m in parser.feed(&buf[..n]).unwrap() {
            events.extend(prov.decode_payload(&m.event, &m.data).unwrap());
        }
        if events.iter().any(|e| matches!(e, StreamEvent::Text(_))) {
            break 'outer;
        }
    }

    let saw_text_before_rest =
        events.iter().any(|e| matches!(e, StreamEvent::Text(t) if t == "Hello "));
    assert!(saw_text_before_rest, "first text must arrive before the rest of the stream");
    assert!(!events.iter().any(|e| matches!(e, StreamEvent::Done)));

    // release the rest and drain until EOF
    release.send(()).unwrap();
    loop {
        let n = reader.read(&mut buf).unwrap_or(0);
        if n == 0 {
            break;
        }
        for m in parser.feed(&buf[..n]).unwrap() {
            events.extend(prov.decode_payload(&m.event, &m.data).unwrap());
        }
    }

    let texts: String =
        events.iter().filter_map(|e| match e { StreamEvent::Text(t) => Some(t.as_str()), _ => None }).collect();
    assert_eq!(texts, "Hello world");
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolCall(c) if c.name == "calc" && c.arguments == "{\"expr\":\"1+2\"}")));
    assert!(events.iter().any(|e| matches!(e, StreamEvent::Usage(u) if u.input == 10 && u.output == 5)));
    assert!(matches!(events.last(), Some(StreamEvent::Done)));
}

#[test]
fn non_200_maps_to_http_error_with_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let mut acc = Vec::new();
        loop {
            match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => acc.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
            if let Some(hs) = find_head_end(&acc) {
                let head = String::from_utf8_lossy(&acc[..hs]).to_ascii_lowercase();
                let cl: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                if acc.len() >= hs + 4 + cl {
                    break;
                }
            }
        }
        let body = b"{\"error\":{\"message\":\"model not found\"}}";
        sock.write_all(format!("HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).unwrap();
        sock.write_all(body).unwrap();
    });

    let backend = TcpBackend::new(2, 2);
    let req = minai_core::http::HttpRequest::post(format!("http://127.0.0.1:{port}/v1/chat/completions"))
        .json_body("{}");
    let err = match backend.send(&req) {
        Ok(_) => panic!("expected a 404 error"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("model not found"), "err: {err}");
}
