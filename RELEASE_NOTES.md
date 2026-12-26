# NimbusWall Lite — Release Notes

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
