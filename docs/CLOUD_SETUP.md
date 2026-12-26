# NimbusWall Lite — Cloud Setup (Free Supabase Storage)

NimbusWall Lite works **100% offline** with local video files. Optional cloud wallpapers require **₹0/month**, no credit card, no authentication, no PostgreSQL tables, and no Edge Functions.

## Free Tier Limits (Verify Current Values Before Uploading)

- Total storage: **1 GB** per project
- Max single file size: **50 MB**
- Egress bandwidth: **10 GB/month** total (5 GB cached + 5 GB uncached)
- Inactivity: free projects pause after **7 consecutive days** without activity (can be manually reactivated)

## Step 1: Create a Public Read-Only Bucket

1. Create a free Supabase project at [supabase.com](https://supabase.com) (no credit card required).
2. Open **Storage** → **New bucket**.
3. Name it `wallpapers`.
4. Toggle **Public bucket** **ON**.
5. Do **not** embed or copy any `service_role` key into NimbusWall Lite. Only public HTTPS object URLs are needed.

## Step 2: Optimize Videos Under 50 MB

```powershell
.\scripts\optimize_video.ps1 `
  -InputFile raw_aurora.mp4 `
  -OutputFile aurora_1080p24.mp4 `
  -Codec h264 -Width 1920 -Height 1080 -Fps 24 -Crf 23 -LoopCrossfade
```

Copy the printed `SHA-256` hash and file size in bytes.

## Step 3: Generate Manifest JSON Automatically & Upload

Use the included PowerShell script (`ffprobe` + SHA-256) to generate `catalog.json` directly from your optimized local videos:

```powershell
.\scripts\generate_manifest.ps1 `
  -InputDir assets `
  -BaseUrl "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers" `
  -OutputFile dist\catalog.json
```

Upload your video(s) and `dist\catalog.json` to your public `wallpapers` bucket. Example `catalog.json`:

```json
{
  "schema_version": 1,
  "updated_at": "2026-12-25",
  "wallpapers": [
    {
      "id": "aurora-night",
      "title": "Aurora Night",
      "description": "Subtle dark charcoal and aurora green ambient loop.",
      "category": "Aurora",
      "video_url": "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers/aurora_1080p24.mp4",
      "width": 1920,
      "height": 1080,
      "fps": 24,
      "codec": "h264",
      "duration_secs": 12,
      "file_size_bytes": 4820192,
      "sha256": "<64-char-lowercase-sha256>",
      "variants": [
        {
          "label": "720p 15fps Eco",
          "video_url": "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers/aurora_720p15.mp4",
          "width": 1280,
          "height": 720,
          "fps": 15,
          "codec": "h264",
          "file_size_bytes": 1920440,
          "sha256": "<64-char-lowercase-sha256>"
        }
      ],
      "source": "Original procedural render",
      "license": "CC0-1.0"
    }
  ]
}
```

## Step 4: Configure NimbusWall Lite

1. Open **NimbusWall Lite** → **Settings**.
2. Paste `https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers/catalog.json` into **Cloud catalogue URL (HTTPS)**.
3. Click **Save Settings**.
4. Open **Cloud Library** → **Refresh Catalogue** → select a wallpaper → **Download & Apply**.

Once downloaded and SHA-256 verified, the video plays from `%LOCALAPPDATA%\NimbusWallLite\cache\videos\` with **zero ongoing network traffic** and works offline.

## Verified Live Project (`v1.0.0`)

- Project ref: `bbactpwucjzlsjvdtdbm`
- Public catalogue URL: `https://bbactpwucjzlsjvdtdbm.supabase.co/storage/v1/object/public/wallpapers/catalog.json`
- Verified `v1.0.0` end-to-end (`cargo test -p nw-net --test loopback -- --ignored --nocapture`, strict TLS `allow_http=false`): **Passed in `3.14s`** (`4/4` wallpapers downloaded, SHA-256 verified, cached, `CACHE_REUSE_ZERO_RX_OK`, `OFFLINE_MANIFEST_OK count=4`).
- Existing `catalog_url` in `%LOCALAPPDATA%\NimbusWallLite\config.json` is preserved automatically across upgrades and uninstalls.
