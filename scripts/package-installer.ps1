# Build RTSP VMS Native Windows Desktop App (.exe) & Setup Wizard Installer (.exe)
param(
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "=====================================================" -ForegroundColor Cyan
Write-Host "  RTSP VMS - Desktop App & Setup Wizard Builder" -ForegroundColor Cyan
Write-Host "=====================================================" -ForegroundColor Cyan

# 1. Ensure ffmpeg.exe is bundled in bin/ for H.265/HEVC fallback
$ffmpegDest = Join-Path $root "bin\ffmpeg.exe"
if (-not (Test-Path $ffmpegDest)) {
    $ffmpegCmd = Get-Command ffmpeg -ErrorAction SilentlyContinue
    if ($ffmpegCmd) {
        $realTarget = (Get-Item $ffmpegCmd.Source).Target
        if (-not $realTarget) { $realTarget = $ffmpegCmd.Source }
        Write-Host "`nCopying ffmpeg.exe into bin\..." -ForegroundColor Yellow
        Copy-Item $realTarget $ffmpegDest -Force
    } else {
        Write-Warning "ffmpeg.exe not found on PATH; H.265 transcoding fallback requires ffmpeg.exe in bin\"
    }
}

# 2. Build React Frontend
Write-Host "`n[1/4] Building React frontend..." -ForegroundColor Yellow
Set-Location (Join-Path $root "frontend")
npm.cmd run build
if ($LASTEXITCODE -ne 0) { throw "Frontend build failed!" }

# 3. Run Backend Tests
Set-Location $root
if (-not $SkipTests) {
    Write-Host "`n[2/4] Running backend unit & integration tests..." -ForegroundColor Yellow
    cargo test -p rtsp_camera_backend
    if ($LASTEXITCODE -ne 0) { throw "Backend tests failed!" }
}

# 4. Build Tauri Desktop App & NSIS Setup Wizard Installer
Write-Host "`n[3/4] Building RTSP VMS Desktop (.exe) & NSIS Setup Wizard..." -ForegroundColor Yellow
$tauriNsisPartial = Join-Path $env:LOCALAPPDATA "tauri\nsis-3.13"
$tauriNsisReady = Join-Path $env:LOCALAPPDATA "tauri\NSIS"
if ((Test-Path $tauriNsisPartial) -and -not (Test-Path $tauriNsisReady)) {
    Write-Host "Cleaning incomplete NSIS cache directory..." -ForegroundColor DarkYellow
    Remove-Item $tauriNsisPartial -Recurse -Force -ErrorAction SilentlyContinue
}
Set-Location (Join-Path $root "src-tauri")
& (Join-Path $root "frontend\node_modules\.bin\tauri.cmd") build --bundles nsis
if ($LASTEXITCODE -ne 0) { throw "Tauri desktop & NSIS build failed!" }

# 5. Collect outputs into dist/
Write-Host "`n[4/4] Collecting distributable executables into dist\..." -ForegroundColor Yellow
$distDir = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $distDir | Out-Null

$desktopExe = Join-Path $root "target\release\rtsp_vms_desktop.exe"
if (Test-Path $desktopExe) {
    Copy-Item $desktopExe (Join-Path $distDir "RTSP-VMS.exe") -Force
}

$nsisDir = Join-Path $root "target\release\bundle\nsis"
if (Test-Path $nsisDir) {
    Get-ChildItem $nsisDir -Filter "*.exe" | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $distDir $_.Name) -Force
    }
}

Set-Location $root
Write-Host "`n✓ Build complete! Outputs in dist\:" -ForegroundColor Green
Get-ChildItem $distDir -Filter "*.exe" | ForEach-Object {
    $mb = [math]::Round($_.Length / 1MB, 1)
    Write-Host "  - $($_.Name) ($mb MB)" -ForegroundColor Cyan
}
