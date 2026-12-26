# NimbusWall Lite

> **Living wallpapers. Minimal footprint.**

[![Platform](https://img.shields.io/badge/platform-Windows%2011%20%7C%2010%20x64-0b2418?style=flat-square)](https://github.com/ab-rar-6024/NimbusWall-Lite)
[![Rust](https://img.shields.io/badge/built%20with-Rust%20%2B%20Win32%20%2B%20D3D11-39c95a?style=flat-square)](https://github.com/ab-rar-6024/NimbusWall-Lite)
[![License](https://img.shields.io/badge/license-MIT-171717?style=flat-square)](LICENSE)

An ultra-lightweight native Windows live wallpaper engine built in **Rust** using `windows-rs`, Direct2D/DirectWrite native UI, Windows Media Foundation (`IMFMediaEngine`), Direct3D 11, DXGI, and WinHTTP — with **zero Electron, zero WebView2, zero Chromium, zero React, zero Node.js, and zero Python/FFmpeg runtime**.

---

## Highlights (`v1.3.0`)

- **Adaptive GPU Budget Controller** (`1%`, `2%` default, `3%`, `5%`, `10%`, `Unlimited`): Tracks **max single GPU engine utilization** (never summing unrelated GPU engines) with rolling averages, hysteresis, cooldowns, gradual quality step-down, controlled recovery, and optional static fallback.
- **Zero-Load Native Engine**: `1:1` zero-crop fast path (`psrc = None` when decoded size matches display size) and raised `120 ms` timer clamp so `8–10 FPS` variants genuinely poll gently.
- **Smart Local Optimized Variants**: Associates pre-encoded variants (`960×600@8/10`, `1280×800@10/12/15`, `1920×1200@8/10/12/15/24/30`, `3840×2160@24` in HEVC / H.264 / AV1) directly under one original wallpaper entry in `library.json`. Switching performance modes swaps variants live while leaving originals untouched.
- **Experimental Selective Motion (`.nwp`)**: Safe manifest-validated selective motion pack renderer (software Direct2D, zero scripting, zero path traversal) animating subtle glow, embers, fog, and light beams over a static background at `12 FPS` — **`14.46 MB` PrivWS, `0%` Video Decode, `0%` Video Processing, `0 MB` Shared GPU Memory**.
- **True Deep Suspend & Clean Stop**: Releases `IMFMediaEngine`, DXGI swap chain, D3D11 device, and wallpaper host HWND completely when idle, obscured, suspended, or stopped (**`5.6–5.8 MB` PrivWS, `0%` GPU, `0 MB` GpuSh**).
- **Optional Free Cloud Library (Supabase Storage)**: HTTPS-only JSON catalogue, cancellable streaming downloads, SHA-256 verification, LRU disk caching, and full offline playback — zero accounts, zero telemetry, ₹0/month.
- **External Google Colab Smart Optimizer**: Offload heavy 4K60 re-encoding to free-tier Colab via [tools/cloud_optimizer/NimbusWall_Optimizer.ipynb](tools/cloud_optimizer/NimbusWall_Optimizer.ipynb).
- **Compact Single Binary**: **`1.04 MB`** (`1,092,608 B`) native x64 executable with embedded multi-resolution branding icons, metadata, Direct2D/DirectWrite UI, and PDH GPU telemetry.

---

## Real-World Benchmark (`Samurai VS Dragon`, `v1.3.0`)

Hardware: `13th Gen Intel Core i7-1360P` (12C/16T), `Intel Iris Xe Graphics` (`32.0.101.7085`), `1920×1200 @ 60 Hz`, Windows 11 Build `26300`.  
Every GPU engine is reported **separately per PID** via Windows PDH (never summed together).

| Scenario | File Size | CPU % | PrivWS | Video Decode | Video Proc | 3D | GpuShared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Idle (no wallpaper)** | — | `0.00%` | **`2.79 MB`** | `0.00%` | `0.00%` | `0.00%` | `0.0 MB` |
| **Deep Suspend (+10s)** | — | `0.00%` | **`5.84 MB`** | `0.00%` | `0.00%` | `0.00%` | `0.0 MB` |
| **Stop (+10s)** | — | `0.00%` | **`5.62 MB`** | `0.00%` | `0.00%` | `0.00%` | `0.0 MB` |
| **`.nwp` Selective Motion (`12 FPS`, opt-in)** | **`0.27 MB`** | `1.00%` | **`14.46 MB`** | **`0.00%`** | **`0.00%`** | **`1.71%`** | **`0.0 MB`** |
| **`960×600 @ 8 FPS` HEVC** | `2.06 MB` | **`0.00%`** | `92.22 MB` | **`0.86%`** | **`2.00%`** | `0.00%` | `83.46 MB` |
| **`960×600 @ 10 FPS` HEVC** | `2.07 MB` | `0.43%` | `92.31 MB` | **`1.14%`** | **`1.86%`** | `0.00%` | `83.46 MB` |
| **`1280×800 @ 10 FPS` HEVC** | `3.37 MB` | `0.29%` | `95.42 MB` | **`1.00%`** | **`2.00%`** | `0.00%` | `95.30 MB` |
| **`1920×1200 @ 8 FPS` HEVC** | `7.67 MB` | `0.29%` | `103.16 MB` | **`1.00%`** | **`1.86%`** | `0.00%` | `115.83 MB` |
| **`1920×1200 @ 10 FPS` HEVC** | `7.80 MB` | `0.29%` | `105.30 MB` | **`1.86%`** | **`2.00%`** | `0.00%` | `117.41 MB` |
| **`1920×1200 @ 12 FPS` HEVC** | `7.92 MB` | `0.29%` | `104.44 MB` | `2.00%` | `3.00%` | `0.00%` | `116.62 MB` |
| **`1920×1200 @ 12 FPS` AV1** | `5.85 MB` | **`0.00%`** | `94.53 MB` | `1.86%` | `3.00%` | `0.00%` | `174.55 MB` |
| **`1920×1200 @ 12 FPS` H.264** | `12.79 MB` | `0.29%` | `98.42 MB` | `2.71%` | `2.86%` | `0.00%` | `167.33 MB` |
| **`1920×1200 @ 15 FPS` HEVC** *(Eco)* | `7.82 MB` | `0.14%` | `109.52 MB` | `2.00%` | `3.43%` | `0.00%` | `122.13 MB` |
| **`1920×1200 @ 24 FPS` HEVC** *(Auto Efficiency)* | `9.27 MB` | `0.86%` | `108.37 MB` | `4.00%` | `5.86%` | `0.00%` | `120.55 MB` |
| **`1920×1200 @ 30 FPS` HEVC** *(Balanced)* | `9.24 MB` | `0.71%` | `105.44 MB` | `4.71%` | `7.00%` | `0.00%` | `117.41 MB` |
| **`3840×2160 @ 24 FPS` HEVC** | `24.83 MB` | `0.29%` | `119.62 MB` | `11.14%` | `17.14%` | `0.00%` | `203.39 MB` |
| **Original `4K60 H.264`** | `36.03 MB` | `1.00%` | `220.85 MB` | **`38.29%`** | **`43.71%`** | `0.00%` | **`458.32 MB`** |

Full comparison tables and rendering-path evaluation: [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

---

## Architecture

| Crate | Responsibility |
| --- | --- |
| `crates/nw-core` | OS-agnostic config, manifest validation, LRU disk cache, local library & variant selector, adaptive GPU budget controller, `.nwp` motion-pack manifest validator, playback/power state machines, logging, safe paths |
| `crates/nw-win32` | COM/MF guards, `Progman`/`WorkerW` desktop integration, DXGI 1.6 GPU selection, runtime codec detection, `IMFMediaEngine` player (`1:1` zero-crop fast path), MF metadata prober, Shell thumbnails/image loader, PDH metrics, single-instance IPC, auto-start |
| `crates/nw-net` | HTTPS-only WinHTTP catalogue fetcher and cancellable streaming downloader with size caps and SHA-256 verification |
| `crates/nw-app` | `NimbusWallLite.exe` — Direct2D/DirectWrite native Win32 UI, system tray, experimental `.nwp` software D2D renderer, controller, and event-driven message loop |

---

## Build, Test & Package

Prerequisites: Windows 10/11 x64, Rust stable MSVC toolchain, Visual Studio Build Tools (C++ workload + Windows SDK), and optionally NSIS for installer generation.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
.\scripts\package.ps1 -Version "1.3.0"
```

### Opt-in Live Cloud Integration Test

```powershell
$env:NIMBUSWALL_LIVE_CATALOG_URL = "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers/catalog.json"
cargo test -p nw-net --test loopback -- --ignored --nocapture
```

### Launch Arguments

- `--show`: Launch or wake the existing instance and open the Settings window (used by Desktop & Start Menu shortcuts).
- `--minimized`: Launch minimized to the system tray (used by Windows startup registration).
- `--motion-pack <dir>`: Load an experimental `.nwp` selective-motion wallpaper directory directly.

---

## Documentation

- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) — `v1.3.0` real-world benchmarks & rendering-path evaluation
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — System design & desktop integration notes
- [docs/CLOUD_SETUP.md](docs/CLOUD_SETUP.md) — Free Supabase Storage bucket setup guide
- [docs/TEST_REPORT.md](docs/TEST_REPORT.md) — Automated tests, live E2E, and pending manual checks
- [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) — Honest hardware, OS, and codec constraints
- [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md) — Current release status
- [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) — Common fixes & codec notes
- [tools/cloud_optimizer/README.md](tools/cloud_optimizer/README.md) — External Google Colab smart optimizer
- [RELEASE_NOTES.md](RELEASE_NOTES.md) — Version changelog

---

## Privacy & Security

- Zero telemetry, zero analytics, zero ads, zero user accounts.
- HTTPS-only downloads with strict size limits and SHA-256 verification.
- Never embeds Supabase `service_role` keys, passwords, or credentials.
- Safe `.nwp` manifest validator rejects path traversal, scripts, and oversized assets.
- Unsigned personal build — Windows SmartScreen may display an unknown-publisher notice on first run.

## Author & License

Created by **Mohamed Abrar S A**. Licensed under MIT — see [LICENSE](LICENSE).
