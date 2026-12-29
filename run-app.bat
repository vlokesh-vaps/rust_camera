@echo off
setlocal EnableExtensions
cd /d "%~dp0"
title RTSP VMS - Application Launcher

if not exist "data" mkdir "data"
if not exist "logs" mkdir "logs"

:: Add GStreamer bin directory to PATH if installed (needed for native D3D11 desktop playback)
set "GST_ROOT="
if defined GSTREAMER_1_0_ROOT_MSVC_X86_64 (
    if exist "%GSTREAMER_1_0_ROOT_MSVC_X86_64%\bin" set "GST_ROOT=%GSTREAMER_1_0_ROOT_MSVC_X86_64%"
)
if not defined GST_ROOT (
    if exist "%LOCALAPPDATA%\Programs\gstreamer\1.0\msvc_x86_64\bin" set "GST_ROOT=%LOCALAPPDATA%\Programs\gstreamer\1.0\msvc_x86_64"
)
if not defined GST_ROOT (
    if exist "C:\gstreamer\1.0\msvc_x86_64\bin" set "GST_ROOT=C:\gstreamer\1.0\msvc_x86_64"
)
if defined GST_ROOT (
    set "PATH=%GST_ROOT%\bin;%PATH%"
    if exist "%GST_ROOT%\lib\pkgconfig" set "PKG_CONFIG_PATH=%GST_ROOT%\lib\pkgconfig"
)

:: Support direct command-line argument: run-app.bat web | desktop | dev | rebuild | rebuild-desktop
if /i "%~1"=="web" goto RUN_WEB
if /i "%~1"=="desktop" goto RUN_DESKTOP
if /i "%~1"=="dev" goto RUN_DEV
if /i "%~1"=="rebuild" goto REBUILD_WEB
if /i "%~1"=="rebuild-desktop" goto REBUILD_DESKTOP

:MENU
cls
echo ==========================================================
echo   RTSP VMS - Camera Management System Launcher
echo ==========================================================
echo.
echo   [1] Run Web App       (http://127.0.0.1:8080)
echo   [2] Run Desktop App   (Tauri + Native D3D11/GStreamer)
echo   [3] Run Dev Mode      (Backend + Vite :5173)
echo   [4] Rebuild ^& Run Web App     (Latest code changes)
echo   [5] Rebuild ^& Run Desktop App (Latest code changes)
echo   [0] Exit
echo.
set "CHOICE="
set /p "CHOICE=Select an option [1-5, 0 to exit, default 1]: "
if defined CHOICE set "CHOICE=%CHOICE: =%"
if "%CHOICE%"=="" set "CHOICE=1"

if "%CHOICE%"=="1" goto RUN_WEB
if "%CHOICE%"=="2" goto RUN_DESKTOP
if "%CHOICE%"=="3" goto RUN_DEV
if "%CHOICE%"=="4" goto REBUILD_WEB
if "%CHOICE%"=="5" goto REBUILD_DESKTOP
if "%CHOICE%"=="0" exit /b 0
echo Invalid choice: "%CHOICE%".
goto MENU

:LOAD_MSVC
set "VCVARS="
if exist "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat" (
    set "VCVARS=C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
) else if exist "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" (
    set "VCVARS=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
) else if exist "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" (
    set "VCVARS=C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
)
if defined VCVARS (
    echo Loading Visual Studio Build Tools environment...
    call "%VCVARS%" >nul
    if errorlevel 1 (
        echo [ERROR] Failed to initialize vcvars64.bat
        exit /b 1
    )
) else (
    where link.exe >nul 2>&1
    if errorlevel 1 (
        echo [WARNING] MSVC link.exe / vcvars64.bat not found. Cargo builds may fail.
    )
)
exit /b 0

:BUILD_FRONTEND
echo Building frontend (TypeScript + Vite)...
call npm.cmd --prefix "frontend" run build
if errorlevel 1 (
    echo [ERROR] Frontend build failed!
    pause
    exit /b 1
)
exit /b 0

:RUN_WEB
set "BACKEND_EXE=target\release\rtsp_camera_backend.exe"
if not exist "%BACKEND_EXE%" (
    if exist "backend\target\release\rtsp_camera_backend.exe" (
        set "BACKEND_EXE=backend\target\release\rtsp_camera_backend.exe"
    ) else (
        echo Prebuilt backend not found. Building now...
        goto REBUILD_WEB
    )
)
if exist "config\mediamtx.yml" (
    if exist "target\release\config" copy /Y "config\mediamtx.yml" "target\release\config\mediamtx.yml" >nul
)
echo.
echo Starting RTSP VMS backend server on http://127.0.0.1:8080 ...
echo Keep this window open while using the application. Press Ctrl+C to stop.
echo.
start "" cmd /c "timeout /t 2 /nobreak >nul & start http://127.0.0.1:8080"
"%BACKEND_EXE%"
:: Return non-zero from :RUN_WEB failure check safely
if errorlevel 1 (
    echo.
    echo [ERROR] Backend server exited with an error. Check logs\mediamtx.log.
    pause
    exit /b 1
)
exit /b 0

:RUN_DESKTOP
set "DESKTOP_EXE="
if exist "target\desktop\release\rtsp_vms_desktop.exe" (
    set "DESKTOP_EXE=target\desktop\release\rtsp_vms_desktop.exe"
) else if exist "dist\RTSP-VMS.exe" (
    set "DESKTOP_EXE=dist\RTSP-VMS.exe"
) else if exist "target\release\rtsp_vms_desktop.exe" (
    set "DESKTOP_EXE=target\release\rtsp_vms_desktop.exe"
)
if not defined DESKTOP_EXE (
    echo Prebuilt desktop executable not found. Building now...
    goto REBUILD_DESKTOP
)
echo.
echo Launching RTSP VMS Desktop App: %DESKTOP_EXE%
if defined GST_ROOT (
    echo GStreamer runtime: %GST_ROOT%\bin
) else (
    echo [NOTE] GStreamer not found; app will use WebRTC playback if native D3D11 is unavailable.
)
start "" "%DESKTOP_EXE%"
exit /b 0

:RUN_DEV
call :LOAD_MSVC
if errorlevel 1 (
    pause
    exit /b 1
)
echo.
echo Starting Backend (dev) and Frontend Vite dev server in separate windows...
if defined VCVARS (
    start "RTSP VMS Backend (Dev)" cmd /s /k "cd /d "%~dp0" && call "%VCVARS%" >nul && cargo run -p rtsp_camera_backend"
) else (
    start "RTSP VMS Backend (Dev)" cmd /s /k "cd /d "%~dp0" && cargo run -p rtsp_camera_backend"
)
timeout /t 3 /nobreak >nul
start "RTSP VMS Frontend (Vite)" cmd /s /k "cd /d "%~dp0frontend" && npm.cmd run dev"
timeout /t 3 /nobreak >nul
start "" "http://localhost:5173"
echo.
echo Dev servers started:
echo   - Frontend: http://localhost:5173
echo   - Backend:  http://127.0.0.1:8080
echo Close the two server windows to stop them.
exit /b 0

:REBUILD_WEB
call :BUILD_FRONTEND
if errorlevel 1 exit /b 1
call :LOAD_MSVC
if errorlevel 1 (
    pause
    exit /b 1
)
echo.
echo Building backend release binary (rtsp_camera_backend)...
cargo build --release -p rtsp_camera_backend
if errorlevel 1 (
    echo [ERROR] Backend release build failed!
    pause
    exit /b 1
)
goto RUN_WEB

:REBUILD_DESKTOP
call :BUILD_FRONTEND
if errorlevel 1 exit /b 1
call :LOAD_MSVC
if errorlevel 1 (
    pause
    exit /b 1
)
if not defined GST_ROOT (
    echo [WARNING] GStreamer MSVC SDK not found; native desktop build may fail without PKG_CONFIG_PATH.
)
echo.
echo Building desktop release binary (rtsp_vms_desktop)...
cargo build --release -p rtsp_vms_desktop --target-dir target/desktop
if errorlevel 1 (
    echo [ERROR] Desktop release build failed!
    pause
    exit /b 1
)
goto RUN_DESKTOP
