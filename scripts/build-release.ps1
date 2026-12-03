# Build Production Release (Backend + Frontend + Windows Desktop Installer)
param(
    [switch]$SkipFrontend,
    [switch]$SkipBackend,
    [switch]$Installer
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

if ($Installer) {
    & "$PSScriptRoot\package-installer.ps1"
    exit $LASTEXITCODE
}

Write-Host "============================================" -ForegroundColor Cyan
Write-Host "  RTSP Camera Manager - Production Build" -ForegroundColor Cyan
Write-Host "============================================" -ForegroundColor Cyan

# Frontend build first so rust-embed picks up latest dist/
if (-not $SkipFrontend) {
    Write-Host "`nBuilding React frontend..." -ForegroundColor Yellow
    Set-Location "$root\frontend"
    if (-not (Test-Path "node_modules")) { npm.cmd install }
    npm.cmd run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed!" }
    Write-Host "Frontend built: frontend\dist\" -ForegroundColor Green
}

# Backend build
if (-not $SkipBackend) {
    Write-Host "`nBuilding Rust backend (release)..." -ForegroundColor Yellow
    Set-Location $root
    cargo build --release -p rtsp_camera_backend
    if ($LASTEXITCODE -ne 0) { throw "Backend build failed!" }
    Write-Host "Backend built: target\release\rtsp_camera_backend.exe" -ForegroundColor Green
}

Write-Host "`n✓ Production build complete!" -ForegroundColor Green
Write-Host "Run .\scripts\package-installer.ps1 to build RTSP-VMS.exe and the Windows Setup Wizard installer." -ForegroundColor Cyan
