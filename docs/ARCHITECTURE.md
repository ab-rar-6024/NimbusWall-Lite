# NimbusWall Lite — Architecture

## 1. Design Principles

1. **Single native process** — one lightweight executable (`NimbusWallLite.exe`) hosts the tray icon, hidden message/event window, wallpaper host window(s), Media Foundation player, and on-demand Win32 settings window.
2. **Zero UI overhead when closed** — creating the settings window allocates Win32 controls only while open; closing it destroys the HWND and frees UI resources while playback continues uninterrupted.
3. **Event-driven first** — Win32 messages, power/session notifications, and Media Foundation callbacks drive state transitions; timers stop completely when paused, locked, or sleeping.
4. **Hardware-accelerated, zero-readback pipeline** — `IMFMediaEngine` decodes directly via `IMFDXGIDeviceManager` into D3D11 textures transferred to `IDXGISwapChain1`.
5. **Offline-first & free** — works with local videos out of the box; cloud catalog is an optional public HTTPS JSON manifest (Supabase Storage compatible) with SHA-256 verification and LRU disk caching.

## 2. Cargo Workspace Layout

```text
NimbusWall-Lite/
├── Cargo.toml                  # Workspace manifest + shared release profile
├── crates/
│   ├── nw-core/                # Pure Rust, OS-agnostic core logic (fully unit-testable)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── config.rs       # AppConfig, GPU/Quality/Mode enums, atomic load/save & recovery
│   │       ├── manifest.rs     # Cloud catalogue JSON schema, HTTPS validation, variant selection
│   │       ├── cache.rs        # LRU disk cache index, atomic staging, SHA-256 verification, eviction
│   │       ├── library.rs      # Local wallpaper library entries & metadata persistence
│   │       ├── power.rs        # Pure state machine for power/occlusion/gaming/lock/battery rules
│   │       ├── playback.rs     # Playback state machine, transition validation, FPS/aspect math
│   │       ├── logging.rs      # Bounded rotating file logger (zero external heavy deps)
│   │       └── paths.rs        # Safe Windows directory layout & filename sanitization
│   ├── nw-win32/               # Win32 platform layer (desktop, GPU, MF playback, power, monitor)
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── com.rs          # RAII COM & Media Foundation guards
│   │       ├── desktop.rs      # Dual-strategy Progman/WorkerW host, TaskbarCreated recovery, fallback
│   │       ├── gpu.rs          # DXGI 1.6 adapter enumeration, iGPU preference, cross-adapter check
│   │       ├── codec.rs        # Runtime MFTEnumEx HW/SW decoder detection (H.264/HEVC/VP9/AV1)
│   │       ├── player.rs       # IMFMediaEngine + DXGI swap chain + IMFMediaEngineNotify
│   │       ├── power_win.rs    # Power/session notifications & SHQueryUserNotificationState
│   │       ├── metrics.rs      # Real CPU, private WS, total WS, GPU decode/adapter telemetry
│   │       ├── startup.rs      # HKCU Run key autostart management (no admin required)
│   │       └── single_instance.rs # Named mutex + activation message
│   ├── nw-net/                 # HTTPS catalogue client & cancellable download manager
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── client.rs       # HTTPS-only JSON manifest fetcher (strict TLS, timeouts, size cap)
│   │       └── downloader.rs   # Streaming downloader with progress, Range resume, cancel, SHA-256
│   └── nw-app/                 # Binary crate: NimbusWallLite.exe
│       └── src/
│           ├── main.rs         # Single-instance guard, COM/MF init, Win32 message loop
│           ├── controller.rs   # AppController coordinating config, cache, power, player, UI
│           ├── tray.rs         # Shell_NotifyIconW tray icon, menu, TaskbarCreated recovery
│           ├── theme.rs        # Dark charcoal (#121417 / #1A1D21) + aurora green (#2EE59D) palette
│           └── ui.rs           # Native Win32 settings window (5 tabs: Home, Cloud, Local, Perf, Settings)
├── assets/
│   └── README.md               # Notes on test wallpaper generation (no large binaries in git)
├── scripts/
│   ├── generate_wallpaper.ps1  # Generates compact looping test MP4s via FFmpeg
│   ├── optimize_video.ps1      # H.264/HEVC/AV1 FFmpeg optimizer with audio strip & size check
│   ├── benchmark.ps1           # Real resource benchmark harness (idle/active/paused/exit)
│   ├── package.ps1             # Portable zip + SHA-256 checksums + optional NSIS build
│   └── installer.nsi           # Optional NSIS installer script (per-user, no admin required)
├── .github/
│   └── workflows/
│       └── windows-ci.yml      # GitHub Actions Windows build, fmt, clippy, test, release artifact
└── docs/
    ├── RESEARCH.md
    ├── ARCHITECTURE.md
    ├── IMPLEMENTATION_PLAN.md
    ├── KNOWN_LIMITATIONS.md
    ├── CLOUD_SETUP.md
    ├── PERFORMANCE.md
    ├── TROUBLESHOOTING.md
    ├── TEST_REPORT.md
    ├── DEVELOPMENT_STATUS.md
    └── COLAB_RENDERING.md
```

## 3. Data Flow

```text
  [Cloud Manifest HTTPS JSON] ──► nw-net::client (TLS, timeout, size limit)
                                         │
                                         ▼
                               nw-core::manifest (validate HTTPS, SHA-256, variants)
                                         │
                                         ▼
                              nw-net::downloader (stream to .part, Range resume, cancel)
                                         │
                                         ▼
                               nw-core::cache (verify SHA-256, atomic rename, LRU evict)
                                         │
                                         ▼
  [Local File Import] ────────► nw-core::library ──► nw-app::controller
                                                          │
                       ┌──────────────────────────────────┼──────────────────────┐
                       ▼                                  ▼                      ▼
              nw-core::power                     nw-win32::desktop       nw-win32::player
         (state machine, debounce)             (Progman / WorkerW /      (IMFMediaEngine +
                       ▲                        static fallback)          D3D11 + DXGI)
                       │
            nw-win32::power_win
   (WM_POWERBROADCAST, WTS session,
    SHQueryUserNotificationState,
    foreground maximized/fullscreen)
```

## 4. Threading Model

- **Main UI/Message Thread (STA/MTA careful)**:
  - Note: Shell UI (`Shell_NotifyIconW`, Win32 windows, `GetOpenFileNameW`) runs best on a **Single-Threaded Apartment (`COINIT_APARTMENTTHREADED`)** thread.
  - `IMFMediaEngine` is multithread-safe internally and fires `IMFMediaEngineNotify` callbacks on Media Foundation worker threads; callbacks post a custom `WM_APP_*` message via `PostMessageW` to the main HWND so all state transitions remain serialized without lock contention.
- **Download Worker Thread (spawned on demand only)**:
  - Runs only while a catalogue refresh or wallpaper download is active; streams in 64 KB chunks (never loads whole video into RAM), checks an `AtomicBool` cancellation flag, and posts progress/completion messages via `PostMessageW`.
  - Exits cleanly when idle — zero persistent network polling threads.
- **Telemetry / Occlusion Timer (WM_TIMER, no busy thread)**:
  - Occlusion/fullscreen timer: 1500 ms debounced only while playback automation is enabled.
  - Performance UI refresh timer: 1000 ms **only while the Settings window is open on the Performance tab**; stopped immediately on tab switch or window close.
  - Video tick timer: ~16–66 ms matching source frame rate **only while actively playing**; killed immediately when paused/stopped/locked/sleeping.

## 5. Persistent Storage Layout (`%LOCALAPPDATA%\NimbusWallLite\`)

| Path | Purpose |
| --- | --- |
| `config.json` | User settings (atomically written) |
| `library.json` | Imported local wallpaper metadata |
| `cache\index.json` | LRU cache index (checksums, sizes, last-used timestamps) |
| `cache\videos\<id>-<hash>.<ext>` | Verified cached video files |
| `cache\thumbs\<id>.jpg` | Optional cached thumbnails |
| `cache\tmp\*.part` | Resumable partial downloads |
| `catalog_cache.json` | Last fetched cloud catalogue for offline browsing |
| `logs\nimbuswall.log` | Bounded rotating log file |

## 6. Performance Modes

| Mode | Preferred Resolution | Preferred FPS | Auto-Pause | Battery Saver |
| --- | --- | --- | --- | --- |
| Eco | ≤ 1080p (prefer 720p/1080p variant) | 15 FPS | Always when obscured | Static wallpaper |
| Balanced (default) | Native up to 4K | 24 FPS | Fullscreen / game / maximized | Static wallpaper |
| Quality | Up to 4K | 30 FPS | Fullscreen / game | Pause / static option |
| Ultra | Up to 4K | 60 FPS | Fullscreen / game | Warns if SW decode |

## 7. Security Boundaries

- HTTPS-only remote catalogue and asset URLs by default (HTTP only permitted if user explicitly overrides in config for local testing — disabled by default).
- Strict download byte caps (50 MB per video default, configurable; 2 MB max manifest JSON; 5 MB max thumbnail).
- SHA-256 verification required before promoting `.part` files into the active cache.
- Filename & ID sanitization blocks path traversal, drive prefixes, and reserved Windows names.
- Never executes downloaded files; never stores service-role keys.
- Safe `unsafe` isolation: every Win32/COM `unsafe` block is localized to `nw-win32` and `nw-app`'s Win32 bindings with documented invariants.
