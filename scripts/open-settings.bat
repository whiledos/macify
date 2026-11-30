@echo off
rem Start Macify with the Settings window open.
cd /d %~dp0..
target\release\macify.exe --quit
set MACIFY_OPEN_SETTINGS=1
start "" "%cd%\target\release\macify.exe"