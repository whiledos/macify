@echo off
rem Start Macify with the Settings window open.
cd /d %~dp0..
taskkill /f /im macify.exe >nul 2>&1
set MACIFY_OPEN_SETTINGS=1
start "" "%cd%\target\release\macify.exe"
