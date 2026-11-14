@echo off
rem Stop Macify, rebuild the release build and start it.
cd /d %~dp0..
taskkill /f /im macify.exe >nul 2>&1
cargo build --release -p macify || (echo BUILD FAILED & pause & exit /b 1)
start "" "%cd%\target\release\macify.exe"
echo Started.
