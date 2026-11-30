//! The control gallery (it replaces `ui/kit/demo.html`) and the prototype of PLAN.md section 4: a sidebar, a glass
//! toolbar, a list of 100,000 rows and a text editor in one window. `macify-apps --demo gallery|prototype` shows
//! them; tests draw them offscreen.

use crate::{
    app::{App, Breakpoint, Cx, Event, ViewCx},
    geometry::Insets,
    icons::Symbol,
    node::{Align, ButtonKind, FieldKind, Ink, Justify, Len, Node, Paint, TextStyle, Track},
    theme::Color,
    widgets::{self, TOOLBAR},
};

pub const ROWS: usize = 100_000;

/// A name for each generated file.
fn name_of(index: usize) -> (String, bool) {
    const WORDS: [&str; 12] = ["Звіт", "Photo", "Notes", "Проект", "Invoice", "Sketch", "Музыка", "Draft", "Backup", "Plan", "Фото", "Archive"];
    let folder = index.is_multiple_of(11);
    let word = WORDS[index % WORDS.len()];
    let name = if folder { format!("{word} {}", index / 11 + 1) } else { format!("{word}-{index:06}.{}", ["txt", "jpg", "pdf"][index % 3]) };
    (name, folder)
}

#[derive(Default)]
pub struct Prototype {
    pub tab: usize,
    pub selected: Option<usize>,
    pub query: String,
    pub text: String,
}

impl Prototype {
    pub fn new() -> Self {
        let text = "Это редактор прототипа.\nType here: undo, redo, selection, clipboard and the IME work in this field.\n\nМожна писати українською 🇺🇦 …".into();
        Self { selected: Some(2), text, ..Self::default() }
    }

    fn sidebar(&self, cx: &ViewCx) -> Node {
        let compact = cx.breakpoint() < Breakpoint::Regular;
        let item = |id: &str, symbol, color, label: &str, on| widgets::sidebar_item(id, symbol, color, cx.t(label), on, compact);
        Node::column()
            .id("sidebar")
            .w(if compact { 76.0 } else { 220.0 })
            .paint(Paint::Sidebar)
            .padding(Insets::new(10.0, 0.0, 10.0, 10.0))
            .gap(2.0)
            .child(Node::row().h(TOOLBAR).padding(Insets::xy(if compact { 2.0 } else { 6.0 }, 0.0)).drag_region().child(Node::traffic_lights()))
            .child(if compact { Node::stack() } else { widgets::sidebar_title("Prototype") })
            .child(item("tab-files", Symbol::Folder, Color::rgb(30, 136, 255), "Finder", self.tab == 0))
            .child(item("tab-editor", Symbol::Document, Color::rgb(255, 159, 10), "Notes", self.tab == 1))
    }

    fn toolbar(&self, cx: &ViewCx) -> Node {
        let narrow = cx.breakpoint() == Breakpoint::Narrow;
        let title = if self.tab == 0 { "100 000" } else { "Notes" };
        let mut items = vec![
            widgets::capsule([
                Node::symbol_button("back", Symbol::ChevronLeft, "Back").enabled(false),
                Node::symbol_button("forward", Symbol::ChevronRight, "Forward").enabled(false),
            ]),
            Node::text(title, TextStyle::title()).fill_width(),
        ];
        if !narrow {
            items.push(widgets::capsule([Node::segmented("view", vec!["List".into(), "Editor".into()], self.tab).h(30.0)]).padding(3.0));
            items.push(widgets::search_capsule("search", self.query.clone(), cx.t("Search"), 200.0));
        }
        let scrolled = self.tab == 0 && (cx.scroll)("files") > 0.5;
        widgets::toolbar(items, scrolled, cx.theme.window)
    }

    fn body(&mut self) -> Node {
        if self.tab == 0 {
            Node::list("files", ROWS, 28.0, self.selected).padding(Insets::new(10.0, TOOLBAR + 4.0, 10.0, 8.0)).name("Files")
        } else {
            Node::column()
                .fill_width()
                .fill_height()
                .padding(Insets::new(16.0, TOOLBAR + 8.0, 16.0, 16.0))
                .child(Node::field("editor", self.text.clone(), "Write something…").field_kind(FieldKind::Area).fill_height().name("Editor"))
        }
    }
}

impl App for Prototype {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let content = Node::stack()
            .fill_width()
            .paint(Paint::Window)
            .child(self.body())
            .child(Node::column().child(self.toolbar(cx)));
        Node::row().align(Align::Stretch).child(self.sidebar(cx)).child(content)
    }

    fn row(&mut self, _: &str, index: usize, cx: &ViewCx) -> Node {
        let (name, folder) = name_of(index);
        let lit = self.selected == Some(index) && cx.focused == Some("files");
        let ink = |ink: Ink| if lit { Ink::OnAccent } else { ink };
        let icon = if folder { (Symbol::Folder, Color::rgb(30, 136, 255)) } else { (Symbol::Document, Color::rgb(142, 142, 147)) };
        let mut row = Node::row()
            .gap(8.0)
            .padding(Insets::xy(8.0, 0.0))
            .height(Len::Fill(1.0))
            .child(Node::tile(icon.0, 18.0, icon.1))
            .child(Node::text(name.clone(), TextStyle::body().color(ink(Ink::Primary))).fill_width());
        if cx.size.w >= 700.0 {
            row = row.child(Node::text(format!("{} KB", (index * 37) % 900 + 1), TextStyle::body().color(ink(Ink::Dim)).align(Align::End)).w(70.0));
        }
        let mut node = Node::pressable(format!("file-{index}")).focusable(false).radius(6.0).name(name).selected(self.selected == Some(index)).child(row);
        if lit {
            node = node.paint(Paint::Accent);
        } else if index % 2 == 1 && self.selected != Some(index) {
            node = node.paint(Paint::Solid(cx.theme.fill.fade(0.5)));
        }
        node
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } if id == "tab-files" => self.tab = 0,
            Event::Click { id } if id == "tab-editor" => self.tab = 1,
            Event::Select { id, index } if id == "view" => self.tab = index,
            Event::Row { index, .. } => self.selected = Some(index),
            Event::Text { id, text } if id == "search" => {
                self.query = text.to_lowercase();
                // jump to the first file whose name starts with what was typed
                if !self.query.is_empty()
                    && let Some(found) = (0..ROWS).find(|&i| name_of(i).0.to_lowercase().starts_with(&self.query))
                {
                    self.selected = Some(found);
                    cx.reveal("files", found);
                }
            }
            Event::Text { id, text } if id == "editor" => self.text = text,
            Event::CloseRequested => cx.close(),
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Gallery {
    pub on: bool,
    pub level: f32,
    pub hue: f32,
    pub segment: usize,
    pub choice: usize,
    pub steps: f32,
    pub swatch: usize,
    pub name: String,
    pub notes: String,
    pub clicks: u32,
}

impl Gallery {
    pub fn new() -> Self {
        Self { on: true, level: 0.6, hue: 210.0, segment: 1, steps: 3.0, swatch: 0, name: "Macify".into(), notes: "Several lines.\nSecond line.".into(), ..Self::default() }
    }

    fn page(&self, cx: &ViewCx) -> Node {
        let row = |label: &str, control: Node| widgets::form_row(cx.t(label), None, control);
        let swatches = [Color::rgb(10, 132, 255), Color::rgb(127, 157, 185), Color::rgb(175, 82, 222), Color::rgb(255, 55, 95), Color::rgb(255, 159, 10), Color::rgb(48, 209, 88), Color::rgb(142, 142, 147)];
        let buttons = Node::row()
            .gap(8.0)
            .child(Node::button("normal", "Normal"))
            .child(Node::button("primary", "Primary").button_kind(ButtonKind::Primary))
            .child(Node::button("danger", "Reset…").button_kind(ButtonKind::Destructive))
            .child(Node::button("plain", "Plain").button_kind(ButtonKind::Plain).with_symbol(Symbol::Sparkle))
            .child(Node::button("off", "Disabled").enabled(false));
        let options = |names: &[&str]| names.iter().map(|n| cx.t(n).to_owned()).collect::<Vec<_>>();
        let icons = Node::grid(40.0, 40.0).gap(6.0).children(Symbol::ALL.iter().enumerate().map(|(index, &symbol)| {
            let color = swatches[index % swatches.len()];
            Node::stack().align(Align::Center).justify(Justify::Center).child(Node::tile(symbol, 32.0, color).self_align(Align::Center))
        }));
        let hue = self.hue / 360.0;
        let column = Node::column()
            .max_width(widgets::PAGE_WIDTH)
            .gap(18.0)
            .child(Node::column().align(Align::Center).gap(6.0).child(widgets::badge(56.0)).child(Node::text("Controls", TextStyle::large())))
            .child(Node::column().child(widgets::group_title("Buttons and switches")).child(widgets::group([
                widgets::form_row("Buttons", Some(format!("Pressed {} times", self.clicks)), buttons),
                row("Open at login", Node::toggle("toggle", self.on)),
                row("Appearance", Node::segmented("segment", options(&["Auto", "Light", "Dark"]), self.segment)),
                row("Language", Node::popup("popup", options(&["Automatic", "English", "Russian", "Ukrainian"]), self.choice)),
                row("Delay", Node::stepper("stepper", self.steps, 0.0, 10.0, 1.0, format!("{:.0} s", self.steps))),
                row("Theme color", Node::swatches("swatches", swatches.to_vec(), Some(self.swatch))),
            ])))
            .child(Node::column().child(widgets::group_title("Sliders")).child(widgets::group([
                row("Size", Node::slider("level", self.level, 0.0, 1.0, 0.05).w(240.0)),
                row("Tint colour", Node::slider("hue", self.hue, 0.0, 360.0, 1.0).track(Track::Hue).w(240.0)),
                row("Tint strength", Node::slider("sat", hue, 0.0, 1.0, 0.01).track(Track::Saturation(Color::rgb(10, 132, 255))).w(240.0)),
                row("Progress", Node::progress(self.level).w(240.0)),
            ])))
            .child(Node::column().child(widgets::group_title("Text")).child(widgets::group([
                row("Name", Node::field("name", self.name.clone(), "Name").w(240.0)),
                row("Search", Node::search("find", "", cx.t("Search")).w(240.0)),
                Node::column().padding(12.0).child(Node::field("notes", self.notes.clone(), "Notes").field_kind(FieldKind::Area).name("Notes")),
                Node::column()
                    .padding(Insets::xy(14.0, 10.0))
                    .gap(4.0)
                    .child(Node::text("Large title 22", TextStyle::large()))
                    .child(Node::text("Title 15 · Заголовок · Заголовок", TextStyle::title()))
                    .child(Node::text("Body 13: the quick brown fox 😀 مرحبا שלום", TextStyle::body()))
                    .child(Node::text("Secondary 11: details in a smaller, dimmer face", TextStyle::small())),
            ])))
            .child(Node::column().child(widgets::group_title("Symbols")).child(Node::column().padding(10.0).paint(Paint::Card).radius(12.0).child(icons)));
        Node::scroll("gallery").padding(Insets::new(24.0, TOOLBAR + 8.0, 24.0, 24.0)).child(column)
    }
}

impl App for Gallery {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let scrolled = (cx.scroll)("gallery") > 0.5;
        Node::stack()
            .paint(Paint::Window)
            .child(self.page(cx))
            .child(Node::column().child(widgets::toolbar(
                [Node::traffic_lights(), Node::space(8.0), Node::text("Gallery", TextStyle::title()).fill_width(), widgets::capsule([Node::symbol_button("info", Symbol::Info, "About")])],
                scrolled,
                cx.theme.window,
            )))
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { .. } => self.clicks += 1,
            Event::Toggle { on, .. } => self.on = on,
            Event::Value { id, value } => match id.as_str() {
                "level" => self.level = value,
                "hue" => self.hue = value,
                "sat" => self.hue = value * 360.0,
                _ => self.steps = value,
            },
            Event::Select { id, index } => match id.as_str() {
                "segment" => self.segment = index,
                "popup" => self.choice = index,
                _ => self.swatch = index,
            },
            Event::Text { id, text } if id == "name" => self.name = text,
            Event::Text { id, text } if id == "notes" => self.notes = text,
            Event::CloseRequested => cx.close(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::{
        app::Mods,
        engine::{Engine, Input},
        geometry::{Point, Size},
        i18n::Lang,
        paint::Backdrop,
        render::Driver,
        snapshot::{Snapshots, material},
        theme::Theme,
    };

    fn engine(app: Box<dyn App>, dark: bool, w: f32, h: f32) -> Engine {
        Engine::new(app, Theme::new(dark, Color::rgb(127, 157, 185)), Lang::Russian, Size::new(w, h))
    }

    /// Snapshots of the gallery and the prototype in both themes and several scales. With `MACIFY_UI_SNAPSHOTS` set
    /// to a folder they are written there as PNG files to look at.
    #[test]
    #[allow(clippy::type_complexity)]
    fn the_screens_draw_at_every_scale() {
        let mut snapshots = Snapshots::new().unwrap();
        let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
        let click = |x: f32, y: f32| {
            let at = Point::new(x, y);
            vec![Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE }, Input::PointerUp(at)]
        };
        let scroll = vec![Input::Wheel { at: Point::new(600.0, 300.0), delta: 95.0, precise: true }];
        let shots: Vec<(&str, Box<dyn App>, bool, f32, f32, f32, Vec<Input>)> = vec![
            ("gallery-light", Box::new(Gallery::new()), false, 760.0, 900.0, 1.0, vec![]),
            ("gallery-dark-150", Box::new(Gallery::new()), true, 760.0, 900.0, 1.5, vec![]),
            ("gallery-popup", Box::new(Gallery::new()), true, 760.0, 600.0, 1.0, click(640.0, 357.0)),
            ("prototype-dark", Box::new(Prototype::new()), true, 1100.0, 700.0, 1.0, vec![]),
            ("prototype-scrolled", Box::new(Prototype::new()), false, 1100.0, 420.0, 1.0, scroll),
            ("prototype-editor", Box::new(Prototype { tab: 1, ..Prototype::new() }), true, 900.0, 520.0, 1.25, click(500.0, 120.0)),
            ("prototype-light-200", Box::new(Prototype::new()), false, 760.0, 520.0, 2.0, vec![]),
            ("prototype-narrow-300", Box::new(Prototype::new()), false, 420.0, 400.0, 3.0, vec![]),
        ];
        for (name, app, dark, w, h, scale, inputs) in shots {
            let mut engine = engine(app, dark, w, h);
            let backdrop = Backdrop::Solid(material(&engine.theme));
            if !inputs.is_empty() {
                snapshots.engine(&mut engine, scale, backdrop).unwrap();
                for input in inputs {
                    engine.input(input, &mut snapshots.renderer.text);
                }
                // let the springs finish
                for _ in 0..60 {
                    engine.tick(1.0 / 60.0);
                }
            }
            let picture = snapshots.engine(&mut engine, scale, backdrop).unwrap();
            assert!(picture.varied() > 2000, "{name} is blank");
            if let Some(folder) = &folder {
                std::fs::create_dir_all(folder).unwrap();
                image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn a_hundred_thousand_rows_scroll_to_the_end_and_back() {
        let mut snapshots = Snapshots::new().unwrap();
        let mut engine = engine(Box::new(Prototype::new()), true, 1000.0, 700.0);
        let backdrop = Backdrop::Solid(material(&engine.theme));
        snapshots.engine(&mut engine, 1.0, backdrop).unwrap();
        let at = Point::new(600.0, 400.0);
        engine.input(Input::Wheel { at, delta: 1e9, precise: true }, &mut snapshots.renderer.text);
        let picture = snapshots.engine(&mut engine, 1.0, backdrop).unwrap();
        let layout = engine.layout();
        assert!(layout.item("file-99999").is_some(), "the last row is there");
        assert!(layout.items.len() < 400, "only visible rows exist: {}", layout.items.len());
        assert!(picture.varied() > 2000);
    }

    /// Layout and drawing time of a frame of the prototype, on the GPU of this machine (printed with --nocapture).
    #[test]
    fn frames_of_the_prototype_are_quick() {
        let mut snapshots = Snapshots::with(Driver::Hardware).unwrap();
        let mut engine = engine(Box::new(Prototype::new()), true, 1280.0, 800.0);
        let backdrop = Backdrop::Solid(material(&engine.theme));
        let target = snapshots.renderer.target(1920, 1200).unwrap();
        let options = crate::paint::Options { scale: 1.5, backdrop, look: engine.theme.look() };
        let mut layers = None;
        let mut times = Vec::new();
        for frame in 0..60 {
            engine.input(Input::Wheel { at: Point::new(700.0, 500.0), delta: 40.0 + frame as f32, precise: true }, &mut snapshots.renderer.text);
            let started = Instant::now();
            crate::paint::paint(&mut snapshots.renderer, &mut engine, &target, &mut layers, &options).unwrap();
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        // a read-back waits for the GPU to finish the last frames
        let started = Instant::now();
        snapshots.renderer.read(&target).unwrap();
        let wait = started.elapsed().as_secs_f64() * 1000.0;
        times.sort_by(f64::total_cmp);
        let (median, p95) = (times[times.len() / 2], times[times.len() * 95 / 100]);
        println!("prototype 1920x1200 with glass ({:?}): median {median:.2} ms, p95 {p95:.2} ms, last read-back {wait:.1} ms", snapshots.renderer.driver);
        // generous: debug builds and busy machines; the budget is checked in release runs
        assert!(median < 100.0, "{median}");
    }
}
