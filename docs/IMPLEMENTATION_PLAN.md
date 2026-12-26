# NimbusWall Lite — Implementation Plan

## Phases

| Phase | Scope | Status |
| --- | --- | --- |
| Phase 0 | Environment inspection, Microsoft/shell/codec research, architecture & docs | Complete |
| Phase 1 | Cargo workspace, `nw-core` (config, manifest, cache, library, power, playback, logging, paths), `nw-win32` desktop integration | In progress |
| Phase 2 | `nw-win32` GPU adapter selection, runtime codec detection, `IMFMediaEngine` + D3D11 + DXGI playback engine | Pending |
| Phase 3 | `nw-app` single-instance guard, system tray, dark charcoal + aurora green native Win32 UI | Pending |
| Phase 4 | `nw-net` HTTPS catalogue client, resumable cancellable downloader, LRU disk cache integration | Pending |
| Phase 5 | Event-driven power/session notifications, fullscreen/game heuristic, performance modes, real resource monitoring | Pending |
| Phase 6 | Unit/integration tests, scripts (`generate_wallpaper.ps1`, `optimize_video.ps1`, `benchmark.ps1`), optimization pass | Pending |
| Phase 7 | Release packaging (`package.ps1`, `installer.nsi`), GitHub Actions CI, full docs (`CLOUD_SETUP.md`, `PERFORMANCE.md`, `TROUBLESHOOTING.md`, `TEST_REPORT.md`, `README.md`) | Pending |

## Verification Strategy

- **Automated (Rust)**: unit tests across `nw-core` (config recovery, manifest validation, variant selection, SHA-256, LRU eviction, cache corruption recovery, playback/power state machines, path sanitization) and `nw-net` (URL policy, cancellation tokens, size caps).
- **Build tooling**: `cargo fmt --check`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`, `cargo build --release`.
- **Host constraint**: `rustc`/`cargo` and VS C++ Build Tools are not currently installed on this machine. We will flag this clearly and provide both exact installation steps and a ready-to-run GitHub Actions Windows workflow.
- **Manual Windows validation**: Checklist in `docs/TEST_REPORT.md` distinguishing automated, manual, and environment-blocked checks.
