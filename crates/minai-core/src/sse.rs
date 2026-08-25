//! Incremental SSE parser. Feed raw bytes (they may arrive split at any
//! boundary, even mid UTF-8 character) and get complete `(event, data)`
//! events. Capped buffer: a line with no newline exceeding the capacity
//! is an error, not an OOM.

use crate::{Error, Result};

const DEFAULT_CAP: usize = 8 * 1024;

#[derive(Debug, PartialEq)]
pub struct SseMessage {
    pub event: String,
    pub data: String,
}

pub struct SseParser {
    buf: Vec<u8>,
    cap: usize,
}

impl SseParser {
    pub fn new() -> Self {
        Self::with_cap(DEFAULT_CAP)
    }

    pub fn with_cap(cap: usize) -> Self {
        Self { buf: Vec::with_capacity(4096), cap }
    }

    /// Adds bytes and returns the completed events.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<SseMessage>> {
        let mut out = Vec::new();
        let mut event = String::new();
        for &b in bytes {
            if b == b'\n' {
                if let Some(msg) = self.complete_line(&mut event)? {
                    out.push(msg);
                }
            } else {
                self.buf.push(b);
                if self.buf.len() > self.cap {
                    return Err(Error::Sse(format!("SSE line exceeds {} bytes", self.cap)));
                }
            }
        }
        Ok(out)
    }

    fn complete_line(&mut self, event: &mut String) -> Result<Option<SseMessage>> {
        let mut line = std::mem::take(&mut self.buf);
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let text = String::from_utf8_lossy(&line).into_owned();
        if text.is_empty() {
            // blank line = end of event; v1 treats each data: as self-contained
            return Ok(None);
        }
        if let Some(data) = text.strip_prefix("data:") {
            let data = data.strip_prefix(' ').unwrap_or(data);
            return Ok(Some(SseMessage { event: std::mem::take(event), data: data.to_string() }));
        }
        if let Some(name) = text.strip_prefix("event:") {
            *event = name.strip_prefix(' ').unwrap_or(name).to_string();
            return Ok(None);
        }
        // ":" comment/keepalive or unknown line → ignore
        Ok(None)
    }
}

impl Default for SseParser {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(p: &mut SseParser, s: &str) -> Vec<SseMessage> {
        p.feed(s.as_bytes()).unwrap()
    }

    #[test]
    fn single_event() {
        let mut p = SseParser::new();
        let evs = feed_all(&mut p, "data: {\"a\":1}\n\n");
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].data, "{\"a\":1}");
    }

    #[test]
    fn chunked_at_awkward_boundaries() {
        let raw = "data: {\"hello\":\"world\"}\ndata: two\n";
        for split in 0..raw.len() {
            let mut p = SseParser::new();
            let mut evs = p.feed(raw[..split].as_bytes()).unwrap();
            evs.extend(p.feed(raw[split..].as_bytes()).unwrap());
            assert_eq!(evs.len(), 2, "split at byte {split}");
            assert_eq!(evs[0].data, "{\"hello\":\"world\"}");
            assert_eq!(evs[1].data, "two");
        }
    }

    #[test]
    fn utf8_split_across_chunks() {
        let payload = "data: \"café ñ 🚀\"\n";
        let bytes = payload.as_bytes();
        // split right inside a multibyte character
        let mut p = SseParser::new();
        let mut evs = p.feed(&bytes[..10]).unwrap();
        evs.extend(p.feed(&bytes[10..]).unwrap());
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].data, "\"café ñ 🚀\"");
    }

    #[test]
    fn crlf_and_comments() {
        let mut p = SseParser::new();
        let evs = feed_all(&mut p, ": keepalive\r\nevent: delta\r\ndata: x\r\n\r\n");
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].event, "delta");
        assert_eq!(evs[0].data, "x");
    }

    #[test]
    fn event_name_resets() {
        let mut p = SseParser::new();
        let evs = feed_all(&mut p, "event: a\ndata: 1\ndata: 2\n");
        assert_eq!(evs[0].event, "a");
        assert_eq!(evs[1].event, "");
    }

    #[test]
    fn oversized_line_errors_not_ooms() {
        let mut p = SseParser::with_cap(64);
        let err = p.feed(&vec![b'x'; 100]).unwrap_err();
        assert!(err.to_string().contains("exceeds"));
    }
}
