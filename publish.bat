@echo off
REM Usage: publish.bat 1.2.0 "What changed"
if "%~1"=="" (
  echo Usage: publish.bat ^<version^> "release notes"
  echo Example: publish.bat 1.2.0 "Faster PDF previews"
  exit /b 1
)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\publish.ps1" -Version "%~1" -Notes "%~2"
