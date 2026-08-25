# Targets & builds

## Matrix

| Target | Command | Result |
|---|---|---|
| Desktop dev | `cargo run -p minai -- hello` | fast debug (Windows/WSL/Linux/macOS) |
| Linux BusyBox | `cargo build -p minai --release --target x86_64-unknown-linux-musl` | static, ~<1MB without tls |
| ESP32-C3 | `cd bins/minai-esp32 && cargo espflash flash --release` | nightly upstream firmware |
| ESP32 classic | same with `--features classic` | requires `espup` (xtensa fork) |

## Size budget (verified at milestone 9)

| Artifact | Budget |
|---|---|
| `minai` musl without tls | **< 1 MB** (actual: 741KB) |
| `minai` musl with tls | < 2 MB |
| ESP32 app partition | **< 2 MB** |

Verification: `cargo bloat --release` (POSIX), `idf_size.py` (ESP32).

## Linux musl from Windows

Requires WSL2 or Docker (cross-compiling from a Windows host is not trivial):

```bash
# WSL2
rustup target add x86_64-unknown-linux-musl
sudo apt-get install build-essential musl-tools
cargo build -p minai --release --target x86_64-unknown-linux-musl
```

The binary is 100% static: runs on any Linux kernel with busybox init.

## ESP32

### Toolchains

- **C3/C6 (RISC-V)**: upstream Rust nightly + espidf targets via espup. No forks.
- **Classic (Xtensa)**: esp-rs fork via `espup install`. Keep the version pinned.

```bash
espup install                        # installs toolchain + targets
cargo install cargo-espflash ldproxy
```

### Standalone workspace

`bins/minai-esp32/` is its **own workspace** (different toolchain from the root).
Core is consumed as a path dependency `../../crates/minai-core`.

### Critical sdkconfig

- BT off (−200KB+)
- Log level ERROR
- mbedTLS only if the `tls` feature is on
- Main task stack ≥ 16KB (JSON allocs)
- PSRAM recommended on classic for long sessions

### Memory (C3, ~400KB heap after WiFi)

| Consumer | Peak |
|---|---|
| TLS handshake | ~45KB |
| SSE buffer + parsing | ~8KB |
| Default history | 16KB (configurable `/set budget`) |
| Response cap | 256KB |

Without TLS (LAN) there's plenty of headroom; with TLS it's tight but viable.
The `heap_stats` tool ships for live diagnostics.

## v1 Timeouts

- connect: 30s
- idle-read during stream: 120s
- No mid-stream cancellation (honest blocking design).
