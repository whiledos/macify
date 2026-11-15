@echo off
rem Stop Macify, rebuild with the quick profile (a few seconds), copy it over the installed Macify (the Start menu
rem shortcut runs %LOCALAPPDATA%\Programs\Macify\macify.exe) and start that. For a full release build use:
rem cargo build --release -p macify
cd /d %~dp0..
taskkill /f /im macify.exe >nul 2>&1
cargo build --profile quick -p macify -p macify-guard || (echo BUILD FAILED & pause & exit /b 1)
set "INSTALLED=%LOCALAPPDATA%\Programs\Macify"
if exist "%INSTALLED%\macify.exe" (
  copy /y "target\quick\macify.exe" "%INSTALLED%\macify.exe" >nul
  copy /y "target\quick\macify-guard.exe" "%INSTALLED%\macify-guard.exe" >nul
  start "" "%INSTALLED%\macify.exe"
) else (
  start "" "%cd%\target\quick\macify.exe"
)
echo Started.
