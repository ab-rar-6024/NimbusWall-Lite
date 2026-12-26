<#
.SYNOPSIS
    Generates compact, seamless-friendly procedural live wallpaper MP4 files via FFmpeg.
    Audio is stripped automatically and output stays well under Supabase Free Tier's 50 MB cap.
#>
param(
    [ValidateSet("aurora", "waves", "breathing", "geometric", "particles", "rain", "space")]
    [string]$Style = "aurora",
    [int]$Width = 1280,
    [int]$Height = 720,
    [int]$Fps = 24,
    [int]$Duration = 8,
    [ValidateSet("h264", "hevc", "av1")]
    [string]$Codec = "h264",
    [int]$Crf = 24,
    [string]$Output = "assets\sample_aurora.mp4"
)

$ErrorActionPreference = "Stop"

if (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue)) {
    throw "ffmpeg not found on PATH. Install FFmpeg to generate test wallpapers."
}

$outDir = Split-Path -Parent $Output
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}

# Build procedural geq/noise filter per style (pure FFmpeg, zero external media needed).
$size = "${Width}x${Height}"
$twoPi = "6.28318530718"
$tExpr = "T/$Duration"

switch ($Style) {
    "aurora" {
        $vf = "format=yuv420p,geq=r='clip(18+28*pow(0.5+0.5*sin($twoPi*$tExpr + X*0.008 + sin($twoPi*$tExpr + Y*0.012)*2.0),2.2),0,255)':g='clip(24+165*pow(0.5+0.5*sin($twoPi*$tExpr + X*0.006 - Y*0.009 + sin($twoPi*$tExpr*2 + X*0.004)*1.6),2.0),0,255)':b='clip(34+110*pow(0.5+0.5*cos($twoPi*$tExpr + X*0.005 + Y*0.011),2.0),0,255)'"
        $inputSpec = "color=c=0x121417:s=${size}:r=${Fps}:d=${Duration}"
    }
    "waves" {
        $vf = "format=yuv420p,geq=r='clip(14+22*sin($twoPi*$tExpr+Y*0.025+sin(X*0.012+$twoPi*$tExpr)),0,255)':g='clip(32+110*(0.5+0.5*sin($twoPi*$tExpr+Y*0.018+cos(X*0.01+$twoPi*$tExpr))),0,255)':b='clip(46+140*(0.5+0.5*cos($twoPi*$tExpr+Y*0.014+sin(X*0.009))),0,255)'"
        $inputSpec = "color=c=0x101418:s=${size}:r=${Fps}:d=${Duration}"
    }
    "breathing" {
        $vf = "format=yuv420p,geq=r='clip(16+20*(0.5+0.5*sin($twoPi*$tExpr)),0,255)':g='clip(24+135*(0.5+0.5*sin($twoPi*$tExpr))*(1-min(1,hypot(X-W/2,Y-H/2)/(W*0.55))),0,255)':b='clip(30+95*(0.5+0.5*sin($twoPi*$tExpr))*(1-min(1,hypot(X-W/2,Y-H/2)/(W*0.55))),0,255)'"
        $inputSpec = "color=c=0x121417:s=${size}:r=${Fps}:d=${Duration}"
    }
    "geometric" {
        $vf = "format=yuv420p,geq=r='clip(18+24*abs(sin((X/W)*12+$twoPi*$tExpr)*cos((Y/H)*8-$twoPi*$tExpr)),0,255)':g='clip(22+120*pow(abs(sin((X/W)*8+$twoPi*$tExpr)*sin((Y/H)*6+$twoPi*$tExpr)),2.4),0,255)':b='clip(28+90*pow(abs(cos((X/W)*8-$twoPi*$tExpr)*cos((Y/H)*6)),2.4),0,255)'"
        $inputSpec = "color=c=0x121417:s=${size}:r=${Fps}:d=${Duration}"
    }
    "particles" {
        $vf = "format=yuv420p,noise=alls=8:allf=t,curves=all='0/0 0.92/0.02 1/0.85',eq=brightness=0.02:saturation=1.4,colorbalance=gs=0.35:bs=0.18"
        $inputSpec = "color=c=0x101317:s=${size}:r=${Fps}:d=${Duration}"
    }
    "rain" {
        $vf = "format=yuv420p,noise=alls=14:allf=t,boxblur=1:12,curves=all='0/0 0.85/0.03 1/0.7',colorbalance=gs=0.22:bs=0.28"
        $inputSpec = "color=c=0x0f1318:s=${size}:r=${Fps}:d=${Duration}"
    }
    "space" {
        $vf = "format=yuv420p,geq=r='clip(8+30*pow(0.5+0.5*sin($twoPi*$tExpr+X*0.004+Y*0.005),3),0,255)':g='clip(12+42*pow(0.5+0.5*cos($twoPi*$tExpr+X*0.003-Y*0.006),3),0,255)':b='clip(22+68*pow(0.5+0.5*sin($twoPi*$tExpr+X*0.002+Y*0.004),2),0,255)'"
        $inputSpec = "color=c=0x090b10:s=${size}:r=${Fps}:d=${Duration}"
    }
}

$vcodec = switch ($Codec) {
    "h264" { @("-c:v", "libx264", "-preset", "medium", "-crf", "$Crf", "-pix_fmt", "yuv420p") }
    "hevc" { @("-c:v", "libx265", "-preset", "medium", "-crf", "$Crf", "-pix_fmt", "yuv420p", "-tag:v", "hvc1") }
    "av1"  { @("-c:v", "libsvtav1", "-crf", "$Crf", "-pix_fmt", "yuv420p") }
}

$args = @(
    "-y",
    "-f", "lavfi", "-i", $inputSpec,
    "-vf", $vf,
    "-an",
    "-movflags", "+faststart"
) + $vcodec + @($Output)

Write-Host "Generating $Style ($size @ ${Fps}fps, ${Duration}s, $Codec) -> $Output"
& ffmpeg @args
if ($LASTEXITCODE -ne 0) {
    throw "FFmpeg exited with code $LASTEXITCODE"
}

$item = Get-Item $Output
$sha = (Get-FileHash -Path $Output -Algorithm SHA256).Hash.ToLower()
Write-Host ("Done: {0} ({1:N2} MB) SHA-256: {2}" -f $item.FullName, ($item.Length / 1MB), $sha)
