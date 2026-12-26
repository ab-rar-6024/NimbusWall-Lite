# NimbusWall Lite — Validation & Test Report (`v1.3.0`)

Last updated: 2026-12-26

## Automated & Build Checks (`v1.3.0`)
- `cargo fmt --all -- --check`: **0 diffs**
- `cargo clippy --workspace --all-targets -- -D warnings`: **0 errors, 0 warnings**
- `cargo test --workspace`: **31 passed; 0 failed; 1 ignored**
  - `nw-core`: 28 passed (includes `budget::tests::*` and `motion_pack::tests::*`)
  - `nw-net` unit: 1 passed
  - `nw-net` loopback: 2 passed; 1 ignored (live Supabase opt-in)
- Live Supabase HTTPS E2E (`bbactpwucjzlsjvdtdbm`): **Passed in `2.10s`** (`4/4` cached, zero-byte reuse, offline manifest intact)
- `cargo build --release --workspace`: **`1,092,608 B` (`1,067.0 KB`)**

## Runtime Validation (`v1.3.0`)
- **All 16 `Samurai VS Dragon` variants encoded, `ffprobe`-verified, SHA-256 hashed, and attached** in `%LOCALAPPDATA%\NimbusWallLite\library.json` (original `D:\Wallpaper\Samurai VS Dragon.mp4` untouched).
- **Full `v1.3.0` benchmark matrix completed** (`docs/benchmark_v130_samurai.json`, 17 rows): includes `orig_4k60_h264`, `4k24_hevc`, `1200p30/24/15/12/10/8 HEVC`, `1200p12 H.264/AV1`, `800p15/12/10 HEVC`, `600p10/8 HEVC`, and experimental `.nwp` selective motion (`samurai-glow`).
- **Lifecycle check completed** (`docs/benchmark_v130_lifecycle.json`):
  - `manual_pause`: `0.00%` CPU, `101.76 MB` PrivWS, `0.00%` Dec/VP, `115.04 MB` GpuShared
  - `deep_suspend_10s` (`CMD_TRAY_DEEP_SUSPEND = 1007`): `0.00%` CPU, **`5.84 MB` PrivWS**, `11.76 MB` Cmt, `0.00%` Dec/VP, **`0.0 MB` GpuShared**
  - `stop_10s` (`CMD_TRAY_STOP = 1005`): `0.00%` CPU, **`5.62 MB` PrivWS**, `11.31 MB` Cmt, `0.00%` Dec/VP, **`0.0 MB` GpuShared**
  - `exit` (`CMD_TRAY_EXIT = 1006`): **`0` remaining processes**
- **Visually inspected `1400×900` Per-Monitor-V2 DPI screenshots**: Overview, Performance (`Target: 2% • Max Engine: 0.96%`), and Settings (`Playback & Adaptive GPU Budget` with `1%..Unlimited` pills and 3 toggles) — zero clipping, crisp branding and thumbnails.

## Pending Manual Interactive Checks
- [ ] Uninterrupted 10-minute active un-obscured Samurai desktop soak (prior `v1.2.1` 10-min run had `0/20` active samples due to a foreground window triggering Deep Suspend)
- [ ] Visual side-by-side quality comparison (`Auto Efficiency` `1200p24 HEVC` vs `1200p8/10 HEVC` vs `4K60 H.264` vs `.nwp` selective motion)
- [ ] Task Manager screenshot during unobstructed active playback
- [ ] Desktop icon drag, `Win+L` lock/unlock, sleep/resume, Explorer restart, reboot auto-start, DC battery discharge test, and hybrid-dGPU/multi-monitor testing
