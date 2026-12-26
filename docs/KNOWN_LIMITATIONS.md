# NimbusWall Lite — Known Limitations (`v1.3.0`)

1. **No universal Windows hard per-process GPU cap**:
   The Adaptive GPU Budget Controller (`1%..Unlimited`) steers variant selection via rolling PDH measurements, hysteresis, and cooldowns — it cannot hard-throttle the Windows GPU scheduler.
2. **Original `4K60 H.264` cannot fit inside a `2%` GPU budget**:
   `Samurai VS Dragon.mp4` (`3840×2160 @ 60 FPS`, H.264 High L4.0, 10s GOP) requires `38.29%` Video Decode / `43.71%` Video Processing on Intel Iris Xe. Pre-encoded `1920×1200@8/10 HEVC` variants achieve `1.0–1.86%` Dec / `1.86–2.00%` VP at native resolution.
3. **Desktop composition blocks hardware Multiplane Overlays (MPO) behind icons**:
   On Windows 11 24H2+/26H2, `SHELLDLL_DefView` sits above `WallpaperHost` inside `Progman`, preventing hardware overlay promotion and shifting NV12→BGRA color conversion into DWM if NV12 swap chains were used.
4. **`power.rs` forces `pause_obscured = true` in `AutoEfficiency` / `Eco` / `UltraEco`**:
   These three modes always pause/Deep Suspend when the desktop is covered by a maximized window, even if individual occlusion toggles are unchecked.
5. **`.nwp` selective motion is experimental & opt-in**:
   It achieves `14.46 MB` PrivWS and `0%` VideoDecode/VideoProcessing, but renders stylized accent regions over a static background rather than arbitrary full-motion video. Loaded via `--motion-pack <dir>`.
6. **Binary size slightly exceeds 1 MB**:
   `v1.3.0` is `1,067.0 KB` (`1,092,608 B`) due to embedded multi-resolution ICO branding, Direct2D/DirectWrite UI, GPU budget logic, and `.nwp` renderer.
7. **Media Foundation codec extensions**:
   H.264 is built in; HEVC, VP9, and AV1 require Microsoft Store Video Extensions.
8. **Unsigned build / SmartScreen**:
   No paid code-signing certificate; Windows SmartScreen may prompt on first run.
9. **Pending interactive OS checks**:
   Un-obscured 10-min active Samurai soak, Task Manager visual check, desktop icon drag, `Win+L`, sleep/resume, Explorer restart, reboot auto-start, DC battery discharge, and hybrid-dGPU/multi-monitor testing.
