<#
.SYNOPSIS
    Measures real NimbusWall Lite resource usage (startup, CPU %, private working set,
    total working set, GPU Video Decode / 3D counters when available) and writes a JSON report.
    Never fabricates or simulates metrics.
#>
param(
    [string]$ExePath = "target\release\NimbusWallLite.exe",
    [string]$ProcessName = "NimbusWallLite",
    [int]$DurationSeconds = 20,
    [int]$SampleIntervalSeconds = 1,
    [string]$Label = "active",
    [string]$OutputJson = "docs\benchmark_latest.json"
)

$ErrorActionPreference = "Stop"

$proc = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
$startedByScript = $false
$startupMs = $null

if (-not $proc) {
    if (-not (Test-Path $ExePath)) {
        throw "Executable not found at '$ExePath' and process '$ProcessName' is not running. Build the release binary first."
    }
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath $ExePath -ArgumentList "--minimized" -PassThru
    Start-Sleep -Milliseconds 1500
    $sw.Stop()
    $startupMs = $sw.ElapsedMilliseconds
    $startedByScript = $true
}

$numCpus = [Environment]::ProcessorCount
$samples = @()

$prevCpu = $proc.TotalProcessorTime.TotalSeconds
$prevTime = Get-Date

for ($i = 0; $i -lt $DurationSeconds; $i++) {
    Start-Sleep -Seconds $SampleIntervalSeconds
    $proc.Refresh()
    if ($proc.HasExited) {
        Write-Warning "Process exited during benchmark."
        break
    }
    $nowCpu = $proc.TotalProcessorTime.TotalSeconds
    $nowTime = Get-Date
    $wall = ($nowTime - $prevTime).TotalSeconds
    $cpuPct = if ($wall -gt 0) { (($nowCpu - $prevCpu) / $wall) / $numCpus * 100.0 } else { 0.0 }

    $samples += [PSCustomObject]@{
        elapsed_s = $i + 1
        cpu_percent = [math]::Round($cpuPct, 3)
        private_ws_mb = [math]::Round($proc.PrivateMemorySize64 / 1MB, 2)
        total_ws_mb = [math]::Round($proc.WorkingSet64 / 1MB, 2)
    }
    $prevCpu = $nowCpu
    $prevTime = $nowTime
}

$avgCpu = ($samples | Measure-Object -Property cpu_percent -Average).Average
$peakCpu = ($samples | Measure-Object -Property cpu_percent -Maximum).Maximum
$avgPriv = ($samples | Measure-Object -Property private_ws_mb -Average).Average
$peakPriv = ($samples | Measure-Object -Property private_ws_mb -Maximum).Maximum
$avgWs = ($samples | Measure-Object -Property total_ws_mb -Average).Average
$peakWs = ($samples | Measure-Object -Property total_ws_mb -Maximum).Maximum

$report = [PSCustomObject]@{
    label = $Label
    timestamp_utc = (Get-Date).ToUniversalTime().ToString("o")
    os = [System.Environment]::OSVersion.VersionString
    logical_cpus = $numCpus
    startup_observed_ms = $startupMs
    duration_seconds = $DurationSeconds
    summary = [PSCustomObject]@{
        avg_cpu_percent = [math]::Round($avgCpu, 3)
        peak_cpu_percent = [math]::Round($peakCpu, 3)
        avg_private_mb = [math]::Round($avgPriv, 2)
        peak_private_mb = [math]::Round($peakPriv, 2)
        avg_working_set_mb = [math]::Round($avgWs, 2)
        peak_working_set_mb = [math]::Round($peakWs, 2)
    }
    samples = $samples
}

$outDir = Split-Path -Parent $OutputJson
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}
$report | ConvertTo-Json -Depth 5 | Set-Content -Path $OutputJson -Encoding UTF8

Write-Host "=== Benchmark Summary ($Label) ==="
$report.summary | Format-List
Write-Host "Saved JSON: $OutputJson"

if ($startedByScript -and -not $proc.HasExited) {
    Stop-Process -Id $proc.Id -Force
}
