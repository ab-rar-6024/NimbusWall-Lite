<p align="center">
  <img src="assets/branding/nimbuswall-256.png" alt="NimbusWall Lite Logo" width="112" />
</p>

<h1 align="center">NimbusWall Lite</h1>

<p align="center">
  <strong>Living wallpapers. Minimal footprint.</strong>
</p>

<p align="center">
  <a href="https://github.com/ab-rar-6024/NimbusWall-Lite"><img src="https://img.shields.io/badge/version-1.4.2-39c95a?style=flat-square" alt="Version 1.4.2" /></a>
  <a href="https://github.com/ab-rar-6024/NimbusWall-Lite"><img src="https://img.shields.io/badge/platform-Windows%2011%20%7C%2010%20x64-0b2418?style=flat-square" alt="Windows 11 / 10 x64" /></a>
  <a href="https://github.com/ab-rar-6024/NimbusWall-Lite"><img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20Win32%20%2B%20D3D11-39c95a?style=flat-square" alt="Rust + Win32 + D3D11" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-171717?style=flat-square" alt="MIT License" /></a>
</p>

<p align="center">
  <img src="docs/images/live_wallpaper_preview.png" alt="NimbusWall Lite live 4K60 wallpaper rendered via Native HWND (MF)" width="820" />
</p>

An ultra-lightweight native Windows live wallpaper engine built in **Rust** using `windows-rs`, Direct2D/DirectWrite native UI, Windows Media Foundation (`IMFMediaEngine`), Direct3D 11, DXGI, and WinHTTP — with **zero Electron, zero WebView2, zero Chromium, zero React, zero Node.js, and zero Python/FFmpeg runtime**.

---

## Highlights (`v1.4.2`)

- **Original Fidelity Mode (Default)**: Plays your exact original video file (up to `3840×2160 @ 60 FPS`) at native speed (`1.00`) with zero automatic resolution/FPS reduction or transcoding. GPU budget becomes advisory only in Original Fidelity while keeping automatic desktop-occlusion pause, Deep Suspend, and Stop/Exit resource cleanup active.
- **Verified `Native HWND (MF)` Rendering Backend (Default)**: Hardware-accelerated `MF_MEDIA_ENGINE_PLAYBACK_HWND` NV12/DXVA presentation behind Windows 11 `24H2+` desktop icons with zero Rust `SetTimer` polling and zero `TransferVideoFrame` copies. Visually verified **`156/156` non-black rendered pixels** (`0.00%` dropped frames, `~114 MB` less shared GPU memory than `DirectComposition`).
  - *Note*: `DirectComposition` (`--backend dcomp`) remains available as an opt-in experimental flag, but rendered pitch-black behind Windows 11 Build `26300`'s `Progman` child (`WS_EX_LAYERED`). `FrameServer` (`BGRA`) serves as automatic compatibility fallback.
- **Full Efficiency Modes Preserved**: `Auto Efficiency`, `Ultra Eco`, `Eco`, `Balanced`, `Quality`, and `Ultra` remain selectable with the global GPU budget (`1%`, `2%` default, `3%`, `5%`, `10%`, `Unlimited`), codec-weighted ranking (`HEVC = 1.0`, `AV1 = 1.1`, `VP9 = 1.25`, `H.264 = 1.55`), and universal SHA-256 variant discovery.
- **Cumulative Telemetry & Honest UI Labels**: Tracks `cum_r`, `cum_d`, `loops`, `resets`, and `max_poll_gap_ms` across `SetLoop(true)` boundaries. Displays `RENDERED FPS` (MF presenter submissions), active backend, codec, and hardware acceleration status.
- **Zero-Waste Lifecycle**: Deferred D3D11/MediaEngine startup when desktop is obscured (`~9.8 MB` PrivWS, `0.0 MB` GpuSh), configurable Deep Suspend (`10–30s` default; releases `GpuSh` to **`0.00 MB`**), manual Pause that never auto-resumes, Stop that cleanly detaches and restores your original Windows wallpaper, and clean Exit (`0` lingering processes).
- **Compact Single Binary**: **`1.12 MB`** (`1,178,112 B`) native x64 executable with zero external runtime dependencies.

---

## Real-World Benchmarks (`Intel Core i7-1360P`, `Intel Iris Xe`, `1920×1200 @ 60 Hz`, Win11 `26300`)

Every GPU engine is reported **separately per PID** via Windows PDH (never summed together).

### Original `4K60 H.264` Backend & Lifecycle Verification (`Samurai VS Dragon.mp4`)

| Scenario | CPU % | PrivWS | PrivCmt | Video Decode | Video Proc | GpuShared | Visual Behind Icons |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| **Deferred Startup (obscured)** | `0.00%` | **`9.84 MB`** | **`12.18 MB`** | `0.00%` | `0.00%` | **`0.0 MB`** | Deferred |
| **Deep Suspend (`+4s`)** | `0.00%` | **`25.51 MB`** | **`33.39 MB`** | `0.00%` | `0.00%` | **`0.0 MB`** | Detached (restored) |
| **Stop (`+4s`)** | `0.00%` | **`28.16 MB`** | **`35.42 MB`** | `0.00%` | `0.00%` | **`0.0 MB`** | Detached (restored) |
| **`Native HWND (MF)` (`4K60`, Default)** | **`1.88%`** | `147.04 MB` | **`242.7 MB`** | `39.25%` | `45.38%` | **`380.0 MB`** | **Verified (`156/156`)** |
| **`FrameServer (BGRA)` (`4K60`, Fallback)** | `2.62%` | — | `325.5 MB` | `43.88%` | `45.12%` | `511.4 MB` | Verified (`156/156`) |
| **`DirectComposition` (`4K60`, Opt-in)\*** | `1.88%` | `~56–214 MB` | `273–295 MB` | `24.04%` | `26.99%` | `494–506 MB` | **Black (`0/156`) on Build 26300** |

*\*`DirectComposition` completed a 15-minute AC soak (`36` loops, `52,771` frames, `cum_d = 0`), but live `PrintWindow(Progman)` captures showed `0/156` pitch-black pixels under Windows 11 Build `26300` `Progman` child `WS_EX_LAYERED`, so `Native HWND (MF)` is the default backend.*

### Pre-Encoded Efficiency Variants (`Samurai VS Dragon`, `v1.3.0`)

| Variant | File Size | CPU % | PrivWS | Video Decode | Video Proc | GpuShared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`.nwp` Selective Motion (`12 FPS`, opt-in)** | `0.27 MB` | `1.00%` | `14.46 MB` | **`0.00%`** | **`0.00%`** | **`0.0 MB`** |
| **`960×600 @ 8 FPS` HEVC** | `2.06 MB` | **`0.00%`** | `92.22 MB` | **`0.86%`** | **`2.00%`** | `83.46 MB` |
| **`1920×1200 @ 8 FPS` HEVC** | `7.67 MB` | `0.29%` | `103.16 MB` | **`1.00%`** | **`1.86%`** | `115.83 MB` |
| **`1920×1200 @ 15 FPS` HEVC** *(Eco)* | `7.82 MB` | `0.14%` | `109.52 MB` | `2.00%` | `3.43%` | `122.13 MB` |
| **`1920×1200 @ 24 FPS` HEVC** *(Auto Efficiency)* | `9.27 MB` | `0.86%` | `108.37 MB` | `4.00%` | `5.86%` | `120.55 MB` |
| **`3840×2160 @ 24 FPS` HEVC** | `24.83 MB` | `0.29%` | `119.62 MB` | `11.14%` | `17.14%` | `203.39 MB` |

Full reports: [docs/v142_VALIDATION_REPORT.md](docs/v142_VALIDATION_REPORT.md) and [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

---

## Architecture

| Crate | Responsibility |
| --- | --- |
| `crates/nw-core` | OS-agnostic config, manifest validation, LRU disk cache, local library & variant selector, adaptive GPU budget controller, `.nwp` motion-pack manifest validator, playback/power state machines, logging, safe paths |
| `crates/nw-win32` | COM/MF guards, `Progman`/`WorkerW` desktop integration, DXGI 1.6 GPU selection, runtime codec detection, `IMFMediaEngine` player (`HwndRender`, `DirectComp`, `FrameServer`), `IMFSourceReader` & Intel `oneVPL` probes, Shell thumbnails, PDH metrics, single-instance IPC, auto-start |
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
.\scripts\package.ps1 -Version "1.4.2"
```

### Opt-in Live Cloud Integration Test

```powershell
$env:NIMBUSWALL_LIVE_CATALOG_URL = "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers/catalog.json"
cargo test -p nw-net --test loopback -- --ignored --nocapture
```

### Launch Arguments

- `--show`: Launch or wake the existing instance and open the Settings window (used by Desktop & Start Menu shortcuts).
- `--minimized`: Launch minimized to the system tray (used by Windows startup registration).
- `--backend hwnd|frameserver|dcomp|onevpl|sourcereader`: Select rendering backend (default: `hwnd`).
- `--motion-pack <dir>`: Load an experimental `.nwp` selective-motion wallpaper directory directly.

---

## Documentation

- [docs/v142_VALIDATION_REPORT.md](docs/v142_VALIDATION_REPORT.md) — `v1.4.2` validation, soak test, cycles, battery benchmark & `Native HWND` visual fix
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
