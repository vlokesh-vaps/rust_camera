# Start Frontend (Development)
Write-Host "Starting RTSP Camera Management Frontend..." -ForegroundColor Cyan

Set-Location "$PSScriptRoot\..\frontend"

Write-Host "Running: npm run dev" -ForegroundColor Yellow
npm.cmd run dev
