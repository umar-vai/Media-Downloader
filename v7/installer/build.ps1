# Media Downloader 7.1: the release program and its setup, in target\dist.
#   installer\build.ps1            build, then make the setup
#   installer\build.ps1 -NoBuild   only the setup (the program is built already)
param([switch]$NoBuild)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
    if (-not $NoBuild) {
        cargo build --release --locked
        if ($LASTEXITCODE) { throw "cargo build failed" }
    }
    $iscc = @(
        (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source,
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $iscc) { throw "Inno Setup 6 isn't installed (winget install JRSoftware.InnoSetup)" }
    New-Item -ItemType Directory -Force target\dist | Out-Null
    & $iscc /Qp "/DAppVersion=$version" installer\mdm.iss
    if ($LASTEXITCODE) { throw "Inno Setup failed" }
    Copy-Item target\release\mediadownloader.exe "target\dist\MediaDownloader-$version-portable.exe" -Force
    Get-ChildItem target\dist "MediaDownloader-$version-*" | ForEach-Object { "{0}  {1:N0} bytes" -f $_.Name, $_.Length }
} finally {
    Pop-Location
}
