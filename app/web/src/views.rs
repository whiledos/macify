//! Opens the windows the shell or a page asks for; Settings and the Glass Lab are made here.

use macify_ipc::Window;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub fn open(app: &AppHandle, window: Window) {
    match window {
        Window::Finder { path: Some(path) } => crate::finder::open(app, Some(path)),
        Window::Finder { path: None } => crate::finder::show(app),
        Window::Settings { panel } => open_settings(app, panel.as_deref()),
        Window::Spotlight { mode } => crate::spotlight::toggle(app, mode.id()),
        Window::NotificationCenter => crate::center::toggle(app),
        Window::Sound { x, y } => crate::sound::toggle(app, x, y),
        Window::GlassLab => open_glass_lab(app),
    }
}

/// The test page for the glass: every variant, the Appearance and Liquid Glass controls, and the
/// same capsule, menu and panel materials the dock, menus and Control Center use.
pub fn open_glass_lab(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("glass-lab") {
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let app = app.clone();
    // Building a window blocks on the UI thread; do it from another one so the caller can return first.
    std::thread::spawn(move || {
        let (width, height, x, y) = crate::place::in_work_area(1040.0, 700.0);
        let built = WebviewWindowBuilder::new(&app, "glass-lab", WebviewUrl::App("glass-lab/index.html".into()))
            .title("Macify Glass Lab")
            .inner_size(width, height)
            .position(x, y)
            .min_inner_size(720.0, 480.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            // A test bench: it stays above the windows it is held over, which is where the glass
            // is interesting (and keeps its backing in the topmost band with it).
            .always_on_top(true)
            .build();
        match built {
            Ok(window) => {
                if let Ok(hwnd) = window.hwnd() {
                    macify_winshell::apps::mark_own(hwnd, false);
                }
            }
            Err(error) => macify_core::log::error(format!("could not open the Glass Lab: {error}")),
        }
    });
}

/// A panel's name as it may appear in the page's address (`general` for anything else).
fn panel_name(panel: Option<&str>) -> &str {
    panel
        .filter(|name| (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase()))
        .unwrap_or("general")
}

/// The Settings window: a transparent window whose sidebar and slider thumbs are real glass
/// (Glass Regions). `panel` picks the page; an open window is brought to the front and moved there.
pub fn open_settings(app: &AppHandle, panel: Option<&str>) {
    let panel = panel_name(panel).to_owned();
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit("settings:goto", panel);
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let (width, height, x, y) = crate::place::in_work_area(900.0, 640.0);
        let built = WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App(format!("settings/index.html#{panel}").into()))
            .title("Macify Settings")
            .inner_size(width, height)
            .position(x, y)
            .min_inner_size(720.0, 460.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .build();
        match built {
            Ok(window) => {
                if let Ok(hwnd) = window.hwnd() {
                    macify_winshell::apps::mark_settings(hwnd);
                }
            }
            Err(error) => macify_core::log::error(format!("could not open Settings: {error}")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::panel_name;

    #[test]
    fn a_panel_name_cannot_change_the_address() {
        assert_eq!(panel_name(Some("dock")), "dock");
        assert_eq!(panel_name(None), "general");
        for name in ["", "../x", "dock?x=1", "Dock", &"a".repeat(33)] {
            assert_eq!(panel_name(Some(name)), "general", "{name}");
        }
    }
}
