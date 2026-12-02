# Builds the setup of Macify 2.0 (app/installer/macify.nsi): the four release programs in one file.
# Output: target/release/bundle/Macify-<version>.exe
# Needs NSIS: makensis on PATH, or the copy a Tauri 1.5 build downloaded.
#
# -Fonts also packs the SF Pro Text fonts from app/fonts (not in the repository) and installs them. Such a setup
# is for your own machine only: Apple's licence does not let the fonts be passed on. Never publish it.
param([switch]$Fonts)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$root = (Get-Location).Path

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) { $makensis = Join-Path $env:LOCALAPPDATA 'tauri\NSIS\makensis.exe' }
if (-not (Test-Path $makensis)) { throw 'makensis was not found: install NSIS' }

cargo build --release -p macify -p macify-island -p macify-apps -p macify-guard
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $version) { throw 'no version in Cargo.toml' }
$bundle = Join-Path $root 'target\release\bundle'
New-Item -ItemType Directory -Force $bundle | Out-Null
$name = "Macify-$version.exe"
$defines = @("/DVERSION=$version", "/DBIN=$root\target\release")
if ($Fonts) {
    $folder = Join-Path $root 'app\fonts'
    foreach ($weight in 'Medium', 'Semibold', 'Bold') {
        if (-not (Test-Path (Join-Path $folder "SF-Pro-Text-$weight.otf"))) { throw "no SF-Pro-Text-$weight.otf in app\fonts" }
    }
    $defines += "/DFONTS=$folder"
    $name = "Macify-$version-with-fonts.exe"
}
$setup = Join-Path $bundle $name
& $makensis /V2 /INPUTCHARSET UTF8 @defines "/DOUTPUT=$setup" app\installer\macify.nsi
if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
Write-Host "Setup: $setup"
