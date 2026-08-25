//! Codex-style UI in linear ANSI flow. The core emits semantic events via
//! `Screen`; `AnsiRenderer` paints them (portable: also works over UART).

use crate::types::{ToolCall, TokenUsage};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct HeaderInfo {
    pub name: String,
    pub version: String,
    pub provider: String,
    pub model: String,
    pub cwd: String,
    pub approval: String,
}

pub enum Answer {
    Yes,
    No,
    All,
}

pub trait Screen {
    fn header(&mut self, info: &HeaderInfo);
    fn user_echo(&mut self, text: &str);
    fn text_delta(&mut self, s: &str);
    fn reasoning_delta(&mut self, s: &str);
    fn tool_start(&mut self, call: &ToolCall);
    fn tool_out(&mut self, name: &str, out: &str);
    fn spin_start(&mut self);
    fn spin_stop(&mut self);
    fn usage(&mut self, u: &TokenUsage);
    fn info(&mut self, msg: &str);
    fn warn(&mut self, msg: &str);
    fn error(&mut self, msg: &str);
    fn confirm(&mut self, prompt: &str) -> Answer;
    /// User input line; None = EOF.
    fn prompt_line(&mut self) -> Option<String>;
}

const CYAN: &str = "\x1b[36m";
const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const ITALIC: &str = "\x1b[3m";
const RESET: &str = "\x1b[0m";

const FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];

struct Spinner {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        print!("\r\x1b[K");
        let _ = std::io::stdout().flush();
    }
}

pub struct AnsiRenderer {
    no_color: bool,
    spin_enabled: bool,
    show_reasoning: bool,
    spinner: Option<Spinner>,
}

impl AnsiRenderer {
    pub fn new(no_color: bool, spin_enabled: bool) -> Self {
        Self { no_color, spin_enabled, show_reasoning: false, spinner: None }
    }

    pub fn set_show_reasoning(&mut self, on: bool) {
        self.show_reasoning = on;
    }

    pub fn set_spin(&mut self, on: bool) {
        if !on {
            self.spin_stop();
        }
        self.spin_enabled = on;
    }

    fn paint(&self, color: &str, s: &str) -> String {
        if self.no_color || color.is_empty() {
            s.to_string()
        } else {
            format!("{color}{s}{RESET}")
        }
    }

    fn raw_out(&self, s: &str) {
        print!("{s}");
        let _ = std::io::stdout().flush();
    }
}

/// Pads " {s} " to inner width w (counting visible chars).
fn pad(s: &str, w: usize) -> String {
    let len = s.chars().count();
    if len + 2 >= w {
        format!(" {s} ")
    } else {
        format!(" {s}{}", " ".repeat(w - len - 1))
    }
}

impl Screen for AnsiRenderer {
    fn header(&mut self, info: &HeaderInfo) {
        let title = format!("{} v{}", info.name, info.version);
        let l1 = format!("provider {} · model {}", info.provider, info.model);
        let l2 = format!("cwd {} · approval {}", info.cwd, info.approval);
        let inner = l1.chars().count().max(l2.chars().count()).max(title.chars().count() + 2) + 2;

        let mut top = format!("┌─ {} ", self.paint(BOLD, &title));
        while top.chars().count() < inner + 4 {
            top.push('─');
        }
        top.push('┐');

        let mut bot = String::from("└");
        for _ in 0..inner + 4 - 2 {
            bot.push('─');
        }
        bot.push('┘');

        self.raw_out(&format!(
            "{}\n{}\n{}\n{}\n",
            top,
            self.paint(CYAN, &format!("│{}│", pad(&l1, inner))),
            self.paint(CYAN, &format!("│{}│", pad(&l2, inner))),
            bot
        ));
    }

    fn user_echo(&mut self, text: &str) {
        self.raw_out(&format!("{} {}\n", self.paint(BOLD, "›"), text));
    }

    fn text_delta(&mut self, s: &str) {
        self.raw_out(s);
    }

    fn reasoning_delta(&mut self, s: &str) {
        if self.show_reasoning {
            self.raw_out(&self.paint(&format!("{DIM}{ITALIC}"), s));
        }
    }

    fn tool_start(&mut self, call: &ToolCall) {
        self.raw_out(&format!(
            "\n{} {}\n",
            self.paint(DIM, &format!("• {}", call.name)),
            self.paint(DIM, &call.arguments)
        ));
    }

    fn tool_out(&mut self, _name: &str, out: &str) {
        const MAX_LINES: usize = 3;
        let lines: Vec<&str> = out.lines().collect();
        if lines.len() <= MAX_LINES {
            for l in &lines {
                self.raw_out(&format!("  {}\n", self.paint(DIM, l)));
            }
        } else {
            for l in lines.iter().take(MAX_LINES) {
                self.raw_out(&format!("  {}\n", self.paint(DIM, l)));
            }
            self.raw_out(&format!(
                "  {}\n",
                self.paint(DIM, &format!("… (+{} more lines)", lines.len() - MAX_LINES))
            ));
        }
    }

    fn spin_start(&mut self) {
        if !self.spin_enabled || self.spinner.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let handle = std::thread::spawn(move || {
            let mut i = 0usize;
            while !stop_t.load(Ordering::Relaxed) {
                print!("\r{} ", FRAMES[i % FRAMES.len()]);
                let _ = std::io::stdout().flush();
                i += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        self.spinner = Some(Spinner { stop, handle: Some(handle) });
    }

    fn spin_stop(&mut self) {
        self.spinner = None; // Drop clears the line with \r\x1b[K
    }

    fn usage(&mut self, u: &TokenUsage) {
        if u.input == 0 && u.output == 0 {
            return;
        }
        self.raw_out(&format!(
            "\n{}\n",
            self.paint(DIM, &format!("· tokens: in {}, out {}, total {}", u.input, u.output, u.input + u.output))
        ));
    }

    fn info(&mut self, msg: &str) {
        self.raw_out(&format!("{}\n", self.paint(CYAN, msg)));
    }

    fn warn(&mut self, msg: &str) {
        self.raw_out(&format!("{}\n", self.paint(YELLOW, msg)));
    }

    fn error(&mut self, msg: &str) {
        self.raw_out(&format!("{}\n", self.paint(RED, &format!("✗ {msg}"))));
    }

    fn confirm(&mut self, prompt: &str) -> Answer {
        self.raw_out(&format!("{} [y/n/a] (n): ", self.paint(YELLOW, prompt)));
        let mut line = String::new();
        let Ok(n) = std::io::stdin().lock().read_line(&mut line) else {
            return Answer::No;
        };
        if n == 0 {
            return Answer::No;
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => Answer::Yes,
            "a" | "all" => Answer::All,
            _ => Answer::No,
        }
    }

    fn prompt_line(&mut self) -> Option<String> {
        self.raw_out(&format!("{} ", self.paint(BOLD, "›")));
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) => None,
            Ok(_) => Some(line.trim_end_matches(['\n', '\r']).to_string()),
            Err(_) => None,
        }
    }
}
