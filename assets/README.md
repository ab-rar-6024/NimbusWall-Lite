# NimbusWall Lite — Assets

Large video files are intentionally excluded from Git to keep the repository lightweight.

To generate a small, original, royalty-free procedural looping test wallpaper locally using FFmpeg:

```powershell
.\scripts\generate_wallpaper.ps1 -Style aurora -Width 1280 -Height 720 -Fps 24 -Duration 8 -Output assets\sample_aurora_720p24.mp4
```

Supported styles: `aurora`, `waves`, `breathing`, `geometric`, `particles`, `rain`, `space`.
