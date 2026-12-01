//! "About This PC" for the web Settings page (kept for comparison until PLAN.md phase 4).

use macify_winshell::pc::SystemInfo;

#[tauri::command]
pub fn system_info() -> SystemInfo {
    macify_winshell::pc::system_info()
}
