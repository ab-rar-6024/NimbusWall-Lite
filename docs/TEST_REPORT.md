# NimbusWall Lite — Validation & Test Report (`v1.4.2`)

Last updated: 2026-12-26

## Automated & Build Checks (`v1.4.2`)
- `cargo fmt --all -- --check`: **0 diffs**
- `cargo clippy --workspace --all-targets -- -D warnings`: **0 errors, 0 warnings**
- `cargo test --workspace`: **35 passed; 0 failed; 1 ignored**
  - `nw-core`: 32 passed
  - `nw-net` unit: 1 passed
  - `nw-net` loopback: 2 passed; 1 ignored (live Supabase opt-in)
- Live Supabase HTTPS E2E (`bbactpwucjzlsjvdtdbm`): **Passed in `3.74s`** (`4/4` cached, zero-byte reuse, offline manifest)
- `cargo build --release --workspace`: **`1,178,112 B` (`1,150.5 KB`)**
- Release artifacts (`dist\v1.4.2\`):
  - `NimbusWallLite.exe` (`1,178,112 B`, SHA-256 `4333dc5189655360db6d19933484ec11243dfd1fd16731a031484d593044cd69`)
  - `NimbusWallLite-1.4.2-windows-x64-portable.zip` (`503,613 B`, SHA-256 `b15d0326133f8e5cee282c6d499d2572eeda23bb81235399eda6a3435d2e5e41`)
  - `NimbusWallLite-1.4.2-setup-x64.exe` (`464,402 B`, SHA-256 `744762c687c483ba2b97d19a9f47f3e73a9ea83b1f1d907f9ec5827aec52b5e0`)

## `v1.4.2` `DirectComposition` Original `4K60 H.264` Validation
Full details in [v142_VALIDATION_REPORT.md](v142_VALIDATION_REPORT.md).
- **15-Minute Uninterrupted AC Soak** ([soak_15min_v142_final_dcomp.json](soak_15min_v142_final_dcomp.json)):
  - `PowerOnline=True` (`74% → 86%`), **`903s`** active playback, **`36` loops**, **`52,771` frames**, **`cum_d = 0` (`0.00%` MF-reported drop)**.
  - CPU avg **`2.09%`** (med `1.88%`), VideoDec avg **`24.04%`**, VideoProc avg **`26.99%`**, GPU 3D avg **`0.01%`**, SysGpuMax avg **`31.25%`**.
  - Memory plateau (`t=510–900s`): **`506.4 MB` GpuSh**, **`289.6–295.3 MB` PrivCmt**; `Thr 23–49`, `Hdl 915–969`.
  - `FinalStop5s`: **`CPU 0.00%`, `PrivWS 8.00 MB`, `PrivCmt 31.52 MB`, `GpuSh 0.00 MB`, `Thr 13`, `Hdl 677`**; **`ExitRemaining = 0`**.
- **20× Pause/Resume + 20× Play/Stop Cycles** ([cycles_v142_dcomp.json](cycles_v142_dcomp.json)):
  - Every pause dropped `Dec/VP` to `0.00%`; every Stop dropped `GpuSh` to `0.00 MB`; cycle #21 resume latency `456 ms`.
  - `FinalStop5s`: **`PrivWS 16.10 MB`, `Cmt 23.64 MB`, `GpuSh 0.00 MB`, `Dec/VP 0.00%`, `Thr 13`, `Hdl 688`**; **`ExitRemaining = 0`**.
- **Controlled Unplugged Battery Comparison** ([benchmark_v142_controlled_battery.json](benchmark_v142_controlled_battery.json)):
  - `DirectComposition`: **`9.32 W`** (`+2.15 W` vs `7.17 W` idle), `1.88%` CPU, `25.75%` VideoDec, `27.88%` VideoProc, `33.38%` SysGpuMax, **`58.85 FPS`**, `0.00%` dropped.
  - Continuous `.wpl` Windows Media Player: **`13.78 W`** (`+6.61 W`), `3.38%` CPU, `30.00%` VideoDec, `48.00%` VideoProc, `52.62%` SysGpuMax.
  - `Native HWND`: `11.18 W` (`+4.01 W`), `1.88%` CPU, `39.25%` VideoDec, `45.38%` VideoProc, `58.58 FPS`, `0.00%` dropped.
  - `FrameServer`: `10.58 W` (`+3.41 W`), `2.62%` CPU, `43.88%` VideoDec, `45.12%` VideoProc, `57.30 FPS`, `1.92%` dropped.

## Pending Manual / External Checks
- Independent physical display scanout check via `PresentMon` / ETW (not executed).
- Interactive desktop lifecycle checks: desktop icon drag/click, `Win+L` lock/unlock, sleep/resume, Explorer restart recovery, reboot auto-start, monitor hotplug, hybrid-dGPU/multi-monitor systems.
- Replacing installed stable **`v1.3.1`** (`C:\Users\samoh\AppData\Local\Programs\NimbusWallLite\NimbusWallLite.exe`) with `v1.4.2` awaits explicit user approval.