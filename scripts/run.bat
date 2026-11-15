@echo off
rem Start the already built Macify (no rebuild): the quick build if there is one, else the release build.
cd /d %~dp0..
if exist target\quick\macify.exe (start "" "%cd%\target\quick\macify.exe") else start "" "%cd%\target\release\macify.exe"
