<#
.SYNOPSIS
    Packages NimbusWall Lite into a portable ZIP with SHA-256 checksums,
    license notices, and optional NSIS installer (when makensis is available).
#>
param(
    [string]$Version = "1.0.0",
    [string]$OutDir = "dist"
)

$ErrorActionPreference = "Stop"

$exe = "target\release\NimbusWallLite.exe"
if (-not (Test-Path $exe)) {
    throw "Release binary not found at $exe. Run: cargo build --release"
}

$pkgName = "NimbusWallLite-$Version-windows-x64-portable"
$stage = Join-Path $OutDir $pkgName
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Copy-Item $exe (Join-Path $stage "NimbusWallLite.exe")
Copy-Item "README.md" $stage
Copy-Item "LICENSE" $stage
Copy-Item "docs\TROUBLESHOOTING.md" $stage
Copy-Item "docs\CLOUD_SETUP.md" $stage

$zipPath = Join-Path $OutDir "$pkgName.zip"
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path "$stage\*" -DestinationPath $zipPath

$exeSha = (Get-FileHash (Join-Path $stage "NimbusWallLite.exe") -Algorithm SHA256).Hash.ToLower()
$zipSha = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
@(
    "$exeSha  NimbusWallLite.exe"
    "$zipSha  $pkgName.zip"
) | Set-Content (Join-Path $OutDir "SHA256SUMS.txt") -Encoding ASCII

Write-Host "Portable package created: $zipPath"
Write-Host "Checksums written:        $(Join-Path $OutDir 'SHA256SUMS.txt')"

if (Get-Command makensis -ErrorAction SilentlyContinue) {
    Write-Host "Building optional NSIS installer..."
    & makensis "/DVERSION=$Version" "scripts\installer.nsi"
    $installerPath = Join-Path $OutDir "NimbusWallLite-$Version-setup-x64.exe"
    if (Test-Path $installerPath) {
        $instSha = (Get-FileHash $installerPath -Algorithm SHA256).Hash.ToLower()
        Add-Content (Join-Path $OutDir "SHA256SUMS.txt") "$instSha  NimbusWallLite-$Version-setup-x64.exe" -Encoding ASCII
    }
} else {
    Write-Host "NSIS (makensis) not installed; skipped optional installer build."
}
