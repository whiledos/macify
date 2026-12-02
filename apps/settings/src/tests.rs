use std::{cell::RefCell, rc::Rc};

use macify_core::settings::{Settings, from_value};
use macify_ui::{
    Lang, Point, Size, Theme,
    engine::{Engine, Input},
    snapshot::{Snapshots, material},
    text::Fixed,
};

use super::*;

/// Keeps what the app asked for, and applies settings changes as the shell would.
#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<String>>>);

impl Backend for Asked {
    fn set(&mut self, path: &str, value: Value) {
        self.0.borrow_mut().push(format!("set {path} {value}"));
    }
    fn reset(&mut self, section: &str) {
        self.0.borrow_mut().push(format!("reset {section}"));
    }
    fn open(&mut self, target: &str) {
        self.0.borrow_mut().push(format!("open {target}"));
    }
    fn status(&mut self, page: &'static str) {
        self.0.borrow_mut().push(format!("status {page}"));
    }
}

impl Asked {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

fn engine(settings: &Settings, size: Size) -> (Engine, Asked) {
    let asked = Asked::default();
    let app = SettingsApp::new(settings, Box::new(asked.clone()));
    (Engine::new(Box::new(app), Theme::new(false, macify_ui::Color::rgb(127, 157, 185)), Lang::English, size), asked)
}

fn centre(engine: &mut Engine, id: &str) -> Point {
    engine.frame(&mut Fixed);
    engine.layout().item(id).unwrap_or_else(|| panic!("{id} is not shown")).rect.center()
}

fn click(engine: &mut Engine, id: &str) {
    let at = centre(engine, id);
    engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: macify_ui::Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerUp(at), &mut Fixed);
}

fn shows(engine: &mut Engine, id: &str) -> bool {
    engine.frame(&mut Fixed);
    engine.layout().item(id).is_some()
}

#[test]
fn every_setting_is_on_a_panel_that_can_be_reached() {
    let (mut engine, _) = engine(&Settings::default(), Size::new(900.0, 6000.0));
    for panel in model::description().panels.iter().filter(|panel| !panel.about) {
        click(&mut engine, &format!("nav:{}", panel.id));
        let settings = serde_json::to_value(Settings::default()).unwrap();
        for row in panel.groups.iter().flat_map(|group| &group.rows).filter(|row| model::shown(row, &settings)) {
            let id = match (&row.path, row.control) {
                (_, model::Control::Reset) => format!("reset:{}", row.section.as_deref().unwrap()),
                (Some(path), model::Control::Iconstyle) => format!("icon:{path}:default"),
                (Some(path), _) => format!("set:{path}"),
                (None, _) => panic!("{} has no setting", row.label),
            };
            assert!(shows(&mut engine, &id), "{}: {id}", panel.id);
        }
    }
    click(&mut engine, "nav:about");
}

#[test]
fn every_text_of_the_panels_is_translated() {
    // the same in every language: shortcuts, product names, a dash, the language names themselves
    const SAME: [&str; 10] = ["—", "Alt", "Ctrl", "Shift", "Alt+Space", "Ctrl+Space", "Ctrl+Alt+Space", "English", "Русский", "Українська"];
    let mut texts: Vec<&str> = Vec::new();
    for panel in &model::description().panels {
        texts.push(&panel.title);
        for group in &panel.groups {
            texts.extend(group.title.as_deref());
            for row in &group.rows {
                texts.push(&row.label);
                texts.extend(row.help.as_deref());
                texts.extend(row.confirm.as_deref());
                texts.extend(row.ends.iter().flat_map(|(low, high)| [low.as_str(), high.as_str()]));
                texts.extend(row.options.iter().map(|(_, label)| label.as_str()));
            }
        }
    }
    let missing: Vec<&str> =
        texts.into_iter().filter(|text| !text.is_empty() && !SAME.contains(text) && !(Lang::Russian.has(text) && Lang::Ukrainian.has(text))).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn changes_go_to_the_shell_and_show_at_once() {
    let (mut engine, asked) = engine(&Settings::default(), Size::new(900.0, 2000.0));
    click(&mut engine, "set:general.openAtLogin");
    assert_eq!(asked.take(), ["set general.openAtLogin true"]);
    click(&mut engine, "nav:missioncontrol");
    click(&mut engine, "set:hotCorners.dwellMs");
    asked.take();
    engine.set_value("set:hotCorners.dwellMs", 250.0, &mut Fixed);
    assert_eq!(asked.take(), ["set hotCorners.dwellMs 250"], "counts stay whole");
    click(&mut engine, "nav:appearance");
    engine.select("set:appearance.accentColor", 4, &mut Fixed);
    assert_eq!(asked.take(), ["set appearance.accentColor \"#ff5257\""]);
    engine.set_text("hex:appearance.accentColor", "12AB3", &mut Fixed);
    assert!(asked.take().is_empty(), "not a colour yet");
    engine.set_text("hex:appearance.accentColor", "12AB34", &mut Fixed);
    assert_eq!(asked.take(), ["set appearance.accentColor \"#12ab34\""]);
}

#[test]
fn an_older_answer_does_not_undo_a_change_just_made() {
    let asked = Asked::default();
    let mut app = SettingsApp::new(&Settings::default(), Box::new(asked));
    app.change("dock.size", model::number(1.3));
    // an answer to an earlier change arrives, and with it a change made elsewhere
    let mut elsewhere = Settings::default();
    elsewhere.dock.size = 1.1;
    elsewhere.dock.autohide = true;
    app.adopt(&elsewhere);
    assert_eq!(app.value("dock.size"), Some(&model::number(1.3)));
    assert_eq!(app.value("dock.autohide"), Some(&Value::Bool(true)));
    std::thread::sleep(OWN);
    app.adopt(&elsewhere);
    assert_eq!(from_value(&app.settings).unwrap().dock.size, 1.1);
}

#[test]
fn a_reset_is_asked_first() {
    let (mut engine, asked) = engine(&Settings::default(), Size::new(900.0, 2400.0));
    click(&mut engine, "nav:dock");
    click(&mut engine, "reset:dock");
    assert!(asked.take().is_empty());
    assert!(shows(&mut engine, "sheet-ok"));
    assert_eq!(engine.focused(), Some("sheet-cancel"));
    // the page under the sheet is out of reach
    let toggle = centre(&mut engine, "set:dock.magnificationEnabled");
    engine.input(Input::PointerDown { at: toggle, right: false, clicks: 1, mods: macify_ui::Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerUp(toggle), &mut Fixed);
    assert!(asked.take().is_empty());
    engine.input(Input::Key { key: Key::Escape, mods: macify_ui::Mods::NONE }, &mut Fixed);
    assert!(!shows(&mut engine, "sheet-ok"));
    click(&mut engine, "reset:dock");
    click(&mut engine, "sheet-ok");
    assert_eq!(asked.take(), ["reset dock"]);
}

#[test]
fn search_and_back_and_forward() {
    let (mut engine, asked) = engine(&Settings::default(), Size::new(900.0, 640.0));
    engine.input(Input::Key { key: Key::Char('F'), mods: macify_ui::Mods::CTRL }, &mut Fixed);
    assert_eq!(engine.focused(), Some("search"));
    for c in "clock".chars() {
        engine.input(Input::Char(c), &mut Fixed);
    }
    assert!(shows(&mut engine, "set:menuBar.clock24h"));
    click(&mut engine, "go:menubar");
    assert!(shows(&mut engine, "reset:menuBar") || shows(&mut engine, "set:menuBar.showDate"));
    assert!(!shows(&mut engine, "go:menubar"), "the search is over");
    click(&mut engine, "nav:displays");
    assert!(asked.take().contains(&"status displays".to_owned()));
    click(&mut engine, "open:ms-settings:display");
    assert_eq!(asked.take(), ["open ms-settings:display"]);
    click(&mut engine, "back");
    assert!(shows(&mut engine, "set:menuBar.showDate"));
    click(&mut engine, "forward");
    assert!(shows(&mut engine, "open:ms-settings:display"));
}

#[test]
fn a_narrow_window_shows_the_list_then_the_panel() {
    let (mut engine, _) = engine(&Settings::default(), Size::new(520.0, 640.0));
    assert!(shows(&mut engine, "nav:general") && !shows(&mut engine, "back"));
    click(&mut engine, "nav:general");
    assert!(shows(&mut engine, "set:general.openAtLogin") && !shows(&mut engine, "sidebar"));
    click(&mut engine, "back");
    assert!(shows(&mut engine, "nav:general"));
}

/// Snapshots of Settings. With `MACIFY_UI_SNAPSHOTS` set to a folder they are written there to look at.
#[test]
fn settings_draw_in_every_language() {
    let mut snapshots = Snapshots::new().unwrap();
    let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
    let mut shots: Vec<(&str, &str, bool, Lang, Size, f32)> = vec![
        ("settings-general", "general", false, Lang::English, Size::new(900.0, 640.0), 1.0),
        ("settings-appearance-dark", "appearance", true, Lang::Russian, Size::new(900.0, 640.0), 1.5),
        ("settings-dock", "dock", false, Lang::Ukrainian, Size::new(900.0, 900.0), 1.0),
        ("settings-about-dark", "about", true, Lang::English, Size::new(900.0, 640.0), 1.0),
        ("settings-displays", "displays", false, Lang::Russian, Size::new(720.0, 480.0), 1.25),
        ("settings-narrow", "list", true, Lang::Ukrainian, Size::new(480.0, 640.0), 1.0),
        ("settings-reset", "reset", true, Lang::Russian, Size::new(900.0, 640.0), 1.0),
        ("settings-search", "search", false, Lang::Russian, Size::new(900.0, 640.0), 1.0),
    ];
    for (name, panel, dark, lang, size, scale) in shots.drain(..) {
        let asked = Asked::default();
        let mut app = SettingsApp::new(&Settings::default(), Box::new(asked));
        match panel {
            "list" => {}
            "reset" => {
                app.current = "dock".into();
                app.confirm = Some(("dock".into(), "Reset Dock Settings…".into(), "Reset all Dock settings to their defaults?".into()));
            }
            "search" => app.query = "увеличение".into(),
            "displays" => {
                app.current = panel.into();
                app.opened = true;
                app.status.insert("displays", system::read("displays"));
            }
            panel => {
                app.current = panel.into();
                app.opened = true;
            }
        }
        let mut theme = Theme::new(dark, macify_ui::Color::rgb(127, 157, 185));
        theme.glass_clarity = 0.3;
        let mut engine = Engine::new(Box::new(app), theme, lang, size);
        let backdrop = macify_ui::paint::Backdrop::Solid(material(&engine.theme));
        let picture = snapshots.engine(&mut engine, scale, backdrop).unwrap();
        assert!(picture.varied() > 2000, "{name} is blank");
        if let Some(folder) = &folder {
            std::fs::create_dir_all(folder).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
