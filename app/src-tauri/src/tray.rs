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
        "hide_idle" => drop(settings::update(|s| s.island.hide_idle = !s.island.hide_idle)),
        "hide_popup" => drop(settings::update(|s| s.island.hide_popup = !s.island.hide_popup)),
        "show_calls" => drop(settings::update(|s| s.island.show_calls = !s.island.show_calls)),
        "show_in_fullscreen" => drop(settings::update(|s| s.island.show_in_fullscreen = !s.island.show_in_fullscreen)),
        "explicit_badge" => drop(settings::update(|s| s.island.explicit_badge = !s.island.explicit_badge)),
        "open_at_login" => drop(settings::update(|s| s.general.open_at_login = !s.general.open_at_login)),
        _ => {}
    }
}
