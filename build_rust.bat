@echo off
REM One-click build of the native Rust PaperFlow.exe (single file, no runtime needed)
setlocal
cd /d "%~dp0"

if not exist upstream (
  git clone --depth 1 https://github.com/google-research/paper-orchestra upstream || goto :err
)
if not exist third_party\pdfium_dl\bin\pdfium.dll (
  echo Downloading PDFium...
  if not exist third_party\pdfium_dl mkdir third_party\pdfium_dl
  curl -L -o third_party\pdfium_dl\pdfium.tgz https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz || goto :err
  tar -xzf third_party\pdfium_dl\pdfium.tgz -C third_party\pdfium_dl || goto :err
)

cd rust
cargo build --release || goto :err
cd ..
if not exist dist mkdir dist
copy /y rust\target\release\paper_orchestra.exe dist\PaperFlow.exe >nul || goto :err
echo.
echo Built: %CD%\dist\PaperFlow.exe
exit /b 0

:err
echo Build failed.
exit /b 1
