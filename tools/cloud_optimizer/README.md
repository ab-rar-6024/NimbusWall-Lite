# NimbusWall Lite — External Smart Wallpaper Optimizer

Offload heavy 4K 60 FPS video encoding to **Google Colab (free tier)** so your laptop never runs background transcoding or installs FFmpeg as a runtime dependency.

## Files

- `NimbusWall_Optimizer.ipynb` — Google Colab notebook (upload video → generate variants + thumbnail + manifest → download ZIP).
- `optimize.py` — Standalone FFmpeg / ffprobe optimizer script (also runnable manually offline if desired).
- `requirements.txt` — Optional Python dependency list.

## Generated Variants (Never Upscales, Audio Stripped, Short 2s GOP)

| Tier | Max Resolution | FPS | Codec | Purpose |
| --- | --- | ---: | --- | --- |
| **Ultra Eco** | `1280×800` | 15 | HEVC (`hvc1`) | Minimum GPU/battery |
| **Eco** | `1280×800` | 15 | H.264 | Universal hardware fallback |
| **Balanced (15)** | `1920×1200` | 15 | HEVC (`hvc1`) | Native crispness, minimal motion |
| **Balanced** | `1920×1200` | 24 | HEVC (`hvc1`) | **Recommended daily default** |
| **Quality (30)** | `1920×1200` | 30 | HEVC (`hvc1`) | Smooth native playback |
| **Quality (1600p)** | `2560×1600` | 24 | HEVC (`hvc1`) | High-DPI displays |
| **Original** | Source (≤ 4K) | Source | Source | Explicit Ultra 4K option |

> **Why short 2s GOP?** `Samurai VS Dragon.mp4` uses a 10-second keyframe interval (600 frames/GOP at 60 FPS), which increases decoder reference buffer memory and seek latency. Re-encoding with a 2s GOP, `yuv420p`, `hvc1`, and `+faststart` reduces DPB RAM and speeds up resume.

## Google Colab Free-Tier Limitations

- CPU sessions time out after idle periods and have temporary storage.
- Upload videos only you have rights to use.
- **Security**: Never embed a Supabase `service_role` key inside NimbusWall Lite, its executable, public catalogue, or Git repo. Manual upload via the Supabase Storage dashboard requires zero keys in scripts.

## Example Local One-Time Usage (Optional)

```powershell
python tools\cloud_optimizer\optimize.py "D:\Wallpaper\Samurai VS Dragon.mp4" `
  -o dist\samurai_optimized `
  --base-url "https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers" `
  --fit-mode crop
```
