//! Optional HTTPS backend over ureq (the `tls` feature). Only used for https://;
//! http:// goes through the core TcpBackend with real idle-read timeouts.

use minai_core::http::{HttpBackend, HttpRequest, HttpResponse};
use minai_core::{Error, Result};
use std::io::Read;

pub struct UreqBackend;

const CAP: usize = 1024 * 1024;

impl HttpBackend for UreqBackend {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse> {
        let mut r = match req.method {
            minai_core::http::Method::Get => ureq::get(&req.url),
            minai_core::http::Method::Post => ureq::post(&req.url),
        };
        for (k, v) in &req.headers {
            r = r.set(k, v);
        }
        let resp = match &req.body {
            Some(b) => r.send_string(b),
            None => r.call(),
        };
        match resp {
            Ok(r) => {
                let status = r.status();
                let reader: Box<dyn Read + Send> = Box::new(r.into_reader());
                Ok(HttpResponse { status, reader })
            }
            Err(ureq::Error::Status(code, r)) => {
                let mut body = String::new();
                let _ = r.into_reader().take((CAP) as u64).read_to_string(&mut body);
                Err(Error::Http { status: code, body })
            }
            Err(ureq::Error::Transport(t)) => Err(Error::Network(format!("{t} ({})", t.url().map(|u| u.to_string()).unwrap_or_else(|| req.url.clone())))),
        }
    }
}
