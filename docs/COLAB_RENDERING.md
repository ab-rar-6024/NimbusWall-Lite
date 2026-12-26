# Optional Google Colab Wallpaper Pre-Rendering Guide

Use free-tier Google Colab to pre-render heavier procedural 4K looping wallpapers remotely so your laptop stays cool and quiet.

## Sample Notebook Cell

```python
!apt-get -y install ffmpeg > /dev/null

# Render a smooth 10-second 4K 24fps dark aurora loop (audio stripped, < 50 MB)
!ffmpeg -y -f lavfi -i color=c=0x121417:s=3840x2160:r=24:d=10 \
  -vf "format=yuv420p,geq=r='clip(16+28*pow(0.5+0.5*sin(6.283*T/10+X*0.004+sin(6.283*T/10+Y*0.006)*2),2.2),0,255)':g='clip(22+165*pow(0.5+0.5*sin(6.283*T/10+X*0.003-Y*0.0045),2),0,255)':b='clip(32+110*pow(0.5+0.5*cos(6.283*T/10+X*0.0025+Y*0.005),2),0,255)'" \
  -an -movflags +faststart -c:v libx264 -preset slow -crf 24 -pix_fmt yuv420p aurora_4k24.mp4

import hashlib, os
h = hashlib.sha256(open("aurora_4k24.mp4", "rb").read()).hexdigest()
print("size_bytes:", os.path.getsize("aurora_4k24.mp4"))
print("sha256:", h)
```

Download the output MP4 from Colab's Files panel, import it locally or upload to Supabase Storage if under 50 MB.
