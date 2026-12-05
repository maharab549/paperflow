# Fetches the build inputs that are not stored in this repo (Windows):
#   upstream\              google-research/paper-orchestra (LaTeX templates + example), pinned commit
#   third_party\pdfium_dl\ prebuilt PDFium (bblanchon/pdfium-binaries), pinned release
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$UpstreamCommit = "290527df7be696e772d2adff1ee257cfe2224bc5"
$PdfiumRelease = "chromium%2F8193"
$Pdfium = "pdfium-win-x64"

function Run([string]$what, [scriptblock]$cmd) {
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}

if (-not (Test-Path "upstream\templates")) {
    Write-Host "==> Fetching upstream paper-orchestra @ $($UpstreamCommit.Substring(0, 8))"
    if (Test-Path upstream) { Remove-Item -Recurse -Force upstream }
    Run "git init" { git init -q upstream }
    Run "git remote" { git -C upstream remote add origin https://github.com/google-research/paper-orchestra }
    Run "git fetch" { git -C upstream fetch -q --depth 1 origin $UpstreamCommit }
    Run "git checkout" { git -C upstream checkout -q FETCH_HEAD }
}

if (-not (Test-Path "third_party\pdfium_dl\bin\pdfium.dll")) {
    Write-Host "==> Fetching PDFium ($Pdfium)"
    New-Item -ItemType Directory -Force third_party\pdfium_dl | Out-Null
    $tgz = "third_party\pdfium_dl\pdfium.tgz"
    Invoke-WebRequest -UseBasicParsing -Uri "https://github.com/bblanchon/pdfium-binaries/releases/download/$PdfiumRelease/$Pdfium.tgz" -OutFile $tgz
    Run "tar" { tar -xzf $tgz -C third_party\pdfium_dl }
    Remove-Item $tgz
}
Write-Host "==> Dependencies ready"
