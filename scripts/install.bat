@echo off
rem Build the release, ask a running Macify to quit (and wait until its guard has finished), copy every program to
rem Programs\Macify and start it.
cd /d %~dp0..
cargo build --release -p macify -p macify-island -p macify-web -p macify-apps -p macify-guard || (echo BUILD FAILED & pause & exit /b 1)
target\release\macify.exe --quit
timeout /t 8 /nobreak >nul
taskkill /f /im macify.exe >nul 2>&1
set DIR=%LOCALAPPDATA%\Programs\Macify
if not exist "%DIR%" mkdir "%DIR%"
for %%f in (macify macify-island macify-web macify-apps macify-guard) do (
  copy /y target\release\%%f.exe "%DIR%\%%f.exe" >nul || (echo COPY FAILED: %%f.exe & pause & exit /b 1)
)
start "" "%DIR%\macify.exe"
echo Installed and started.