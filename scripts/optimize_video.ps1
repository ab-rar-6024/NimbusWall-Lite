<#
.SYNOPSIS
    Optimizes an existing video for NimbusWall Lite (H.264 / HEVC / AV1, audio removed,
    faststart enabled, configurable resolution/FPS/CRF, Supabase 50 MB size check).
#>
param(
    [Parameter(Mandatory = $true)]
    [string]$InputFile,
    [Parameter(Mandatory = $true)]
    [string]$OutputFile,
    [ValidateSet("h264", "hevc", "av1")]
    [string]$Codec = "h264",
    [int]$Width = 1920,
    [int]$Height = 1080,
    [int]$Fps = 24,
    [int]$Crf = 23,
    [int]$MaxSizeMB = 50,
    [switch]$LoopCrossfade,
    [double]$CrossfadeSec = 1.0
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $InputFile)) {
    throw "Input file not found: $InputFile"
}
if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    throw "ffmpeg not found on PATH."
}

$scaleFilter = "scale=${Width}:${Height}:force_original_aspect_ratio=increase,crop=${Width}:${Height},fps=${Fps},format=yuv420p"

$vcodec = switch ($Codec) {
    "h264" { @("-c:v", "libx264", "-preset", "slow", "-crf", "$Crf", "-profile:v", "high", "-pix_fmt", "yuv420p") }
    "hevc" { @("-c:v", "libx265", "-preset", "medium", "-crf", "$Crf", "-pix_fmt", "yuv420p", "-tag:v", "hvc1") }
    "av1"  { @("-c:v", "libsvtav1", "-preset", "6", "-crf", "$Crf", "-pix_fmt", "yuv420p") }
}

$outDir = Split-Path -Parent $OutputFile
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}

if ($LoopCrossfade) {
    $durRaw = & ffprobe -v error -show_entries format=duration -of default=noprint_wrappers=1:nokey=1 $InputFile
    $dur = [double]$durRaw
    if ($dur -le ($CrossfadeSec * 2)) {
        throw "Video duration ($dur s) is too short for a $CrossfadeSec s loop crossfade."
    }
    $offset = [math]::Round($dur - $CrossfadeSec, 3)
    $fc = "[0:v]${scaleFilter},split=2[a][b];[a]trim=0:${CrossfadeSec},setpts=PTS-STARTPTS[head];[b]trim=${CrossfadeSec},setpts=PTS-STARTPTS[body];[body][head]xfade=transition=fade:duration=${CrossfadeSec}:offset=${offset}[out]"
    $args = @("-y", "-i", $InputFile, "-filter_complex", $fc, "-map", "[out]", "-an", "-movflags", "+faststart") + $vcodec + @($OutputFile)
} else {
    $args = @("-y", "-i", $InputFile, "-vf", $scaleFilter, "-an", "-movflags", "+faststart") + $vcodec + @($OutputFile)
}

Write-Host "Optimizing $InputFile -> $OutputFile ($Codec ${Width}x${Height} @ ${Fps}fps, CRF $Crf)"
& ffmpeg @args
if ($LASTEXITCODE -ne 0) {
    throw "FFmpeg exited with code $LASTEXITCODE"
}

$item = Get-Item $OutputFile
$sizeMB = [math]::Round($item.Length / 1MB, 2)
$sha = (Get-FileHash -Path $OutputFile -Algorithm SHA256).Hash.ToLower()

Write-Host "Output size: $sizeMB MB"
Write-Host "SHA-256:     $sha"
if ($sizeMB -gt $MaxSizeMB) {
    Write-Warning "File exceeds ${MaxSizeMB} MB limit (Supabase Free Tier max is 50 MB). Try higher CRF, lower FPS, or shorter duration."
}
