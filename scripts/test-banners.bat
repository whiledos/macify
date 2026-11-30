@echo off
rem Start Macify so that it shows two sample notification banners a few seconds after start.
cd /d %~dp0..
target\release\macify.exe --quit
set MACIFY_TEST_NOTIFY=1
start "" "%cd%\target\release\macify.exe"