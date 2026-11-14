@echo off
rem Bring the Windows taskbar back after a crashed run.
cd /d %~dp0..
target\release\macify.exe --restore
