@echo off
rem All controls of the UI kit on one page (combo box, tooltips, alerts, switch...) in the browser.
cd /d %~dp0..
start http://localhost:4173/kit/demo.html
node tools\ui-dev-server.mjs
