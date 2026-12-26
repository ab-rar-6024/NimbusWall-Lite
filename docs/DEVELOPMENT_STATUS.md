# NimbusWall Lite — Development Status

- **Installed & Current Release:** **`v1.4.2`** (`C:\Users\samoh\AppData\Local\Programs\NimbusWallLite\NimbusWallLite.exe`, `1,178,112 B`, SHA-256 `4333dc5189655360db6d19933484ec11243dfd1fd16731a031484d593044cd69`)
- **Last Updated:** 2026-12-26
- **Automated Tests:** **35 passed; 0 failed; 1 ignored** (+ live Supabase HTTPS E2E **passed in `3.74s`**)
- **Clippy (`-D warnings`) / `rustfmt`:** **0 warnings, 0 diffs**
- **Prior Releases Preserved:** `v0.1.0` through `v1.4.2-rc.1` (all under `dist\`, plus `dist\rollback-v1.3.1-backup\`)

## Completed in `v1.4.2`
- Set **`Original Fidelity`** as the default performance mode (`performance_mode = "original_fidelity"`, zero automatic resolution/FPS reduction, advisory GPU budget).
- Diagnosed and fixed black wallpaper rendering on Windows 11 Build `26300`: live `PrintWindow(Progman)` captures proved `DirectComposition` rendered `0/156` pitch-black pixels under `Progman` child `WS_EX_LAYERED`, while **`Native HWND (MF)`** rendered **`156/156` full-color `4K60` pixels** behind desktop icons. Switched default backend to **`Native HWND (MF)`** (`HwndRender → FrameServer` fallback; `--backend dcomp` kept opt-in).
- Implemented cumulative loop/reset telemetry (`[loop]`, `[stats]`, monotonic `elapsed_ms`, `rate`, `avg_fps`, `drop_pct`, `max_poll_gap_ms`).
- Updated UI labels (`v1.4.2 • Native`, `RENDERED FPS`, active backend name, GPU Budget proxy row, `Original Fidelity` note).
- Verified controlled battery benchmark, 20× Pause/Resume + 20× Play/Stop cycles, uninterrupted 15-min AC soak (`36` loops, `52,771` frames, `cum_d=0`), single-instance `--show`, deferred startup, manual pause, Deep Suspend (`0.00 MB` GpuSh), Stop (`0.00 MB` GpuSh), Exit (`0` procs), and live Supabase catalog (`HTTP 200`, `4` wallpapers).
- Installed **`v1.4.2`** over `v1.3.1` with rollback backup preserved in `dist\rollback-v1.3.1-backup\`.

## Pending / External
- Independent physical display scanout verification via `PresentMon`/ETW (not executed).
- Interactive OS checks: desktop icon drag/click, `Win+L`, Explorer restart recovery, reboot auto-start, monitor hotplug.