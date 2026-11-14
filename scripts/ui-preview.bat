@echo off
rem UI in a normal browser with mocked Tauri (no Macify needed): http://localhost:4173/finder/index.html , /settings/index.html , /spotlight/index.html
cd /d %~dp0..
start http://localhost:4173/finder/index.html
node tools\ui-dev-server.mjs
