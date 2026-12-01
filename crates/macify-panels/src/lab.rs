//! The Glass Lab: a bench of glass shapes to hold over bright, dark and busy windows, with the Appearance and Liquid
//! Glass controls the Dock, the menus and Control Center follow.

use std::any::Any;

use macify_core::settings::{AppearanceMode, Settings};
use macify_ui::{Align, App, Cx, Event, Glass, Ink, Insets, Justify, Key, Node, Paint, Size, Symbol, TextStyle, ViewCx};

pub const SIZE: Size = Size::new(1040.0, 700.0);

/// What the lab asks of the program showing it.
pub trait Backend {
    fn set(&mut self, path: &str, value: serde_json::Value);
}

pub enum Message {
    Settings(Box<Settings>),
}

pub struct Lab {
    settings: Settings,
    /// Where the glass blob was dragged to, and where it was when this drag started.
    blob: (f32, f32),
    grabbed: Option<(f32, f32)>,
    backend: Box<dyn Backend>,
}

const MODES: [(AppearanceMode, &str, &str); 3] = [(AppearanceMode::Auto, "auto", "Auto"), (AppearanceMode::Light, "light", "Light"), (AppearanceMode::Dark, "dark", "Dark")];

impl Lab {
    pub fn new(settings: &Settings, backend: Box<dyn Backend>) -> Self {
        Self { settings: settings.clone(), blob: (330.0, 420.0), grabbed: None, backend }
    }

    fn controls(&self, cx: &ViewCx) -> Node {
        let title = |text: &str| Node::text(text, TextStyle::new(12.0, 700).color(Ink::Dim));
        let mode = MODES.iter().position(|(mode, _, _)| *mode == self.settings.appearance.mode).unwrap_or(0);
        let toggle = |id: &str, label: &str, on: bool| {
            Node::row().gap(10.0).h(28.0).child(Node::text(label, TextStyle::label()).fill_width()).child(Node::toggle(id, on).name(label))
        };
        Node::column()
            .id("controls")
            .w(270.0)
            .radius(22.0)
            .glass(Glass::frosted(0.75, 0.0))
            .padding(16.0)
            .gap(8.0)
            .self_align(Align::Start)
            .child(title(cx.t("Appearance")))
            .child(Node::segmented("mode", MODES.iter().map(|(_, _, label)| cx.t(label).to_owned()).collect(), mode).name(cx.t("Appearance")))
            .child(Node::space(6.0))
            .child(title("Liquid Glass"))
            .child(Node::slider("clarity", self.settings.appearance.liquid_glass, 0.0, 1.0, 0.01).name("Liquid Glass"))
            .child(Node::row().child(Node::text(cx.t("Clear"), TextStyle::small()).fill_width()).child(Node::text(cx.t("Tinted"), TextStyle::small())))
            .child(Node::space(6.0))
            .child(title(cx.t("Accessibility")))
            .child(toggle("reduce", cx.t("Reduce Transparency"), self.settings.accessibility.reduce_transparency))
            .child(toggle("contrast", cx.t("Increase Contrast"), self.settings.accessibility.increase_contrast))
            .child(Node::space(6.0))
            .child(Node::text(
                cx.t("Move this window over bright, dark and busy content. The same slider drives the dock, the menus and Control Center."),
                TextStyle::help().size(12.0),
            ))
    }

    fn stage(&self) -> Node {
        let card = |title: &str, text: &str| {
            Node::column().gap(2.0).padding(Insets::xy(18.0, 14.0)).child(Node::text(title, TextStyle::new(13.0, 700))).child(Node::text(text, TextStyle::new(12.0, 500).color(Ink::Dim)))
        };
        let menu_row = |text: &str, keys: &str, hot: bool| {
            let ink = if hot { Ink::OnAccent } else { Ink::Primary };
            Node::row()
                .h(24.0)
                .radius(6.0)
                .padding(Insets::xy(10.0, 0.0))
                .paint(if hot { Paint::Accent } else { Paint::None })
                .child(Node::text(text, TextStyle::new(13.0, 500).color(ink)).fill_width())
                .child(Node::text(keys, TextStyle::new(12.0, 500).color(if hot { Ink::OnAccent } else { Ink::Faint })))
        };
        let circle = |text: &str, glass: Glass| {
            Node::stack().w(96.0).h(96.0).radius(48.0).glass(glass).align(Align::Center).justify(Justify::Center).child(Node::text(text, TextStyle::new(13.0, 600).align(Align::Center)).w(96.0).self_align(Align::Center))
        };
        let at = |x: f32, y: f32, node: Node| node.self_align(Align::Start).offset(x, y);
        Node::stack()
            .fill_width()
            .fill_height()
            .align(Align::Start)
            .child(at(20.0, 10.0, card("Dock capsule", "Regular glass, as in the liquid-glass prototype").w(420.0).h(64.0).radius(32.0).glass(Glass::regular())))
            .child(at(
                40.0,
                110.0,
                Node::column()
                    .w(220.0)
                    .padding(6.0)
                    .radius(14.0)
                    .glass(Glass::frosted(0.75, 0.0))
                    .child(menu_row("Menu", "", false))
                    .child(menu_row("New Window", "Ctrl N", false))
                    .child(menu_row("Open…", "Ctrl O", true))
                    .child(menu_row("Close", "Ctrl W", false))
                    .child(Node::column().padding(Insets::xy(10.0, 5.0)).child(Node::divider().h(1.0)))
                    .child(menu_row("Quit Macify", "", false)),
            ))
            .child(at(300.0, 130.0, card("Control Center", "Regular glass, frost 0.88, text on top").w(320.0).h(100.0).radius(24.0).glass(Glass::frosted(0.88, 0.0))))
            .child(at(80.0, 350.0, circle("Clear", Glass { clear: true, frost: None, adapt: 0.0 })))
            .child(at(200.0, 350.0, circle("Regular", Glass::regular())))
            .child(at(self.blob.0, self.blob.1, circle("Drag me", Glass::regular()).id("blob").draggable()))
    }
}

impl App for Lab {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let bar = Node::row()
            .h(44.0)
            .radius(22.0)
            .glass(Glass { clear: false, frost: None, adapt: 0.0 })
            .padding(Insets::new(16.0, 0.0, 8.0, 0.0))
            .gap(8.0)
            .drag_region()
            .child(Node::text("Glass Lab", TextStyle::title()).fill_width())
            .child(Node::symbol_button("close", Symbol::Close, cx.t("Close")));
        Node::column()
            .padding(12.0)
            .gap(12.0)
            .child(bar)
            .child(Node::row().gap(12.0).fill_height().align(Align::Stretch).child(self.controls(cx)).child(self.stage()))
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Select { id, index } if id == "mode" => {
                let (mode, value, _) = MODES[index.min(2)];
                self.settings.appearance.mode = mode;
                self.backend.set("appearance.mode", value.into());
            }
            Event::Value { id, value } if id == "clarity" => {
                self.settings.appearance.liquid_glass = value;
                self.backend.set("appearance.liquidGlass", f64::from((value * 100.0).round() / 100.0).into());
            }
            Event::Toggle { id, on } if id == "reduce" => {
                self.settings.accessibility.reduce_transparency = on;
                self.backend.set("accessibility.reduceTransparency", on.into());
            }
            Event::Toggle { id, on } if id == "contrast" => {
                self.settings.accessibility.increase_contrast = on;
                self.backend.set("accessibility.increaseContrast", on.into());
            }
            Event::Drag { id, dx, dy } if id == "blob" => {
                let from = *self.grabbed.get_or_insert(self.blob);
                self.blob = (from.0 + dx, from.1 + dy);
            }
            Event::Click { id } if id == "close" => cx.hide(),
            Event::Key { key: Key::Escape, .. } | Event::CloseRequested => cx.hide(),
            Event::Released { id } if id == "blob" => self.grabbed = None,
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, _: &mut Cx) {
        if let Ok(message) = message.downcast::<Message>() {
            let Message::Settings(settings) = *message;
            self.settings = *settings;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use macify_ui::{Color, Lang, Mods, Point, Theme, engine::{Engine, Input}, paint::Backdrop, snapshot::Snapshots, text::Fixed};

    use super::*;

    #[derive(Clone, Default)]
    struct Asked(Rc<RefCell<Vec<String>>>);

    impl Backend for Asked {
        fn set(&mut self, path: &str, value: serde_json::Value) {
            self.0.borrow_mut().push(format!("{path}={value}"));
        }
    }

    fn engine(asked: &Asked) -> Engine {
        let lab = Lab::new(&Settings::default(), Box::new(asked.clone()));
        Engine::new(Box::new(lab), Theme::new(false, Color::rgb(10, 132, 255)), Lang::English, SIZE)
    }

    #[test]
    fn the_controls_change_the_settings_and_the_blob_drags() {
        let asked = Asked::default();
        let mut engine = engine(&asked);
        engine.select("mode", 2, &mut Fixed);
        engine.set_value("clarity", 0.5, &mut Fixed);
        engine.invoke("contrast", &mut Fixed);
        assert_eq!(*asked.0.borrow(), ["appearance.mode=\"dark\"", "appearance.liquidGlass=0.5", "accessibility.increaseContrast=true"]);
        engine.frame(&mut Fixed);
        let before = engine.layout().item("blob").unwrap().rect;
        let at = before.center();
        engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE }, &mut Fixed);
        for step in 1..=3 {
            engine.input(Input::PointerMove(Point::new(at.x + 20.0 * step as f32, at.y - 10.0 * step as f32)), &mut Fixed);
        }
        engine.input(Input::PointerUp(Point::new(at.x + 60.0, at.y - 30.0)), &mut Fixed);
        engine.frame(&mut Fixed);
        let after = engine.layout().item("blob").unwrap().rect;
        assert_eq!((after.x - before.x, after.y - before.y), (60.0, -30.0));
    }

    #[test]
    fn the_lab_draws() {
        let mut snapshots = Snapshots::new().unwrap();
        let mut engine = engine(&Asked::default());
        let picture = snapshots.engine(&mut engine, 1.0, Backdrop::Wallpaper).unwrap();
        assert!(picture.varied() > 2000);
        if let Some(folder) = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from) {
            std::fs::create_dir_all(&folder).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join("glass-lab.png")).unwrap();
        }
    }
}
