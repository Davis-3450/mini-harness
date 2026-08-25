# UI (codex look, linear flow)

## Philosophy

Codex CLI aesthetics **without a repainting TUI**: linear output with ANSI.
Robust over UART (minicom/screen), minimal terminals, and Windows Terminal.

## Render

```
┌─ <app> v0.1.0 ─────────────────────────┐
│ provider zen · model big-pickle        │   ← startup banner, thin box, cyan
│ cwd ~/proj · approval auto             │
└────────────────────────────────────────┘

› list the files and tell me which is biggest    ← input prefix ›

• list_dir {"path":"."}                          ← tool block, dim
  → main.rs  todo.rs  … (+3 more lines)          ← output truncated to 3 lines

The files are…                                   ← model text streaming
⠋                                                ← braille spinner while waiting
· tokens: in 1,200, out 34                       ← per-turn footer, dim

Allow write_file todo.txt? [y/n/a] (n):          ← only side-effect tools, by mode
```

## Semantic events (`trait Screen`)

The core emits events; the renderer decides how to paint them:

```rust
pub trait Screen {
    fn header(&mut self, info: &HeaderInfo);
    fn user_echo(&mut self, text: &str);
    fn text_delta(&mut self, s: &str);
    fn reasoning_delta(&mut self, s: &str);
    fn tool_start(&mut self, call: &ToolCall);
    fn tool_out(&mut self, name: &str, out: &str, truncated_to: usize);
    fn spin_start(&mut self); fn spin_stop(&mut self);
    fn usage(&mut self, u: &TokenUsage);
    fn info(&mut self, msg: &str); fn warn(&mut self, msg: &str); fn error(&mut self, msg: &str);
    fn confirm(&mut self, prompt: &str) -> bool;
}
```

- `AnsiRenderer` (core, portable): used by desktop and ESP32 over UART alike.
  Cyan/dim colors; honors `no_color` (config or `NO_COLOR` env).
- Spinner: secondary thread with braille frames `⠋⠙⠹⠸⠼⠴⠦⠧` every 100ms,
  single-line rewrite with `\r` when finished. Disable with (`spin=false`, default off on serial).
- Reasoning deltas: gray italic, toggle with `/reasoning on|off`.

## Slash commands (no popup, plain listing)

```
/help                     this listing
/set <k> <v>              max_tokens | budget | spin | approval ...
/model <name>             switch model
/provider <preset>        switch provider
/reset                    clear history (keeps system)
/history                  dump current messages + bytes
/save [name]              save session JSON
/load [name]              load session
/tools                    list on/off state
/tools on|off <name>      enable/disable a tool
/skills                   list available skills
/skill <name> [args]      inject a skill ($ARGUMENTS expanded)
/reasoning on|off         show/hide reasoning deltas
/quit                     exit
```

## Cancellation

- Desktop: Ctrl+C during a stream aborts the process (honest v1: no mid-stream cancel).
- Ctrl+C on empty prompt → exits. With text in input → clears the line.
