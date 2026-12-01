use std::{cell::RefCell, rc::Rc};

use macify_ui::{Color, Lang, Point, Theme, engine::{Engine, Input}, paint::Backdrop, snapshot::Snapshots, text::Fixed};

use super::*;

#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<String>>>);

impl Backend for Asked {
    fn search(&mut self, token: u64, query: &str, scope: Scope) {
        self.0.borrow_mut().push(format!("search {token} {query} {scope:?}"));
    }
    fn apps(&mut self) {
        self.0.borrow_mut().push("apps".into());
    }
    fn icon(&mut self, key: &str) {
        self.0.borrow_mut().push(format!("icon {key}"));
    }
    fn run(&mut self, hit: Hit) {
        self.0.borrow_mut().push(format!("run {hit:?}"));
    }
}

impl Asked {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
    /// The token and query of the last search asked.
    fn last_search(&self) -> (u64, String) {
        let asked = self.take();
        let last = asked.iter().rev().find(|line| line.starts_with("search")).unwrap_or_else(|| panic!("no search in {asked:?}"));
        let mut words = last.split(' ').skip(1);
        (words.next().unwrap().parse().unwrap(), words.next().unwrap().to_owned())
    }
}

fn installed() -> Vec<Installed> {
    ["Calculator", "Notepad", "Paint", "Snipping Tool", "Terminal"].iter().map(|name| Installed { name: (*name).into(), id: format!("{name}.exe") }).collect()
}

fn open(mode: Mode) -> (Engine, Asked) {
    let asked = Asked::default();
    let spotlight = Spotlight::new(&Settings::default(), Box::new(asked.clone()));
    let mut engine = Engine::new(Box::new(spotlight), Theme::new(true, Color::rgb(10, 132, 255)), Lang::English, mode.size());
    engine.message(Box::new(Message::Open(mode)), &mut Fixed);
    engine.message(Box::new(Message::Apps(installed())), &mut Fixed);
    engine.take_requests();
    asked.take();
    (engine, asked)
}

fn type_text(engine: &mut Engine, text: &str) {
    for c in text.chars() {
        engine.input(Input::Char(c), &mut Fixed);
    }
}

fn key(engine: &mut Engine, key: Key, mods: Mods) {
    engine.input(Input::Key { key, mods }, &mut Fixed);
}

fn shows(engine: &mut Engine, id: &str) -> bool {
    engine.frame(&mut Fixed);
    engine.layout().item(id).is_some()
}

fn note_hits() -> Vec<Hit> {
    vec![Hit::App { name: "Notepad".into(), target: "shell:AppsFolder\\Notepad.exe".into() }, Hit::Action(Action::Restart)]
}

fn found(engine: &mut Engine, token: u64, hits: Vec<Hit>) {
    engine.message(Box::new(Message::Found { token, hits }), &mut Fixed);
}

#[test]
fn it_opens_empty_with_the_keyboard_in_the_field() {
    let (mut engine, _) = open(Mode::Search);
    assert_eq!(engine.focused(), Some("q"));
    assert!(shows(&mut engine, "bar") && !shows(&mut engine, "panel"), "only the bar until something is typed");
}

#[test]
fn typing_searches_and_only_the_newest_answer_counts() {
    let (mut engine, asked) = open(Mode::Search);
    type_text(&mut engine, "no");
    let (token, query) = asked.last_search();
    assert_eq!(query, "no");
    found(&mut engine, token - 1, note_hits());
    assert!(!shows(&mut engine, "hit:0"), "an old answer is ignored");
    found(&mut engine, token, note_hits());
    assert!(shows(&mut engine, "hit:0") && shows(&mut engine, "hit:1"));
}

#[test]
fn arrows_choose_and_enter_runs() {
    let (mut engine, asked) = open(Mode::Search);
    type_text(&mut engine, "n");
    let (token, _) = asked.last_search();
    found(&mut engine, token, note_hits());
    key(&mut engine, Key::Down, Mods::NONE);
    key(&mut engine, Key::Down, Mods::NONE);
    key(&mut engine, Key::Enter, Mods::NONE);
    assert_eq!(asked.take().iter().filter(|line| line.starts_with("run")).count(), 1);
    assert!(engine.take_requests().contains(&macify_ui::Request::Hide));
}

#[test]
fn a_restart_is_confirmed_first() {
    let (mut engine, asked) = open(Mode::Search);
    type_text(&mut engine, "rest");
    let (token, _) = asked.last_search();
    found(&mut engine, token, vec![Hit::Action(Action::Restart)]);
    key(&mut engine, Key::Enter, Mods::NONE);
    assert!(asked.take().iter().all(|line| !line.starts_with("run")));
    assert_eq!(engine.focused(), Some("confirm-cancel"));
    assert!(shows(&mut engine, "confirm-ok"));
    key(&mut engine, Key::Escape, Mods::NONE);
    assert!(!shows(&mut engine, "confirm-ok"));
    key(&mut engine, Key::Enter, Mods::NONE);
    engine.invoke("confirm-ok", &mut Fixed);
    assert_eq!(asked.take(), ["run Action(Restart)"]);
}

#[test]
fn tab_and_control_digits_change_the_scope() {
    let (mut engine, asked) = open(Mode::Search);
    type_text(&mut engine, "x");
    asked.take();
    key(&mut engine, Key::Tab, Mods::NONE);
    assert!(asked.take().iter().any(|line| line.ends_with("x Apps")));
    assert_eq!(engine.focused(), Some("q"), "Tab does not leave the field");
    key(&mut engine, Key::Tab, Mods::SHIFT);
    assert!(asked.take().iter().any(|line| line.ends_with("x All")));
    key(&mut engine, Key::Char('5'), Mods::CTRL);
    assert!(asked.take().iter().any(|line| line.ends_with("x Clipboard")));
}

#[test]
fn escape_clears_and_then_hides() {
    let (mut engine, _) = open(Mode::Search);
    type_text(&mut engine, "abc");
    engine.take_requests();
    key(&mut engine, Key::Escape, Mods::NONE);
    engine.frame(&mut Fixed);
    assert_eq!(engine.editor("q").map(|(editor, _)| editor.text().to_owned()), Some(String::new()));
    assert!(engine.take_requests().is_empty());
    key(&mut engine, Key::Escape, Mods::NONE);
    assert!(engine.take_requests().contains(&macify_ui::Request::Hide));
}

#[test]
fn the_pointer_selects_and_clicks() {
    let (mut engine, asked) = open(Mode::Search);
    type_text(&mut engine, "n");
    let (token, _) = asked.last_search();
    found(&mut engine, token, note_hits());
    engine.frame(&mut Fixed);
    let at = engine.layout().item("hit:1").unwrap().rect.center();
    engine.input(Input::PointerMove(at), &mut Fixed);
    key(&mut engine, Key::Enter, Mods::NONE);
    assert!(shows(&mut engine, "confirm-ok"), "the hovered action ran");
    key(&mut engine, Key::Escape, Mods::NONE);
    let beside = Point::new(5.0, 500.0);
    engine.take_requests();
    engine.input(Input::PointerDown { at: beside, right: false, clicks: 1, mods: Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerUp(beside), &mut Fixed);
    assert!(engine.take_requests().contains(&macify_ui::Request::Hide), "a click beside the panel dismisses it");
}

#[test]
fn the_apps_view_filters_and_opens() {
    let (mut engine, asked) = open(Mode::Apps);
    assert!(shows(&mut engine, "app:4"));
    type_text(&mut engine, "pa");
    assert!(shows(&mut engine, "app:1") && !shows(&mut engine, "app:2"), "Notepad and Paint");
    key(&mut engine, Key::Enter, Mods::NONE);
    let ran = asked.take();
    assert!(ran.iter().any(|line| line.starts_with("run App { name: \"Notepad\"")), "{ran:?}");
}

#[test]
fn icons_are_asked_for_once() {
    let asked = Asked::default();
    let mut spotlight = Spotlight::new(&Settings::default(), Box::new(asked.clone()));
    assert_eq!(spotlight.image("30:C:\\a.txt"), None);
    assert_eq!(spotlight.image("30:C:\\a.txt"), None);
    assert_eq!(asked.take(), ["icon 30:C:\\a.txt"]);
    let pixels = Pixels { width: 1, height: 1, bgra: vec![0, 0, 0, 255] };
    let mut cx = Cx::default();
    spotlight.message(Box::new(Message::Icon { key: "30:C:\\a.txt".into(), pixels: pixels.clone() }), &mut cx);
    assert_eq!(spotlight.image("30:C:\\a.txt"), Some(pixels));
}

/// Pictures of Spotlight over a desktop. With `MACIFY_UI_SNAPSHOTS` set to a folder they are written there.
#[test]
fn spotlight_draws() {
    let mut snapshots = Snapshots::new().unwrap();
    let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
    let hits = vec![
        Hit::Calc { value: "42".into(), typed: "6*7".into() },
        Hit::App { name: "Calculator".into(), target: "shell:AppsFolder\\calc".into() },
        Hit::File { name: "Calculations.xlsx".into(), path: "C:\\Users\\me\\Documents\\Calculations.xlsx".into(), folder: false },
        Hit::Action(Action::Lock),
    ];
    for (name, mode, dark, lang) in [("spotlight-search", Mode::Search, true, Lang::Russian), ("spotlight-apps", Mode::Apps, false, Lang::English), ("spotlight-confirm", Mode::Search, false, Lang::Ukrainian)] {
        let asked = Asked::default();
        let mut spotlight = Spotlight::new(&Settings::default(), Box::new(asked));
        spotlight.mode = mode;
        spotlight.apps = installed().into_iter().cycle().take(40).collect();
        if mode == Mode::Search {
            spotlight.query = "6*7".into();
            spotlight.hits = hits.clone();
            spotlight.selected = 1;
        }
        if name == "spotlight-confirm" {
            spotlight.confirm = Some(Action::ShutDown);
        }
        let mut theme = Theme::new(dark, Color::rgb(10, 132, 255));
        theme.glass_clarity = 0.2;
        let mut engine = Engine::new(Box::new(spotlight), theme, lang, mode.size());
        let picture = snapshots.engine(&mut engine, 1.25, Backdrop::Wallpaper).unwrap();
        assert!(picture.varied() > 2000, "{name} is blank");
        if let Some(folder) = &folder {
            std::fs::create_dir_all(folder).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
