//! Minimal HTTP/1.1 backend over std::TcpStream. No TLS.
//! Enough for LAN APIs (Ollama/llama.cpp), test mocks, and ultra-light
//! builds where even ureq is too much. Decodes chunked transfer encoding
//! on the fly (critical for incremental SSE).

use crate::http::{HttpBackend, HttpRequest, HttpResponse};
use crate::{Error, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub struct TcpBackend {
    connect_timeout: Duration,
    io_timeout: Duration,
}

impl TcpBackend {
    pub fn new(connect_secs: u64, idle_read_secs: u64) -> Self {
        Self {
            connect_timeout: Duration::from_secs(connect_secs),
            io_timeout: Duration::from_secs(idle_read_secs),
        }
    }
}

impl Default for TcpBackend {
    fn default() -> Self {
        Self::new(30, 120)
    }
}

struct ParsedUrl<'a> {
    host: &'a str,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> Result<ParsedUrl<'_>> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| Error::Network("TcpBackend only supports http:// (use another backend for https)".into()))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| Error::Network(format!("invalid port: {authority}")))?),
        None => (authority, 80),
    };
    Ok(ParsedUrl { host, port, path: path.to_string() })
}

/// Reads headers until \r\n\r\n with a hard cap.
fn read_headers(stream: &mut TcpStream) -> Result<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte)?;
        if n == 0 {
            return Err(Error::Network("connection closed before end of headers".into()));
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") || buf.ends_with(b"\n\n") {
            let extra = if buf.ends_with(b"\r\n\r\n") { 4 } else { 2 };
            buf.truncate(buf.len() - extra);
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
        if buf.len() > 32 * 1024 {
            return Err(Error::Network("headers exceed 32KB".into()));
        }
    }
}

/// Reader decoding chunked transfer encoding on the fly.
struct ChunkedReader {
    inner: TcpStream,
    remaining_in_chunk: u64,
    finished: bool,
}

impl ChunkedReader {
    fn new(inner: TcpStream) -> Self {
        Self { inner, remaining_in_chunk: 0, finished: false }
    }

    /// Reads the size line of the next chunk. Returns None when done.
    fn next_chunk_size(&mut self) -> Result<Option<u64>> {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            let n = self.inner.read(&mut byte)?;
            if n == 0 {
                return Ok(None);
            }
            if byte[0] == b'\n' {
                break;
            }
            if byte[0] != b'\r' {
                line.push(byte[0]);
            }
            if line.len() > 128 {
                return Err(Error::Network("invalid chunk line".into()));
            }
        }
        let s = String::from_utf8_lossy(&line);
        let hex = s.split(';').next().unwrap_or("").trim();
        let size = u64::from_str_radix(hex, 16).map_err(|_| Error::Network(format!("invalid chunk size: {hex}")))?;
        if size == 0 {
            // trailers until blank line
            let mut blank_seen = false;
            loop {
                let n = self.inner.read(&mut byte)?;
                if n == 0 {
                    break;
                }
                if byte[0] == b'\n' {
                    if blank_seen {
                        break;
                    }
                    blank_seen = true;
                } else if byte[0] != b'\r' && !byte[0].is_ascii_graphic() {
                    // trailer content; keep reading
                } else if byte[0] != b'\r' {
                    blank_seen = false;
                }
            }
            self.finished = true;
            return Ok(None);
        }
        Ok(Some(size))
    }
}

impl Read for ChunkedReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.finished {
            return Ok(0);
        }
        while self.remaining_in_chunk == 0 {
            match self.next_chunk_size().map_err(std::io::Error::other)? {
                Some(sz) => self.remaining_in_chunk = sz,
                None => return Ok(0),
            }
        }
        let want = out.len().min(self.remaining_in_chunk as usize) as u64;
        let n = self.inner.read(&mut out[..want as usize])?;
        self.remaining_in_chunk -= n as u64;
        if self.remaining_in_chunk == 0 {
            // CRLF after each chunk
            let mut crlf = [0u8; 2];
            let _ = self.inner.read_exact(&mut crlf);
        }
        Ok(n)
    }
}

impl HttpBackend for TcpBackend {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse> {
        let url = parse_url(&req.url)?;
        let host = url.host;
        let port = url.port;
        let addrs: Vec<_> = std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
            .map_err(|e| Error::Network(format!("dns {host}: {e}")))?
            .collect();
        if addrs.is_empty() {
            return Err(Error::Network(format!("no address for {host}")));
        }
        // try all addresses (IPv4/IPv6): localhost often resolves ::1 first
        let mut last_err = None;
        let mut stream = None;
        for a in &addrs {
            match TcpStream::connect_timeout(a, self.connect_timeout) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let mut stream = stream.ok_or_else(|| {
            Error::Network(format!("connect {host}:{port}: {}", last_err.map(|e| e.to_string()).unwrap_or_default()))
        })?;
        stream.set_read_timeout(Some(self.io_timeout))?;
        stream.set_write_timeout(Some(self.io_timeout))?;

        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: text/event-stream\r\n",
            req.method.as_str(), url.path, url.host
        );
        for (k, v) in &req.headers {
            if !k.eq_ignore_ascii_case("connection") && !k.eq_ignore_ascii_case("host") {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        let body_bytes = req.body.as_deref().unwrap_or("").as_bytes().to_vec();
        if req.body.is_some() {
            head.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
        }
        head.push_str("\r\n");

        stream.write_all(head.as_bytes())?;
        if !body_bytes.is_empty() {
            stream.write_all(&body_bytes)?;
        }
        stream.flush()?;

        let head = read_headers(&mut stream)?;
        let mut lines = head.split("\r\n").flat_map(|l| l.split('\n'));
        let status_line = lines.next().unwrap_or_default();
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Error::Network(format!("invalid status line: {status_line}")))?;

        let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
        let content_length: Option<u64> = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length:").or_else(|| l.strip_prefix("content-length:")))
            .and_then(|v| v.trim().parse().ok());

        if !(200..300).contains(&status) {
            let mut limited: Box<dyn Read> = if chunked {
                Box::new(ChunkedReader::new(stream))
            } else {
                Box::new(stream)
            };
            let mut body = Vec::new();
            limited.read_to_end(&mut body)?;
            return Err(Error::Http { status, body: String::from_utf8_lossy(&body).into_owned() });
        }

        let reader: Box<dyn Read + Send> = if chunked {
            Box::new(ChunkedReader::new(stream))
        } else if let Some(n) = content_length {
            Box::new(stream.take(n))
        } else {
            Box::new(stream)
        };
        Ok(HttpResponse { status, reader })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let u = parse_url("http://localhost:11434/v1/chat/completions").unwrap();
        assert_eq!(u.host, "localhost");
        assert_eq!(u.port, 11434);
        assert_eq!(u.path, "/v1/chat/completions");

        let u = parse_url("http://example.com").unwrap();
        assert_eq!(u.port, 80);
        assert_eq!(u.path, "/");
    }

    #[test]
    fn rejects_https() {
        assert!(parse_url("https://api.openai.com/v1").is_err());
    }
}
