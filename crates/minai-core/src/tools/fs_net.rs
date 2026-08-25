//! Filesystem/network/shell tools for POSIX (and any platform with std::fs).
//! Sandbox: every path is canonicalized and prefix-checked against the workdir.

use super::{resolve_sandboxed, Tool, ToolCtx};
use crate::types::ToolDef;
use crate::{Error, Result};

const FS_CAP: usize = 256 * 1024;
const NET_CAP: usize = 256 * 1024;
const SHELL_CAP: usize = 64 * 1024;

fn tool_err(name: &str, msg: impl Into<String>) -> Error {
    Error::Tool { name: name.into(), message: msg.into() }
}

fn need_sandbox<'a>(ctx: &'a ToolCtx) -> Result<&'a std::path::Path> {
    ctx.sandbox_root
        .ok_or_else(|| tool_err("fs", "no sandbox configured (fs unavailable)"))
}

fn get_str_arg(args_json: &str, key: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(args_json)
        .ok()
        .and_then(|v| v.get(key).and_then(|s| s.as_str()).map(|s| s.to_string()))
}

// ---------- read_file ----------

pub struct ReadFile;

impl Tool for ReadFile {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "read_file".into(),
            description: "Reads a text file (cap 256KB) relative to the working directory.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"}},\"required\":[\"path\"]}".into(),
        })
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let root = need_sandbox(ctx)?;
        let rel = get_str_arg(args_json, "path").ok_or_else(|| tool_err("read_file", "missing 'path'"))?;
        let p = resolve_sandboxed(root, &rel, false)?;
        if p.is_dir() {
            return Err(tool_err("read_file", format!("'{rel}' is a directory")));
        }
        let meta = std::fs::metadata(&p).map_err(|e| tool_err("read_file", e.to_string()))?;
        if meta.len() as usize > FS_CAP {
            return Err(tool_err("read_file", format!("file exceeds {} bytes", FS_CAP)));
        }
        let bytes = std::fs::read(&p).map_err(|e| tool_err("read_file", e.to_string()))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

// ---------- write_file ----------

pub struct WriteFile;

impl Tool for WriteFile {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "write_file".into(),
            description: "Writes (or overwrites) a text file inside the working directory.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"content\":{\"type\":\"string\"}},\"required\":[\"path\",\"content\"]}".into(),
        })
    }
    fn side_effects(&self) -> bool {
        true
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let root = need_sandbox(ctx)?;
        let v: serde_json::Value = serde_json::from_str(args_json).map_err(|e| tool_err("write_file", e.to_string()))?;
        let rel = v.get("path").and_then(|p| p.as_str()).ok_or_else(|| tool_err("write_file", "missing 'path'"))?;
        let content = v.get("content").and_then(|c| c.as_str()).unwrap_or("");
        let p = resolve_sandboxed(root, rel, true)?;
        let bytes = content.as_bytes();
        if bytes.len() > FS_CAP {
            return Err(tool_err("write_file", format!("content exceeds {} bytes", FS_CAP)));
        }
        std::fs::write(&p, bytes).map_err(|e| tool_err("write_file", e.to_string()))?;
        Ok(format!("wrote {} to {} ({} bytes)", rel, p.display(), bytes.len()))
    }
}

// ---------- list_dir ----------

pub struct ListDir;

impl Tool for ListDir {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "list_dir".into(),
            description: "Lists files in a directory with sizes.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"description\":\"default '.'\"}}}".into(),
        })
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let root = need_sandbox(ctx)?;
        let rel = get_str_arg(args_json, "path").unwrap_or_else(|| ".".into());
        let p = resolve_sandboxed(root, &rel, false)?;
        if !p.is_dir() {
            return Err(tool_err("list_dir", format!("'{rel}' is not a directory")));
        }
        let mut entries: Vec<String> = Vec::new();
        for entry in std::fs::read_dir(&p).map_err(|e| tool_err("list_dir", e.to_string()))? {
            let entry = entry.map_err(|e| tool_err("list_dir", e.to_string()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let kind = if entry.path().is_dir() { "/" } else { "" };
            entries.push(format!("{name}{kind} {}", fmt_size(size)));
        }
        entries.sort();
        if entries.is_empty() {
            return Ok("(empty)".into());
        }
        Ok(entries.join("\n"))
    }
}

fn fmt_size(n: u64) -> String {
    if n < 1024 {
        format!("{n}B")
    } else if n < 1024 * 1024 {
        format!("{:.1}KB", n as f64 / 1024.0)
    } else {
        format!("{:.1}MB", n as f64 / (1024.0 * 1024.0))
    }
}

// ---------- http_get ----------

pub struct HttpGet;

impl Tool for HttpGet {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "http_get".into(),
            description: "GET an http(s) URL, returns text (cap 256KB). Text only; no binaries.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"url\":{\"type\":\"string\"}},\"required\":[\"url\"]}".into(),
        })
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        let url = get_str_arg(args_json, "url").ok_or_else(|| tool_err("http_get", "missing 'url'"))?;
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(tool_err("http_get", "URL must start with http:// or https://"));
        }
        let backend = ctx.http.ok_or_else(|| tool_err("http_get", "no HTTP backend available"))?;
        let req = crate::http::HttpRequest::get(url.clone()).header("User-Agent", concat!(env!("CARGO_PKG_NAME"), "/0.1"));
        let resp = backend.send(&req)?;
        if !(200..300).contains(&resp.status) {
            return Err(tool_err("http_get", format!("status {}", resp.status)));
        }
        Ok(resp.read_capped(NET_CAP)?)
    }
}

// ---------- shell_exec ----------

pub struct ShellExec;

impl Tool for ShellExec {
    fn def(&self) -> &ToolDef {
        static DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();
        DEF.get_or_init(|| ToolDef {
            name: "shell_exec".into(),
            description: "Runs a shell command and returns stdout+stderr (cap 64KB). Requires explicit enablement.".into(),
            parameters_json: "{\"type\":\"object\",\"properties\":{\"command\":{\"type\":\"string\"}},\"required\":[\"command\"]}".into(),
        })
    }
    fn side_effects(&self) -> bool {
        true
    }
    fn is_shell(&self) -> bool {
        true
    }
    fn run(&mut self, args_json: &str, ctx: &mut ToolCtx) -> Result<String> {
        if !ctx.allow_shell {
            return Err(tool_err("shell_exec", "disabled: restart with --allow-shell to use it"));
        }
        let cmd = get_str_arg(args_json, "command").ok_or_else(|| tool_err("shell_exec", "missing 'command'"))?;
        let output = if cfg!(windows) {
            std::process::Command::new("cmd").args(["/C", &cmd]).output()
        } else {
            std::process::Command::new("sh").args(["-c", &cmd]).output()
        }
        .map_err(|e| tool_err("shell_exec", e.to_string()))?;
        let mut out = output.stdout.clone();
        out.extend_from_slice(&output.stderr);
        if out.len() > SHELL_CAP {
            out.truncate(SHELL_CAP);
        }
        let code = output.status.code().unwrap_or(-1);
        Ok(format!("exit={code}\n{}", String::from_utf8_lossy(&out)))
    }
}

/// Registers the fs/net/shell tools.
pub fn register_all(reg: &mut super::ToolRegistry) {
    reg.register(Box::new(ReadFile));
    reg.register(Box::new(WriteFile));
    reg.register(Box::new(ListDir));
    reg.register(Box::new(HttpGet));
    reg.register(Box::new(ShellExec));
}
