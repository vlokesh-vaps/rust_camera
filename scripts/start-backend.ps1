# Start Backend (Development)
Write-Host "Starting RTSP Camera Management Backend..." -ForegroundColor Cyan

Set-Location "$PSScriptRoot\..\backend"

$env:DATABASE_URL = "sqlite:./data/cameras.db"
$env:HOST = "0.0.0.0"
$env:PORT = "8080"
$env:RUST_LOG = "rtsp_camera_backend=info,axum=info,sqlx=warn"
$env:CAMERA_ENCRYPTION_KEY = "dev-key-change-this-in-production-32ch"

# Create data directory if not exists
New-Item -ItemType Directory -Force -Path ".\data" | Out-Null
New-Item -ItemType Directory -Force -Path "..\logs" | Out-Null

Write-Host "Running: cargo run" -ForegroundColor Yellow
cargo run
