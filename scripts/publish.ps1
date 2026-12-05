# Publishes a new PaperFlow version. Every installed copy offers it on its next start.
#   publish.bat 1.2.0 "What changed in this version"
# Steps: checks -> set version in Cargo.toml -> tests -> build dist\PaperFlow.exe
#        -> write latest.json -> commit, tag v<version>, push.
# GitHub Actions (release.yml) then builds Linux + macOS and publishes a Release with
# every binary and a latest.json covering all platforms.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Notes = ""
)
$ErrorActionPreference = "Stop"
$Root = Split-Path $PSScriptRoot -Parent
Set-Location $Root
$Repo = "maharab549/paperflow"

function Run([string]$what, [scriptblock]$cmd) {
    & $cmd
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}
function VersionKey([string]$v) { $p = $v.TrimStart("v", "V").Split("."); [int]$p[0] * 1000000 + [int]$p[1] * 1000 + [int]$p[2] }

# ---- checks -------------------------------------------------------------
$Version = $Version.Trim().Trim('"').TrimStart("v", "V")
$Notes = $Notes.Trim().Trim('"').Trim()
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must look like 1.2.3" }
$tag = "v$Version"
if (git tag --list $tag) { throw "Tag $tag already exists. Use a higher version." }
# compare with the last *committed* manifest, so a failed run can simply be re-run
$ErrorActionPreference = "Continue"
$committed = (git show HEAD:latest.json 2>&1 | Out-String)
$ok = $LASTEXITCODE -eq 0
$ErrorActionPreference = "Stop"
if ($ok -and $committed.Trim()) {
    $published = ($committed | ConvertFrom-Json).version
    if ((VersionKey $Version) -le (VersionKey $published)) {
        throw "Version $Version must be higher than the published $published, or installed apps won't update."
    }
}
Run "git fetch" { git fetch -q origin main }
$behind = git rev-list --count HEAD..origin/main
if ([int]$behind -gt 0) { throw "GitHub has $behind commit(s) you don't have. Run 'git pull' first." }

# ---- version + tests + build ---------------------------------------------
$toml = Join-Path $Root "Cargo.toml"
$text = [IO.File]::ReadAllText($toml)
$text = ([regex]'(?m)^version = "[^"]*"').Replace($text, "version = `"$Version`"", 1)
[IO.File]::WriteAllText($toml, $text)

Get-Process paperflow, paper_orchestra, PaperFlow -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

Run "Tests" { cargo test --release --quiet }
Run "Build" { cmd /c build.bat }

# ---- manifest (exe URL pinned to the tag, so it never changes after publishing)
$exe = Join-Path $Root "dist\PaperFlow.exe"
$info = (Get-Item $exe).VersionInfo
if ($info.ProductVersion -and -not $info.ProductVersion.StartsWith($Version)) {
    throw "Built exe reports version $($info.ProductVersion), expected $Version"
}
$manifest = [ordered]@{
    version = $Version
    url     = "https://raw.githubusercontent.com/$Repo/$tag/dist/PaperFlow.exe"
    sha256  = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
    size    = (Get-Item $exe).Length
    notes   = $Notes
}
[IO.File]::WriteAllText((Join-Path $Root "latest.json"), ($manifest | ConvertTo-Json) + "`n")

# ---- publish ----------------------------------------------------------------
# commit message via a file: PowerShell 5 mangles quotes/newlines in native arguments
$msgFile = Join-Path $env:TEMP "paperflow_release_msg.txt"
$msg = if ($Notes) { "Release $tag`n`n$Notes`n" } else { "Release $tag`n" }
[IO.File]::WriteAllText($msgFile, $msg)
Run "git add" { git add -A }
Run "git commit" { git commit -q -F $msgFile }
Remove-Item $msgFile -ErrorAction SilentlyContinue
Run "git tag" { git tag $tag }
Run "git push" { git push -q origin HEAD:main }
Run "git push tag" { git push -q origin $tag }
Write-Host ""
Write-Host "Published $tag." -ForegroundColor Green
Write-Host "Windows installs see it within ~5 minutes; Linux/macOS once the Release workflow finishes (~10 minutes):"
Write-Host "  https://github.com/$Repo/actions"
