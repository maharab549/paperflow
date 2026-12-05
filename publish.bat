@echo off
REM Usage: publish.bat 1.0.1 "What changed"
if "%~1"=="" (
  echo Usage: publish.bat ^<version^> "release notes"
  echo Example: publish.bat 1.0.1 "Faster PDF previews"
  exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0publish.ps1" -Version "%~1" -Notes "%~2"
