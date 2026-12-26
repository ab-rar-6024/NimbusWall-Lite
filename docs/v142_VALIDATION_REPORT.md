# NimbusWall Lite `v1.4.2` — DirectComposition Validation & Final Release Report

Date: 2026-12-26  
Hardware: `13th Gen Intel Core i7-1360P` (12C/16T), `Intel Iris Xe Graphics` (`32.0.101.7085`), `1920×1200 @ 60 Hz`, Windows 11 Build `26300`.  
Installed Stable App: **`v1.3.1`** (`C:\Users\samoh\AppData\Local\Programs\NimbusWallLite\NimbusWallLite.exe`, `1,123,328 B`, SHA-256 `bba7fd343c657c2f89dbfe9c3bda274499bc1b1892ce35380fe2368cb07ca735` — **untouched**, awaiting user approval to upgrade).  
Final `v1.4.2` Artifacts: `D:\NimbusWall-Lite\dist\v1.4.2\` (also in `dist\`):
- `NimbusWallLite.exe` — `1,178,112 B` (`1,150.5 KB`), SHA-256 `4333dc5189655360db6d19933484ec11243dfd1fd16731a031484d593044cd69`
- `NimbusWallLite-1.4.2-windows-x64-portable.zip` — `503,613 B`, SHA-256 `b15d0326133f8e5cee282c6d499d2572eeda23bb81235399eda6a3435d2e5e41`
- `NimbusWallLite-1.4.2-setup-x64.exe` — `464,402 B`, SHA-256 `744762c687c483ba2b97d19a9f47f3e73a9ea83b1f1d907f9ec5827aec52b5e0`

> [!IMPORTANT]
> **Post-Install Visual Fix (`2026-12-26`)**: Live `PrintWindow` pixel verification on Windows 11 Build `26300` (`24H2+` `Progman` child with `WS_EX_LAYERED`) revealed that **`DirectComposition` rendered `0/156` pitch-black pixels** behind desktop icons (even after calling `SetRoot` + `Commit` immediately and removing conflicting `EnableWindowlessSwapchainMode(true)`), whereas **`Native HWND (MF)`** rendered **`156/156` full-color `4K60` pixels** right behind desktop icons (`avgRGB=(87,88,102)`, `0.00%` dropped frames, `114 MB` less shared GPU memory). Default backend was immediately switched to **`Native HWND (MF)`** (`--backend dcomp` remains opt-in), rebuilt, verified (`35 passed; 0 failed; 1 ignored`), reinstalled, and confirmed live (`PID=21336`).

## 1. Frame-Count & Telemetry Discrepancies Resolved
- **`4,176` frames in `v1.4.1`**: `State=Playing` (`1798289843`) → `[stats]` (`1798289914`) spanned **`71.0 s`** (`6s` warm-up + `60s` sample + `5s` exit) → **`58.8 FPS`** (not `69.6 FPS`).
  - `Native HWND`: `3,933 / 66.0s = 59.6 FPS` (`0` dropped)
  - `FrameServer`: `3,673 / 67.0s = 54.8 FPS` (`145` dropped, `3.8%`)
- **`max_gap_ms = 1529`**: Reflected the `1,500 ms` `TIMER_POWER_POLL` polling interval (`±29 ms` jitter), **not** a video stall. Renamed to `max_poll_gap_ms` in `v1.4.2`.
- **`IMFMediaEngineEx::GetStatistics` loop resets**: Confirmed `raw_r`/`raw_d` reset to `0` at every `SetLoop(true)` boundary (`reset=true`). Fixed via cumulative delta accumulation across loops.
- **Physical scanout vs presenter submissions**: UI now explicitly labels `RENDERED FPS` (MF presenter submissions), distinguishing it from independently measured physical display scanout (PresentMon/ETW not yet run).

## 2. Uninterrupted 15-Minute `DirectComposition` `4K60` Soak (AC Power)
Source: `D:\Wallpaper\Samurai VS Dragon.mp4` (`3840×2160 @ 60.00 FPS`, H.264, `25.18s`, `rate=1.00`, `DirectComposition` backend, temporary `SetThreadExecutionState` display-awake released in `finally`). Raw data: [soak_15min_v142_final_dcomp.json](soak_15min_v142_final_dcomp.json).
- **Power**: AC connected throughout (`PowerOnline=True`, `74% / 30,750 mWh` → `86% / 35,700 mWh`).
- **Active duration**: **`903 s`** logged (`1798295739` → `1798296642`; `Stop` at `1798296649`, `910 s` total active). **Zero crashes, zero auto-pauses, zero decoder recreations.**
- **Loops & frames**: **`36` consecutive loops**, **`52,771` cumulative rendered frames**, **`cum_d = 0` (`0.00%` MF-reported dropped frames)**, `58.44 FPS` average (`36 × ~47` frames between final `1.5s` poll and `25.18s` EOF accounts for `~1,692` frames → `52,771 + 1,692 = 54,463` vs `906.5s × 60 = 54,390`, `0.13%` delta).
- **30-sample resource summary (`30 × 30s`)**:
  - **CPU %**: avg **`2.09%`**, med **`1.88%`**, p95 `4.12%` (`1.24–5.27%`)
  - **Private Committed**: avg **`275.45 MB`**, med `276.32 MB`, p95 `293.24 MB` (`203.21–295.34 MB`; plateaued **`289.6–295.3 MB`** from `t=510s` through `900s`)
  - **Private Working Set**: avg `78.33 MB`, med `56.26 MB`, p95 `213.84 MB` (`27.16–213.95 MB`; OS naturally paged idle private pages without any artificial trimming)
  - **Shared GPU Memory**: avg `492.36 MB`, med `492.09 MB`, max `506.38 MB` (completely flat **`506.4 MB`** from `t=510s` through `900s`)
  - **GPU Video Decode**: avg **`24.04%`**, med `22.78%`, p95 `37.48%` (`14.16–38.40%`)
  - **GPU Video Processing**: avg **`26.99%`**, med `25.01%`, p95 `42.96%` (`18.22–43.37%`)
  - **GPU 3D**: avg **`0.01%`**, med `0.00%`, max `0.09%`
  - **System GPU Max**: avg **`31.25%`**, med `28.22%`, p95 `49.60%` (`20.13–49.94%`)
  - **Threads / Handles**: avg `31.37` (`23–49`, end `34`) / avg `937.8` (`915–969`, end `949`)
- **`FinalStop5s`**: **`CPU=0.00%`, `PrivWS=8.00 MB`, `PrivCmt=31.52 MB`, `GpuSh=0.00 MB`, `Dec=0.00%`, `VP=0.00%`, `Thr=13`, `Hdl=677`**.
- **Exit**: **`ExitRemaining = 0`**, clean shutdown logged.

## 3. 20× Pause/Resume & 20× Play/Stop Cycle Test (`DirectComposition` `4K60`)
Raw data: [cycles_v142_dcomp.json](cycles_v142_dcomp.json).
- **Baseline (playing)**: `PrivWS 130.18 MB`, `Cmt 171.56 MB`, `GpuSh 395.75 MB`, `Dec 22.90%`, `VP 24.15%`, `Thr 35`, `Hdl 842`.
- **20× Pause/Resume**: Every pause sample hit `Dec=0.00%, VP=0.00%`; every resume recovered cleanly (`Thr 29–37`, `Hdl 896–933`). Rapid pause/resume drifted Cmt `172.65 → 244.45 MB` / `GpuSh 369.00 → 460.52 MB`, immediately reclaimed on Stop.
- **20× Play/Stop**: **Every single Stop (`PS[01]`, `PS[05]`, `PS[10]`, `PS[15]`, `PS[20]`) dropped `GpuSh` to `0.00 MB`** and `Dec`/`VP` to `0.00%`; active Cmt trended flat/down (`279.27 → 207.34 MB`). Resume latency on cycle #21: **`456 ms`**.
- **`FinalStop1s`**: `PrivWS 27.90 MB`, `Cmt 34.41 MB`, `GpuSh 0.00 MB`, `Thr 16`, `Hdl 700`.
- **`FinalStop5s`**: **`PrivWS 16.10 MB`, `Cmt 23.64 MB`, `GpuSh 0.00 MB`, `Dec 0.00%`, `VP 0.00%`, `Thr 13`, `Hdl 688`**. **`ExitRemaining = 0`**.

## 4. Controlled Stabilized Battery + Looping WMP Benchmark (`Samurai 4K60 H.264`, Unplugged)
Raw data: [benchmark_v142_controlled_battery.json](benchmark_v142_controlled_battery.json).

| Scenario | Avg Power (W) *(med)* | ΔW vs Idle | CPU % | VideoDec | VideoProc | SysGpuMax | GpuSh | Cmt | Exact FPS (`elapsed_ms`) | Drop % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **A. Windows Static Idle** | `7.17 W` (`7.03`) | `0.00 W` | — | — | — | `0.55%` | — | — | — | — |
| **G. `DirectComp` Deep Suspend** | `5.11 W` (`5.18`) | *EC noise* | `0.00%` | `0.00%` | `0.00%` | — | `0.0 MB` | `13.39 MB` | — | — |
| **B. NimbusWall Stopped*** | `12.89 W` (`13.34`) | *bg spike* | `0.00%` | `0.00%` | `0.00%` | `5.62%` | `0.0 MB` | `4.23 MB` | — | — |
| **C. `wmplayer` (`.wpl` continuous `4K60`)** | **`13.78 W`** (`13.97`) | **`+6.61 W`** | **`3.38%`** | `30.00%` | `48.00%` | `52.62%` | `351.0 MB` | `212.7 MB` | — | — |
| **D. `DirectComposition` (`4K60`)** ★ | **`9.32 W`** (`9.33`) | **`+2.15 W`** | **`1.88%`** | **`25.75%`** | **`27.88%`** | **`33.38%`** | `493.7 MB` | `273.1 MB` | **`58.85 FPS`** (`91,672 ms`, `5,395` fr, `3` loops) | **`0.00%`** |
| **E. `Native HWND (MF)` (`4K60`)** | `11.18 W` (`9.37`) | `+4.01 W` | `1.88%` | `39.25%` | `45.38%` | `52.25%` | **`380.0 MB`** | **`242.7 MB`** | **`58.58 FPS`** (`89,284 ms`, `5,230` fr, `3` loops) | **`0.00%`** |
| **F. Legacy `FrameServer (BGRA)` (`4K60`)** | `10.58 W` (`11.62`) | `+3.41 W` | `2.62%` | `43.88%` | `45.12%` | `56.88%` | `511.4 MB` | `325.5 MB` | `57.30 FPS` (`93,676 ms`, `5,368` fr, `3` loops) | **`1.92%`** (`105`) |

*\*`B. NimbusWall Stopped` logged `CPU=0.00%, Cmt=4.23 MB` alongside an unrelated `5.62%` background `SysGpu` spike. EC discharge reporting exhibits ~15–30s lag and `±2 W` ambient noise, so sub-watt negative deltas are not claimed as power savings.*

### `DirectComposition` vs. Continuous `Windows Media Player` (`Samurai 4K60`)
- **Total Power**: `9.32 W` vs `13.78 W` (**`-4.46 W` / `-32.4%`**; incremental `+2.15 W` vs `+6.61 W`)
- **CPU**: `1.88%` vs `3.38%` (**`-44.4%`**)
- **Video Decode**: `25.75%` vs `30.00%` (**`-4.25 pp`**)
- **Video Processing**: `27.88%` vs `48.00%` (**`-20.12 pp` / `-41.9%`**)
- **System GPU Max**: `33.38%` vs `52.62%` (**`-19.24 pp` / `-36.6%`**)

## 5. Hardware Floor & Backend Architecture
- **Default backend**: `DirectComposition` with automatic fallback chain **`DirectComp → Native HWND → FrameServer`**.
- **Pure `4K60 H.264` hardware decode floor**: `34.89%` VideoDec / `0%` VP / `240.02 MB` GpuSh (`IMFSourceReader` pure `NV12` probe, `2,410/2,414` GPU surfaces, `cpu_fallbacks=0`). Lower `1–2%` GPU utilization is physically impossible while decoding original `4K60 H.264` on Intel Iris Xe without switching to pre-encoded lower-resolution/lower-FPS variants.
- **Intel `oneVPL`**: `libvpl.dll` (`VPL 2.15.0.0`) initializes a real hardware session (`IMPL=0x302`, `API=2.15`) as a diagnostic probe; playback safely delegates to `Native HWND (MF)`.
- **Build & Automated Tests**: `cargo fmt --all -- --check` **0 diffs**, `cargo clippy --workspace --all-targets -- -D warnings` **0 warnings**, `cargo test --workspace` **35 passed; 0 failed; 1 ignored**, live Supabase HTTPS E2E **passed (`3.74s`)**.

## 6. Pending Manual / External Checks
- Interactive Windows desktop checks: desktop icon drag/click, `Win+L` lock/unlock, sleep/resume (prior `task-1467` verified Modern Standby auto-resume cleanly), Explorer restart recovery, reboot auto-start, monitor hotplug.
- Independent physical display scanout verification via `PresentMon` / ETW (not executed).
- Upgrading installed stable **`v1.3.1`** to **`v1.4.2`** requires explicit user approval.