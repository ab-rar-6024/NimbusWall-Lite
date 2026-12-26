# NimbusWall Lite `v1.4.1` (Experimental) — Final Native Rendering Report

Date: 2026-12-26  
Hardware: `13th Gen Intel Core i7-1360P` (12C/16T), `Intel Iris Xe Graphics` (`32.0.101.7085`), `1920×1200 @ 60 Hz`, Windows 11 Build `26300`.  
Installed Stable App: **`v1.3.1`** (`C:\Users\samoh\AppData\Local\Programs\NimbusWallLite\NimbusWallLite.exe`, `1,123,328 B`, **untouched**).  
Experimental Binary: [target/release/NimbusWallLite.exe](file:///D:/NimbusWall-Lite/target/release/NimbusWallLite.exe) (`1,175,040 B` / `1,147.5 KB`).  
Archived `v1.4.0`: `dist\v1.4.0-exp\NimbusWallLite.exe`.

## 1. Root Cause of `rendered=913 / dropped=2753`
- Verified via `[loop]` telemetry on every `IMFMediaEngine` backend (`frameserver`, `hwnd`, `dcomp`, `onevpl`): **`IMFMediaEngineEx::GetStatistics(FRAMES_RENDERED / FRAMES_DROPPED)` resets to `0` on every `SetLoop(true)` loop boundary** (`reset=true`, `recreations=1`).
- Therefore `raw_rendered=913` was only the final ~15s of loop #25, NOT 640 seconds! Cumulative delta tracking across loops fixes reporting completely.

## 2. Fair 60s Synchronized Benchmark (`Samurai VS Dragon`, Original `4K60 H.264`, Fixed PDH `SysGpuMax`)

| Backend | Cum Rendered | Cum Dropped | CPU Avg (med / p95) | PrivWS | PrivCmt | VideoDec | VideoProc | 3D | GpuShared | SysGpuMax |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `Windows Media Player`* | — | — | `0.83%` (`0.5` / `2`) | `87.4 MB` | `172.7 MB` | `6.67%` | `10.33%` | `0.25%` | `199.6 MB` | `14.83%` |
| `FrameServer (BGRA)` *(v1.3.1)* | `3,673` | **`145`** | `2.45%` (`2` / `5`) | `276.6 MB` | `314.8 MB` | `40.36%` | `41.91%` | `0.00%` | `512.4 MB` | `52.55%` |
| `Native HWND (MF)` | `3,933` | **`0`** | `2.91%` (`3` / `6`) | **`163.7 MB`** | **`202.6 MB`** | `39.18%` | `43.91%` | `0.00%` | **`339.4 MB`** | `51.82%` |
| **`DirectComposition`** *(winner!)* | **`4,176`** | **`0`** | **`2.67%`** (`2.5` / `6`) | `204.7 MB` | `226.8 MB` | **`21.42%`** | **`23.25%`** | **`0.00%`** | `448.6 MB` | **`29.00%`** |
| `Intel oneVPL (probe+MF)` | `4,031` | **`0`** | `2.75%` (`3` / `5`) | `181.0 MB` | `209.1 MB` | `41.00%` | `45.33%` | `0.00%` | `344.8 MB` | `45.33%` |
| `IMFSourceReader (NV12 pure decode)` | `2,414` dec | `3` | `0.92%` | `278.7 MB` | `314.5 MB` | **`34.89%`** | `0.00%` | `0.00%` | `240.0 MB` | — |

*\*`wmplayer.exe` does not auto-loop without a playlist, so it stopped after `25.18s` of the `60s` run (active window averages `~18%` Dec / `~28%` VP / `~130–200 MB` GpuSh).*

## 3. Real DC Battery Discharge Wattage (`root\wmi\BatteryStatus.DischargeRate`, Unplugged)

| Scenario | Avg Power (W) | Range (W) | Delta vs Windows Idle |
| --- | ---: | ---: | ---: |
| **A. Windows Idle (no NimbusWall)** | `12.18 W` | `12.11–12.26 W` | `0.00 W` |
| **B. NimbusWall Idle / Stopped** | `12.11 W` | `12.11–12.11 W` | `-0.07 W` |
| **C. `wmplayer.exe` (`Samurai 4K60`, active)** | `11.98 W` | `11.60–12.11 W` | `-0.20 W` |
| **D. `DirectComposition` (`Samurai 4K60`)** | **`11.59 W`** | `11.47–11.60 W` | **`-0.59 W`** |
| **E. `Native HWND (MF)` (`Samurai 4K60`)** | `12.12 W` | `10.18–13.89 W` | `-0.06 W` |
| **F. `FrameServer (BGRA)` (`Samurai 4K60`)** | **`19.96 W`** | `19.96–19.96 W` | **`+7.78 W` (+63.9%)** |

*(Caveat: EC-reported discharge rate lags ~15–30s; small sub-watt negative deltas reflect ambient drift/lag, whereas legacy `FrameServer`'s `+7.78 W` spike is unmistakable.)*

## 4. 19-Loop `DirectComposition` Stability Test (`476s` Active, Stopped by User Interaction)
- `loop=#1` (`cum_r=1,447`, `cum_d=0`, `priv_cmt=224.5 MB`) → `loop=#19` (**`cum_r=27,907`**, **`cum_d=0`**, **`priv_cmt=310.2 MB`**).
- Memory plateaued completely across Loops 5–19 (`301.3–315.0 MB` Cmt, `527.8 MB` GpuSh).
- On user **Stop** at `476s`: `PrivWS` immediately dropped `236.1 → 8.6 MB`, `GpuSh` dropped `527.8 → 0.0 MB`, `Dec/VP = 0%`, `0` warnings / `0` errors / `0` remaining procs on Exit.

## 5. `oneVPL` & `IMFSourceReader` Status
- **Intel `oneVPL` (`crates/nw-win32/src/onevpl.rs`)**: Dynamically loads `C:\Windows\System32\libvpl.dll` (`VPL 2.15.0.0`, zero redistribution), verified real hardware session (`MFXCreateSession → st=0`, `IMPL=0x302`, `hw=true`, `API=2.15`). Full Annex-B bitstream decode + surface allocator requires C-SDK headers outside `windows-rs`; delegates demux/present safely to `Native HWND`.
- **`IMFSourceReader` (`crates/nw-win32/src/sourcereader.rs`)**: Real working hardware DXVA `NV12` decode (`2,410 / 2,414` pure GPU surfaces, `cpu_fallbacks=0`), proving pure Intel Iris Xe `4K60 H.264` hardware decode floor is **`34.89%` VideoDec / `240.02 MB` GpuSh**. `windows-0.58` does not expose `ID3D11VideoDevice` for NV12→BGRA `VideoProcessorBlt`.

## 6. Release Decision
- **Do NOT replace `v1.3.1` automatically yet** until `DirectComposition` completes an uninterrupted 15-minute hands-off soak (without manual Stop at `476s`) and desktop icon/sleep/lock validation.
- **Recommended default backend for `v1.4.x` final:** **`DirectComposition`** (zero dropped frames across `27,907` frames / 19 loops, `-45%` VideoDec, `-47%` VideoProc, `-44%` SysGpuMax vs `Native HWND`, and **`11.59 W`** vs legacy `FrameServer`'s **`19.96 W`**!).
