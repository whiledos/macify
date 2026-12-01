use std::{cell::RefCell, rc::Rc};

use macify_ui::{Lang, Mods, Request, Size, Theme, engine::{Engine, Input}, paint::Backdrop, snapshot::Snapshots, text::Fixed};

use super::*;

#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<String>>>);

impl Backend for Asked {
    fn watch(&mut self, watching: bool) {
        self.0.borrow_mut().push(format!("watch {watching}"));
    }
    fn clear(&mut self) {
        self.0.borrow_mut().push("clear".into());
    }
    fn save_note(&mut self, text: &str) {
        self.0.borrow_mut().push(format!("note {text}"));
    }
    fn icon(&mut self, app: &str) {
        self.0.borrow_mut().push(format!("icon {app}"));
    }
}

impl Asked {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

const NOW: Now = Now { year: 2026, month: 12, day: 1, hour: 10, minute: 9, second: 30, unix: 1_796_119_770 };

fn english() -> Names {
    let own = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    Names {
        months: own(&["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]).try_into().unwrap(),
        weekdays: own(&["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]).try_into().unwrap(),
        weekdays_short: own(&["M", "T", "W", "T", "F", "S", "S"]).try_into().unwrap(),
    }
}

fn history() -> Vec<Entry> {
    let entry = |age: u64, app: &str, title: &str, body: &str| Entry { time: NOW.unix - age, app: String::new(), app_name: app.into(), title: title.into(), body: body.into(), date: "Nov 29".into() };
    vec![entry(20, "Macify", "Screenshot saved", "Pictures › Screenshots"), entry(7200, "Telegram", "Anna", "See you at seven? I will bring the cake and the candles, and the plates too."), entry(200_000, "Mail", "Invoice", "")]
}

fn open() -> (Engine, Asked) {
    let asked = Asked::default();
    let mut engine = Engine::new(Box::new(Center::new(Box::new(asked.clone()))), Theme::new(true, Color::rgb(10, 132, 255)), Lang::English, Size::new(WIDTH, 1400.0));
    engine.message(Box::new(Message::Open { now: NOW, names: Box::new(english()), note: "milk".into() }), &mut Fixed);
    engine.message(Box::new(Message::History(history())), &mut Fixed);
    engine.frame(&mut Fixed);
    asked.take();
    (engine, asked)
}

fn texts(engine: &mut Engine) -> Vec<String> {
    engine.frame(&mut Fixed);
    engine
        .layout()
        .items
        .iter()
        .filter_map(|item| match &item.node.kind {
            macify_ui::Kind::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn dates_are_right() {
    assert_eq!(days_from(1970, 1, 1), 0);
    for days in [-800_000, -1, 0, 59, 60, 11_016, 20_000, 100_000] {
        let (y, m, d) = date_of(days);
        assert_eq!(days_from(y, m, d), days);
    }
    // 1 December 2026 is a Tuesday
    assert_eq!(weekday(days_from(2026, 12, 1)), 1);
    let december = month_grid(2026, 12, (2026, 12, 1));
    assert_eq!(&december[..3], &[(30, false, false), (1, true, true), (2, true, false)]);
    assert_eq!(december.len(), 35);
    // five weeks at least; August 2026 runs into a sixth, which ends with it
    assert_eq!(month_grid(2027, 2, (2026, 1, 1)).len(), 35);
    assert_eq!(month_grid(2026, 8, (2026, 1, 1)).len(), 36);
}

#[test]
fn ages_read_as_people_say_them() {
    let (mut engine, _) = open();
    let texts = texts(&mut engine);
    for expected in ["now", "2 h", "Nov 29", "December 2026", "TUESDAY"] {
        assert!(texts.iter().any(|text| text == expected), "{expected} in {texts:?}");
    }
}

#[test]
fn the_calendar_turns_and_the_notes_are_kept() {
    let (mut engine, asked) = open();
    engine.invoke("next", &mut Fixed);
    assert!(texts(&mut engine).contains(&"January 2027".to_owned()));
    engine.invoke("prev", &mut Fixed);
    engine.invoke("prev", &mut Fixed);
    assert!(texts(&mut engine).contains(&"November 2026".to_owned()));
    engine.set_text("note", "milk and eggs", &mut Fixed);
    assert_eq!(asked.take(), ["note milk and eggs"]);
    engine.set_text("note", &"x".repeat(NOTE_LIMIT + 10), &mut Fixed);
    assert_eq!(asked.take()[0].len(), "note ".len() + NOTE_LIMIT);
}

#[test]
fn clearing_and_leaving() {
    let (mut engine, asked) = open();
    engine.invoke("clear", &mut Fixed);
    assert!(texts(&mut engine).contains(&"No notifications".to_owned()));
    engine.input(Input::Key { key: Key::Escape, mods: Mods::NONE }, &mut Fixed);
    assert_eq!(asked.take(), ["clear", "watch false"]);
    assert!(engine.take_requests().contains(&Request::Hide));
}

#[test]
fn the_center_draws() {
    let mut snapshots = Snapshots::new().unwrap();
    let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
    for (name, dark) in [("center-dark", true), ("center-light", false)] {
        let mut center = Center::new(Box::new(Asked::default()));
        center.now = NOW;
        center.names = english();
        center.shown = (2026, 12);
        center.history = history();
        center.note = "Call the plumber".into();
        let mut theme = Theme::new(dark, Color::rgb(10, 132, 255));
        theme.glass_clarity = 0.2;
        let mut engine = Engine::new(Box::new(center), theme, Lang::English, Size::new(WIDTH, 920.0));
        let picture = snapshots.engine(&mut engine, 1.0, Backdrop::Wallpaper).unwrap();
        assert!(picture.varied() > 2000, "{name} is blank");
        if let Some(folder) = &folder {
            std::fs::create_dir_all(folder).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
