@echo off
REM One-click build of PaperOrchestraStudio.exe
setlocal
cd /d "%~dp0"

if not exist upstream (
  git clone --depth 1 https://github.com/google-research/paper-orchestra upstream || goto :err
)
if not exist .venv (
  python -m venv .venv || goto :err
  .venv\Scripts\python -m pip install --upgrade pip
  .venv\Scripts\pip install -r upstream\requirements.txt pywebview pyinstaller || goto :err
)

cd app
..\.venv\Scripts\pyinstaller --noconfirm --clean --distpath ..\dist --workpath ..\build PaperOrchestraStudio.spec || goto :err
cd ..
echo.
echo Built: %CD%\dist\PaperOrchestraStudio.exe
exit /b 0

:err
echo Build failed.
exit /b 1
