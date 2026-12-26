# NimbusWall Lite — Known Limitations (`v1.4.2`)

1. **`DirectComposition` black output on Windows 11 Build `26300` (`Progman` child `WS_EX_LAYERED`)**:
   Live `PrintWindow(Progman)` captures verified `0/156` pitch-black pixels with `--backend dcomp` (even after fixing immediate `SetRoot` + `Commit` and removing conflicting `EnableWindowlessSwapchainMode(true)`). **`Native HWND (MF)`** is therefore the default backend (`156/156` full-color pixels verified behind desktop icons, `0.00%` dropped frames, `~114 MB` less shared GPU memory).
2. **Hardware floor for original `4K60 H.264` decoding**:
   Pure `MFVideoFormat_NV12` DXVA hardware decoding of `Samurai VS Dragon.mp4` (`3840×2160 @ 60 FPS`) consumes `34.89%` Video Decode and `240.02 MB` GpuSh on Intel Iris Xe. Achieving `1–2%` GPU utilization requires manually selecting `Eco`/`Auto Efficiency` with pre-encoded lower-resolution/lower-FPS variants.
3. **No universal Windows hard per-process GPU cap**:
   In efficiency modes, the global GPU budget (`1%..10%`, default `2%`) uses **max single GPU engine** as a proxy metric with rolling averages, hysteresis, and cooldowns. In `Original Fidelity` mode, the GPU budget is advisory only.
4. **No independent `PresentMon`/ETW physical scanout measurement yet**:
   `RENDERED FPS` and `cum_r` report Media Foundation presenter submissions, not independent display scanout counts.
5. **Binary size slightly above 1 MB**:
   `v1.4.2` is `1,178,112 B` (`1,150.5 KB`) with embedded icons, Direct2D/DirectWrite UI, GPU budget logic, universal variant discovery, `.nwp` renderer, and `oneVPL`/`SourceReader` probes.
6. **Unsigned build / SmartScreen & Media Foundation codec extensions**:
   Windows SmartScreen may display an unknown-publisher notice on first run. HEVC/AV1/VP9 require their respective Windows hardware/extension decoders.
7. **Intel `oneVPL` backend status**:
   `libvpl.dll` (`VPL 2.15.0.0`) is probed dynamically as a hardware capability check (`IMPL=0x302`, `API=2.15`); playback delegates to `Native HWND (MF)`.