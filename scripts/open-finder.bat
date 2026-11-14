@echo off
rem Start Macify with a Finder window open (optional path as the first argument).
cd /d %~dp0..
taskkill /f /im macify.exe >nul 2>&1
set MACIFY_OPEN_FINDER=%~1
if "%~1"=="" set MACIFY_OPEN_FINDER=1
start "" "%cd%\target\release\macify.exe"
