# NimbusWall Lite — Technical Research & Feasibility Validation

> Living wallpapers. Minimal footprint.

Date: 2026-12-25

## 1. Development Environment Inspection

Inspected on the active build host:

| Item | Observed Value |
| --- | --- |
| OS | Windows 11 x64 (`10.0.26300.0`, DisplayVersion `26H2`, Build `26300.10253`) |
| CPU | 13th Gen Intel(R) Core(TM) i7-1360P |
| GPU | Intel(R) Iris(R) Xe Graphics (driver `32.0.101.7085`) |
| Target Primary Machine (user spec) | ASUS ROG Strix G18 (2024) (hybrid iGPU + dGPU laptop — not the active host) |
| `ffmpeg` / `ffprobe` | Installed (`ffmpeg 9.0.2-full_build-www.gyan.dev`) |
| `git` | Installed (`C:\Program Files\Git\cmd\git.exe`) |
| `winget` | Installed |
| `rustc` / `cargo` / `rustup` | **Not installed** on this host |
| Visual Studio C++ Build Tools / Windows SDK | **Not installed** (`C:\Program Files (x86)\Microsoft Visual Studio\2022` has no product folders; `Windows Kits\10` not present) |
| NSIS (`makensis`) | **Not installed** |

> **Note:** Because `rustc`, `cargo`, and MSVC/Windows SDK build tools are missing on this host, compilation, automated `cargo test`, `cargo clippy`, and live execution require installing the Rust toolchain + C++ Build Tools (or running via GitHub Actions on `windows-latest`). Live desktop integration verification against `Progman`/`WorkerW` also requires running outside an isolated terminal sandbox.

## 2. Windows Desktop Integration (`Progman` / `WorkerW` / `SHELLDLL_DefView`)

### Pre-Windows 11 24H2 Behavior
Historically, live wallpaper hosts (including Lively Wallpaper and Wallpaper Engine) sent the undocumented message `0x052C` to `Progman` via `SendMessageTimeoutW`. Explorer then spawned a top-level `WorkerW` window behind the `WorkerW` containing `SHELLDLL_DefView` (which hosts `SysListView32` desktop icons). Parenting the wallpaper window to that secondary `WorkerW` placed video behind desktop icons.

### Windows 11 24H2 / 25H2 / 26H2 ("Raised Desktop") Changes
Starting in Windows 11 24H2 (and present on Build 26300 / 26H2), Microsoft changed the desktop shell composition hierarchy:
- `Progman` uses `WS_EX_NOREDIRECTIONBITMAP` and hosts **child** windows directly rather than relying on a separate top-level `WorkerW` behind the icon layer.
- Typical hierarchy after `SendMessageTimeoutW(progman, 0x052C, 0xD, 0x1, SMTO_NORMAL, 1000, ...)`:
  - `Progman`
    - `SHELLDLL_DefView` (desktop icons — `SysListView32`)
    - *(insert our layered wallpaper host window directly here with `SetParent(hwnd, progman)` + `SetWindowPos(hwnd, shell_def_view, ..., SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)`)*
    - `WorkerW` (static system wallpaper layer)
- Failing to detect the 24H2+ raised-desktop layout causes wallpaper windows to cover icons, steal clicks, or disappear on Explorer/theme changes.

### Dual-Strategy Compatibility Design
NimbusWall Lite detects the active hierarchy at runtime and implements both paths cleanly, with zero Explorer code injection and zero admin rights:
1. **Strategy A (Windows 11 24H2+ Raised Desktop / Child-of-`Progman`)**:
   - Send `0x052C` to `Progman` (`wParam=0xD, lParam=0x1` or `0, 0`).
   - Check if `SHELLDLL_DefView` is a direct child of `Progman` **and** a sibling `WorkerW` exists under `Progman`.
   - Attach wallpaper HWND as child of `Progman` with `WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS`, `WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT`.
   - Position immediately **below** `SHELLDLL_DefView` in Z-order using `SetWindowPos`.
   - Also apply `SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA)` so DWM composites the layered child reliably above `WorkerW` and below `SHELLDLL_DefView`.
2. **Strategy B (Classic Pre-24H2 / Windows 10 Secondary Top-Level `WorkerW`)**:
   - Enumerate top-level windows to locate the `WorkerW` containing `SHELLDLL_DefView`.
   - Find the sibling `WorkerW` immediately following it in Z-order.
   - Reparent wallpaper HWND onto that background `WorkerW` and size to cover the virtual/target monitor rect.
3. **Strategy C (Static Wallpaper Fallback)**:
   - If neither strategy succeeds (e.g., future Windows shell refactor, third-party shell replacement, or desktop icons disabled in an unexpected configuration), extract/apply a static image via `SystemParametersInfoW(SPI_SETDESKWALLPAPER, ...)` and notify the user.

### Recovery & Lifecycle
- Listen for the registered window message `TaskbarCreated` to detect Explorer restarts, wait briefly for `Progman` stabilization, and re-attach.
- Listen for `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE`, `WM_POWERBROADCAST`, and `WM_WTSSESSION_CHANGE` (via `WTSRegisterSessionNotification`).
- On exit, detach (`SetParent(hwnd, HWND::default())`), destroy our window, restore static wallpaper refresh via `SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE)`, and leave Explorer intact.

### Reference & License Verification
- **Lively Wallpaper** (`https://github.com/lively-community/lively`, originally `rocksdanister/lively`) is licensed under **GPLv3**.
- **Important:** NimbusWall Lite does **not** copy source code from Lively Wallpaper (preserving license cleanliness and avoiding copyleft contamination). Only publicly documented Win32 shell concepts (`Progman`, `0x052C`, `SHELLDLL_DefView`, `WorkerW`, Z-order positioning) are used in an original Rust implementation.
- **No Explorer injection / no system file modification / no elevation required.**

## 3. Video Playback Engine Feasibility (Windows Media Foundation + D3D11)

### Recommended Backend: `IMFMediaEngine` + `IMFDXGIDeviceManager` + `IDXGISwapChain1`
Microsoft's `IMFMediaEngine` provides:
- Built-in playback state machine, clock, timestamps, seeking (`SetCurrentTime`), pause/resume, audio mute (`SetMuted(true)`), and looping (`SetLoop(true)`).
- Native DXVA / D3D11 Video Acceleration via `IMFDXGIDeviceManager` bound to our chosen `ID3D11Device`.
- GPU-side frame transfer directly onto our `IDXGISwapChain1` back buffer via `TransferVideoFrame`, avoiding CPU readbacks.
- Minimal dependency surface: pure `windows-rs`, zero bundled DLLs or runtime (~1–3 MB binary vs. >40 MB for libmpv/FFmpeg runtime).

### Event-Driven Frame Presentation
Instead of a busy render loop:
- `IMFMediaEngineNotify` signals `MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA`, `CANPLAY`, `ENDED`, `ERROR`, `TIMEUPDATE`, `SEEKED`, `PLAYING`, `PAUSE`.
- A lightweight frame-tick wait/timer aligned to the video's frame rate (or `OnVideoStreamTick`) checks if a new frame is ready (`pts >= 0`). Only when `OnVideoStreamTick` returns `true` do we call `TransferVideoFrame` and `swap_chain.Present(1, 0)`.
- When paused/obscured/locked/sleeping, the tick timer stops completely so CPU usage drops to near-zero idle.

### Runtime Codec Support & Microsoft Store Extensions
Media Foundation codec availability varies per Windows machine:

| Codec | Container(s) | Windows 10/11 Built-in | Notes |
| --- | --- | --- | --- |
| H.264 / AVC | MP4, MKV (limited) | Yes (universal) | Broadest HW decode support via Intel QuickSync, NVDEC, AMD VCN |
| H.265 / HEVC | MP4, MKV | Requires **HEVC Video Extensions** | Often OEM-preinstalled on gaming laptops (e.g. ROG Strix); may be missing on clean installs |
| VP9 | WebM, MP4 | Requires **VP9 Video Extensions** | Preinstalled on most Windows 11 builds |
| AV1 | MP4, WebM, MKV | Requires **AV1 Video Extension** | HW decode on Intel 11th+ gen (incl. i7-1360P Iris Xe), RTX 30/40+, RX 6000/7000+ |

Runtime detection queries `MFTEnumEx` with `MFT_CATEGORY_VIDEO_DECODER` and flags `MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER` vs. `MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT`. The app reports actual detected codecs and hardware acceleration status without claiming unavailable support.

### Optional Fallback Evaluation: `libmpv`
Not adopted in the MVP because:
- Adds ~40–80 MB of native DLLs (`libmpv-2.dll` + dependencies).
- Carries LGPL/GPL build-configuration constraints.
- Increases private working set and startup latency compared to OS-native Media Foundation.
- Documented as an optional future backend only if a user requires exotic MKV/AV1 streams lacking Windows Store extensions.

## 4. GPU Selection & Hybrid Graphics (DXGI 1.6)

- Use `IDXGIFactory6::EnumAdapterByGpuPreference` with:
  - `DXGI_GPU_PREFERENCE_MINIMUM_POWER` (default for Automatic / Integrated Preferred)
  - `DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE` (Dedicated Preferred)
- Fall back to `IDXGIFactory1::EnumAdapters1` if `IDXGIFactory6` is unavailable.
- Skip software adapters (`DXGI_ADAPTER_FLAG_SOFTWARE`, e.g., Microsoft Basic Render Driver) unless no hardware adapter exists.
- Pass `D3D_DRIVER_TYPE_UNKNOWN` when supplying an explicit `IDXGIAdapter`.
- Detect cross-adapter display topologies by enumerating `IDXGIOutput` on each adapter and matching against the target monitor's `HMONITOR` so we avoid costly cross-adapter copies on external monitors wired directly to a dGPU (common on hybrid laptops like ROG Strix G18).

## 5. Cloud Infrastructure (Supabase Storage Free Tier)

Current verified Supabase Free Tier limits (₹0/month, no credit card):
- **Total storage:** 1 GB per project
- **Max individual file size:** 50 MB per object
- **Egress bandwidth:** 5 GB cached + 5 GB uncached (10 GB total/month per org)
- **Inactivity policy:** Free projects pause after 7 consecutive days of inactivity (manual reactivation restores data)

Because of the 50 MB per-file cap, NimbusWall Lite defaults to caching compressed H.264/HEVC/AV1 loops once, verifying SHA-256 checksums, enforcing HTTPS-only URLs, and never polling continuously. The app functions 100% offline with local videos and zero Supabase account.

## 6. Power, Session, and Desktop Visibility APIs

- `RegisterPowerSettingNotification`:
  - `GUID_BATTERY_PERCENTAGE_REMAINING`
  - `GUID_ACDC_POWER_SOURCE`
  - `GUID_POWER_SAVING_STATUS` (Energy Saver / Battery Saver)
  - `GUID_CONSOLE_DISPLAY_STATE` (display on/off/dimmed)
- `WM_POWERBROADCAST` (`PBT_APMSUSPEND`, `PBT_APMRESUMEAUTOMATIC`, `PBT_APMRESUMESUSPEND`, `PBT_POWERSETTINGCHANGE`)
- `WTSRegisterSessionNotification` + `WM_WTSSESSION_CHANGE` (`WTS_SESSION_LOCK`, `WTS_SESSION_UNLOCK`)
- `SHQueryUserNotificationState` (`QUNS_RUNNING_D3D_FULL_SCREEN`, `QUNS_BUSY`, `QUNS_PRESENTATION_MODE`, `QUNS_ACCEPTS_NOTIFICATIONS`) — lightweight OS-level fullscreen & game heuristic without high-frequency process enumeration
- `GetForegroundWindow` + `GetWindowRect` + `IsZoomed` + `MonitorFromWindow` — conservative maximized/fullscreen occlusion check debounced on a configurable interval (default 1500 ms)
- `GlobalMemoryStatusEx` — low-memory detection to trim non-essential caches/buffers

## 7. Security & Reliability Notes

- Single-instance lock via named mutex `Local\NimbusWallLite.SingleInstance`.
- Safe path handling: reject traversal (`..`), absolute remote names, and invalid Windows filename chars.
- Atomic file writes (`.tmp` + `flush` + `sync_all` + `rename`) for config, downloads, and cache index.
- TLS certificate verification always enabled (`ureq` with `rustls` or `native-tls` — never disabled).
- Bounded log rotation (e.g., max 2 MB × 2 rotated files) in `%LOCALAPPDATA%\NimbusWallLite\logs\`.
- Zero telemetry, zero analytics, zero privileged keys, zero code execution of downloaded files.
