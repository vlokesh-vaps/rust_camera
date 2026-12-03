@ECHO OFF
ECHO ============================================
ECHO   RTSP Camera Management System - Startup
ECHO ============================================
ECHO.

:: Check if backend is built
SET BINARY=target\release\rtsp_camera_backend.exe
IF NOT EXIST "%BINARY%" (
    IF EXIST "backend\target\release\rtsp_camera_backend.exe" (
        SET BINARY=backend\target\release\rtsp_camera_backend.exe
    ) ELSE (
        ECHO Building backend (release)...
        cargo build --release
        IF ERRORLEVEL 1 (
            ECHO Backend build failed!
            PAUSE
            EXIT /B 1
        )
    )
)

:: Create data directory
IF NOT EXIST "data" mkdir data
IF NOT EXIST "logs" mkdir logs

:: Set environment variables
SET DATABASE_URL=sqlite:./data/cameras.db
SET HOST=0.0.0.0
SET PORT=8080
SET RUST_LOG=rtsp_camera_backend=info,axum=info,sqlx=warn

:: Start backend in background
ECHO Starting backend server on http://0.0.0.0:8080...
START "RTSP Backend" /B %BINARY%

:: Wait for backend to start
TIMEOUT /T 3 /NOBREAK >NUL

:: Start frontend
ECHO Starting frontend dev server on http://localhost:5173...
cd frontend
npm.cmd run dev

PAUSE
