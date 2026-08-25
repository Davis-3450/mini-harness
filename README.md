# A minimalist AI agent harness for constrained environments

Runs on **BusyBox/embedded Linux and ESP32**. One binary, no async, Codex-CLI-style terminal UI.

```
┌─ <app> v0.1.0 ─────────────────────┐
│ provider ollama · model qwen3.5    │
│ cwd ~/proj · approval auto         │
└────────────────────────────────────┘
› use the calc tool for (123*4)+7
• calc {"expr":"(123*4)+7"}
  499
· tokens: in 210, out 12
```

## Features

- **Multi-provider**: `openai`, **zen**, **go**, `ollama`, `anthropic`, `gemini`, `custom` — chat completions,
  Responses API (GPT-5.x via Zen/Go), native Messages API and generateContent.
- **Built-in tools**: `calc` `get_time` `echo` `rand` + file sandbox (`read_file`/`write_file`/`list_dir`),
  `http_get`, and `shell_exec` (opt-in). On ESP32: GPIO/NVS/heap.
- **Skills** with progressive disclosure: markdown + frontmatter, `/skill name args` or the `load_skill` tool.
- **Codex-style approval modes**: `read-only | auto | full`.
- **Sessions** `/save` `/load`; byte-budgeted history.
- **Size budget**: static musl binary **~740KB** without TLS; TLS is an opt-in feature.

## Quick start (desktop)

```bash
# against local Ollama (no TLS, no key)
cargo run -p minai -- -p ollama -m qwen3.5:0.8b

# one-shot
cargo run -p minai -- -p ollama "what day is it today?" --no-spin

# OpenCode Zen (free models)
export OPENCODE_API_KEY=sk-...
cargo run -p minai -- -p zen -m big-pickle

#TODO: add opencode go

# GPT-5.x via Zen → Responses API
cargo run -p minai -- -p zen -m gpt-5.4 --wire openai_responses --features tls

# Anthropic / Gemini
ANTHROPIC_API_KEY=... cargo run -p minai -- -p anthropic
GEMINI_API_KEY=...     cargo run -p minai -- -p gemini
```

REPL: type text to chat; `/help` lists commands; `/quit` exits.
Persistent config at `~/.config/<name>/config.json` (or `%APPDATA%`) with per-project override in `.<name>/config.json`.
The `<name>` directory and all display names derive from `[package].name` — renaming the project
means editing Cargo.toml only.

## Static BusyBox binary

```bash
just build-musl          # WSL2/Linux with rustup + musl-tools
file target-musl/x86_64-unknown-linux-musl/release/minai
# statically linked, ~740KB
```

## ESP32

See `docs/targets.md`. Summary:

```bash
cargo install espflash ldproxy
espup install            # esp-rs toolchain (nightly; fork needed for Xtensa)

cd bins/minai-esp32
just flash-esp           # from repo root
```

Status: complete scaffold (standalone workspace, tuned sdkconfig, WiFi+NVS+UART+HTTP adapter).
Building requires `espup` plus real hardware; not yet verified on device.

## Structure

```
crates/minai-core   # portable core: providers, tools, skills, agent, UI
bins/minai          # POSIX CLI (desktop + static musl); TLS opt-in
bins/minai-esp32    # ESP-IDF firmware (own workspace, nightly)
docs/               # architecture, providers, tools, UI, targets, skills, todos
```

## Tests

```bash
just test    # 59 tests: unit + integration (real HTTP mock server) + SSE fixtures per provider
```

Live smoke test verified against Ollama (full end-to-end tool-calling).
