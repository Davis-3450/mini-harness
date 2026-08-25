//! The CLI binary. http:// goes through the built-in TcpBackend (real idle-read
//! timeouts for SSE); https:// through ureq only when built with --features tls.

mod config_file;
mod enable_vt;
mod repl;
#[cfg(feature = "tls")]
mod ureq_backend;

use argh::FromArgs;
use config_file::{build_config, load_overrides, Overrides};
use minai_core::agent::Agent;
use minai_core::config::{ApprovalMode, Config, WireProtocol};
use minai_core::http::{HttpBackend, HttpRequest, HttpResponse};
use minai_core::http_tcp::TcpBackend;
use minai_core::ui::AnsiRenderer;
use minai_core::{Error, Result};
use repl::Repl;
use std::path::PathBuf;

/// App name: this crate's package name ("minai"). Dot-dirs (`.minai/`),
/// user config dir and env var (`MINAI_CONFIG`) derive from it — renaming
/// the app = changing `[package].name` here only.
pub const NAME: &str = env!("CARGO_PKG_NAME");

#[derive(FromArgs)]
#[argh(description = "a minimalist AI agent for terminals and constrained hardware")]
struct Args {
    /// preset: openai|zen|go|ollama|anthropic|gemini|custom
    #[argh(option, short = 'p')]
    provider: Option<String>,

    /// model name
    #[argh(option, short = 'm')]
    model: Option<String>,

    /// api key (falls back to the preset's env var)
    #[argh(option)]
    api_key: Option<String>,

    /// base url (required for custom)
    #[argh(option)]
    base_url: Option<String>,

    /// wire protocol: openai_chat|openai_responses|anthropic|gemini
    #[argh(option)]
    wire: Option<String>,

    /// approval mode: read-only|auto|full
    #[argh(option)]
    approval: Option<String>,

    /// enable shell_exec (still subject to approval)
    #[argh(switch)]
    allow_shell: bool,

    /// disable ANSI colors
    #[argh(switch)]
    no_color: bool,

    /// disable the animated spinner (recommended over serial)
    #[argh(switch)]
    no_spin: bool,

    /// history budget in bytes
    #[argh(option)]
    budget: Option<usize>,

    /// one-shot prompt: answer and exit (no REPL)
    #[argh(positional)]
    prompt: Option<String>,
}

/// Routes by scheme.
struct Router {
    tcp: TcpBackend,
}

impl HttpBackend for Router {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse> {
        if req.url.starts_with("https://") {
            https_send(req)
        } else {
            self.tcp.send(req)
        }
    }
}

#[cfg(feature = "tls")]
fn https_send(req: &HttpRequest) -> Result<HttpResponse> {
    ureq_backend::UreqBackend.send(req)
}

#[cfg(not(feature = "tls"))]
fn https_send(_req: &HttpRequest) -> Result<HttpResponse> {
    Err(Error::Config(
        "https requires TLS: rebuild with `cargo build --features tls`, or use an http:// LAN endpoint".into(),
    ))
}

fn main() {
    enable_vt::enable_ansi();
    let args: Args = argh::from_env();

    let cli = Overrides {
        provider: args.provider.clone(),
        model: args.model.clone(),
        base_url: args.base_url.clone(),
        api_key: args.api_key.clone(),
        wire: None,
        approval: None,
        max_tokens: None,
        budget: args.budget,
        spin: Some(!args.no_spin),
        no_color: Some(args.no_color),
    };

    match (|| -> Result<()> {
        let (mut o, notes) = load_overrides(cli)?;
        if let Some(w) = args.wire.as_deref() {
            o.wire = Some(WireProtocol::parse(w)?);
        }
        if let Some(a) = args.approval.as_deref() {
            o.approval = Some(ApprovalMode::parse(a)?);
        }
        let cfg = build_config(&o)?;
        run_with(cfg, &notes, &args)
    })() {
        Ok(()) => {}
        Err(e) => {
            eprintln!("✗ {e}");
            std::process::exit(1);
        }
    }
}

fn run_with(mut cfg: Config, notes: &[String], args: &Args) -> Result<()> {
    cfg.allow_shell = args.allow_shell;

    for n in notes {
        eprintln!("· {n}");
    }

    let skills = repl::build_skills();
    let (registry, skill_block) = repl::build_registry(skills.as_ref());

    let backend = Router { tcp: TcpBackend::new(cfg.timeouts.connect_secs, cfg.timeouts.idle_read_secs) };
    let screen = AnsiRenderer::new(cfg.no_color, cfg.spin);
    let session_dir = PathBuf::from(format!(".{NAME}"));
    let _ = std::fs::create_dir_all(&session_dir);

    let mut agent = Agent::new(cfg, registry);
    agent.set_system_prompt(format!(
        "{}{}",
        repl::system_prompt(&agent.cfg, args.allow_shell),
        skill_block
    ));

    let mut r = Repl {
        agent,
        screen,
        skills,
        session_dir,
        allow_shell: args.allow_shell,
        _marker: Default::default(),
    };

    match &args.prompt {
        Some(p) => r.turn(&backend, p),
        None => r.run(&backend)?,
    }
    Ok(())
}
