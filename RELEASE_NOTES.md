# NimbusWall Lite — Release Notes

## `v1.4.2` — Original Fidelity & DirectComposition Final Release (`2026-12-26`)

- **`DirectComposition` Default Backend (`DirectComp → Native HWND → FrameServer`)**:
  - Original Fidelity (`PerformanceMode::OriginalFidelity`) is now the default mode, playing the exact original file with zero automatic resolution/FPS reduction or transcoding while keeping automatic desktop-occlusion pause/deep-suspend and Stop/Exit cleanup intact.
  - Added selectable rendering backends (`--backend dcomp|hwnd|frameserver|onevpl|sourcereader`) with graceful runtime fallback.
  - On `Samurai VS Dragon` (`4K60 H.264`, unplugged controlled benchmark), **`DirectComposition`** beats continuous looping Windows Media Player across power (**`9.32 W` vs `13.78 W`, `-32.4%`**), CPU (**`1.88%` vs `3.38%`**), Video Decode (**`25.75%` vs `30.00%`**), Video Processing (**`27.88%` vs `48.00%`**), and System GPU Max (**`33.38%` vs `52.62%`**) with `0.00%` dropped frames.
- **Accurate Cumulative Telemetry & UI Labels**:
  - Reconciled `IMFMediaEngineEx::GetStatistics` loop-boundary resets via cumulative delta tracking (`cum_r`, `cum_d`, `loops`, `resets`, `recreations`).
  - Clarified `max_poll_gap_ms` (renamed from `max_gap_ms`) as the `1,500 ms` `TIMER_POWER_POLL` interval rather than a playback stall.
  - Updated UI to `v1.4.2 • Native` and relabeled FPS as `RENDERED FPS` (MF presenter submissions), clearly distinguishing it from physical scanout FPS.
- **Intel `oneVPL` & `IMFSourceReader` Probes**:
  - Added zero-redistribution dynamic `libvpl.dll` probe (`VPL 2.15.0.0`, live HW session `IMPL=0x302`; delegates playback to `Native HWND`).
  - Added pure `MFVideoFormat_NV12` `IMFSourceReader` probe confirming the `4K60 H.264` hardware decode floor (`34.89%` VideoDec / `240.02 MB` GpuSh).
- **Verified**:
  - `cargo fmt --all -- --check`: **0 diffs**; `cargo clippy --workspace --all-targets -- -D warnings`: **0 warnings**; `cargo test --workspace`: **35 passed; 0 failed; 1 ignored**; live Supabase HTTPS E2E: **passed (`3.74s`)**.
  - **15-min uninterrupted AC soak (`903s`, `36` loops, `52,771` frames, `cum_d=0`)**: CPU avg `2.09%`, VideoDec avg `24.04%`, VideoProc avg `26.99%`, GPU 3D avg `0.01%`, flat plateau `506.4 MB` GpuSh / `289.6–295.3 MB` Cmt (`t=510–900s`), `FinalStop5s`: `8.00 MB` PrivWS / `0.00 MB` GpuSh, `ExitRemaining=0`.
  - **20× Pause/Resume + 20× Play/Stop cycles**: Every pause hit `Dec/VP = 0%`; every Stop hit `GpuSh = 0.00 MB`; `FinalStop5s`: `16.10 MB` PrivWS / `23.64 MB` Cmt / `0.00 MB` GpuSh; `ExitRemaining=0`.
  - Release artifacts (`dist\v1.4.2\`): `NimbusWallLite.exe` (`1,178,112 B`), portable ZIP (`503,613 B`), NSIS installer (`464,475 B`). Installed stable `v1.3.1` preserved untouched awaiting user approval.

## `v1.3.1` — Universal Optimization, Strict Global GPU Budget & Metadata Fix (`2026-12-26`)

- **Fixed GPU Budget Enforcement Across All Modes**:
  - `active_local_variants_sorted()` now includes the original file (`entry.path`) so `Ultra` mode and unoptimized originals actually step down under the global `2%` budget.
  - Switched variant cost ranking to codec-weighted `estimated_cost_score()` (`HEVC = 1.0`, `AV1 = 1.1`, `VP9 = 1.25`, `H.264 = 1.55`) so `1920×1200@8 HEVC` is never ranked heavier than `1280×800@15 H.264`.
  - Unavailable PDH counters now stay `Measuring` instead of falsely displaying `Within budget`; switching wallpapers resets rolling telemetry without altering the global target; background budget polling runs every `~6s` with the Settings window closed.
- **Fixed Variant Metadata Mismatch**:
  - Separated `preferred_variant_label` from `active_variant_label`, binding `active_variant_label` strictly to `saved_source_path` (`play_video_file` sets it *before* probing metadata).
  - Added compact GPU Budget proxy indicator row to Overview (`Target`, `Max Engine (proxy)`, `Mode`, `Preferred`, `Status`, diagnostic reason).
- **Universal Wallpaper Optimization**:
  - Added fast SHA-256 `source_fingerprint` (size + head/tail 1 MB) and `auto_discover_variants()` on import, drag-drop, apply, restore, and mode switch.
- **Fixed `power.rs` Occlusion Override**: `AutoEfficiency`, `Eco`, and `UltraEco` now respect unchecked occlusion toggles while keeping automatic suspension enabled by default.
- **UI Resource Release**: Explicit `thumb_cache.clear()` and `d2d = None` in `WM_DESTROY`.
- **Verified**: `cargo fmt` 0 diffs, `cargo clippy -- -D warnings` 0 warnings, `cargo test` **35 passed; 0 failed; 1 ignored**, live Supabase E2E **passed in `1.93s`**, `1,123,328 B` (`1,097.0 KB`) executable.

## `v1.3.0` — ZeroLoad Engine, Adaptive GPU Budget & Selective Motion (`2026-12-26`)

- **Adaptive GPU Budget Controller (`nw-core/src/budget.rs`)**:
  - Configurable targets: `1%`, `2%` (default), `3%`, `5%`, `10%`, `Unlimited`.
  - Tracks **max single GPU engine utilization** (never summing unrelated GPU engines).
  - Rolling 8-sample window, 3-sample warmup, hysteresis (`+10%` / `65%`), cooldowns (`15s` down / `45s` up), gradual variant step-down, controlled recovery, and optional static fallback.
  - Low-frequency background enforcement (`~9s`) while playing with an active budget, releasing PDH handles cleanly when paused/stopped/Unlimited.
- **1:1 Zero-Crop Rendering Fast Path & Low-FPS Timer Clamp**:
  - `MediaEnginePlayer::tick_render()` passes `psrc = None` when decoded resolution matches swap-chain dimensions (`1920×1200`), skipping subpixel scaling/filtering.
  - Lowered FPS poll floors from `12–15 FPS` to `6 FPS` and raised `tick_interval_ms` clamp to `120 ms` so `8 FPS` and `10 FPS` variants genuinely poll gently.
- **16 Pre-Encoded Real-World `Samurai VS Dragon` Variants** (original untouched):
  - Added `960×600@8/10`, `1280×800@10/12`, `1920×1200@8/10/12` HEVC, plus `1920×1200@12` H.264 & AV1.
  - **`1920×1200 @ 8 FPS` HEVC**: `1.00%` Video Decode, `1.86%` Video Processing, `0.00%` 3D, `0.29%` CPU.
  - **`1920×1200 @ 10 FPS` HEVC**: `1.86%` Video Decode, `2.00%` Video Processing, `0.00%` 3D, `0.29%` CPU.
  - **`960×600 @ 8 FPS` HEVC**: `0.86%` Video Decode, `2.00%` Video Processing, `0.00%` 3D, `0.00%` CPU.
- **Experimental Selective Motion (`.nwp`) Format & Renderer**:
  - Safe JSON manifest validator (`nw-core/src/motion_pack.rs`) rejecting path traversal, scripts, and oversized assets.
  - Lightweight zero-dependency software Direct2D renderer (`nw-app/src/motion.rs`, `--motion-pack <dir>`).
  - Measured on `samurai-glow` (`12 FPS`): **`14.46 MB` PrivWS, `0.00%` Video Decode, `0.00%` Video Processing, `1.71%` 3D, `0.0 MB` Shared GPU Memory**. Kept experimental/opt-in (does not replace real video playback).
- **Updated External Optimizer**: Extended `tools/cloud_optimizer/optimize.py` with `960×600@8/10`, `1280×800@10/12`, and `1920×1200@8/10/12` presets.
- **UI**: Added GPU Budget target pills (`1%..Unlimited`), live budget status badge, and 3 policy toggles on Settings, plus budget status & max-engine summary on Performance.
- **Verified**: `cargo fmt` 0 diffs, `cargo clippy -- -D warnings` 0 warnings, `cargo test` **31 passed; 0 failed; 1 ignored**, live Supabase HTTPS E2E passed (`2.10s`), `1,092,608 B` (`1,067.0 KB`) executable.

## `v1.2.1` — Local Optimized Variants & Auto Efficiency Fix (`2026-12-26`)
- Attached 7 pre-encoded `Samurai VS Dragon` variants under one library entry with automatic mode switching.
- Reduced `Auto Efficiency` Video Decode by `-90.4%` (`39.20%` → `3.78%`) and `Ultra Eco` by `-96.6%` (`1.32%`).

## `v1.2.0` — Native MF Metadata Prober, Shell Thumbnails & Colab Optimizer (`2026-12-26`)
- Added native `IMFSourceReader` codec/FPS/resolution prober, `IShellItemImageFactory` thumbnails, and `tools/cloud_optimizer/` Google Colab workflow.

## `v1.1.0` — Modern Direct2D/DirectWrite UI & Stop Lifecycle Fix (`2026-12-26`)
- Complete native dark charcoal + aurora green Win32/Direct2D/DirectWrite redesign, explicit playback state machine, and clean Stop restoring original desktop wallpaper.

## `v1.0.0` — Branding, Desktop Shortcut & Live Supabase Release (`2026-12-26`)
- Embedded multi-res app icon, single-instance `--show`/`--minimized` IPC, OneDrive-aware Desktop shortcut, verified Supabase HTTPS caching, 10-min soak tests.
