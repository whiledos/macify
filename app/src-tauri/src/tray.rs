//! The one tray icon: the island's timers and toggles (from Islet), "Open at login", quit.
//! The menu always reflects the settings store; it is rebuilt after every change.

use macify_core::settings;
use tauri::{
    AppHandle, Emitter, Wry,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
};

const ID: &str = "macify";
const TIMERS: &[(u32, &str)] = &[
    (60, "1 minute"),
    (300, "5 minutes"),
    (600, "10 minutes"),
    (900, "15 minutes"),
    (1500, "25 minutes"),
];
const STYLES: &[(&str, &str)] = &[("inline", "One line"), ("stacked", "Two lines"), ("minimal", "Artwork only")];

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let s = settings::get();
    let check = |id: &str, label: &str, on: bool| CheckMenuItem::with_id(app, id, label, true, on, None::<&str>);

    let timer = Submenu::with_id(app, "timer", "Island timer", true)?;
    for (secs, label) in TIMERS {
        timer.append(&MenuItem::with_id(app, format!("timer:{secs}"), *label, true, None::<&str>)?)?;
    }
    timer.append(&PredefinedMenuItem::separator(app)?)?;
    timer.append(&MenuItem::with_id(app, "timer:0", "Cancel timer", true, None::<&str>)?)?;

    let style = Submenu::with_id(app, "style", "Island compact style", true)?;
    for (id, label) in STYLES {
        style.append(&check(&format!("style:{id}"), label, s.island.compact_style == *id)?)?;
    }

    Menu::with_items(
        app,
        &[
            &timer,
            &style,
            &PredefinedMenuItem::separator(app)?,
            &check("hide_idle", "Hide island when idle", s.island.hide_idle)?,
            &check("hide_popup", "Hide Windows volume popup", s.island.hide_popup)?,
            &check("show_calls", "Show calls (Discord, Telegram, ...)", s.island.show_calls)?,
            &check("show_in_fullscreen", "Show island over fullscreen apps", s.island.show_in_fullscreen)?,
            &check("explicit_badge", "Explicit badge (looks songs up online)", s.island.explicit_badge)?,
            &PredefinedMenuItem::separator(app)?,
            &check("open_at_login", "Open at login", s.general.open_at_login)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "finder", "Finder", true, None::<&str>)?,
            &MenuItem::with_id(app, "settings", "Settings\u{2026}", true, None::<&str>)?,
            &MenuItem::with_id(app, "glass_lab", "Glass Lab", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit Macify", true, None::<&str>)?,
        ],
    )
}

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon(app.default_window_icon().expect("the app icon is bundled").clone())
        .tooltip("Macify")
        .menu(&build_menu(app)?)
        .on_menu_event(|app, event| on_menu(app, event.id.as_ref()))
        .build(app)?;
    Ok(())
}

/// Rebuild the menu so its ticks match the settings. Safe to call from any thread.
pub fn refresh(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let (Some(tray), Ok(menu)) = (handle.tray_by_id(ID), build_menu(&handle)) {
            let _ = tray.set_menu(Some(menu));
        }
    });
}

fn on_menu(app: &AppHandle, id: &str) {
    if let Some(secs) = id.strip_prefix("timer:") {
        let _ = app.emit("timer", secs.parse::<u32>().unwrap_or(0));
        return;
    }
    if let Some(style) = id.strip_prefix("style:") {
        let style = style.to_string();
        settings::update(|s| s.island.compact_style = style);
        return;
    }
    match id {
        "quit" => app.exit(0),
        "finder" => crate::finder::show(app),
        "settings" => open_settings(app, None),
        "glass_lab" => open_glass_lab(app),
        "hide_idle" => drop(settings::update(|s| s.island.hide_idle = !s.island.hide_idle)),
        "hide_popup" => drop(settings::update(|s| s.island.hide_popup = !s.island.hide_popup)),
        "show_calls" => drop(settings::update(|s| s.island.show_calls = !s.island.show_calls)),
        "show_in_fullscreen" => drop(settings::update(|s| s.island.show_in_fullscreen = !s.island.show_in_fullscreen)),
        "explicit_badge" => drop(settings::update(|s| s.island.explicit_badge = !s.island.explicit_badge)),
        "open_at_login" => drop(settings::update(|s| s.general.open_at_login = !s.general.open_at_login)),
        _ => {}
    }
}

/// The test page for the glass: every variant, the Appearance and Liquid Glass controls, and the
/// same capsule, menu and panel materials the dock, menus and Control Center use.
pub fn open_glass_lab(app: &AppHandle) {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    if let Some(window) = app.get_webview_window("glass-lab") {
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let app = app.clone();
    // Building a window blocks on the UI thread; do it from another one so this event handler
    // can return first.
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

/// The Settings window: a transparent window whose sidebar and slider thumbs are real glass
/// (Glass Regions). `panel` picks the page; an open window is brought to the front and moved there.
pub fn open_settings(app: &AppHandle, panel: Option<&str>) {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    let panel = panel.unwrap_or("general").to_owned();
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = tauri::Emitter::emit(&window, "settings:goto", panel);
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
