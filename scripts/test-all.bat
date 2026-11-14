@echo off
rem Rust tests, then the UI (node) tests.
cd /d %~dp0..
cargo test --workspace || (echo RUST TESTS FAILED & pause & exit /b 1)
for %%f in (tools\tests\*.mjs) do node --test %%f || (echo UI TEST FAILED: %%f & pause & exit /b 1)
echo ALL TESTS PASSED
pause
