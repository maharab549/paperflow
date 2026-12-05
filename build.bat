@echo off
REM Builds dist\PaperFlow.exe (Windows). Needs the Rust toolchain: https://rustup.rs
setlocal
cd /d "%~dp0"

powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-deps.ps1 || goto :err
cargo build --release --locked || goto :err
if not exist dist mkdir dist
copy /y target\release\paperflow.exe dist\PaperFlow.exe >nul || goto :err
echo.
echo Built: %CD%\dist\PaperFlow.exe
exit /b 0

:err
echo Build failed.
exit /b 1
