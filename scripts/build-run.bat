@echo off
rem Stop Macify, rebuild with the quick profile (a few seconds) and start it. For a full release build use: cargo build --release -p macify
cd /d %~dp0..
taskkill /f /im macify.exe >nul 2>&1
cargo build --profile quick -p macify || (echo BUILD FAILED & pause & exit /b 1)
start "" "%cd%\target\quick\macify.exe"
echo Started.
