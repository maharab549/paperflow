# Publishes a new PaperFlow version. Every installed copy picks it up on its next start.
#   publish.bat 1.0.1 "What changed in this version"
# Steps: set the version in Cargo.toml -> build dist\PaperFlow.exe -> write latest.json
#        -> commit, tag v<version>, push. GitHub Actions then attaches the exe to a Release.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Notes = ""
)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$Repo = "maharab549/paperflow"
$Version = $Version.TrimStart("v", "V")
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3" }

$tag = "v$Version"
if (git tag --list $tag) { throw "Tag $tag already exists. Pick a higher version." }

# 1. version
$toml = "rust\Cargo.toml"
$text = Get-Content $toml -Raw
$text = [regex]::Replace($text, '(?m)^version = "[^"]*"', "version = `"$Version`"", 1)
[IO.File]::WriteAllText((Resolve-Path $toml), $text)

# 2. build
taskkill /IM paper_orchestra.exe /F 2>$null | Out-Null
taskkill /IM PaperFlow.exe /F 2>$null | Out-Null
cmd /c build_rust.bat
if ($LASTEXITCODE -ne 0) { throw "Build failed" }

# 3. manifest (the exe URL is pinned to the tag, so it never changes after publishing)
$exe = "dist\PaperFlow.exe"
$manifest = [ordered]@{
    version = $Version
    url     = "https://raw.githubusercontent.com/$Repo/$tag/dist/PaperFlow.exe"
    sha256  = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
    size    = (Get-Item $exe).Length
    notes   = $Notes
}
[IO.File]::WriteAllText("$PSScriptRoot\latest.json", ($manifest | ConvertTo-Json) + "`n")

# 4. publish
git add -A
$msg = if ($Notes) { "Release $tag`n`n$Notes" } else { "Release $tag" }
git commit -m $msg
git tag $tag
git push origin HEAD
git push origin $tag
Write-Host ""
Write-Host "Published $tag. Installed apps will offer the update on their next start." -ForegroundColor Green
