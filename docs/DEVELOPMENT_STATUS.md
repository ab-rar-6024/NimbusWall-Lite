# NimbusWall Lite — Development Status

- **Current Version:** **`v1.3.0`** (ZeroLoad Engine, Adaptive GPU Budget & Experimental `.nwp` Selective Motion)
- **Last Updated:** 2026-12-26
- **Binary Size:** `1,092,608 B` (`1,067.0 KB`)
- **Automated Tests:** **31 passed; 0 failed; 1 ignored** (+ live Supabase HTTPS E2E **passed in `2.10s`**)
- **Clippy (`-D warnings`) / `rustfmt`:** **0 warnings, 0 diffs**
- **Prior Releases Preserved:** `v0.1.0`, `v0.2.0`, `v1.0.0-rc.1`, `v1.0.0`, `v1.1.0`, `v1.2.0`, `v1.2.1` (all under `dist\`)

## Completed in `v1.3.0`
- Adaptive GPU Budget Controller (`1%`, `2%` default, `3%`, `5%`, `10%`, `Unlimited`) with rolling average, hysteresis, cooldowns, recovery, and low-frequency background polling.
- `1:1` zero-crop fast path (`psrc = None`) and `120 ms` low-FPS timer clamp.
- 16 real-world `Samurai VS Dragon` variants generated, verified, and benchmarked (`≤ 2%` GPU achieved at `1920×1200@8/10 HEVC`, `1280×800@10 HEVC`, `960×600@8/10 HEVC`).
- Experimental `.nwp` selective motion manifest validator + software Direct2D renderer benchmarked (`14.46 MB` PrivWS, `0%` VideoDec/VideoProc, `1.71%` 3D).
- Extended `tools/cloud_optimizer/optimize.py` with `v1.3.0` ultra-low-resource presets.
- Clean `v1.3.0` UI screenshots verified (`Overview`, `Performance`, `Settings`).

## Pending
- Interactive manual OS checks listed in [TEST_REPORT.md](TEST_REPORT.md).
- Uninterrupted 10-min un-obscured active Samurai playback soak (requires leaving desktop clear of maximized windows).
