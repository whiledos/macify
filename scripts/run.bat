@echo off
rem Start the already built Macify (no rebuild).
cd /d %~dp0..
start "" "%cd%\target\release\macify.exe"
