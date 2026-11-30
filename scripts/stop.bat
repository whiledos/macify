@echo off
rem Stop Macify the way Quit does (the taskbar comes back); if it does not answer, end it. If the taskbar is still
rem missing afterwards, run restore.bat.
cd /d %~dp0..
if exist target\release\macify.exe (target\release\macify.exe --quit) else if exist target\quick\macify.exe (target\quick\macify.exe --quit)
taskkill /f /im macify.exe >nul 2>&1