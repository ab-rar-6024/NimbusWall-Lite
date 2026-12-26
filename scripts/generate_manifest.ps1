<#
.SYNOPSIS
    Generates a validated NimbusWall Lite catalog.json manifest from local video files
    using ffprobe and SHA-256 checksums, ready to upload to a public Supabase Storage bucket.
    Never embeds credentials or modifies remote infrastructure.
#>
param(
    [string]$InputDir = "assets",
    [Parameter(Mandatory = $true)]
    [string]$BaseUrl,
    [string]$OutputFile = "dist\catalog.json",
    [string]$Category = "Ambient",
    [string]$License = "CC0-1.0",
    [string]$Source = "Original local render"
)

$ErrorActionPreference = "Stop"

if (-not (Get-Command ffprobe -ErrorAction SilentlyContinue)) {
    throw "ffprobe not found on PATH. Install FFmpeg to inspect video metadata."
}
if (-not (Test-Path $InputDir)) {
    throw "Input directory not found: $InputDir"
}

$trimmedBase = $BaseUrl.TrimEnd('/')
$files = Get-ChildItem -Path $InputDir -File | Where-Object {
    $_.Extension.ToLower() -in @('.mp4', '.m4v', '.webm', '.mkv', '.mov')
} | Sort-Object Name

$wallpapers = @()
foreach ($f in $files) {
    $raw = & ffprobe -v error -select_streams v:0 `
        -show_entries stream=codec_name,width,height,avg_frame_rate,duration `
        -show_entries format=duration `
        -of json $f.FullName | ConvertFrom-Json

    if (-not $raw.streams -or $raw.streams.Count -eq 0) {
        Write-Warning "Skipping $($f.Name): no video stream detected."
        continue
    }

    $st = $raw.streams[0]
    $w = [int]$st.width
    $h = [int]$st.height
    $fps = 24.0
    if ($st.avg_frame_rate -and $st.avg_frame_rate -match '^(\d+)/(\d+)$') {
        $num = [double]$Matches[1]
        $den = [double]$Matches[2]
        if ($den -gt 0) { $fps = [math]::Round($num / $den, 2) }
    }
    $dur = 0.0
    if ($st.duration) { $dur = [double]$st.duration }
    elseif ($raw.format.duration) { $dur = [double]$raw.format.duration }
    $dur = [math]::Round($dur, 2)

    $sha = (Get-FileHash -Path $f.FullName -Algorithm SHA256).Hash.ToLower()
    $id = ($f.BaseName.ToLower() -replace '[^a-z0-9_-]', '-').Trim('-', '_')
    $title = ($f.BaseName -replace '[_-]', ' ')
    $url = "$trimmedBase/$($f.Name)"

    if ($f.Length -gt 50MB) {
        Write-Warning "$($f.Name) is $([math]::Round($f.Length/1MB,2)) MB — exceeds Supabase Free Tier 50 MB per-file limit!"
    }

    $wallpapers += [PSCustomObject]@{
        id              = $id
        title           = $title
        description     = "Video wallpaper ($w x $h @ ${fps}fps, $($st.codec_name))"
        category        = $Category
        thumbnail_url   = $null
        video_url       = $url
        width           = $w
        height          = $h
        fps             = $fps
        codec           = [string]$st.codec_name
        duration_secs   = $dur
        file_size_bytes = [int64]$f.Length
        sha256          = $sha
        variants        = @()
        source          = $Source
        license         = $License
    }
}

$manifest = [PSCustomObject]@{
    schema_version = 1
    updated_at     = (Get-Date).ToUniversalTime().ToString("yyyy-MM-dd")
    wallpapers     = $wallpapers
}

$outDir = Split-Path -Parent $OutputFile
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}
$json = $manifest | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText($OutputFile, $json, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "Generated manifest with $($wallpapers.Count) wallpaper(s): $OutputFile"
