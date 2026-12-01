use std::{cell::RefCell, rc::Rc};

use macify_core::settings::Settings;
use macify_ui::{Color, Lang, Mods, Request, Size, Theme, engine::{Engine, Input}, paint::Backdrop, snapshot::Snapshots, text::Fixed};

use super::*;

#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<String>>>);

impl Backend for Asked {
    fn watch(&mut self, watching: bool) {
        self.0.borrow_mut().push(format!("watch {watching}"));
    }
    fn command(&mut self, command: Command) {
        self.0.borrow_mut().push(format!("{command:?}"));
    }
    fn icon(&mut self, path: &str) {
        self.0.borrow_mut().push(format!("icon {path}"));
    }
    fn settings(&mut self) {
        self.0.borrow_mut().push("settings".into());
    }
}

impl Asked {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

fn open() -> (Engine, Asked) {
    let asked = Asked::default();
    let mut engine = Engine::new(Box::new(Sound::new(Box::new(asked.clone()))), Theme::new(true, Color::rgb(10, 132, 255)), Lang::English, Size::new(WIDTH, 400.0));
    engine.message(Box::new(Message::Open), &mut Fixed);
    engine.message(Box::new(Message::State(sample())), &mut Fixed);
    engine.frame(&mut Fixed);
    asked.take();
    (engine, asked)
}

fn shows(engine: &mut Engine, id: &str) -> bool {
    engine.frame(&mut Fixed);
    engine.layout().item(id).is_some()
}

#[test]
fn it_fits_its_height_to_what_it_shows() {
    let (mut engine, _) = open();
    let wanted = |engine: &mut Engine| {
        engine.frame(&mut Fixed);
        engine.take_requests().into_iter().rev().find_map(|request| match request {
            Request::Resize(size) => Some(size.h),
            _ => None,
        })
    };
    let first = wanted(&mut engine);
    engine.invoke("pick:output", &mut Fixed);
    let open = wanted(&mut engine).expect("the open list needs more room");
    assert!(first.is_none_or(|first| open > first));
}

#[test]
fn only_what_plays_or_was_set_apart_shows_until_all_is_asked() {
    let (mut engine, _) = open();
    assert!(shows(&mut engine, "app:C:\\music.exe") && shows(&mut engine, "app:C:\\game.exe"));
    assert!(!shows(&mut engine, "app:C:\\chat.exe"));
    engine.invoke("all", &mut Fixed);
    assert!(shows(&mut engine, "app:C:\\chat.exe") && shows(&mut engine, "app:"));
}

#[test]
fn levels_mutes_and_devices_become_commands() {
    let (mut engine, asked) = open();
    engine.set_value("volume", 0.3, &mut Fixed);
    engine.invoke("mute", &mut Fixed);
    engine.invoke("pick:output", &mut Fixed);
    engine.invoke("out:1", &mut Fixed);
    engine.set_value("app:C:\\game.exe", 0.2, &mut Fixed);
    engine.invoke("app-mute:C:\\music.exe", &mut Fixed);
    assert_eq!(
        asked.take(),
        [
            "Volume { level: 0.3, input: false }",
            "Mute { muted: true, input: false }",
            "Default(\"b\")",
            "AppVolume { key: \"C:\\\\game.exe\", level: 0.2 }",
            "AppMute { key: \"C:\\\\music.exe\", muted: true }",
        ]
    );
    // a look that started before the changes does not undo them
    engine.message(Box::new(Message::State(sample())), &mut Fixed);
    engine.frame(&mut Fixed);
    assert!(shows(&mut engine, "mute"));
    let layout = engine.layout();
    let volume = layout.item("volume").unwrap();
    assert!(matches!(volume.node.kind, macify_ui::Kind::Slider { value: 0.0, .. }), "still muted");
}

#[test]
fn leaving_stops_the_looking() {
    for leave in [Input::Key { key: Key::Escape, mods: Mods::NONE }, Input::Active(false)] {
        let (mut engine, asked) = open();
        match leave {
            Input::Active(_) => engine.notify(Event::Outside, &mut Fixed),
            input => {
                engine.input(input, &mut Fixed);
            }
        }
        assert_eq!(asked.take(), ["watch false"]);
        assert!(engine.take_requests().contains(&Request::Hide));
    }
}

#[test]
fn the_gear_opens_windows_sound_settings() {
    let (mut engine, asked) = open();
    engine.invoke("settings", &mut Fixed);
    assert_eq!(asked.take(), ["watch false", "settings"]);
}

#[test]
fn the_panel_draws() {
    let mut snapshots = Snapshots::new().unwrap();
    let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
    for (name, dark, lang, pick) in [("sound-dark", true, Lang::Russian, Some(Pick::Input)), ("sound-light", false, Lang::English, None)] {
        let mut sound = Sound::new(Box::new(Asked::default()));
        sound.state = sample();
        sound.open = pick;
        let mut theme = Theme::new(dark, Color::rgb(10, 132, 255));
        theme.glass_clarity = Settings::default().appearance.liquid_glass;
        let mut engine = Engine::new(Box::new(sound), theme, lang, Size::new(WIDTH, 400.0));
        engine.frame(&mut snapshots.renderer.text);
        if let Some(Request::Resize(size)) = engine.take_requests().into_iter().find(|request| matches!(request, Request::Resize(_))) {
            engine.resize(size);
        }
        let picture = snapshots.engine(&mut engine, 1.5, Backdrop::Wallpaper).unwrap();
        assert!(picture.varied() > 2000, "{name} is blank");
        if let Some(folder) = &folder {
            std::fs::create_dir_all(folder).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
