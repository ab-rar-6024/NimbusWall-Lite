# NimbusWall Lite — Performance & Architecture Report (`v1.3.0`)

Last updated: 2026-12-26  
Hardware: `13th Gen Intel Core i7-1360P` (12C/16T), `15.69 GB` RAM, `Intel Iris Xe Graphics` (`32.0.101.7085`), `1920×1200 @ 60 Hz`, Windows 11 Build `26300`.  
**Measurement rule:** Every GPU engine (`VideoDecode`, `VideoProcessing`, `Copy`, `3D`) is measured **per PID** via Windows PDH and reported separately — unrelated GPU engines are **never summed**.

## Real-World `Samurai VS Dragon` Matrix (`v1.3.0`, All 16 Variants + `.nwp` + Lifecycle)

| Scenario | Size | Codec | CPU % (pk) | PrivWS | PrivCmt | Total WS | VideoDec | VideoProc | Copy | 3D | GpuShared | SysGpuMax | Thr | Hdl |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Idle (no wallpaper)** | — | — | `0.00%` (`0.00%`) | **`2.79 MB`** | `3.59 MB` | `21.25 MB` | `0.00%` | `0.00%` | `0%` | `0.00%` | `0.0 MB` | `1.14%` | 9 | 343 |
| **Manual Pause** | — | HEVC | `0.00%` (`0.00%`) | `101.76 MB` | `150.95 MB` | — | `0.00%` | `0.00%` | `0%` | `0.00%` | `115.04 MB` | — | — | — |
| **Deep Suspend (+10s)** | — | — | `0.00%` (`0.00%`) | **`5.84 MB`** | **`11.76 MB`** | — | `0.00%` | `0.00%` | `0%` | `0.00%` | **`0.0 MB`** | — | — | — |
| **Stop (+10s)** | — | — | `0.00%` (`0.00%`) | **`5.62 MB`** | **`11.31 MB`** | — | `0.00%` | `0.00%` | `0%` | `0.00%` | **`0.0 MB`** | — | — | — |
| **Exit** | — | — | — | — | — | — | — | — | — | — | — | — | — | **`0` procs** |
| **`.nwp` Selective Motion (`12 FPS`)** | **`0.27 MB`** | NWP-D2D | `1.00%` (`2.00%`) | **`14.46 MB`** | — | — | **`0.00%`** | **`0.00%`** | `0%` | **`1.71%`** | **`0.0 MB`** | — | — | — |
| **`960×600 @ 8 FPS` HEVC** | `2.06 MB` | HEVC | **`0.00%`** | `92.22 MB` | — | — | **`0.86%`** | **`2.00%`** | `0%` | `0.00%` | `83.46 MB` | — | — | — |
| **`960×600 @ 10 FPS` HEVC** | `2.07 MB` | HEVC | `0.43%` | `92.31 MB` | — | — | **`1.14%`** | **`1.86%`** | `0%` | `0.00%` | `83.46 MB` | — | — | — |
| **`1280×800 @ 10 FPS` HEVC** | `3.37 MB` | HEVC | `0.29%` | `95.42 MB` | — | — | **`1.00%`** | **`2.00%`** | `0%` | `0.00%` | `95.30 MB` | — | — | — |
| **`1280×800 @ 12 FPS` HEVC** | `3.39 MB` | HEVC | `0.14%` | `95.14 MB` | — | — | `1.00%` | `2.86%` | `0%` | `0.00%` | `94.94 MB` | — | — | — |
| **`1280×800 @ 15 FPS` HEVC** | `3.35 MB` | HEVC | `0.14%` | `95.00 MB` | — | — | `1.00%` | `3.29%` | `0%` | `0.00%` | `94.94 MB` | — | — | — |
| **`1920×1200 @ 8 FPS` HEVC** | `7.67 MB` | HEVC | `0.29%` | `103.16 MB` | — | — | **`1.00%`** | **`1.86%`** | `0%` | `0.00%` | `115.83 MB` | — | — | — |
| **`1920×1200 @ 10 FPS` HEVC** | `7.80 MB` | HEVC | `0.29%` | `105.30 MB` | — | — | **`1.86%`** | **`2.00%`** | `0%` | `0.00%` | `117.41 MB` | — | — | — |
| **`1920×1200 @ 12 FPS` HEVC** | `7.92 MB` | HEVC | `0.29%` | `104.44 MB` | — | — | `2.00%` | `3.00%` | `0%` | `0.00%` | `116.62 MB` | — | — | — |
| **`1920×1200 @ 12 FPS` AV1** | `5.85 MB` | AV1 | **`0.00%`** | `94.53 MB` | — | — | `1.86%` | `3.00%` | `0%` | `0.00%` | `174.55 MB` | — | — | — |
| **`1920×1200 @ 12 FPS` H.264** | `12.79 MB` | H.264 | `0.29%` | `98.42 MB` | — | — | `2.71%` | `2.86%` | `0%` | `0.00%` | `167.33 MB` | — | — | — |
| **`1920×1200 @ 15 FPS` HEVC** *(Eco)* | `7.82 MB` | HEVC | `0.14%` | `109.52 MB` | — | — | `2.00%` | `3.43%` | `0%` | `0.00%` | `122.13 MB` | — | — | — |
| **`1920×1200 @ 24 FPS` HEVC** *(Auto Efficiency)* | `9.27 MB` | HEVC | `0.86%` | `108.37 MB` | — | — | `4.00%` | `5.86%` | `0%` | `0.00%` | `120.55 MB` | — | — | — |
| **`1920×1200 @ 30 FPS` HEVC** *(Balanced)* | `9.24 MB` | HEVC | `0.71%` | `105.44 MB` | — | — | `4.71%` | `7.00%` | `0%` | `0.00%` | `117.41 MB` | — | — | — |
| **`3840×2160 @ 24 FPS` HEVC** | `24.83 MB` | HEVC | `0.29%` | `119.62 MB` | — | — | `11.14%` | `17.14%` | `0%` | `0.00%` | `203.39 MB` | — | — | — |
| **Original `4K60 H.264`** | `36.03 MB` | H.264 | `1.00%` | `220.85 MB` | — | — | **`38.29%`** | **`43.71%`** | `0%` | `0.00%` | **`458.32 MB`** | — | — | — |

*(Raw JSON saved locally in `docs/benchmark_v130_samurai.json` and `docs/benchmark_v130_lifecycle.json`, gitignored.)*

## Key Findings

1. **`≤ 2%` GPU Achieved on Real Full-Motion Video at Native Resolution**:
   - `1920×1200 @ 8 FPS` HEVC hits **`1.00%` Video Decode / `1.86%` Video Processing / `0.00%` 3D**.
   - `1920×1200 @ 10 FPS` HEVC hits **`1.86%` Video Decode / `2.00%` Video Processing / `0.00%` 3D**.
   - `960×600 @ 8 FPS` HEVC hits **`0.86%` Video Decode / `2.00%` Video Processing / `0.00%` 3D**.
2. **`.nwp` Selective Motion Dominates RAM & Shared GPU Memory**:
   - `samurai-glow` (`0.27 MB`, software Direct2D @ `12 FPS`) uses **`14.46 MB` PrivWS** (`-93.5%` vs `4K60`, `-86.7%` vs `1200p24`!), **`0.00%` Video Decode**, **`0.00%` Video Processing**, **`0.0 MB` Shared GPU Memory**, and **`1.71%` 3D** (DWM BitBlt composition). Best suited as an opt-in low-power mode for stylized wallpapers, not a replacement for arbitrary full-motion videos.
3. **Codec Comparison at Identical `1920×1200 @ 12 FPS`**:
   - **HEVC** (`7.92 MB`): `2.00%` Dec / `3.00%` VP / **`116.62 MB` GpuShared** (**best overall memory efficiency**).
   - **AV1** (`5.85 MB`): `1.86%` Dec / `3.00%` VP / `174.55 MB` GpuShared (**smallest file size, 0.00% avg CPU**).
   - **H.264** (`12.79 MB`): `2.71%` Dec / `2.86%` VP / `167.33 MB` GpuShared (broadest legacy compatibility).
4. **Why `IMFMediaEngine` + D3D11 Remains the Primary Video Renderer**:
   - **Approach A (`IMFMediaEngine` + D3D11, `psrc = None` 1:1)**: Stable, hardware-decoded, zero-copy to swap chain except driver-side NV12→BGRA Video Processor blit.
   - **Approach B/C (NV12 / DirectComposition)**: On Windows 11 24H2+/26H2, `SHELLDLL_DefView` sits *above* `WallpaperHost` inside `Progman`, preventing hardware Multiplane Overlay (MPO) promotion behind desktop icons. NV12 swap chains shift color conversion into DWM rather than eliminating it.
   - **Approach D (`IMFSourceReader` custom loop)**: Higher complexity with no proven advantage over `IMFMediaEngine` frame-server mode when Video Processor blit dominates.
   - **Approach E (Hardware Overlays / MPO)**: Restricted by desktop shell window layering; cannot be forced without unsupported OS modifications.
