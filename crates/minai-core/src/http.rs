//! Blocking HTTP abstraction. Each platform implements `HttpBackend`:
//! POSIX uses the built-in TCP client (or ureq for TLS), ESP-IDF uses
//! EspHttpClient, tests use MockBackend.

use crate::{Error, Result};
use std::io::Read;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    pub fn as_str(&self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl HttpRequest {
    pub fn post(url: impl Into<String>) -> Self {
        Self { method: Method::Post, url: url.into(), headers: Vec::new(), body: None }
    }
    pub fn get(url: impl Into<String>) -> Self {
        Self { method: Method::Get, url: url.into(), headers: Vec::new(), body: None }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.to_string(), v.to_string()));
        self
    }
    pub fn json_body(mut self, body: impl Into<String>) -> Self {
        self.headers.push(("Content-Type".into(), "application/json".into()));
        self.body = Some(body.into());
        self
    }
}

/// Response with a streaming body (never fully buffered).
pub struct HttpResponse {
    pub status: u16,
    pub reader: Box<dyn Read + Send>,
}

impl HttpResponse {
    /// Reads the whole body capped at `max` bytes; error if it exceeds.
    pub fn read_capped(mut self, max: usize) -> Result<String> {
        let mut buf = Vec::with_capacity(4096);
        let mut chunk = [0u8; 8192];
        loop {
            let n = self.reader.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            if buf.len() + n > max {
                return Err(Error::Http { status: self.status, body: "body exceeds size limit".into() });
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }
}

pub trait HttpBackend: Send + Sync {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse>;
}

/// Test backend: returns pre-loaded responses in order.
pub struct MockBackend {
    queue: Mutex<std::collections::VecDeque<MockResponse>>,
}

pub struct MockResponse {
    pub status: u16,
    pub body: String,
}

impl MockBackend {
    pub fn new(responses: Vec<MockResponse>) -> Self {
        Self { queue: Mutex::new(responses.into()) }
    }

    #[allow(dead_code)]
    pub fn ok(body: impl Into<String>) -> Self {
        Self::new(vec![MockResponse { status: 200, body: body.into() }])
    }
}

impl HttpBackend for MockBackend {
    fn send(&self, _req: &HttpRequest) -> Result<HttpResponse> {
        let mut q = self.queue.lock().unwrap();
        let r = q.pop_front().ok_or_else(|| Error::Network("mock has no queued responses".into()))?;
        Ok(HttpResponse { status: r.status, reader: Box::new(std::io::Cursor::new(r.body.into_bytes())) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_capped_ok() {
        let r = HttpResponse { status: 200, reader: Box::new(std::io::Cursor::new(b"hello".to_vec())) };
        assert_eq!(r.read_capped(100).unwrap(), "hello");
    }

    #[test]
    fn read_capped_rejects_oversize() {
        let big = "x".repeat(200);
        let r = HttpResponse { status: 200, reader: Box::new(std::io::Cursor::new(big.into_bytes())) };
        assert!(r.read_capped(100).is_err());
    }

    #[test]
    fn request_builder() {
        let req = HttpRequest::post("http://x/v1/chat").header("Authorization", "Bearer k").json_body("{}");
        assert_eq!(req.method.as_str(), "POST");
        assert!(req.headers.iter().any(|(k, v)| k == "Content-Type" && v == "application/json"));
    }

    #[test]
    fn mock_queue_order() {
        let b = MockBackend::new(vec![
            MockResponse { status: 200, body: "a".into() },
            MockResponse { status: 429, body: "b".into() },
        ]);
        let req = HttpRequest::get("http://x");
        assert_eq!(b.send(&req).unwrap().status, 200);
        assert_eq!(b.send(&req).unwrap().status, 429);
        assert!(b.send(&req).is_err());
    }
}
