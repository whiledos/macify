@echo off
rem Start Macify with a Finder window open (optional path as the first argument). Build first (build-run.bat or
rem cargo build --release of every program).
cd /d %~dp0..
target\release\macify.exe --quit
set MACIFY_OPEN_FINDER=%~1
if "%~1"=="" set MACIFY_OPEN_FINDER=1
start "" "%cd%\target\release\macify.exe"