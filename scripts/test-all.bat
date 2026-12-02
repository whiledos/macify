@echo off
rem Rust tests, then the smoke test of the built programs.
cd /d %~dp0..
cargo test --workspace --lib --bins --tests || (echo RUST TESTS FAILED & pause & exit /b 1)
cargo build -p macify-island -p macify-apps || (echo BUILD FAILED & pause & exit /b 1)
cargo test -p macify -- --ignored the_built_programs || (echo SMOKE TEST FAILED & pause & exit /b 1)
echo ALL TESTS PASSED
pause