//! esp-idf-svc EspHttpClient adapter → core HttpBackend trait.
//! TLS is handled by esp-http-client based on the URL scheme (if IDF was
//! built with support; see sdkconfig).

use minai_core::http::{HttpBackend, HttpRequest, HttpResponse};
use minai_core::{Error, Result};
use std::io::Read;

pub struct EspHttpAdapter;

impl EspHttpAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for EspHttpAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpBackend for EspHttpAdapter {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse> {
        use esp_idf_svc::http::client::{Configuration, EspHttpConnection, Method, Request, Response};

        let url = req.url.as_str();
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(Error::Network(format!("invalid URL: {url}")));
        }

        let headers: Vec<(&str, &str)> = req.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let config = Configuration {
            buffer_size: 4096,
            buffer_size_tx: 2048,
            timeout: Some(core::time::Duration::from_secs(60)),
            ..Default::default()
        };

        let method = match req.method {
            minai_core::http::Method::Get => Method::Get,
            minai_core::http::Method::Post => Method::Post,
        };

        let conn = EspHttpConnection::new(&config, method, url, &headers)
            .map_err(|e| Error::Network(format!("connect: {e}")))?;
        let request = Request::new(conn);

        let response: Response<_> = match &req.body {
            Some(b) => request.send(b.as_bytes()).map_err(|e| Error::Network(format!("send: {e}")))?,
            None => request.send(&[] as &[u8]).map_err(|e| Error::Network(format!("send: {e}")))?,
        };

        let status = response.status() as u16;
        // HTTP errors: read a capped body and return Error::Http
        if !(200..300).contains(&status) {
            let mut body = String::new();
            let mut reader = response.into_reader();
            let _ = reader.take(64 * 1024).read_to_string(&mut body);
            return Err(Error::Http { status, body });
        }

        let status_code = status;
        Ok(HttpResponse {
            status: status_code,
            reader: Box::new(response.into_reader()),
        })
    }
}
