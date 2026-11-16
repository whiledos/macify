# Builds the Macify setup (NSIS): the release guard as a sidecar next to macify.exe, the SF Pro Text fonts the setup
# installs when they are missing, then the Tauri bundle. Output: target/release/bundle/nsis/Macify_<version>_x64-setup.exe
# Needs the Tauri CLI:  cargo install tauri-cli --version "^2" --locked
# -Fonts: a folder with SF-Pro-Text-{Medium,Semibold,Bold}.otf (Apple's fonts are not kept in this repository).
param(
    [string]$Fonts = (Join-Path $env:USERPROFILE 'Desktop\projects\islet-mod\src-frontend\fonts')
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

cargo build --release -p macify-guard
if ($LASTEXITCODE -ne 0) { throw 'guard build failed' }
$bin = 'app/src-tauri/binaries'
New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item target/release/macify-guard.exe "$bin/macify-guard-x86_64-pc-windows-msvc.exe" -Force

$dest = 'app/src-tauri/fonts'
New-Item -ItemType Directory -Force $dest | Out-Null
foreach ($face in 'Medium', 'Semibold', 'Bold') {
    $file = Join-Path $Fonts "SF-Pro-Text-$face.otf"
    if (-not (Test-Path $file)) { throw "missing font: $file (pass -Fonts <folder>)" }
    Copy-Item $file $dest -Force
}

Push-Location app/src-tauri
try {
    cargo tauri build --config tauri.bundle.conf.json
    if ($LASTEXITCODE -ne 0) { throw 'tauri build failed' }
} finally {
    Pop-Location
}
# The setup is published as Macify-<major>.<minor>.exe (Macify-1.0.exe), with the patch number only when there is
# one (Macify-1.0.1.exe), not Tauri's Macify_1.0.0_x64-setup.exe.
$version = (Get-Content app/src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
$short = $version -replace '\.0$', ''
$built = Get-ChildItem "target/release/bundle/nsis/Macify_${version}_x64-setup.exe"
$named = Join-Path $built.DirectoryName "Macify-$short.exe"
Move-Item $built.FullName $named -Force
Write-Host "Setup: $named"
