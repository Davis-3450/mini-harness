//! Agentic loop: message → request → stream → tool-calls → repeat.
//! Blocking with strict timeouts and retries with backoff for 429/5xx.
//! The Screen is injected per turn to avoid ownership coupling.

use crate::config::{ApprovalMode, Config};
use crate::history::History;
use crate::http::{HttpBackend, HttpRequest, HttpResponse};
use crate::providers::{make_provider, Provider};
use crate::sse::SseParser;
use crate::tools::{ToolCtx, ToolRegistry};
use crate::types::{Message, StreamEvent, TokenUsage};
use crate::ui::{Answer, Screen};
use crate::{Error, Result};
use std::io::Read;

const MAX_ROUNDS: usize = 8;
const RETRY_BACKOFF_MS: [u64; 2] = [1000, 3000];

pub struct Agent {
    pub cfg: Config,
    pub registry: ToolRegistry,
    pub history: History,
    provider: Box<dyn Provider>,
    system_prompt: Option<String>,
}

impl Agent {
    pub fn new(cfg: Config, registry: ToolRegistry) -> Self {
        let provider = make_provider(cfg.wire);
        let history = History::new(cfg.history_budget_bytes);
        Self { cfg, registry, history, provider, system_prompt: None }
    }

    pub fn set_system_prompt(&mut self, prompt: impl Into<String>) {
        self.system_prompt = Some(prompt.into());
    }

    fn ensure_system(&mut self) {
        if self.history.is_empty() {
            if let Some(p) = &self.system_prompt {
                let p = p.clone();
                self.history.push(Message::system(p));
            }
        }
    }

    /// One full user turn. May run several tool-call rounds.
    pub fn run_turn(
        &mut self,
        backend: &dyn HttpBackend,
        screen: &mut dyn Screen,
        user: &str,
        ctx: &mut ToolCtx,
    ) -> Result<()> {
        screen.user_echo(user);
        self.ensure_system();
        self.history.push(Message::user(user));

        let mut approve_all = false;

        for _round in 0..MAX_ROUNDS {
            let req = self.provider.build_request(&self.cfg, self.history.messages(), &self.registry.defs())?;
            let resp = self.send_with_retries(backend, screen, &req)?;

            let mut text = String::new();
            let mut calls = Vec::new();
            let mut usage = TokenUsage::default();

            screen.spin_start();
            let stream_result = self.drain_stream(resp, screen, &mut text, &mut calls, &mut usage);
            screen.spin_stop();
            stream_result?;

            if calls.is_empty() {
                self.history.push(Message::assistant(text));
                screen.usage(&usage);
                return Ok(());
            }

            self.history.push(Message::assistant_with_tool_calls(text, calls.clone()));

            for call in calls {
                screen.tool_start(&call);

                let side_effects = self.registry.side_effects_of(&call.name).unwrap_or(true);
                let is_shell = self.registry.is_shell(&call.name);
                let needs_confirm = match self.cfg.approval {
                    ApprovalMode::Full => false,
                    ApprovalMode::ReadOnly => side_effects,
                    ApprovalMode::Auto => is_shell,
                };

                if needs_confirm && !approve_all {
                    let args_short: String = call.arguments.chars().take(80).collect();
                    match screen.confirm(&format!("Allow {} {}?", call.name, args_short)) {
                        Answer::Yes | Answer::All => approve_all = true,
                        Answer::No => {
                            let msg = "(cancelled by user)";
                            screen.tool_out(&call.name, msg);
                            self.history.push(Message::tool_result(call.id.clone(), call.name.clone(), msg));
                            continue;
                        }
                    }
                }

                let outcome = self.registry.execute(&call.name, &call.arguments, ctx);
                let out_text = match outcome {
                    Ok(s) => s,
                    Err(e) => format!("ERROR: {e}"),
                };
                screen.tool_out(&call.name, &out_text);
                self.history.push(Message::tool_result(call.id.clone(), call.name.clone(), out_text));
            }
        }
        Err(Error::Config(format!("exceeded {MAX_ROUNDS} tool rounds")))
    }

    fn drain_stream(
        &mut self,
        resp: HttpResponse,
        screen: &mut dyn Screen,
        text: &mut String,
        calls: &mut Vec<crate::types::ToolCall>,
        usage: &mut TokenUsage,
    ) -> Result<()> {
        let mut parser = SseParser::new();
        let mut reader = resp.reader;
        let mut buf = [0u8; 4096];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for m in parser.feed(&buf[..n])? {
                for ev in self.provider.decode_payload(&m.event, &m.data)? {
                    match ev {
                        StreamEvent::Text(t) => {
                            screen.text_delta(&t);
                            text.push_str(&t);
                        }
                        StreamEvent::Reasoning(r) => screen.reasoning_delta(&r),
                        StreamEvent::ToolCall(c) => calls.push(c),
                        StreamEvent::Usage(u) => *usage = u,
                        StreamEvent::Done => return Ok(()),
                    }
                }
            }
        }
        Ok(())
    }

    fn send_with_retries(
        &self,
        backend: &dyn HttpBackend,
        screen: &mut dyn Screen,
        req: &HttpRequest,
    ) -> Result<HttpResponse> {
        for attempt in 0..=RETRY_BACKOFF_MS.len() {
            match backend.send(req) {
                Ok(r) => return Ok(r),
                Err(e @ Error::Http { status, .. }) if retryable(status) && attempt < RETRY_BACKOFF_MS.len() => {
                    screen.warn(&format!("http {status}, retry {}/{}…", attempt + 1, RETRY_BACKOFF_MS.len()));
                    std::thread::sleep(std::time::Duration::from_millis(RETRY_BACKOFF_MS[attempt]));
                    let _ = e;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}

fn retryable(status: u16) -> bool {
    status == 429 || status >= 500
}
