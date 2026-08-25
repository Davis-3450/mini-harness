//! REPL with a codex-style look: › prompt, slash commands, agent turns.

use minai_core::agent::Agent;
use minai_core::config::{ApprovalMode};
use minai_core::http::HttpBackend;
use minai_core::session;
use minai_core::skills::{CompositeStore, EmbeddedStore, FsStore, SkillStore};
use minai_core::tools::{core_tools, fs_net, skill_tool, ToolRegistry};
use minai_core::ui::{AnsiRenderer, Screen};
use std::path::PathBuf;

pub const HELP: &str = "\
/help                     this listing
/set <k> <v>              approval|max_tokens|budget|spin|reasoning
/model <name>             switch model
/reset                    clear history (keeps system)
/history                  dump messages + bytes
/save [name]              save session
/load [name]              load session
/tools                    on/off status
/tools on|off <name>      enable/disable a tool
/skills                   list skills
/skill <name> [args]      inject skill into context
/quit                     exit";

pub struct Repl<'a> {
    pub agent: Agent,
    pub screen: AnsiRenderer,
    pub skills: Box<dyn SkillStore>,
    pub session_dir: PathBuf,
    pub allow_shell: bool,
    pub _marker: std::marker::PhantomData<&'a ()>,
}

impl<'a> Repl<'a> {
    pub fn run(&mut self, backend: &'a dyn HttpBackend) -> minai_core::Result<()> {
        let info = minai_core::ui::HeaderInfo {
            name: crate::NAME.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            provider: self.agent.cfg.provider.clone(),
            model: self.agent.cfg.model.clone(),
            cwd: cwd_short(),
            approval: self.agent.cfg.approval.as_str().to_string(),
        };
        self.screen.header(&info);
        loop {
            let Some(line) = self.screen.prompt_line() else {
                break;
            };
            let line = line.trim().to_string();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('/') {
                if self.command(&line) {
                    break;
                }
            } else {
                self.turn(backend, &line);
            }
        }
        Ok(())
    }

    pub fn turn(&mut self, backend: &'a dyn HttpBackend, line: &str) {
        let cwd: PathBuf = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        // per-field borrows (disjoint) to satisfy the borrow checker
        let skills: &dyn SkillStore = self.skills.as_ref();
        let allow_shell = self.allow_shell;
        let mut ctx = minai_core::tools::ToolCtx {
            sandbox_root: Some(cwd.as_path()),
            http: Some(backend),
            skills: Some(skills),
            allow_shell,
        };
        if let Err(e) = self.agent.run_turn(backend, &mut self.screen, line, &mut ctx) {
            self.screen.error(&e.to_string());
        } else {
            println!();
        }
    }

    /// Returns true when it is time to exit.
    fn command(&mut self, line: &str) -> bool {
        let mut parts = line.splitn(3, ' ');
        let cmd = parts.next().unwrap_or("");
        match cmd {
            "/help" | "?" => self.screen.info(HELP),
            "/quit" | "/exit" | "/q" => return true,
            "/reset" => {
                self.agent.history.clear();
                self.screen.info("history cleared");
            }
            "/model" => match parts.next() {
                Some(m) => {
                    self.agent.cfg.model = m.to_string();
                    self.screen.info(&format!("model={m}"));
                }
                None => self.screen.info(&format!("model={}", self.agent.cfg.model)),
            },
            "/provider" => {
                self.screen.warn("switching provider requires restarting with --provider (api key/base_url)");
            }
            "/set" => {
                let k = parts.next().unwrap_or("");
                let v = parts.next().unwrap_or("");
                self.set_kv(k, v);
            }
            "/history" => {
                for m in self.agent.history.messages() {
                    let tag = m.role.as_str();
                    let body: String = m.content.chars().take(120).collect();
                    self.screen.info(&format!("[{tag}] {body}"));
                }
                self.screen.info(&format!(
                    "{} messages · ~{}/{} bytes",
                    self.agent.history.len(),
                    self.agent.history.approx_bytes(),
                    self.agent.history.budget()
                ));
            }
            "/save" => {
                let name = parts.next().unwrap_or("default");
                let path = self.session_dir.join(format!("{}-{name}.session.json", crate::NAME));
                match session::save(&path, &self.agent.cfg, &self.agent.history) {
                    Ok(_) => self.screen.info(&format!("session saved to {}", path.display())),
                    Err(e) => self.screen.error(&e.to_string()),
                }
            }
            "/load" => {
                let name = parts.next().unwrap_or("default");
                let path = self.session_dir.join(format!("{}-{name}.session.json", crate::NAME));
                match session::load(&path) {
                    Ok((cfg, hist)) => {
                        self.agent.cfg = cfg;
                        self.agent.history = hist;
                        self.screen.info(&format!("session loaded from {}", path.display()));
                    }
                    Err(e) => self.screen.error(&e.to_string()),
                }
            }
            "/tools" => match parts.next() {
                None => {
                    for n in self.agent.registry.names() {
                        self.screen
                            .info(&format!("{n}: {}", if self.agent.registry.is_enabled(&n) { "on" } else { "off" }));
                    }
                }
                Some(state) => match (state, parts.next()) {
                    ("on" | "off", Some(name)) => {
                        let on = state == "on";
                        if self.agent.registry.set_enabled(name, on) {
                            self.screen.info(&format!("{name}={}", if on { "on" } else { "off" }));
                        } else {
                            self.screen.warn(&format!("unknown tool: {name}"));
                        }
                    }
                    _ => self.screen.warn("usage: /tools on|off <name>"),
                },
            },
            "/skills" => {
                let list = self.skills.list();
                if list.is_empty() {
                    self.screen.info("(no skills)");
                }
                for m in &list {
                    self.screen.info(&format!("{}: {}", m.name, m.description));
                }
            }
            "/skill" => {
                let rest = line.splitn(3, ' ').nth(2).unwrap_or("").trim();
                let (name, args) = match rest.split_once(' ') {
                    Some((n, a)) => (n, a),
                    None => (rest, ""),
                };
                match skill_tool::expand_for_injection(self.skills.as_ref(), name, args) {
                    Some(body) => {
                        self.agent.history.push(minai_core::types::Message::user(body));
                        self.screen.info(&format!("skill '{name}' injected"));
                    }
                    None => self.screen.warn(&format!("skill '{name}' not found")),
                }
            }
            other => self.screen.warn(&format!("unknown command: {other} (/help)")),
        }
        false
    }

    fn set_kv(&mut self, k: &str, v: &str) {
        match k {
            "approval" => match ApprovalMode::parse(v) {
                Ok(a) => {
                    self.agent.cfg.approval = a;
                    self.screen.info(&format!("approval={}", a.as_str()));
                }
                Err(e) => self.screen.error(&e.to_string()),
            },
            "max_tokens" => match v.parse::<u32>() {
                Ok(n) => {
                    self.agent.cfg.max_tokens = n;
                    self.screen.info(&format!("max_tokens={n}"));
                }
                Err(_) => self.screen.warn("max_tokens must be an integer"),
            },
            "budget" => match v.parse::<usize>() {
                Ok(n) => {
                    self.agent.cfg.history_budget_bytes = n;
                    self.agent.history.set_budget(n);
                    self.screen.info(&format!("budget={n}"));
                }
                Err(_) => self.screen.warn("budget must be an integer (bytes)"),
            },
            "spin" => {
                let on = matches!(v, "on" | "true" | "1");
                self.agent.cfg.spin = on;
                self.screen.set_spin(on);
                self.screen.info(&format!("spin={}", if on { "on" } else { "off" }));
            }
            "reasoning" => {
                let on = matches!(v, "on" | "true" | "1");
                self.screen.set_show_reasoning(on);
                self.screen.info(&format!("reasoning={}", if on { "on" } else { "off" }));
            }
            "" => self.screen.warn("usage: /set <approval|max_tokens|budget|spin|reasoning> <v>"),
            other => self.screen.warn(&format!("unknown key: {other}")),
        }
    }
}

fn cwd_short() -> String {
    let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default();
    let chars: Vec<char> = cwd.chars().collect();
    if chars.len() > 40 {
        chars[chars.len() - 40..].iter().collect()
    } else {
        cwd
    }
}

/// Builds the standard registry. Also returns the skills block for the system prompt.
pub fn build_registry(store: &dyn SkillStore) -> (ToolRegistry, String) {
    let mut reg = ToolRegistry::new();
    core_tools::register_all(&mut reg);
    fs_net::register_all(&mut reg);
    let skill_block = skill_tool::register_with_prompt(&mut reg, store);
    (reg, skill_block)
}

/// Composed store: project (.dir/skills) > user > embedded.
/// The dot-dir derives from the package name so renaming stays trivial.
pub fn build_skills() -> Box<dyn SkillStore> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    dirs.push(PathBuf::from(format!("./{}/skills", crate::NAME)));
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(appdata).join(crate::NAME).join("skills"));
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".config").join(crate::NAME).join("skills"));
    }
    Box::new(CompositeStore {
        stores: vec![Box::new(FsStore { dirs }), Box::new(EmbeddedStore { entries: &[] })],
    })
}

/// Base system prompt for the agent.
pub fn system_prompt(cfg: &minai_core::config::Config, allow_shell: bool) -> String {
    let mut s = String::from(
        "You are a concise assistant running inside a terminal. \
         Answer briefly and directly. Use tools when they add precision \
         (dates, math, files); never invent tool results.",
    );
    s.push_str(&format!(
        "\nContext: provider {}, model {}. The working directory is the file sandbox.",
        cfg.provider, cfg.model
    ));
    if !allow_shell {
        s.push_str("\nshell_exec is disabled in this session: do not invoke it.");
    }
    s
}
