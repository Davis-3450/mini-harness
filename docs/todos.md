# Todos

Living checklist. States: `[ ]` pending · `[~]` in progress · `[x]` done.

## 1. Scaffold + base ✅
- [x] root virtual workspace (core + bins/minai), ESP32 separate workspace
- [x] `types.rs` canonical (Role/Message/ToolCall/ToolDef/StreamEvent) + tests
- [x] `config.rs` presets openai/zen/go/ollama/anthropic/gemini/custom + ApprovalMode + tests
- [x] `history.rs` byte-budgeted ring buffer, pinned system + tests
- [x] `/docs` complete

## 2. SSE + Provider trait ✅
- [x] `http.rs`: HttpRequest/Response + HttpBackend trait + MockBackend (tests)
- [x] `sse.rs`: incremental line-by-line parser, 8KB cap, tests with aggressive chunk splits
- [x] `providers/mod.rs`: Provider trait { build_request, decode_payload } + factory by WireProtocol
- [x] real SSE fixtures per provider (`tests/fixtures*.rs`)

## 3. openai_chat end-to-end ✅
- [x] full request encode (messages/tools/stream)
- [x] delta decode: content, accumulated tool_calls, usage; OpenAI **and** Zen error envelopes
- [x] `http_tcp.rs`: built-in HTTP/1.1 client over TcpStream with streaming chunked decoding,
      connect/idle-read timeouts, multi-address connect (IPv4+IPv6)
- [x] std TcpListener mock server → verified streaming round-trip (deterministic gate)

## 4. Agent + core tools + skills + codex UI ✅
- [x] `agent.rs`: stream→tool_calls→execute→repeat loop; 429/5xx retries with retry backoff (2 tries); connect/idle timeouts
- [x] `tools/mod.rs`: Tool trait, Registry, ToolCtx, canonicalize+prefix sandbox
- [x] `core_tools.rs`: calc (own parser + tests), get_time (no chrono), echo, rand
- [x] `fs_net.rs`: read_file/write_file/list_dir/http_get (256KB cap), shell_exec gated
- [x] `skill_tool.rs`: load_skill
- [x] `skills.rs`: frontmatter parser + Embedded/Fs stores + tests
- [x] `ui.rs`: Screen trait + AnsiRenderer (box banner, dim • tools, braille spinner on side thread,
      token footer, inline y/n/a confirm)
- [x] REPL slash commands: /help /set /model /provider /reset /history /save /load /tools /skills /skill /reasoning /quit

## 5. bins/minai complete ✅
- [x] scheme router: http→TcpBackend (default, real timeouts), https→ureq behind feature flag
- [x] argh CLI: --provider --model --api-key --base-url --wire --approval --allow-shell --no-color --no-spin --budget
- [x] config file user dir (%APPDATA%|XDG) + project override (.dir/config.json), precedence flags>project>user>preset
- [x] `session.rs` JSON save/load
- [x] static musl build verified: **741KB statically linked** (<1MB budget ✓)
- [x] Windows release: 446KB without tls / 752KB with tls
- [x] **live smoke test against Ollama**: qwen3.5 calc tool-calling end-to-end OK

## 6. anthropic + gemini adapters ✅
- [x] anthropic: top-level system, consecutive-turn merging, accumulated input_json_delta,
      thinking_delta→Reasoning, message_start/delta usage, tool_use blocks
- [x] gemini: alt=sse, functionCall complete args, functionResponse as user part,
      systemInstruction, x-goog-api-key, finishReason→Done
- [x] fixtures + unit tests for both

## 7. openai_responses adapter ✅
- [x] POST /responses, instructions/input items, response.* events (output_text.delta,
      reasoning_text.delta, output_item.added, function_call_arguments.delta/done)
- [x] function_call_output mapping; pending dedupe on response.completed
- [x] GPT-5.x via zen (--wire openai_responses); already-full URL respected
- [x] fixtures + tests

## 8. bins/minai-esp32 — SCAFFOLD COMPLETE, flashing pending hardware/toolchain
- [x] own workspace (standalone Cargo.toml, nightly rust-toolchain, .cargo/config c3|classic features)
- [x] sdkconfig.defaults (BT off, ERROR logs, size opt, 16KB main stack, custom partitions)
- [x] partitions.csv (3MB app + storage)
- [x] main.rs: NVS config → blocking WiFi STA → UART REPL via native stdio
- [x] http.rs: EspHttpAdapter → HttpBackend
- [ ] install espup + ldproxy + cargo-espflash (multi-GB, needs chip decision)
- [ ] build for riscv32imc-esp-espidf and adjust APIs if esp-idf-svc version drift
- [ ] flash + test on real hardware
- [ ] esp tools: gpio_read/write, adc_read, heap_stats, wifi_info, nvs_get/set

## 9. Polish ✅ (partial)
- [x] README quickstart per platform
- [x] justfile (test/run/build/build-tls/build-musl/size/flash-esp)
- [x] size verified: musl 741KB <1MB ✓ · ESP32 app <2MB pending a real build
- [ ] optional live smoke MINAI_LIVE=1 against Anthropic/Gemini/Zen (needs keys)
