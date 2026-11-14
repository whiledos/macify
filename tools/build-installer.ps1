# Builds the NSIS installer: release guard as a sidecar next to macify.exe, then the Tauri bundle.
# Needs the Tauri CLI:  cargo install tauri-cli --version "^2"
# Not yet run end to end (see PLAN.md, phase 11).
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

cargo build --release -p macify-guard
$bin = 'app/src-tauri/binaries'
New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item target/release/macify-guard.exe "$bin/macify-guard-x86_64-pc-windows-msvc.exe" -Force

Set-Location app/src-tauri
cargo tauri build --config tauri.bundle.conf.json
Write-Host 'Installer: target/release/bundle/nsis'
