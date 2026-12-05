@echo off
REM Legacy Python/WebView edition (superseded by the native Rust app in the repo root).
REM Builds dist\PaperOrchestraStudio.exe. Needs Python 3.11+ and the Edge WebView2 runtime.
setlocal
cd /d "%~dp0..\.."

if not exist upstream\templates (
  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\fetch-deps.ps1 || goto :err
)
if not exist .venv (
  python -m venv .venv || goto :err
  .venv\Scripts\python -m pip install --upgrade pip
  .venv\Scripts\pip install -r upstream\requirements.txt pywebview pyinstaller || goto :err
)

cd legacy\python-webview\app
..\..\..\.venv\Scripts\pyinstaller --noconfirm --clean --distpath ..\..\..\dist --workpath ..\..\..\build PaperOrchestraStudio.spec || goto :err
cd ..\..\..
echo.
echo Built: %CD%\dist\PaperOrchestraStudio.exe
exit /b 0

:err
echo Build failed.
exit /b 1
