//! A view rendered into memory, the way its window would show it: how screens are checked without a screen
//! (PLAN.md section 14), and the pictures in the documentation.

use windows::core::Result;

use crate::{
    app::App,
    engine::Engine,
    geometry::Size,
    i18n::Lang,
    paint::{self, Backdrop, Options},
    render::{Driver, Renderer},
    theme::{Color, Theme},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }

    /// How many of the pixels differ from the first one: a blank picture has none.
    pub fn varied(&self) -> usize {
        let Some(first) = self.rgba.get(0..4) else { return 0 };
        self.rgba.as_chunks::<4>().0.iter().filter(|pixel| *pixel != first).count()
    }
}


pub struct Snapshots {
    pub renderer: Renderer,
}

impl Snapshots {
    /// With the software rasteriser: the same picture on every machine.
    pub fn new() -> Result<Self> {
        Ok(Self { renderer: Renderer::new(Driver::Warp)? })
    }

    pub fn with(driver: Driver) -> Result<Self> {
        Ok(Self { renderer: Renderer::new(driver)? })
    }

    /// Draw the engine's view at `scale`.
    pub fn engine(&mut self, engine: &mut Engine, scale: f32, backdrop: Backdrop) -> Result<Image> {
        let size = engine.size();
        let (width, height) = ((size.w * scale).round() as u32, (size.h * scale).round() as u32);
        let target = self.renderer.target(width, height)?;
        let options = Options { scale, backdrop, look: engine.theme.look() };
        paint::paint(&mut self.renderer, engine, &target, &mut None, &options)?;
        Ok(Image { width: target.width, height: target.height, rgba: self.renderer.read(&target)? })
    }

    /// Draw an app's first view: `window` paints the window color behind it, a panel gets a desktop picture.
    pub fn app(&mut self, app: Box<dyn App>, theme: Theme, lang: Lang, size: Size, scale: f32, panel: bool) -> Result<Image> {
        let backdrop = if panel { Backdrop::Wallpaper } else { Backdrop::Solid(material(&theme)) };
        let mut engine = Engine::new(app, theme, lang, size);
        self.engine(&mut engine, scale, backdrop)
    }
}

/// What a window's system material looks like, roughly, in a snapshot.
pub fn material(theme: &Theme) -> Color {
    if theme.dark { Color::rgb(32, 32, 34) } else { Color::rgb(243, 243, 245) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{Cx, Event, ViewCx},
        geometry::Point,
        icons::Symbol,
        node::{Node, Paint, TextStyle},
    };

    struct Controls;

    impl App for Controls {
        fn view(&mut self, _: &ViewCx) -> Node {
            Node::column()
                .paint(Paint::Window)
                .padding(10.0)
                .gap(8.0)
                .align(crate::node::Align::Start)
                .child(Node::toggle("on", true))
                .child(Node::button("b", "Primary").button_kind(crate::node::ButtonKind::Primary))
                .child(Node::slider("s", 0.5, 0.0, 1.0, 0.0).w(150.0))
                .child(Node::search("q", "text", "Search"))
                .child(Node::icon(Symbol::Gear, 24.0, crate::node::Ink::Primary).id("gear"))
                .child(Node::text("Привіт 👋", TextStyle::large()))
        }
        fn event(&mut self, _: Event, _: &mut Cx) {}
    }

    #[test]
    fn controls_are_painted_where_they_are_placed() {
        let mut snapshots = Snapshots::new().unwrap();
        let accent = Color::rgb(20, 120, 230);
        let mut engine = Engine::new(Box::new(Controls), Theme::new(false, accent), Lang::English, Size::new(240.0, 240.0));
        let picture = snapshots.engine(&mut engine, 1.5, Backdrop::Solid(Color::white(1.0))).unwrap();
        assert_eq!((picture.width, picture.height), (360, 360));
        assert!(picture.varied() > 1000, "not blank");
        let at = |engine: &Engine, id: &str, dx: f32| {
            let rect = engine.layout().item(id).unwrap().rect;
            Point::new((rect.x + dx) * 1.5, rect.center().y * 1.5)
        };
        let pixel = |p: Point| picture.pixel(p.x as u32, p.y as u32);
        // the toggle that is on: accent on the left side of its track
        let track = pixel(at(&engine, "on", 6.0));
        assert!(track[2] > 200 && track[0] < 80, "{track:?}");
        let primary = pixel(at(&engine, "b", 4.0));
        assert!(primary[2] > 200 && primary[0] < 80, "{primary:?}");
        // the symbol drew something dark
        let gear = engine.layout().item("gear").unwrap().rect;
        let dark = (0..36).flat_map(|x| (0..36).map(move |y| (x, y))).filter(|&(x, y)| picture.pixel((gear.x * 1.5) as u32 + x, (gear.y * 1.5) as u32 + y)[0] < 100).count();
        assert!(dark > 40, "{dark}");
    }
}
