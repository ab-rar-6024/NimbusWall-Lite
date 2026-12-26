# NimbusWall Lite `v1.4.0` (Experimental) — Original Fidelity Rendering Report

Date: 2026-12-26  
Hardware: `13th Gen Intel Core i7-1360P` (12C/16T), `Intel Iris Xe Graphics` (`32.0.101.7085`), `1920×1200 @ 60 Hz`, Windows 11 Build `26300` (plugged into AC: `PowerOnline=True`, `DischargeRate=0` W).  
Stable Installed App: **`v1.3.1`** (`C:\Users\samoh\AppData\Local\Programs\NimbusWallLite\NimbusWallLite.exe`, untouched).  
Experimental Binary: [target/release/NimbusWallLite.exe](file:///D:/NimbusWall-Lite/target/release/NimbusWallLite.exe) (`1,135,104 B` / `1,108.5 KB`).

## Exact Original Files Tested (Zero Re-encoding, Zero Variants Generated)
- `D:\Wallpaper\Samurai VS Dragon.mp4` (`36.03 MB`, `3840×2160`, `60.00 FPS`, H.264 High L4.0, 10s GOP)
- `C:\Users\samoh\Downloads\goku-ultra-instinct_2.3840x2160.mp4` (`5.53 MB`, `3840×2160`, `23.976 FPS`, H.264 High L5.1)

## Phase 1 & 2 — Player & Backend Comparison

| Video | Player / Backend | Rendered | Dropped | Corrupted | CPU % | PrivWS | PrivCmt | VideoDec | VideoProc | 3D | GpuShared |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `Samurai 4K60` | `wmplayer.exe` (WMP) | — | — | — | `4.50%` | — | `149.09 MB` | `18.00%` | `28.00%` | `1.00%` | `129.91 MB` |
| `Samurai 4K60` | `ffplay.exe` (CPU SW) | — | — | — | `8.29%` | — | `607.86 MB` | `0.00%` | `0.00%` | `8.29%` | `87.19 MB` |
| `Samurai 4K60` | `FrameServer (BGRA)` *(v1.3.1)* | `1,278` | `0` | `0` | `1.67%` | `202.98 MB` | `244.11 MB` | `35.08%` | `37.75%` | `0.00%` | `432.82 MB` |
| `Samurai 4K60` | **`Native HWND (MF)`** *(v1.4.0)* | **`1,449`** | **`0`** | **`0`** | **`1.25%`** | **`155.76 MB`** | **`200.71 MB`** | **`31.00%`** | **`34.08%`** | **`0.00%`** | **`338.82 MB`** |
| `Samurai 4K60` | `DirectComposition` | `399` | `0` | `0` | `1.75%` | `199.24 MB` | `240.23 MB` | `29.90%` | `33.16%` | `0.01%` | `460.52 MB` |
| `Goku 4K24` | `wmplayer.exe` *(t0–t3 active)* | — | — | — | `2.60%` | `85.61 MB` | `162.88 MB` | `10.85%` | `18.43%` | `0.41%` | `271.72 MB` |
| `Goku 4K24` | `FrameServer (BGRA)` *(v1.3.1)* | `106` | `0` | `0` | `0.75%` | `201.28 MB` | `238.08 MB` | `14.25%` | `17.00%` | `0.00%` | `453.20 MB` |
| `Goku 4K24` | **`Native HWND (MF)`** *(v1.4.0)* | **`125`** | **`0`** | **`0`** | **`1.00%`** | **`188.46 MB`** | **`220.51 MB`** | **`14.50%`** | **`17.25%`** | **`0.00%`** | **`389.37 MB`** |
| `Goku 4K24` | `DirectComposition` | `135` | `0` | `0` | `0.67%` | `228.82 MB` | `261.61 MB` | `10.68%` | `13.34%` | `0.01%` | `509.08 MB` |

## Phase 4 — Uninterrupted 10-Min Active `4K60` Soak (`Native HWND`)
- Continuous playback: `640s` (`20/20` active samples, **`0` warns, `0` errs, `0` remaining procs on exit**).
- `S01–S07` (0–210s): `PrivWS = 161.7–205.9 MB`, `GpuSh = 342.4–380.6 MB`, `Dec = 23–46%`, `VP = 26–51%`.
- `S08–S20` (240–600s): Driver surface pool stepped up once to `496.3 MB` GpuSh / `315–322 MB` PrivWS and stayed flat for the remaining 6.5 min (no unbounded leak).
- `SOAK_STATS`: `rendered=913 dropped=2753 corrupted=0` — indicates a mid-run loop/presentation interruption around `S08–S10` (note `S09: Thr=15, S10: Dec=3.5%`), so long-run 4K60 frame pacing in `Native HWND` requires further investigation before replacing stable `v1.3.1`.
