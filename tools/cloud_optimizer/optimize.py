#!/usr/bin/env python3
"""NimbusWall Lite — External Smart Wallpaper Optimizer (FFmpeg / ffprobe).

Designed to run in Google Colab (free tier) or locally as a one-time tool.
NEVER embedded inside NimbusWallLite.exe. Never embeds privileged credentials.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

# Target presets tuned for 16:10 (e.g., 1920x1200) and 16:9 laptops.
PRESETS: list[dict[str, Any]] = [
    {
        "tier": "zero_load_600p8",
        "label": "ZeroLoad 600p 8fps HEVC",
        "max_w": 960,
        "max_h": 600,
        "fps": 8,
        "codec": "hevc",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "zero_load_600p10",
        "label": "ZeroLoad 600p 10fps HEVC",
        "max_w": 960,
        "max_h": 600,
        "fps": 10,
        "codec": "hevc",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "ultra_eco_10",
        "label": "Ultra Eco 800p 10fps HEVC",
        "max_w": 1280,
        "max_h": 800,
        "fps": 10,
        "codec": "hevc",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "ultra_eco_12",
        "label": "Ultra Eco 800p 12fps HEVC",
        "max_w": 1280,
        "max_h": 800,
        "fps": 12,
        "codec": "hevc",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "ultra_eco",
        "label": "Ultra Eco 800p 15fps",
        "max_w": 1280,
        "max_h": 800,
        "fps": 15,
        "codec": "hevc",
        "crf": 28,
        "preset": "medium",
    },
    {
        "tier": "eco",
        "label": "Eco 800p 15fps H264",
        "max_w": 1280,
        "max_h": 800,
        "fps": 15,
        "codec": "h264",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "eco_1200p8",
        "label": "Native 1200p 8fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 8,
        "codec": "hevc",
        "crf": 25,
        "preset": "medium",
    },
    {
        "tier": "eco_1200p10",
        "label": "Native 1200p 10fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 10,
        "codec": "hevc",
        "crf": 25,
        "preset": "medium",
    },
    {
        "tier": "eco_1200p12",
        "label": "Native 1200p 12fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 12,
        "codec": "hevc",
        "crf": 25,
        "preset": "medium",
    },
    {
        "tier": "balanced_15",
        "label": "Native 1200p 15fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 15,
        "codec": "hevc",
        "crf": 26,
        "preset": "medium",
    },
    {
        "tier": "balanced",
        "label": "Balanced 1200p 24fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 24,
        "codec": "hevc",
        "crf": 25,
        "preset": "medium",
    },
    {
        "tier": "quality_30",
        "label": "Quality 1200p 30fps HEVC",
        "max_w": 1920,
        "max_h": 1200,
        "fps": 30,
        "codec": "hevc",
        "crf": 24,
        "preset": "medium",
    },
    {
        "tier": "quality_1600p",
        "label": "Quality 1600p 24fps HEVC",
        "max_w": 2560,
        "max_h": 1600,
        "fps": 24,
        "codec": "hevc",
        "crf": 24,
        "preset": "medium",
    },
]


def run_cmd(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, check=True, text=True, capture_output=True)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_ratio(raw: str) -> float:
    if not raw or raw == "0/0":
        return 0.0
    if "/" in raw:
        n, d = raw.split("/", 1)
        return float(n) / max(float(d), 1e-9)
    return float(raw)


def probe_video(path: Path) -> dict[str, Any]:
    res = run_cmd(
        [
            "ffprobe",
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-select_streams",
            "v:0",
            "-of",
            "json",
            str(path),
        ]
    )
    data = json.loads(res.stdout)
    stream = (data.get("streams") or [{}])[0]
    fmt = data.get("format") or {}
    return {
        "codec": stream.get("codec_name", "unknown"),
        "profile": stream.get("profile", ""),
        "pix_fmt": stream.get("pix_fmt", "yuv420p"),
        "width": int(stream.get("width", 0)),
        "height": int(stream.get("height", 0)),
        "r_fps": parse_ratio(stream.get("r_frame_rate", "0/1")),
        "avg_fps": parse_ratio(stream.get("avg_frame_rate", "0/1")),
        "duration_secs": float(fmt.get("duration", stream.get("duration", 0.0)) or 0.0),
        "bit_rate": int(fmt.get("bit_rate", stream.get("bit_rate", 0)) or 0),
        "size_bytes": path.stat().st_size,
        "color_space": stream.get("color_space", ""),
        "color_transfer": stream.get("color_transfer", ""),
    }


def slugify(name: str) -> str:
    s = re.sub(r"[^a-zA-Z0-9]+", "-", name.strip().lower()).strip("-")
    return s or "wallpaper"


def build_scale_filter(
    src_w: int, src_h: int, max_w: int, max_h: int, mode: str
) -> tuple[str, int, int]:
    """Never upscales; preserves aspect ratio via crop-to-fill or fit."""
    if src_w <= max_w and src_h <= max_h:
        tw = src_w - (src_w % 2)
        th = src_h - (src_h % 2)
        return f"scale={tw}:{th}:flags=lanczos", tw, th

    if mode == "crop":
        # Fill max_w x max_h cleanly while preserving aspect ratio (center crop).
        ratio = max(max_w / src_w, max_h / src_h)
        sw = max(2, int(round(src_w * ratio)) & ~1)
        sh = max(2, int(round(src_h * ratio)) & ~1)
        tw = min(sw, max_w & ~1)
        th = min(sh, max_h & ~1)
        return f"scale={sw}:{sh}:flags=lanczos,crop={tw}:{th}", tw, th

    # Fit inside max_w x max_h without cropping or upscaling.
    ratio = min(max_w / src_w, max_h / src_h, 1.0)
    tw = max(2, int(round(src_w * ratio)) & ~1)
    th = max(2, int(round(src_h * ratio)) & ~1)
    return f"scale={tw}:{th}:flags=lanczos", tw, th


def has_encoder(name: str) -> bool:
    try:
        res = run_cmd(["ffmpeg", "-hide_banner", "-encoders"])
        return name in res.stdout
    except Exception:
        return False


def optimize_wallpaper(
    input_path: Path,
    output_dir: Path,
    base_url: str,
    fit_mode: str = "crop",
    include_original: bool = True,
    max_file_mb: int = 50,
    title: str | None = None,
) -> dict[str, Any]:
    if not shutil.which("ffmpeg") or not shutil.which("ffprobe"):
        raise RuntimeError("ffmpeg and ffprobe must be installed and on PATH.")

    output_dir.mkdir(parents=True, exist_ok=True)
    meta = probe_video(input_path)
    wp_title = title or input_path.stem.replace("_", " ").replace("-", " ")
    wp_id = slugify(input_path.stem)
    use_hevc = has_encoder("libx265")
    use_h264 = has_encoder("libx264")
    if not use_h264 and not use_hevc:
        raise RuntimeError("Neither libx264 nor libx265 encoder is available in ffmpeg.")

    # Generate static PNG/JPEG thumbnail (first bright frame at ~1s).
    thumb_path = output_dir / f"{wp_id}_thumb.jpg"
    thumb_seek = min(1.0, max(0.0, meta["duration_secs"] * 0.1))
    run_cmd(
        [
            "ffmpeg",
            "-y",
            "-ss",
            f"{thumb_seek:.2f}",
            "-i",
            str(input_path),
            "-frames:v",
            "1",
            "-vf",
            "scale=640:-2:flags=lanczos",
            "-q:v",
            "3",
            str(thumb_path),
        ]
    )

    variants: list[dict[str, Any]] = []
    seen_targets: set[tuple[int, int, int, str]] = set()
    base = base_url.rstrip("/")
    max_bytes = max_file_mb * 1024 * 1024

    for p in PRESETS:
        codec = p["codec"]
        if codec == "hevc" and not use_hevc:
            codec = "h264"
        target_fps = min(float(p["fps"]), meta["avg_fps"] or float(p["fps"]))
        fps_int = max(1, int(round(target_fps)))
        vf_scale, tw, th = build_scale_filter(
            meta["width"], meta["height"], p["max_w"], p["max_h"], fit_mode
        )
        key = (tw, th, fps_int, codec)
        if key in seen_targets:
            continue
        seen_targets.add(key)

        out_name = f"{wp_id}_{tw}x{th}_{fps_int}fps_{codec}.mp4"
        out_path = output_dir / out_name
        gop = max(24, fps_int * 2)  # Short 2s GOP for fast loop/seek & lower DPB RAM!

        cmd = [
            "ffmpeg",
            "-y",
            "-i",
            str(input_path),
            "-an",  # Strip audio
            "-vf",
            f"{vf_scale},fps={fps_int},format=yuv420p",
            "-g",
            str(gop),
            "-movflags",
            "+faststart",
        ]
        if codec == "hevc":
            cmd += [
                "-c:v",
                "libx265",
                "-preset",
                p["preset"],
                "-crf",
                str(p["crf"]),
                "-tag:v",
                "hvc1",
                "-x265-params",
                f"log-level=error:keyint={gop}:min-keyint={gop}",
            ]
        else:
            cmd += [
                "-c:v",
                "libx264",
                "-preset",
                p["preset"],
                "-crf",
                str(p["crf"]),
                "-profile:v",
                "high",
            ]
        cmd.append(str(out_path))

        print(f"Encoding {out_name} ...", flush=True)
        run_cmd(cmd)
        vmeta = probe_video(out_path)
        size = out_path.stat().st_size
        if size > max_bytes:
            print(f"  WARN: {out_name} is {size/1e6:.2f} MB (> {max_file_mb} MB cap)", flush=True)
        variants.append(
            {
                "label": f"{tw}x{th} {fps_int}fps {codec.upper()}",
                "video_url": f"{base}/{out_name}" if base else out_name,
                "width": vmeta["width"],
                "height": vmeta["height"],
                "fps": round(vmeta["avg_fps"] or float(fps_int), 2),
                "codec": vmeta["codec"],
                "file_size_bytes": size,
                "sha256": sha256_file(out_path),
            }
        )

    primary = variants[0]
    if include_original and meta["size_bytes"] <= max_bytes:
        orig_copy_name = f"{wp_id}_original_{meta['width']}x{meta['height']}.mp4"
        orig_copy = output_dir / orig_copy_name
        shutil.copy2(input_path, orig_copy)
        orig_entry = {
            "label": f"Original {meta['width']}x{meta['height']} {round(meta['avg_fps'])}fps {meta['codec'].upper()}",
            "video_url": f"{base}/{orig_copy_name}" if base else orig_copy_name,
            "width": meta["width"],
            "height": meta["height"],
            "fps": round(meta["avg_fps"], 2),
            "codec": meta["codec"],
            "file_size_bytes": meta["size_bytes"],
            "sha256": sha256_file(orig_copy),
        }
        variants.append(orig_entry)

    # Prefer balanced 1200p 24fps HEVC as default manifest item if present.
    for v in variants:
        if v["height"] <= 1200 and abs(v["fps"] - 24.0) <= 1.0 and v["codec"] == "hevc":
            primary = v
            break

    item = {
        "id": wp_id,
        "title": wp_title,
        "description": f"Optimized from {meta['width']}x{meta['height']} {meta['avg_fps']:.0f}fps {meta['codec'].upper()}",
        "category": "Optimized",
        "thumbnail_url": f"{base}/{thumb_path.name}" if base else None,
        "video_url": primary["video_url"],
        "width": primary["width"],
        "height": primary["height"],
        "fps": primary["fps"],
        "codec": primary["codec"],
        "duration_secs": round(meta["duration_secs"], 2),
        "file_size_bytes": primary["file_size_bytes"],
        "sha256": primary["sha256"],
        "variants": variants,
        "source": "External Smart Optimizer",
        "license": "Personal use",
    }

    manifest = {
        "schema_version": 1,
        "updated_at": "",
        "wallpapers": [item],
    }
    manifest_path = output_dir / f"{wp_id}_catalog_entry.json"
    manifest_path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(f"Done! Manifest entry written to {manifest_path}")
    return manifest


def main() -> int:
    ap = argparse.ArgumentParser(description="NimbusWall Lite External Smart Wallpaper Optimizer")
    ap.add_argument("input", type=Path, help="Input video file")
    ap.add_argument("-o", "--output-dir", type=Path, default=Path("optimized_out"))
    ap.add_argument("--base-url", default="https://<PROJECT>.supabase.co/storage/v1/object/public/wallpapers")
    ap.add_argument("--fit-mode", choices=["crop", "fit"], default="crop")
    ap.add_argument("--title", default=None)
    ap.add_argument("--max-mb", type=int, default=50)
    ap.add_argument("--skip-original", action="store_true")
    args = ap.parse_args()

    optimize_wallpaper(
        input_path=args.input,
        output_dir=args.output_dir,
        base_url=args.base_url,
        fit_mode=args.fit_mode,
        include_original=not args.skip_original,
        max_file_mb=args.max_mb,
        title=args.title,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
