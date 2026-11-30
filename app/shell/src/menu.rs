//! What the tray icon's menu says: the island's timers and switches (from Islet), "Open at login", the windows and
//! Quit. Its ticks are read from the settings each time it opens. This is plain data; `tray.rs` draws it.

use macify_core::settings::{COMPACT_STYLES, Settings};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Seconds; 0 cancels.
    Timer(u32),
    Style(&'static str),
    IslandEnabled,
    HideIdle,
    HidePopup,
    ShowCalls,
    ShowInFullscreen,
    ExplicitBadge,
    OpenAtLogin,
    Finder,
    Settings,
    GlassLab,
    Quit,
}

#[derive(Debug, PartialEq)]
pub enum Entry {
    Item { choice: Choice, label: &'static str, checked: bool, enabled: bool },
    Menu { label: &'static str, enabled: bool, entries: Vec<Entry> },
    Separator,
}

const TIMERS: &[(u32, &str)] = &[(60, "1 minute"), (300, "5 minutes"), (600, "10 minutes"), (900, "15 minutes"), (1500, "25 minutes")];
const STYLES: [&str; 3] = ["One line", "Two lines", "Artwork only"];

pub fn entries(settings: &Settings) -> Vec<Entry> {
    let island = &settings.island;
    let on = island.enabled;
    let item = |choice, label, checked, enabled| Entry::Item { choice, label, checked, enabled };
    let plain = |choice, label| item(choice, label, false, true);
    let mut timers: Vec<Entry> = TIMERS.iter().map(|&(seconds, label)| plain(Choice::Timer(seconds), label)).collect();
    timers.push(Entry::Separator);
    timers.push(plain(Choice::Timer(0), "Cancel timer"));
    let styles = COMPACT_STYLES
        .iter()
        .zip(STYLES)
        .map(|(&id, label)| item(Choice::Style(id), label, island.compact_style == id, true))
        .collect();
    vec![
        item(Choice::IslandEnabled, "Show the Dynamic Island", on, true),
        Entry::Menu { label: "Island timer", enabled: on, entries: timers },
        Entry::Menu { label: "Island compact style", enabled: on, entries: styles },
        Entry::Separator,
        item(Choice::HideIdle, "Hide island when idle", island.hide_idle, on),
        item(Choice::HidePopup, "Hide Windows volume popup", island.hide_popup, on),
        item(Choice::ShowCalls, "Show calls (Discord, Telegram, ...)", island.show_calls, on),
        item(Choice::ShowInFullscreen, "Show island over fullscreen apps", island.show_in_fullscreen, on),
        item(Choice::ExplicitBadge, "Explicit badge (looks songs up online)", island.explicit_badge, on),
        Entry::Separator,
        item(Choice::OpenAtLogin, "Open at login", settings.general.open_at_login, true),
        Entry::Separator,
        plain(Choice::Finder, "Finder"),
        plain(Choice::Settings, "Settings\u{2026}"),
        plain(Choice::GlassLab, "Glass Lab"),
        Entry::Separator,
        plain(Choice::Quit, "Quit Macify"),
    ]
}

/// Make the change a choice stands for; `false` for the choices that are not settings.
pub fn change(choice: Choice, settings: &mut Settings) -> bool {
    let island = &mut settings.island;
    let flip = |value: &mut bool| *value = !*value;
    match choice {
        Choice::IslandEnabled => flip(&mut island.enabled),
        Choice::Style(style) => island.compact_style = style.to_owned(),
        Choice::HideIdle => flip(&mut island.hide_idle),
        Choice::HidePopup => flip(&mut island.hide_popup),
        Choice::ShowCalls => flip(&mut island.show_calls),
        Choice::ShowInFullscreen => flip(&mut island.show_in_fullscreen),
        Choice::ExplicitBadge => flip(&mut island.explicit_badge),
        Choice::OpenAtLogin => flip(&mut settings.general.open_at_login),
        Choice::Timer(_) | Choice::Finder | Choice::Settings | Choice::GlassLab | Choice::Quit => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(entries: &[Entry]) -> Vec<(Choice, bool, bool)> {
        entries
            .iter()
            .flat_map(|entry| match entry {
                Entry::Item { choice, checked, enabled, .. } => vec![(*choice, *checked, *enabled)],
                Entry::Menu { entries, .. } => all(entries),
                Entry::Separator => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn every_switch_shows_its_setting_and_flips_it() {
        let mut settings = Settings::default();
        let toggles = [Choice::IslandEnabled, Choice::HideIdle, Choice::HidePopup, Choice::ShowCalls, Choice::ShowInFullscreen, Choice::ExplicitBadge, Choice::OpenAtLogin];
        let ticked = |settings: &Settings, wanted: Choice| all(&entries(settings)).into_iter().find(|(choice, _, _)| *choice == wanted).unwrap().1;
        for toggle in toggles {
            let before = ticked(&settings, toggle);
            assert!(change(toggle, &mut settings), "{toggle:?}");
            assert_eq!(ticked(&settings, toggle), !before, "{toggle:?}");
        }
    }

    #[test]
    fn the_island_entries_are_greyed_while_it_is_off() {
        let mut settings = Settings::default();
        settings.island.enabled = false;
        let menu = entries(&settings);
        assert!(all(&menu).iter().any(|&(choice, _, enabled)| choice == Choice::IslandEnabled && enabled), "it can be switched on");
        assert!(menu.iter().any(|entry| matches!(entry, Entry::Menu { label: "Island timer", enabled: false, .. })));
        assert!(all(&menu).iter().any(|&(choice, _, enabled)| choice == Choice::HideIdle && !enabled));
        assert!(all(&menu).iter().any(|&(choice, _, enabled)| choice == Choice::Quit && enabled));
    }

    #[test]
    fn one_style_is_ticked_and_choosing_another_moves_the_tick() {
        let mut settings = Settings::default();
        change(Choice::Style("minimal"), &mut settings);
        let styles: Vec<(Choice, bool)> = all(&entries(&settings))
            .into_iter()
            .filter(|(choice, _, _)| matches!(choice, Choice::Style(_)))
            .map(|(choice, checked, _)| (choice, checked))
            .collect();
        assert_eq!(styles, [(Choice::Style("inline"), false), (Choice::Style("stacked"), false), (Choice::Style("minimal"), true)]);
    }

    #[test]
    fn commands_change_no_settings() {
        let mut settings = Settings::default();
        for choice in [Choice::Timer(60), Choice::Finder, Choice::Settings, Choice::GlassLab, Choice::Quit] {
            assert!(!change(choice, &mut settings));
        }
        assert_eq!(settings, Settings::default());
    }
}
