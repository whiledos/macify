@echo off
rem The control gallery of the native UI engine, in a real window. "kit-demo prototype" shows the test window
rem instead: a sidebar, a glass toolbar, a list of 100,000 rows and a text editor.
cd /d %~dp0..
set WHICH=%1
if "%WHICH%"=="" set WHICH=gallery
cargo run -q -p macify-apps -- --demo %WHICH%
