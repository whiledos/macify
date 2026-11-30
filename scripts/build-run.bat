@echo off
rem Ask a running Macify to quit, rebuild every program with the quick profile (a few seconds) and start the new
rem macify.exe from target\quick. The installed Macify is left as it is (use install.bat to replace it).
rem Note: with "Open at login" on, the login entry points to this build until the installed Macify starts again.
cd /d %~dp0..
if exist target\quick\macify.exe (target\quick\macify.exe --quit) else if exist target\release\macify.exe (target\release\macify.exe --quit)
taskkill /im macify.exe >nul 2>&1
timeout /t 2 /nobreak >nul
cargo build --profile quick -p macify -p macify-island -p macify-web -p macify-apps -p macify-guard || (echo BUILD FAILED & pause & exit /b 1)
start "" "%cd%\target\quick\macify.exe"
echo Started.