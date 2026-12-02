@echo off
rem The Dynamic Island's page in a normal browser with mocked Tauri (no Macify needed).
cd /d %~dp0..
start http://localhost:4173/island/index.html
node tools\ui-dev-server.mjs
