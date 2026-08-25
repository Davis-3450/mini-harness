# Architecture

A minimalist AI agent harness for very resource-constrained environments
(BusyBox/embedded Linux, ESP32). One concept: a **blocking agentic loop**
(chat → stream → tool-calls → repeat) over two injectable abstractions.

## Principles

1. **Blocking, no async.** Same core code on all 3 platforms; on ESP-IDF it runs in its own FreeRTOS task.
2. **No platform deps in core.** The kernel compiles with plain `std`; HTTP and console are injected via traits.
3. **Hard memory budgets.** Byte-budgeted history, capped buffers, size caps on responses.
4. **TLS optional.** LAN servers (Ollama/llama.cpp/vLLM) don't need it; opt-in feature where possible.
5. **One BusyBox-style binary.** Subcommands, embeddable everywhere.
6. **Name-neutral.** All display strings, dot-dirs and config paths derive from `[package].name`;
   renaming the project touches Cargo.toml only.

## Diagram

```
┌──────────────────────────────────────────────────────┐
│ minai-core                                           │
│                                                      │
│ Console ──► repl ──► agent ──► Provider trait        │
│                        │        ├─ openai_chat       │
│                        │        ├─ openai_responses   │
│                        │        ├─ anthropic          │
│                        │        └─ gemini             │
│                        ▼                              │
│                   tools registry ──► ToolCtx         │
│                        │            (sandbox, http,  │
│                        │             skills, shell)   │
│                   history (byte-budgeted ring)        │
│                   session (save/load JSON)           │
│                   skills (markdown stores)           │
│                                                      │
│ traits: HttpBackend { send(req)->(status, stream) }  │
│         Provider   { build_request, decode_sse }     │
│         Tool       { def, run, side_effects? }       │
│         Screen     { semantic UI events }            │
│         SkillStore { list, load }                    │
└───────────────┬───────────────────┬──────────────────┘
                │                   │
      bins/minai (POSIX)    bins/minai-esp32 (own workspace)
      built-in TCP http (+ureq tls opt)  esp-idf-svc std, EspHttpClient
      stdin/stdout ANSI     UART0 console, WiFi STA, NVS config
      static musl           features: tls, c3|classic, esp-tools
```

## Key decisions

| Decision | Choice | Reason |
|---|---|---|
| Runtime | Blocking | Total portability, single mental model |
| Stream | Incremental SSE line-by-line | ~8KB peak heap, full response never buffered |
| History | Ring buffer by bytes | Bounded, predictable RAM |
| Tool calls | Adapter accumulates deltas, emits complete call | Avoids parsing partial JSON |
| v1 cancellation | Not cancellable mid-stream + strict timeouts | Honest without async; 30s connect / 120s idle-read |
| UI | Codex-style linear ANSI | No repainting TUI: robust over UART and minimal terminals |
| Skills | Markdown-only, dual path (slash + `load_skill` tool) | Zero deps, works without a FS (embedded) |
| ESP32 workspace | Separate from root | Different toolchains (stable vs nightly espidf) |

## Layout

```
crates/minai-core/src/
├── lib.rs            # unified Error, NAME const, re-exports
├── types.rs          # canonical Role, Message, ToolCall, ToolDef, StreamEvent
├── config.rs         # Presets, AuthKind, ApprovalMode, Timeouts, Config
├── history.rs        # byte-budgeted ring buffer, pinned systems
├── http.rs           # HttpRequest/Response + HttpBackend trait + MockBackend
├── http_tcp.rs       # built-in HTTP/1.1 client over TcpStream (chunked SSE)
├── sse.rs            # shared incremental SSE parser
├── providers/
│   ├── mod.rs        # Provider trait, factory by WireProtocol
│   ├── openai_chat.rs
│   ├── openai_responses.rs
│   ├── anthropic.rs
│   └── gemini.rs
├── tools/
│   ├── mod.rs        # Tool trait, Registry, ToolCtx, sandbox helpers
│   ├── core_tools.rs # calc/get_time/echo/rand
│   ├── fs_net.rs     # read_file/write_file/list_dir/http_get/shell_exec
│   └── skill_tool.rs # load_skill
├── skills.rs         # frontmatter parser, EmbeddedStore/FsStore
├── agent.rs          # agentic loop, approvals, retries
├── session.rs        # JSON session save/load
└── ui.rs             # Screen trait + AnsiRenderer (codex look)
```
