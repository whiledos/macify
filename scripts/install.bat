@echo off
rem Build the release, stop Macify (and wait until its guard has finished), copy it and its guard to Programs\Macify, start it.
cd /d %~dp0..
cargo build --release -p macify || (echo BUILD FAILED & pause & exit /b 1)
taskkill /f /im macify.exe >nul 2>&1
timeout /t 8 /nobreak >nul
set DIR=%LOCALAPPDATA%\Programs\Macify
if not exist "%DIR%" mkdir "%DIR%"
copy /y target\release\macify.exe "%DIR%\macify.exe" >nul || (echo COPY FAILED & pause & exit /b 1)
copy /y target\release\macify-guard.exe "%DIR%\macify-guard.exe" >nul || (echo COPY FAILED & pause & exit /b 1)
start "" "%DIR%\macify.exe"
echo Installed and started.
