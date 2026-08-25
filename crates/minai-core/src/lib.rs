//! Core harness: a minimalist AI agent runtime for very resource-constrained environments.
//!
//! No async, no platform deps. HTTP backends and consoles are injected via traits.

pub mod agent;
pub mod config;
pub mod history;
pub mod http;
pub mod http_tcp;
pub mod providers;
pub mod session;
pub mod skills;
pub mod sse;
pub mod tools;
pub mod types;
pub mod ui;

use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Config(String),
    /// Unsuccessful HTTP response from the provider.
    Http { status: u16, body: String },
    Network(String),
    Sse(String),
    Json(String),
    Io(std::io::Error),
    Tool { name: String, message: String },
    /// The user cancelled (Ctrl+C / "n" on approval).
    Aborted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Config(s) => write!(f, "config: {s}"),
            Error::Http { status, body } => {
                let short = body.chars().take(300).collect::<String>();
                write!(f, "http {status}: {short}")
            }
            Error::Network(s) => write!(f, "network: {s}"),
            Error::Sse(s) => write!(f, "stream: {s}"),
            Error::Json(s) => write!(f, "json: {s}"),
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Tool { name, message } => write!(f, "tool {name}: {message}"),
            Error::Aborted => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
