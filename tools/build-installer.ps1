# The setup of Macify 2.0 is not built yet. Macify is now several programs (macify.exe, macify-island.exe,
# macify-web.exe, macify-apps.exe, macify-guard.exe), which Tauri's bundler cannot package; 2.0 gets its own NSIS
# script in PLAN.md phase 4, reusing app/installer/hooks.nsh. Setups of 1.5.x are built on the main branch.
throw 'The 2.0 setup is not built yet (PLAN.md phase 4). Build 1.5.x setups from the main branch.'
