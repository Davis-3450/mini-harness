default:
    @just --list

test:
    cargo test

run *args:
    cargo run -q -p minai -- {{args}}

build:
    cargo build --release -p minai

build-tls:
    cargo build --release -p minai --features tls

# static BusyBox binary (requires WSL2/Linux with musl-tools)
build-musl:
    wsl -e bash -lc 'source ~/.cargo/env && cd $(wslpath "{{justfile_directory()}}") && CARGO_TARGET_DIR=target-musl cargo build --release -p minai --target x86_64-unknown-linux-musl'

size:
    @powershell -c "[math]::Round((Get-Item target/release/minai.exe).Length/1KB)"

size-musl:
    @wsl -e bash -lc 'stat -c "%s bytes" target-musl/x86_64-unknown-linux-musl/release/minai'

# firmware ESP32 (requiere espup + ldproxy + cargo-espflash)
flash-esp:
    cd bins/minai-esp32 && cargo espflash flash --release --monitor
