//! The studio's window: the presets on the left, pieces of Macify made of the chosen glass in the middle, the
//! sliders on the right. The glass is Macify's own shader, drawn by Macify's own UI engine.

use std::{cell::Cell, collections::HashMap, path::Path, rc::Rc};

use image::{RgbaImage, imageops};
use macify_glass::{
    engine::{Look, Scene, Shape},
    material::{MACIFY, Material},
    offscreen::{Image, Offscreen},
};
use macify_ui::{
    Align, App, ButtonKind, Color, Cx, Event, Glass, Ink, Insets, Justify, Node, Paint, Pixels, Proxy, Size, Symbol, TextStyle, Theme, ViewCx, clipboard::SystemClipboard, engine::Clipboard,
};

use crate::presets::{KNOBS, PRESETS};

pub const SIZE: Size = Size::new(1280.0, 800.0);
pub const MIN: Size = Size::new(1000.0, 640.0);
const LEFT: f32 = 196.0;
const RIGHT: f32 = 272.0;
/// The picture on a preset's card, DIP, and its pixels per DIP.
const CARD: (f32, f32) = (164.0, 76.0);
const CARD_SCALE: f32 = 2.0;
const BACKDROPS: [&str; 4] = ["Картинка", "Цветной", "Страница с текстом", "Тёмный код"];
const PAGE: &str = "Стекло лежит поверх страницы, и сквозь него должен читаться текст. Чем сильнее линза, тем больше буквы гнутся у края, а матовое стекло прячет их совсем. ";
const CODE: &str = "let glass = Shape::rounded(center, half, radius).dock_body(); scene.shapes.push(glass); if frost > 0.0 { lod += frost } else { sharp } ";

pub fn accent() -> Color {
    Color::rgb(10, 132, 255)
}

/// Any picture the decoder knows, not larger than a big screen.
pub fn load(path: &Path) -> Option<RgbaImage> {
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let picture = if picture.width().max(picture.height()) > 3840 { picture.thumbnail(3840, 3840) } else { picture };
    Some(picture.into_rgba8())
}

/// What Windows shows on the desktop now.
pub fn wallpaper() -> Option<RgbaImage> {
    load(&Path::new(&std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"))
}

/// Dusk over hills: strong colours, soft and sharp edges.
fn colourful() -> RgbaImage {
    RgbaImage::from_fn(1600, 1000, |x, y| {
        let (u, v) = (x as f32 / 1600.0, y as f32 / 1000.0);
        let hill = |base: f32, high: f32, turns: f32, at: f32| base + high * (u * turns + at).sin();
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
        let c = if v > hill(0.86, 0.035, 9.0, 1.0) {
            [12.0, 48.0, 82.0]
        } else if v > hill(0.72, 0.04, 7.0, 0.0) {
            [24.0, 122.0, 142.0]
        } else if v > hill(0.58, 0.06, 6.0, 2.0) {
            [74.0, 84.0, 142.0]
        } else {
            mix(mix([38.0, 28.0, 96.0], [196.0, 62.0, 128.0], v * 2.6), [255.0, 190.0, 104.0], (v - 0.25) * 2.4 + u * 0.35 - 0.1)
        };
        image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
    })
}

fn pixels(picture: &RgbaImage) -> Pixels {
    let mut bgra = picture.as_raw().clone();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let a = u16::from(pixel[3]);
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(|c| (u16::from(c) * a / 255) as u8);
        (pixel[0], pixel[1], pixel[2]) = (b, g, r);
    }
    Pixels { width: picture.width(), height: picture.height(), bgra }
}

/// The size of a picture that covers `area`.
fn cover(picture: &RgbaImage, area: Size) -> Size {
    let scale = (area.w / picture.width() as f32).max(area.h / picture.height() as f32);
    Size::new(picture.width() as f32 * scale, picture.height() as f32 * scale)
}

pub struct Studio {
    pub material: Material,
    preset: usize,
    /// Showing Macify's glass of today instead, to compare.
    before: bool,
    dark: bool,
    backdrop: usize,
    /// The desktop picture (or one dropped on the window) and the colourful one.
    pictures: [RgbaImage; 2],
    /// Counts the pictures dropped, so the renderer asks for the new one.
    dropped: u32,
    /// How far each piece was dragged, and where the current drag began.
    moved: HashMap<String, (f32, f32)>,
    grabbed: Option<(f32, f32)>,
    copied: bool,
    offscreen: Option<Offscreen>,
    proxy: Option<Proxy>,
    window: Rc<Cell<isize>>,
}

impl Studio {
    pub fn new(picture: Option<RgbaImage>, dark: bool, proxy: Option<Proxy>, window: Rc<Cell<isize>>) -> Self {
        let colours = colourful();
        Self {
            material: MACIFY,
            preset: 0,
            before: false,
            dark,
            backdrop: usize::from(picture.is_none()),
            pictures: [picture.unwrap_or_else(|| colours.clone()), colours],
            dropped: 0,
            moved: HashMap::new(),
            grabbed: None,
            copied: false,
            offscreen: Offscreen::new().ok(),
            proxy,
            window,
        }
    }

    pub fn choose(&mut self, preset: usize) {
        self.preset = preset;
        self.material = PRESETS[preset].1;
        self.before = false;
        self.copied = false;
    }

    pub fn show_backdrop(&mut self, index: usize) {
        self.backdrop = index;
    }

    /// The picture on the cards: over text they keep the picture shown before it.
    fn picture(&self) -> usize {
        usize::from(self.backdrop == 1)
    }

    fn picture_key(&self, which: usize) -> String {
        format!("picture-{which}-{}", if which == 0 { self.dropped } else { 0 })
    }

    fn changed(&self) -> bool {
        self.material != PRESETS[self.preset].1
    }

    fn name(&self) -> String {
        let name = PRESETS[self.preset].0;
        if self.changed() { format!("{name}, изменено") } else { name.to_owned() }
    }

    /// A capsule of a preset's glass over the picture.
    fn card(&self, preset: usize) -> Option<Pixels> {
        let (w, h) = ((CARD.0 * CARD_SCALE) as u32, (CARD.1 * CARD_SCALE) as u32);
        let source = &self.pictures[self.picture()];
        // a piece of the picture, not all of it: the bending has to show
        let side = (source.width() / 2).min(source.height() * w / h / 2).max(1);
        let tall = (side * h / w).max(1);
        let piece = imageops::crop_imm(source, (source.width() - side) / 2, (source.height() - tall) / 2, side, tall).to_image();
        let piece = imageops::resize(&piece, w, h, imageops::FilterType::Triangle);
        let back = Image { width: w, height: h, rgba: piece.into_raw() };
        let mut scene = Scene::new([w as f32, h as f32], CARD_SCALE, Look { dark: self.dark, ..Look::default() });
        scene.material = PRESETS[preset].1;
        scene.shapes.push(Shape::rounded([w as f32 / 2.0, h as f32 / 2.0], [w as f32 * 0.38, h as f32 * 0.31], h as f32 * 0.31).dock_body());
        let drawn = self.offscreen.as_ref()?.render(&back, &scene).ok()?;
        Some(pixels(&RgbaImage::from_raw(w, h, drawn.rgba)?))
    }

    fn presets(&self) -> Node {
        let cards = PRESETS.iter().enumerate().map(|(index, (name, _))| {
            let key = format!("card-{index}-{}-{}", self.picture_key(self.picture()), self.dark);
            Node::pressable(format!("preset-{index}"))
                .radius(12.0)
                .padding(6.0)
                .hover(Paint::Fill)
                .selected(index == self.preset)
                .name(*name)
                .child(
                    Node::column()
                        .gap(5.0)
                        .child(Node::picture(key).w(CARD.0).h(CARD.1))
                        .child(Node::text(*name, TextStyle::new(13.0, if index == self.preset { 700 } else { 500 })).h(18.0)),
                )
        });
        Node::column()
            .w(LEFT)
            .fill_height()
            .paint(Paint::Window)
            .child(Node::row().h(48.0).padding(Insets::xy(14.0, 0.0)).drag_region().child(Node::traffic_lights()))
            .child(Node::scroll("presets").fill_height().padding(Insets::new(10.0, 0.0, 10.0, 12.0)).gap(4.0).children(cards))
    }

    fn controls(&self) -> Node {
        let mut shown = self.material;
        let was = PRESETS[self.preset].1;
        // the prototype's glass has no knobs
        let knobs = KNOBS.iter().map(|knob| {
            let value = *(knob.value)(&mut shown);
            let touched = value != *(knob.value)(&mut { was });
            Node::column()
                .child(
                    Node::row()
                        .h(18.0)
                        .child(Node::text(knob.label, TextStyle::new(12.0, 500)).fill_width())
                        .child(Node::text(format!("{value:.2}"), TextStyle::new(12.0, 500).color(if touched { Ink::Accent } else { Ink::Dim }))),
                )
                .child(Node::slider(knob.id, value, knob.min, knob.max, 0.01).name(knob.label).enabled(!shown.prototype))
        });
        let words = |options: &[&str]| options.iter().map(|&option| option.to_owned()).collect::<Vec<_>>();
        Node::column()
            .w(RIGHT)
            .fill_height()
            .paint(Paint::Window)
            .child(Node::row().h(48.0).padding(Insets::xy(16.0, 0.0)).drag_region().child(Node::text(self.name(), TextStyle::title()).fill_width()))
            .child(
                Node::column()
                    .padding(Insets::new(16.0, 0.0, 16.0, 10.0))
                    .gap(8.0)
                    .child(Node::segmented("compare", words(&["Сейчас", "Новое"]), usize::from(!self.before)).name("Сравнить"))
                    .child(Node::segmented("theme", words(&["Тёмное", "Светлое"]), usize::from(!self.dark)).name("Тема"))
                    .child(Node::popup("backdrop", words(&BACKDROPS), self.backdrop).name("Фон")),
            )
            .child(Node::scroll("knobs").fill_height().padding(Insets::new(16.0, 4.0, 16.0, 8.0)).gap(7.0).children(knobs))
            .child(
                Node::column()
                    .padding(Insets::new(16.0, 8.0, 16.0, 16.0))
                    .gap(8.0)
                    .child(Node::button("reset", "Сбросить").enabled(self.changed()))
                    .child(Node::button("copy", if self.copied { "Скопировано" } else { "Скопировать для Macify" }).button_kind(ButtonKind::Primary)),
            )
    }

    fn behind(&self, stage: Size) -> Vec<Node> {
        if self.backdrop < 2 {
            let size = cover(&self.pictures[self.backdrop], stage);
            let at = ((stage.w - size.w) / 2.0, (stage.h - size.h) / 2.0);
            return vec![Node::picture(self.picture_key(self.backdrop)).w(size.w).h(size.h).self_align(Align::Start).offset(at.0, at.1).passive()];
        }
        let (paper, ink, words, style) = if self.backdrop == 2 {
            (Color::rgb(251, 251, 250), Color::rgb(36, 36, 40), PAGE, TextStyle::new(15.0, 400))
        } else {
            (Color::rgb(24, 25, 30), Color::rgb(150, 205, 170), CODE, TextStyle::new(14.0, 400).mono())
        };
        let page = Node::text(words.repeat(40), style.color(Ink::Custom(ink)).lines(200)).w(stage.w - 48.0).h(stage.h).self_align(Align::Start).offset(24.0, 14.0).passive();
        vec![Node::stack().paint(Paint::Solid(paper)).w(stage.w).h(stage.h).self_align(Align::Start).passive(), page]
    }

    /// The pieces of Macify, with the glass each has there.
    fn pieces(&self, stage: Size) -> Vec<Node> {
        let place = |id: &str, x: f32, y: f32, w: f32, h: f32, node: Node| {
            let moved = self.moved.get(id).copied().unwrap_or_default();
            let x = (x + moved.0).clamp(0.0, (stage.w - w).max(0.0));
            let y = (y + moved.1).clamp(0.0, (stage.h - h).max(0.0));
            node.id(id).w(w).h(h).self_align(Align::Start).offset(x, y).draggable()
        };
        let menu_row = |text: &str, keys: &str, hot: bool| {
            Node::row()
                .h(24.0)
                .radius(6.0)
                .padding(Insets::xy(10.0, 0.0))
                .paint(if hot { Paint::Accent } else { Paint::None })
                .child(Node::text(text, TextStyle::new(13.0, 500).color(if hot { Ink::OnAccent } else { Ink::Primary })).fill_width())
                .child(Node::text(keys, TextStyle::new(12.0, 500).color(if hot { Ink::OnAccent } else { Ink::Dim })))
        };
        let line = || Node::column().padding(Insets::xy(10.0, 5.0)).child(Node::divider().h(1.0));
        let menu = Node::column()
            .padding(6.0)
            .radius(12.0)
            .glass(Glass::frosted(0.6, 0.0))
            .child(menu_row("О программе", "", false))
            .child(menu_row("Настройки", "Ctrl ,", true))
            .child(line())
            .child(menu_row("Новое окно", "Ctrl N", false))
            .child(menu_row("Показать всё", "", false))
            .child(line())
            .child(menu_row("Выйти", "Ctrl Q", false));
        let network = |symbol: Symbol, name: &str, state: &str, on: bool| {
            let disc = if on { Paint::Accent } else { Paint::FillStrong };
            Node::row()
                .gap(10.0)
                .child(Node::stack().w(34.0).h(34.0).radius(17.0).paint(disc).justify(Justify::Center).child(Node::icon(symbol, 18.0, if on { Ink::OnAccent } else { Ink::Primary }).self_align(Align::Center)))
                .child(Node::column().fill_width().child(Node::text(name, TextStyle::new(13.0, 700))).child(Node::text(state, TextStyle::new(11.0, 500).color(Ink::Dim))))
        };
        let panel = Node::column()
            .padding(16.0)
            .gap(14.0)
            .radius(28.0)
            .glass(Glass::frosted(0.8, 0.0))
            .child(network(Symbol::Wifi, "Wi-Fi", "Дом", true))
            .child(network(Symbol::Bluetooth, "Bluetooth", "Выкл.", false))
            .child(Node::progress(0.65).h(6.0));
        let icons = [
            (Symbol::Finder, Color::rgb(40, 140, 250)),
            (Symbol::Compass, Color::rgb(50, 180, 240)),
            (Symbol::Message, Color::rgb(60, 200, 90)),
            (Symbol::Music, Color::rgb(250, 60, 90)),
            (Symbol::Picture, Color::rgb(250, 160, 40)),
            (Symbol::Terminal, Color::rgb(50, 50, 56)),
            (Symbol::Gear, Color::rgb(130, 134, 142)),
            (Symbol::Trash, Color::rgb(160, 164, 172)),
        ];
        let dock_w = icons.len() as f32 * 56.0 + 12.0;
        let dock = Node::row().padding(Insets::xy(10.0, 0.0)).gap(8.0).radius(24.0).glass(Glass { dock: true, ..Glass::regular() }).children(icons.map(|(symbol, color)| Node::tile(symbol, 48.0, color)));
        let round = Node::stack().radius(26.0).glass(Glass::regular()).justify(Justify::Center).child(Node::icon(Symbol::Plus, 22.0, Ink::Primary).self_align(Align::Center));
        let (cx, cy) = (stage.w / 2.0, stage.h / 2.0);
        vec![
            place("menu", cx - 236.0, cy - 270.0, 210.0, 154.0, menu),
            place("panel", cx + 26.0, cy - 280.0, 210.0, 148.0, panel),
            place("drop", cx - 210.0, cy - 40.0, 260.0, 120.0, Node::stack().radius(60.0).glass(Glass::regular())),
            place("round", cx + 130.0, cy - 6.0, 52.0, 52.0, round),
            place("dock", cx - dock_w / 2.0, stage.h - 92.0, dock_w, 68.0, dock),
        ]
    }
}

impl App for Studio {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let stage = Size::new((cx.size.w - LEFT - RIGHT).max(1.0), cx.size.h.max(1.0));
        let middle = Node::stack().w(stage.w).h(stage.h).self_align(Align::Start).offset(LEFT, 0.0).children(self.behind(stage)).children(self.pieces(stage));
        // the panels come after the stage: they cover what of the picture is wider than it
        Node::stack().paint(Paint::Window).child(middle).child(Node::row().child(self.presets()).child(Node::spacer().w(stage.w)).child(self.controls()))
    }

    fn material(&self) -> Material {
        if self.before { MACIFY } else { self.material }
    }

    fn image(&mut self, key: &str) -> Option<Pixels> {
        if let Some(card) = key.strip_prefix("card-") {
            return self.card(card.split('-').next()?.parse().ok()?);
        }
        let which: usize = key.strip_prefix("picture-")?.split('-').next()?.parse().ok()?;
        self.pictures.get(which).map(pixels)
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } => match id.as_str() {
                "reset" => self.choose(self.preset),
                "copy" => {
                    SystemClipboard { window: self.window.get() }.set(&format!("Стекло для Macify: {}\n{:#?}", self.name(), self.material));
                    self.copied = true;
                }
                id => {
                    if let Some(preset) = id.strip_prefix("preset-").and_then(|index| index.parse().ok()) {
                        self.choose(preset);
                    }
                }
            },
            Event::Value { id, value } => {
                if let Some(knob) = KNOBS.iter().find(|knob| knob.id == id) {
                    *(knob.value)(&mut self.material) = value;
                    self.before = false;
                    self.copied = false;
                }
            }
            Event::Select { id, index } => match id.as_str() {
                "compare" => self.before = index == 0,
                "backdrop" => self.show_backdrop(index),
                "theme" => {
                    self.dark = index == 0;
                    let dark = self.dark;
                    if let Some(proxy) = &self.proxy {
                        proxy.run(move |ui| ui.set_theme(&Theme::new(dark, accent()), macify_ui::Lang::Russian));
                    }
                }
                _ => {}
            },
            Event::Drag { id, dx, dy } => {
                let moved = self.moved.entry(id).or_default();
                let from = *self.grabbed.get_or_insert(*moved);
                *moved = (from.0 + dx, from.1 + dy);
            }
            Event::Released { .. } => self.grabbed = None,
            Event::ExternalDrop { paths, .. } => {
                if let Some(picture) = paths.iter().find_map(|path| load(path)) {
                    let old = self.picture_key(0);
                    self.pictures[0] = picture;
                    self.dropped += 1;
                    self.backdrop = 0;
                    cx.forget_image(old);
                }
            }
            Event::CloseRequested => cx.close(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use macify_ui::{Lang, Mods, Point, engine::{Engine, Input}, paint::Backdrop, snapshot::Snapshots, text::Fixed};

    use super::*;

    fn engine(studio: Studio, size: Size) -> Engine {
        let dark = studio.dark;
        Engine::new(Box::new(studio), Theme::new(dark, accent()), Lang::Russian, size)
    }

    fn studio(dark: bool) -> Studio {
        Studio::new(None, dark, None, Rc::default())
    }

    #[test]
    fn presets_sliders_and_pieces_answer() {
        let mut engine = engine(studio(true), SIZE);
        engine.invoke("preset-2", &mut Fixed);
        assert_eq!(engine.app().material(), PRESETS[2].1);
        engine.set_value("frost", 1.5, &mut Fixed);
        assert_eq!(engine.app().material(), Material { frost: 1.5, ..PRESETS[2].1 });
        engine.select("compare", 0, &mut Fixed);
        assert_eq!(engine.app().material(), MACIFY, "today's glass, to compare");
        engine.select("compare", 1, &mut Fixed);
        engine.invoke("reset", &mut Fixed);
        assert_eq!(engine.app().material(), PRESETS[2].1);

        engine.frame(&mut Fixed);
        let before = engine.layout().item("drop").unwrap().rect;
        let at = before.center();
        engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE }, &mut Fixed);
        for step in 1..=3 {
            engine.input(Input::PointerMove(Point::new(at.x + 20.0 * step as f32, at.y)), &mut Fixed);
        }
        engine.input(Input::PointerUp(Point::new(at.x + 60.0, at.y)), &mut Fixed);
        engine.frame(&mut Fixed);
        assert_eq!(engine.layout().item("drop").unwrap().rect.x - before.x, 60.0);
    }

    /// Every preset draws, and none looks like another. With `MACIFY_UI_SNAPSHOTS` set to a folder the pictures are
    /// written there, over this computer's wallpaper.
    #[test]
    fn every_preset_draws_its_own_glass() {
        let mut snapshots = Snapshots::new().unwrap();
        let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(std::path::PathBuf::from);
        let save = |name: &str, picture: &macify_ui::snapshot::Image| {
            if let Some(folder) = &folder {
                std::fs::create_dir_all(folder).unwrap();
                RgbaImage::from_raw(picture.width, picture.height, picture.rgba.clone()).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
            }
        };
        let picture = folder.as_ref().and_then(|_| wallpaper());
        let stage = |picture: &macify_ui::snapshot::Image| -> Vec<u8> {
            // the drop, without the panels whose controls differ anyway
            (300..460).flat_map(|y| (420..700).flat_map(move |x| [(x, y)])).flat_map(|(x, y)| picture.pixel(x, y)).collect()
        };
        let mut seen: Vec<Vec<u8>> = Vec::new();
        // one studio for all: its cards are drawn once
        let mut shown = engine(Studio::new(picture.clone(), true, None, Rc::default()), MIN);
        for (index, (name, _)) in PRESETS.iter().enumerate() {
            shown.invoke(&format!("preset-{index}"), &mut Fixed);
            let drawn = snapshots.engine(&mut shown, 1.0, Backdrop::Solid(Color::rgb(30, 30, 31))).unwrap();
            save(&format!("{index}-{name}"), &drawn);
            let now = stage(&drawn);
            assert!(!seen.contains(&now), "{name} looks like another preset");
            seen.push(now);
        }
        for (backdrop, preset, dark) in [(2, 0, false), (3, 2, true)] {
            let mut studio = Studio::new(picture.clone(), dark, None, Rc::default());
            studio.choose(preset);
            studio.show_backdrop(backdrop);
            let drawn = snapshots.engine(&mut engine(studio, SIZE), 1.0, Backdrop::Solid(Color::rgb(30, 30, 31))).unwrap();
            assert!(drawn.varied() > 2000);
            save(&format!("back{backdrop}-{preset}"), &drawn);
        }
    }
}
