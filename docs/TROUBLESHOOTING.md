# NimbusWall Lite — Troubleshooting

## Wallpaper covers desktop icons or does not animate
- Verify **Show desktop icons** is enabled (Right-click desktop → **View** → **Show desktop icons**).
- Check `%LOCALAPPDATA%\NimbusWallLite\logs\nimbuswall.log` for the line `Attached strategy=...`.
- On Windows 11 24H2/25H2/26H2, NimbusWall Lite uses the `RaisedDesktopProgmanChild` strategy; on Windows 10 / pre-24H2 it uses `ClassicWorkerW`. If Explorer restarted, the app automatically re-attaches on `TaskbarCreated`.

## "Format or codec not supported" error
Media Foundation relies on OS Video Extensions:
- **H.264**: Built into Windows 10/11 (always recommended for maximum compatibility).
- **HEVC (H.265)**: Install *HEVC Video Extensions* from the Microsoft Store.
- **VP9**: Install *VP9 Video Extensions* from the Microsoft Store.
- **AV1**: Install *AV1 Video Extension* from the Microsoft Store.
Open the **Performance** tab to inspect which codecs are detected as Hardware vs. Software vs. Unavailable on your PC.

## Dedicated GPU wakes up unexpectedly
- Set **Settings → GPU preference → Integrated GPU Preferred** (or **Automatic**).
- On hybrid laptops (e.g., ROG Strix G18), if an external monitor is wired directly to the dGPU, Automatic mode may select the dGPU to avoid cross-adapter copy overhead.

## Cloud catalogue or download fails
- Ensure the catalogue URL uses `https://` and returns valid JSON under 2 MB.
- Ensure video objects are under the configured max download limit (default 50 MB).
- Confirm SHA-256 in `catalog.json` matches the uploaded file (`Get-FileHash <file> -Algorithm SHA256`).
- Check if your Supabase Free Tier project paused after 7 days of inactivity.

## Windows SmartScreen warning
Unsigned open-source builds compiled locally or in CI trigger SmartScreen on first launch. Click **More info → Run anyway** only for binaries you built yourself or verified against `SHA256SUMS.txt`.

## Corrupted settings or cache
- If `config.json` becomes unreadable, NimbusWall Lite backs it up to `config.json.corrupt` and automatically restores defaults.
- Use **Settings → Clear Cache** to wipe cached videos (your active wallpaper is protected).
