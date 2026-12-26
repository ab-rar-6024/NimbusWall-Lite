# AGENTS.md — NimbusWall Lite Developer Instructions

## Project Goal
Native Windows live wallpaper application in Rust (`windows-rs`, Win32 UI, Media Foundation, Direct3D 11, DXGI). Zero Electron/WebView2/React/Node/Python runtime. Personal-use, ₹0 budget, minimal CPU/RAM/GPU/battery/network footprint.

## Workspace Crates
- `crates/nw-core`: OS-agnostic domain logic (config, manifest, cache, library, power state machine, playback state machine, logging, safe paths). Keep free of Win32/network dependencies so `cargo test -p nw-core` is fast everywhere.
- `crates/nw-win32`: Native Windows API layer (COM/MF guards, `Progman`/`WorkerW` desktop integration, DXGI 1.6 GPU selection, runtime codec detection, `IMFMediaEngine` player, power/session notifications, metrics, autostart, single-instance mutex).
- `crates/nw-net`: HTTPS-only catalogue fetcher and cancellable streaming downloader with size caps and SHA-256 verification.
- `crates/nw-app`: Executable `NimbusWallLite.exe` combining system tray, dark charcoal + aurora green native Win32 UI, controller, and message loop.

## Coding & Safety Rules
1. Keep dependencies minimal; prefer std and Win32 APIs.
2. Document safety invariants above every `unsafe` block.
3. Never disable TLS verification, never include privileged credentials/keys, never execute downloaded files.
4. Never load full video files into RAM or store decoded frames in large CPU buffers.
5. Never copy GPL source code (e.g., Lively Wallpaper) into this repository.
6. Run `cargo fmt --check`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`, and `cargo build --release` when modifying Rust code on a host with the toolchain installed.
7. Never falsify benchmarks or mark unexecuted tests as passed.
8. Keep `docs/DEVELOPMENT_STATUS.md` and `docs/TEST_REPORT.md` truthful and up to date.
