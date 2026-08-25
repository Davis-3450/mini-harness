//! Full agentic loop test: mock backend + real tools + recording screen.

mod fixtures;

use fixtures::*;
use minai_core::agent::Agent;
use minai_core::config::{ApprovalMode, Config};
use minai_core::http::{HttpBackend, HttpRequest, HttpResponse, MockBackend, MockResponse};
use minai_core::tools::{core_tools, fs_net, ToolCtx, ToolRegistry};
use minai_core::types::{Message, Role, TokenUsage, ToolCall};
use minai_core::ui::{Answer, HeaderInfo, Screen};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Recorded {
    log: Arc<Mutex<Vec<String>>>,
    approve_all: bool,
    confirm_yes: bool,
}

impl Recorded {
    fn push(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }
    fn lines(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Screen for Recorded {
    fn header(&mut self, _: &HeaderInfo) {}
    fn user_echo(&mut self, t: &str) { self.push(format!("user:{t}")); }
    fn text_delta(&mut self, s: &str) { self.push(format!("text:{s}")); }
    fn reasoning_delta(&mut self, _: &str) {}
    fn tool_start(&mut self, c: &ToolCall) { self.push(format!("start:{} {}", c.name, c.arguments)); }
    fn tool_out(&mut self, n: &str, o: &str) { self.push(format!("out:{n}:{o}")); }
    fn spin_start(&mut self) {}
    fn spin_stop(&mut self) {}
    fn usage(&mut self, u: &TokenUsage) { self.push(format!("usage:{}-{}", u.input, u.output)); }
    fn info(&mut self, m: &str) { self.push(format!("info:{m}")); }
    fn warn(&mut self, m: &str) { self.push(format!("warn:{m}")); }
    fn error(&mut self, m: &str) { self.push(format!("error:{m}")); }
    fn confirm(&mut self, p: &str) -> Answer {
        self.push(format!("confirm:{p}"));
        if !self.confirm_yes {
            return Answer::No;
        }
        if self.approve_all { Answer::All } else { Answer::Yes }
    }
    fn prompt_line(&mut self) -> Option<String> { None }
}

fn cfg() -> Config {
    let mut c = Config::from_preset("ollama", Some("test"), None).unwrap();
    c.approval = ApprovalMode::ReadOnly; // forces confirmation for side-effect tools
    c
}

fn ctx() -> ToolCtx<'static> {
    ToolCtx { sandbox_root: None, http: None, skills: None, allow_shell: false }
}

fn agent_with_core_tools() -> (Agent, Recorded) {
    let mut reg = ToolRegistry::new();
    core_tools::register_all(&mut reg);
    (Agent::new(cfg(), reg), Recorded::default())
}

fn run(agent: &mut Agent, rec: &mut Recorded, backend: &dyn HttpBackend, msg: &str) {
    let mut ctx = ctx();
    agent.run_turn(backend, &mut *rec, msg, &mut ctx).unwrap();
}

#[test]
fn full_loop_text_only() {
    let backend = MockBackend::new(vec![
        MockResponse { status: 200, body: OPENAI_STREAM_PLAIN.into() },
        MockResponse { status: 200, body: OPENAI_STREAM_PLAIN.into() },
    ]);
    let (mut agent, mut rec) = agent_with_core_tools();

    run(&mut agent, &mut rec, &backend, "hello");
    run(&mut agent, &mut rec, &backend, "again");

    let hist = agent.history.messages();
    assert_eq!(hist.len(), 4);
    assert_eq!(hist[0].content, "hello");
    assert_eq!(hist[1].role, Role::Assistant);
    assert_eq!(hist[3].content, "one two");
}

#[test]
fn tool_call_executes_and_feeds_back() {
    let backend = MockBackend::new(vec![
        MockResponse { status: 200, body: OPENAI_STREAM_WITH_TOOLS.into() },
        MockResponse { status: 200, body: OPENAI_STREAM_PLAIN.into() },
    ]);
    let (mut agent, mut rec) = agent_with_core_tools();

    run(&mut agent, &mut rec, &backend, "how much is 1+2");

    let log = rec.lines();
    assert!(log.iter().any(|l| l.starts_with("start:calc")), "log: {log:?}");
    assert!(log.iter().any(|l| l == "out:calc:3"), "calc result must be 3, log: {log:?}");

    let hist = agent.history.messages();
    // no system set → [user, assistant(tool_calls), tool_result, assistant(final)]
    assert_eq!(hist.len(), 4);
    assert_eq!(hist[2].role, Role::Tool);
    assert_eq!(hist[2].tool_call_id.as_deref(), Some("call_1"));
    assert_eq!(hist[2].content, "3");
    assert_eq!(hist[3].content, "one two");
}

const WRITE_STREAM: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"w1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\":\\\"x.txt\\\",\\\"content\\\":\\\"hi\\\"}\"}}]}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: [DONE]\n\n"
);

#[test]
fn approval_denied_skips_execution() {
    let backend = MockBackend::new(vec![
        MockResponse { status: 200, body: WRITE_STREAM.into() },
        MockResponse { status: 200, body: OPENAI_STREAM_PLAIN.into() },
    ]);

    let mut reg = ToolRegistry::new();
    fs_net::register_all(&mut reg);
    let mut agent = Agent::new(cfg(), reg);

    let dir = std::env::temp_dir().join("harness-sandbox-test");
    std::fs::create_dir_all(&dir).unwrap();
    let cwd = dir.clone();
    let mut rec = Recorded::default();

    let mut ctx = ToolCtx {
        sandbox_root: Some(cwd.as_path()),
        http: None,
        skills: None,
        allow_shell: false,
    };
    agent.run_turn(&backend, &mut rec, "write a file", &mut ctx).unwrap();

    let log = rec.lines();
    assert!(log.iter().any(|l| l.starts_with("confirm:Allow write_file")), "log: {log:?}");
    assert!(!dir.join("x.txt").exists(), "must not write without approval");
    assert!(agent.history.messages().iter().any(|m| m.role == Role::Tool && m.content.contains("cancelled")));
}

#[test]
fn approval_granted_executes_in_sandbox() {
    let backend = MockBackend::new(vec![
        MockResponse { status: 200, body: WRITE_STREAM.into() },
        MockResponse { status: 200, body: OPENAI_STREAM_PLAIN.into() },
    ]);

    let mut reg = ToolRegistry::new();
    fs_net::register_all(&mut reg);
    let mut agent = Agent::new(cfg(), reg);

    let dir = std::env::temp_dir().join(format!("harness-sandbox-ok-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut rec = Recorded { log: Default::default(), approve_all: false, confirm_yes: true };

    let mut ctx = ToolCtx { sandbox_root: Some(dir.as_path()), http: None, skills: None, allow_shell: false };
    agent.run_turn(&backend, &mut rec, "write", &mut ctx).unwrap();

    let written = dir.join("x.txt");
    assert!(written.exists());
    assert_eq!(std::fs::read_to_string(&written).unwrap(), "hi");
    let _ = std::fs::remove_dir_all(&dir);
}

struct Flaky;
static FLAKY_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
impl HttpBackend for Flaky {
    fn send(&self, _req: &HttpRequest) -> minai_core::Result<HttpResponse> {
        use std::sync::atomic::Ordering;
        if FLAKY_N.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(minai_core::Error::Http { status: 500, body: "boom".into() });
        }
        Ok(HttpResponse { status: 200, reader: Box::new(Cursor::new(OPENAI_STREAM_PLAIN.as_bytes().to_vec())) })
    }
}

#[test]
fn retry_on_500_then_success() {
    FLAKY_N.store(0, std::sync::atomic::Ordering::SeqCst);
    let (mut agent, mut rec) = agent_with_core_tools();
    run(&mut agent, &mut rec, &Flaky, "hello");
    assert_eq!(agent.history.len(), 2);
    assert!(rec.lines().iter().any(|l| l.contains("retry")));
}

#[test]
fn usage_event_reaches_screen() {
    const STREAM_USAGE: &str = concat!(
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
        "data: [DONE]\n\n"
    );
    let backend = MockBackend::new(vec![MockResponse { status: 200, body: STREAM_USAGE.into() }]);
    let (mut agent, mut rec) = agent_with_core_tools();
    run(&mut agent, &mut rec, &backend, "x");
    assert!(rec.lines().iter().any(|l| l == "usage:5-2"), "log: {:?}", rec.lines());
}
