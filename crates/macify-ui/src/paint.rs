//! Painting a placed view with Direct2D: every control's look, the in-window glass over the content, popup menus,
//! scroll thumbs and focus rings. The same code draws windows and snapshots.

use macify_glass::engine::{Look, Scene, Shape, Variant};
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::{Interface, Result},
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::{
    engine::{Engine, Visual, field_style, field_text_area, slider_track, thumb, thumb_x},
    geometry::{Point, Rect},
    icons::{Part, Symbol},
    layout::{Item, Layout},
    node::{ButtonKind, Draw, FieldKind, Ink, Kind, Paint, TextStyle, Track},
    render::{GlassLayers, Renderer, Target, d2d},
    text::Measure,
    theme::{Color, Theme},
};

/// What is behind the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backdrop {
    /// A window whose background the system draws (Mica): transparent where nothing is painted.
    Material,
    /// An opaque color (snapshots, and windows without a material).
    Solid(Color),
    /// A panel over the desktop: transparent, and the shell draws the glass under it.
    Desktop,
    /// A picture of a desktop drawn behind the view, with real glass over it (snapshots of panels).
    Wallpaper,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Physical pixels per DIP.
    pub scale: f32,
    pub backdrop: Backdrop,
    /// How in-window glass looks (the Liquid Glass slider and accessibility).
    pub look: Look,
}

/// Whether in-window glass is drawn by the glass shader.
fn real_glass(theme: &Theme, options: &Options) -> bool {
    !theme.reduce_transparency && !options.look.reduce_transparency && options.backdrop != Backdrop::Desktop
}

/// The glass shapes of the view, in pixels.
fn scene(layout: &Layout, size: (u32, u32), options: &Options) -> Option<Scene> {
    let scale = options.scale;
    let mut scene = Scene::new([size.0 as f32, size.1 as f32], scale, options.look);
    for (index, item) in layout.items.iter().enumerate() {
        let Some(glass) = item.node.glass else { continue };
        if item.glass != Some(index) || item.rect.is_empty() || item.overlay {
            continue;
        }
        let rect = item.rect.snap(scale);
        let centre = rect.center();
        let radius = item.node.radius.min(rect.h / 2.0).min(rect.w / 2.0);
        let mut shape = Shape::rounded([centre.x * scale, centre.y * scale], [rect.w * scale / 2.0, rect.h * scale / 2.0], radius * scale)
            .variant(if glass.clear { Variant::Clear } else { Variant::Regular })
            .adapt(glass.adapt)
            .opacity(item.opacity);
        shape.frost = glass.frost;
        shape.dock_body = glass.dock;
        scene.shapes.push(shape);
    }
    (!scene.shapes.is_empty()).then_some(scene)
}

/// Draw the engine's view into `target` (`size` pixels).
pub fn paint(renderer: &mut Renderer, engine: &mut Engine, target: &Target, layers: &mut Option<GlassLayers>, options: &Options) -> Result<()> {
    engine.frame(&mut renderer.text);
    // images are asked of the app before drawing starts
    let wanted: Vec<String> = engine
        .layout()
        .items
        .iter()
        .filter_map(|item| match &item.node.kind {
            Kind::Image { key, .. } => Some(key.clone()),
            _ => None,
        })
        .collect();
    for key in wanted {
        if !renderer.has_image(&key)
            && let Some(pixels) = engine.app().image(&key)
        {
            renderer.put_image(&key, &pixels)?;
        }
    }
    let theme = engine.theme.clone();
    let material = engine.app().material();
    let mut glass = if real_glass(&theme, options) { scene(engine.layout(), (target.width, target.height), options) } else { None };
    if let Some(scene) = &mut glass {
        scene.material = material;
    }
    let clear = match options.backdrop {
        Backdrop::Solid(color) => color,
        _ => Color::default(),
    };
    let engine = &*engine;
    let shader = glass.is_some();
    let size = Rect::new(0.0, 0.0, target.width as f32, target.height as f32);
    let under = |r: &mut Renderer| {
        if options.backdrop == Backdrop::Wallpaper {
            wallpaper(r, size)?;
        }
        draw_pass(r, engine, &theme, options, shader, false)
    };
    let over = |r: &mut Renderer| draw_pass(r, engine, &theme, options, shader, true);
    renderer.compose(target, layers, clear, glass, under, over)
}

/// A colorful desktop picture, so glass shows what it does.
fn wallpaper(r: &mut Renderer, area: Rect) -> Result<()> {
    unsafe { r.dc.SetTransform(&Matrix3x2::identity()) };
    gradient(r, area, 0.0, &[(0.0, Color::rgb(38, 70, 110)), (0.55, Color::rgb(112, 78, 140)), (1.0, Color::rgb(208, 132, 94))], false)?;
    for (x, y, size, color) in [(0.18, 0.2, 0.16, Color::rgb(244, 170, 90)), (0.78, 0.35, 0.2, Color::rgb(80, 180, 255)), (0.4, 0.82, 0.26, Color::rgb(60, 200, 140)), (0.92, 0.92, 0.1, Color::white(0.9))] {
        circle(r, Point::new(area.w * x, area.h * y), area.w.min(area.h) * size, color);
    }
    // sharp stripes show how the glass bends and blurs
    for stripe in 0..12 {
        let x = area.w * (0.05 + stripe as f32 * 0.08);
        fill(r, Rect::new(x, area.h * 0.55, 6.0, area.h * 0.3), 0.0, Color::white(0.55));
    }
    Ok(())
}

fn draw_pass(r: &mut Renderer, engine: &Engine, theme: &Theme, options: &Options, shader: bool, top: bool) -> Result<()> {
    let scale = options.scale;
    unsafe { r.dc.SetTransform(&Matrix3x2::scale(scale, scale)) };
    let layout = engine.layout();
    let painter = Painter { engine, theme, options, shader };
    let belongs = |item: &Item| (item.overlay || item.glass.is_some()) == top;
    for item in layout.items.iter().filter(|item| belongs(item)) {
        painter.clipped(r, item, |r| painter.item(r, item))?;
    }
    for item in layout.items.iter().filter(|item| belongs(item) && item.scrolls()) {
        painter.clipped(r, item, |r| {
            painter.thumb(r, item);
            Ok(())
        })?;
    }
    for item in layout.items.iter().filter(|item| belongs(item)) {
        let visual = engine.visual(item);
        if visual.ring && !matches!(item.node.kind, Kind::List { .. }) {
            painter.clipped(r, item, |r| {
                painter.ring(r, item);
                Ok(())
            })?;
        }
    }
    unsafe { r.dc.SetTransform(&Matrix3x2::identity()) };
    Ok(())
}

fn rect_f(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.x, top: rect.y, right: rect.right(), bottom: rect.bottom() }
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius.max(0.0).min(rect.w / 2.0).min(rect.h / 2.0);
    D2D1_ROUNDED_RECT { rect: rect_f(rect), radiusX: radius, radiusY: radius }
}

fn vec(p: Point) -> Vector2 {
    Vector2::new(p.x, p.y)
}

pub fn fill(r: &Renderer, rect: Rect, radius: f32, color: Color) {
    if color.a <= 0.0 || rect.is_empty() {
        return;
    }
    unsafe {
        if radius > 0.0 {
            r.dc.FillRoundedRectangle(&rounded(rect, radius), r.ink(color));
        } else {
            r.dc.FillRectangle(&rect_f(rect), r.ink(color));
        }
    }
}

pub fn stroke(r: &Renderer, rect: Rect, radius: f32, color: Color, width: f32) {
    if color.a <= 0.0 || rect.is_empty() {
        return;
    }
    unsafe { r.dc.DrawRoundedRectangle(&rounded(rect, radius), r.ink(color), width, None) };
}

pub fn circle(r: &Renderer, center: Point, radius: f32, color: Color) {
    if color.a > 0.0 && radius > 0.0 {
        unsafe { r.dc.FillEllipse(&D2D1_ELLIPSE { point: vec(center), radiusX: radius, radiusY: radius }, r.ink(color)) };
    }
}

pub fn ring(r: &Renderer, center: Point, radius: f32, color: Color, width: f32) {
    if color.a > 0.0 && radius > 0.0 {
        unsafe { r.dc.DrawEllipse(&D2D1_ELLIPSE { point: vec(center), radiusX: radius, radiusY: radius }, r.ink(color), width, None) };
    }
}

pub fn line(r: &Renderer, from: Point, to: Point, color: Color, width: f32) {
    unsafe { r.dc.DrawLine(vec(from), vec(to), r.ink(color), width, &r.round) };
}

/// A fill that goes through `stops`, across (horizontal) or down the rectangle.
pub fn gradient(r: &Renderer, rect: Rect, radius: f32, stops: &[(f32, Color)], across: bool) -> Result<()> {
    if rect.is_empty() {
        return Ok(());
    }
    let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color: d2d(color) }).collect();
    unsafe {
        let collection = r.dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        let end = if across { Vector2::new(rect.right(), rect.y) } else { Vector2::new(rect.x, rect.bottom()) };
        let brush: ID2D1Brush = r
            .dc
            .CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2::new(rect.x, rect.y), endPoint: end }, None, &collection)?
            .cast()?;
        r.dc.FillRoundedRectangle(&rounded(rect, radius), &brush);
    }
    Ok(())
}

/// A symbol fitted into the square `rect`.
pub fn symbol(r: &mut Renderer, which: Symbol, rect: Rect, color: Color, scale: f32) -> Result<()> {
    let unit = rect.w.min(rect.h) / 24.0;
    if unit <= 0.0 || color.a <= 0.0 {
        return Ok(());
    }
    let left = rect.x + (rect.w - 24.0 * unit) / 2.0;
    let top = rect.y + (rect.h - 24.0 * unit) / 2.0;
    // 1.9 units of line; thinner when big so large symbols stay light
    let width = if unit > 2.0 { 1.5 } else { 1.9 };
    let transform = Matrix3x2 { M11: unit * scale, M12: 0.0, M21: 0.0, M22: unit * scale, M31: left * scale, M32: top * scale };
    for (part_index, part) in which.parts().iter().enumerate() {
        let path = r.symbol_path(which, part_index)?;
        unsafe {
            r.dc.SetTransform(&transform);
            match *part {
                Part::Stroke(_) => {
                    if let Some(path) = &path {
                        r.dc.DrawGeometry(path, r.ink(color), width, &r.round);
                    }
                }
                Part::Fill(_) => {
                    if let Some(path) = &path {
                        r.dc.FillGeometry(path, r.ink(color), None);
                    }
                }
                Part::Circle(x, y, radius, filled) => {
                    if filled {
                        circle(r, Point::new(x, y), radius, color);
                    } else {
                        ring(r, Point::new(x, y), radius, color, width);
                    }
                }
                Part::Rect(x, y, w, h, radius, filled) => {
                    if filled {
                        fill(r, Rect::new(x, y, w, h), radius, color);
                    } else {
                        stroke(r, Rect::new(x, y, w, h), radius, color, width);
                    }
                }
            }
            r.dc.SetTransform(&Matrix3x2::scale(scale, scale));
        }
    }
    Ok(())
}

/// Text in `rect`, centred vertically when it is shorter.
pub fn text(r: &mut Renderer, value: &str, style: &TextStyle, rect: Rect, color: Color) {
    let Some(laid) = r.text.layout(value, style, rect.w) else { return };
    let y = rect.y + ((rect.h - laid.size.h) / 2.0).max(0.0);
    unsafe {
        r.dc.DrawTextLayout(Vector2::new(rect.x, y), &laid.layout, r.ink(color), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
    }
}

struct Painter<'a> {
    engine: &'a Engine,
    theme: &'a Theme,
    options: &'a Options,
    /// Glass is drawn by the shader (else glass nodes get a plain fill, or nothing over the desktop).
    shader: bool,
}

impl Painter<'_> {
    fn ink(&self, ink: Ink) -> Color {
        match ink {
            Ink::Primary => self.theme.ink,
            Ink::Dim => self.theme.ink_dim,
            Ink::Faint => self.theme.ink_faint,
            Ink::Accent => self.theme.accent,
            Ink::OnAccent => self.theme.on_accent,
            Ink::Danger => self.theme.danger,
            Ink::Custom(color) => color,
        }
    }

    /// The accent, greyed while the window is not in front (as on macOS).
    fn accent(&self) -> Color {
        if self.theme.active { self.theme.accent } else { self.theme.fill_strong.mix(self.theme.ink, 0.18) }
    }

    fn clipped(&self, r: &mut Renderer, item: &Item, draw: impl FnOnce(&mut Renderer) -> Result<()>) -> Result<()> {
        if item.clip.is_empty() || item.rect.is_empty() {
            return Ok(());
        }
        // room for shadows and focus rings, but never past what scrolls
        let clip = item.clip;
        unsafe { r.dc.PushAxisAlignedClip(&rect_f(clip), D2D1_ANTIALIAS_MODE_ALIASED) };
        let drawn = draw(r);
        unsafe { r.dc.PopAxisAlignedClip() };
        drawn
    }

    fn paint_color(&self, paint: Paint) -> Option<(Color, Color)> {
        let theme = self.theme;
        let one = |c: Color| Some((c, c));
        match paint {
            Paint::None => None,
            Paint::Window => one(theme.window),
            Paint::Sidebar => {
                let veil = self.options.backdrop == Backdrop::Material && !theme.reduce_transparency;
                one(theme.sidebar.alpha(if veil { 0.72 } else { 1.0 }))
            }
            Paint::Card => one(theme.card),
            Paint::Fill => one(theme.fill),
            Paint::FillStrong => one(theme.fill_strong),
            Paint::Selected => one(theme.selected),
            Paint::Accent => one(self.accent()),
            Paint::Danger => one(theme.danger),
            Paint::Solid(color) => one(color),
            Paint::Gradient(top, bottom) => Some((top, bottom)),
        }
    }

    fn background(&self, r: &mut Renderer, item: &Item, visual: &Visual, alpha: f32) -> Result<()> {
        let node = &item.node;
        let rect = item.rect.snap(self.options.scale);
        if node.shadow {
            for step in 1..=5 {
                let spread = step as f32 * 2.0;
                let shadow = Rect::new(rect.x - spread, rect.y - spread + 4.0, rect.w + spread * 2.0, rect.h + spread * 2.0);
                fill(r, shadow, node.radius + spread, self.theme.shadow.fade(0.12 * alpha));
            }
        }
        if node.glass.is_some() && !self.shader && self.options.backdrop != Backdrop::Desktop {
            // no real glass: a capsule that reads like it
            let solid = if self.theme.reduce_transparency { self.theme.menu.alpha(1.0) } else { self.theme.capsule };
            fill(r, rect, node.radius, solid.fade(alpha));
            stroke(r, rect.shrink(0.25), node.radius, self.theme.line.fade(alpha), 0.5);
        }
        if node.glass.is_some() && self.options.backdrop == Backdrop::Desktop && self.theme.reduce_transparency {
            fill(r, rect, node.radius, self.theme.menu.alpha(1.0).fade(alpha));
        }
        if let Some((top, bottom)) = self.paint_color(node.paint) {
            if top == bottom {
                fill(r, rect, node.radius, top.fade(alpha));
            } else {
                gradient(r, rect, node.radius, &[(0.0, top.fade(alpha)), (1.0, bottom.fade(alpha))], false)?;
            }
        }
        if self.engine.is_row(item) && node.paint == Paint::None && self.selected_row(item) {
            fill(r, rect, node.radius.max(6.0), self.theme.selected.fade(alpha));
        } else if node.selected && node.paint == Paint::None && matches!(node.kind, Kind::Pressable | Kind::Button { .. }) {
            fill(r, rect, node.radius, self.theme.selected.fade(alpha));
        }
        if visual.hover && node.interactive() && let Some((hover, _)) = self.paint_color(node.hover) {
            fill(r, rect, node.radius, hover.fade(alpha));
        }
        if node.border {
            stroke(r, rect.shrink(0.25), node.radius, self.theme.line.fade(alpha), 0.5);
        }
        let container = node.glass.is_some() || matches!(node.paint, Paint::Card | Paint::Sidebar);
        if self.theme.show_borders && container && node.radius > 0.0 {
            stroke(r, rect.shrink(0.5), node.radius, self.theme.ink_faint.fade(alpha), 1.0);
        }
        Ok(())
    }

    fn selected_row(&self, item: &Item) -> bool {
        let Some((list, row)) = &item.row else { return false };
        self.engine.layout().item(list).is_some_and(|list| matches!(list.node.kind, Kind::List { selected: Some(at), .. } if at == *row))
    }

    fn item(&self, r: &mut Renderer, item: &Item) -> Result<()> {
        let visual = self.engine.visual(item);
        let node = &item.node;
        let disabled = !node.enabled && node.focusable != Some(false) && !matches!(node.kind, Kind::Flex(_) | Kind::Stack);
        let alpha = item.opacity * if disabled { 0.4 } else { 1.0 };
        self.background(r, item, &visual, alpha)?;
        let rect = item.rect.snap(self.options.scale);
        let theme = self.theme;
        let scale = self.options.scale;
        match &node.kind {
            Kind::Text { text: value, style } => {
                let mut area = item.rect;
                area.w = area.w.max(0.0);
                text(r, value, style, area, self.ink(style.color).fade(alpha));
            }
            Kind::Button { label, symbol: glyph, kind } => {
                let radius = match kind {
                    ButtonKind::Toolbar => rect.h / 2.0,
                    _ => node.radius.max(7.0),
                };
                let (back, ink) = match kind {
                    ButtonKind::Normal => (Some(theme.fill_strong), theme.ink),
                    ButtonKind::Primary => (Some(self.accent()), theme.on_accent),
                    ButtonKind::Destructive => (Some(theme.fill), theme.danger),
                    ButtonKind::Plain | ButtonKind::Toolbar => (None, theme.ink),
                };
                if let Some(back) = back {
                    fill(r, rect, radius, back.fade(alpha));
                }
                if node.enabled && (visual.hover && back.is_none()) {
                    fill(r, rect.shrink(if *kind == ButtonKind::Toolbar { 3.0 } else { 0.0 }), radius, theme.hover.fade(alpha));
                }
                if visual.pressed && node.enabled {
                    fill(r, rect.shrink(if *kind == ButtonKind::Toolbar { 3.0 } else { 0.0 }), radius, theme.fill_strong.fade(alpha));
                }
                let label_w = if label.is_empty() { 0.0 } else { r.text.size(label, &TextStyle::label(), f32::INFINITY).w };
                let glyph_w = glyph.map_or(0.0, |_| if label.is_empty() { 18.0 } else { 16.0 });
                let gap = if glyph.is_some() && !label.is_empty() { 6.0 } else { 0.0 };
                let mut x = rect.x + ((rect.w - label_w - glyph_w - gap) / 2.0).max(0.0);
                if let Some(glyph) = glyph {
                    symbol(r, *glyph, Rect::new(x, rect.center().y - glyph_w / 2.0, glyph_w, glyph_w), ink.fade(alpha), scale)?;
                    x += glyph_w + gap;
                }
                if !label.is_empty() {
                    text(r, label, &TextStyle::label(), Rect::new(x, rect.y, (rect.right() - x).min(label_w + 1.0), rect.h), ink.fade(alpha));
                }
            }
            Kind::Pressable => {
                if visual.pressed && node.enabled {
                    fill(r, rect, node.radius, theme.hover.fade(alpha));
                }
            }
            Kind::Toggle { .. } => {
                let size_w = 38.0;
                let body = Rect::new(rect.right() - size_w, rect.center().y - 11.0, size_w, 22.0);
                let t = visual.animation;
                let off = theme.fill_strong;
                fill(r, body, 11.0, off.mix(self.accent(), t.clamp(0.0, 1.0)).fade(alpha));
                let stretch = if visual.pressed { 3.0 } else { 0.0 };
                let x = body.x + 2.0 + t * (size_w - 22.0 - stretch);
                let knob = Rect::new(x, body.y + 2.0, 18.0 + stretch, 18.0);
                fill(r, knob.offset(0.0, 0.7), 9.0, theme.shadow.fade(alpha));
                fill(r, knob, 9.0, theme.knob.fade(alpha));
            }
            Kind::Slider { value, min, max, track, .. } => {
                let line_rect = slider_track(rect);
                let t = if max > min { ((value - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
                match track {
                    Track::Accent => {
                        fill(r, line_rect, 2.0, theme.fill_strong.fade(alpha));
                        fill(r, Rect::new(line_rect.x, line_rect.y, line_rect.w * t, line_rect.h), 2.0, self.accent().fade(alpha));
                    }
                    Track::Hue => {
                        let bar = Rect::new(line_rect.x - 4.0, rect.center().y - 4.0, line_rect.w + 8.0, 8.0);
                        let colors = [(255, 0, 0), (255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255), (255, 0, 0)];
                        let stops: Vec<(f32, Color)> = colors.iter().enumerate().map(|(i, &(red, g, b))| (i as f32 / 6.0, Color::rgb(red, g, b).fade(alpha))).collect();
                        gradient(r, bar, 4.0, &stops, true)?;
                    }
                    Track::Saturation(color) => {
                        let bar = Rect::new(line_rect.x - 4.0, rect.center().y - 4.0, line_rect.w + 8.0, 8.0);
                        gradient(r, bar, 4.0, &[(0.0, Color::white(alpha)), (1.0, color.fade(alpha))], true)?;
                    }
                }
                let center = Point::new(line_rect.x + line_rect.w * t, rect.center().y);
                if visual.pressed {
                    // while held, the knob becomes a clear lens (macOS 26 and later)
                    let lens = Rect::new(center.x - 15.0, center.y - 11.0, 30.0, 22.0);
                    fill(r, lens, 11.0, Color::white(0.28).fade(alpha));
                    stroke(r, lens, 11.0, Color::white(0.9).fade(alpha), 1.0);
                    stroke(r, lens.shrink(-0.5), 11.5, theme.shadow.fade(alpha), 0.5);
                } else {
                    let knob = Rect::new(center.x - 10.0, center.y - 8.0, 20.0, 16.0);
                    fill(r, knob.offset(0.0, 0.8).shrink(-0.4), 8.4, theme.shadow.fade(alpha));
                    fill(r, knob, 8.0, theme.knob.fade(alpha));
                }
            }
            Kind::Segmented { options, selected } => {
                if !node.flat {
                    fill(r, rect, rect.h / 2.0, theme.fill.fade(alpha));
                }
                let each = (rect.w - 4.0) / options.len().max(1) as f32;
                let pill = Rect::new(rect.x + 2.0 + visual.animation * each, rect.y + 2.0, each, rect.h - 4.0);
                let pill_color = if theme.dark || node.flat { theme.fill_strong } else { theme.knob };
                if !theme.dark && !node.flat {
                    fill(r, pill.offset(0.0, 0.8), pill.h / 2.0, theme.shadow.fade(alpha));
                }
                fill(r, pill, pill.h / 2.0, pill_color.fade(alpha));
                for (index, option) in options.iter().enumerate() {
                    let style = TextStyle::new(13.0, if index == *selected { 600 } else { 500 }).align(crate::node::Align::Center);
                    let slot = Rect::new(rect.x + 2.0 + index as f32 * each, rect.y, each, rect.h);
                    text(r, option, &style, slot, theme.ink.fade(alpha));
                }
            }
            Kind::Popup { options, selected } => {
                if !node.flat || visual.hover {
                    fill(r, rect, rect.h / 2.0, theme.fill_strong.fade(if visual.hover { alpha } else { alpha * 0.8 }));
                }
                let label = options.get(*selected).map_or("", String::as_str);
                text(r, label, &TextStyle::label(), Rect::new(rect.x + 11.0, rect.y, rect.w - 30.0, rect.h), theme.ink.fade(alpha));
                symbol(r, Symbol::ChevronUpDown, Rect::new(rect.right() - 20.0, rect.center().y - 7.0, 14.0, 14.0), theme.ink_dim.fade(alpha), scale)?;
            }
            Kind::Stepper { text: value, min, max, value: now, .. } => {
                let label = Rect::new(rect.x, rect.y, rect.w - 62.0, rect.h);
                text(r, value, &TextStyle::label().align(crate::node::Align::End), label, theme.ink.fade(alpha));
                for (index, (glyph, usable)) in [(Symbol::Minus, now > min), (Symbol::Plus, now < max)].into_iter().enumerate() {
                    let center = Point::new(rect.right() - 41.0 + index as f32 * 28.0, rect.center().y);
                    let lit = visual.hover && visual.part == Some(index) && usable;
                    circle(r, center, 12.0, if lit { theme.fill_strong } else { theme.fill }.fade(alpha));
                    let ink = if usable { theme.ink } else { theme.ink_faint };
                    symbol(r, glyph, Rect::new(center.x - 7.0, center.y - 7.0, 14.0, 14.0), ink.fade(alpha), scale)?;
                }
            }
            Kind::Swatches { colors, selected } => {
                for (index, color) in colors.iter().enumerate() {
                    let center = Point::new(rect.x + 10.0 + index as f32 * 28.0, rect.center().y);
                    circle(r, center, if visual.hover && visual.part == Some(index) { 10.5 } else { 10.0 }, color.fade(alpha));
                    ring(r, center, 10.0, theme.line.fade(alpha), 0.5);
                    if *selected == Some(index) {
                        circle(r, center, 3.6, Color::white(alpha));
                        ring(r, center, 12.6, theme.ink_dim.fade(alpha), 1.4);
                    }
                }
            }
            Kind::Field { placeholder, kind, .. } => self.field(r, item, &visual, placeholder, *kind, alpha)?,
            Kind::Icon { symbol: glyph, size, color, tile } => {
                let square = Rect::new(rect.center().x - size / 2.0, rect.center().y - size / 2.0, *size, *size);
                match tile {
                    Some(tile) => {
                        let radius = size * 0.26;
                        fill(r, square.offset(0.0, 0.6), radius, theme.shadow.fade(alpha));
                        gradient(r, square, radius, &[(0.0, tile.mix(Color::white(1.0), 0.28).fade(alpha)), (1.0, tile.fade(alpha))], false)?;
                        symbol(r, *glyph, square.shrink(size * 0.17), self.ink(*color).fade(alpha), scale)?;
                    }
                    None => symbol(r, *glyph, square, self.ink(*color).fade(alpha), scale)?,
                }
            }
            Kind::Image { key, size } => {
                let box_rect = if *size > 0.0 {
                    Rect::new(rect.center().x - size / 2.0, rect.center().y - size / 2.0, *size, *size).snap(scale)
                } else {
                    rect.snap(scale)
                };
                match r.image(key) {
                    Some(bitmap) => {
                        let bmp = unsafe { bitmap.GetSize() };
                        let drawn = if bmp.width > 0.0 && bmp.height > 0.0 && box_rect.w > 0.0 && box_rect.h > 0.0 {
                            let s = (box_rect.w / bmp.width).min(box_rect.h / bmp.height);
                            let (w, h) = (bmp.width * s, bmp.height * s);
                            Rect::new(box_rect.center().x - w / 2.0, box_rect.center().y - h / 2.0, w, h).snap(scale)
                        } else {
                            box_rect
                        };
                        unsafe {
                            r.dc.DrawBitmap(&bitmap, Some(&rect_f(drawn)), alpha, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        }
                    }
                    None if *size > 0.0 => fill(r, box_rect, size * 0.22, theme.fill.fade(alpha)),
                    None => {}
                }
            }
            Kind::Divider => {
                let thin = if rect.w <= 1.5 { Rect::new(rect.x, rect.y, 0.75, rect.h) } else { Rect::new(rect.x, rect.y, rect.w, 0.75) };
                fill(r, thin, 0.0, theme.line.fade(alpha));
            }
            Kind::TrafficLights => {
                let colors = [Color::rgb(255, 95, 87), Color::rgb(254, 188, 46), Color::rgb(40, 200, 64)];
                let over = visual.hover;
                for (index, color) in colors.into_iter().enumerate() {
                    let center = Point::new(rect.x + 6.0 + index as f32 * 20.0, rect.center().y);
                    let color = if self.theme.active || over { color } else { theme.fill_strong };
                    circle(r, center, 6.0, color);
                    ring(r, center, 5.75, Color::black(0.12), 0.5);
                    if over {
                        let glyph = [Symbol::Close, Symbol::Minus, Symbol::Plus][index];
                        symbol(r, glyph, Rect::new(center.x - 4.5, center.y - 4.5, 9.0, 9.0), Color::black(0.62), scale)?;
                    }
                }
            }
            Kind::Progress { fraction } => {
                fill(r, rect, rect.h / 2.0, theme.fill_strong.fade(alpha));
                let part = Rect::new(rect.x, rect.y, rect.w * fraction.clamp(0.0, 1.0), rect.h);
                fill(r, part, rect.h / 2.0, self.accent().fade(alpha));
            }
            Kind::Drawing(parts) => {
                let at = |p: (f32, f32)| Point::new(rect.x + p.0 * rect.w, rect.y + p.1 * rect.h);
                for part in parts {
                    match *part {
                        Draw::Line { from, to, width, color } => line(r, at(from), at(to), self.ink(color).fade(alpha), width),
                        Draw::Circle { center, radius, color, width } => match width {
                            Some(width) => ring(r, at(center), radius * rect.w, self.ink(color).fade(alpha), width),
                            None => circle(r, at(center), radius * rect.w, self.ink(color).fade(alpha)),
                        },
                    }
                }
            }
            Kind::Flex(_) | Kind::Stack | Kind::Grid { .. } | Kind::Scroll | Kind::ScrollX | Kind::List { .. } | Kind::Spacer => {}
        }
        Ok(())
    }

    fn field(&self, r: &mut Renderer, item: &Item, visual: &Visual, placeholder: &str, kind: FieldKind, alpha: f32) -> Result<()> {
        let theme = self.theme;
        let scale = self.options.scale;
        let rect = item.rect.snap(scale);
        let radius = match kind {
            FieldKind::Search => rect.h / 2.0,
            _ => 8.0,
        };
        if !matches!(kind, FieldKind::Bare(_)) && !item.node.flat {
            fill(r, rect, radius, theme.fill.fade(alpha));
            stroke(r, rect.shrink(0.25), radius, theme.line.fade(alpha), 0.5);
        }
        let area = field_text_area(rect, kind);
        let style = field_style(kind);
        let Some((editor, scroll)) = self.engine.editor(&item.id) else { return Ok(()) };
        let shown = editor.shown();
        if kind == FieldKind::Search {
            symbol(r, Symbol::Search, Rect::new(rect.x + 10.0, rect.center().y - 7.0, 14.0, 14.0), theme.ink_dim.fade(alpha), scale)?;
            if !shown.text.is_empty() {
                let center = Point::new(rect.right() - 13.0, rect.center().y);
                circle(r, center, 7.0, theme.fill_strong.fade(alpha));
                symbol(r, Symbol::Close, Rect::new(center.x - 4.0, center.y - 4.0, 8.0, 8.0), theme.ink.fade(alpha), scale)?;
            }
        }
        let multiline = kind == FieldKind::Area;
        let width = if multiline { area.w } else { f32::INFINITY };
        let line_height = r.text.size("Ag", &style, f32::INFINITY).h;
        let origin = if multiline {
            Point::new(area.x, area.y - scroll)
        } else {
            Point::new(area.x - scroll, area.y + (area.h - line_height) / 2.0)
        };
        unsafe { r.dc.PushAxisAlignedClip(&rect_f(area.inset(crate::geometry::Insets::xy(-1.0, -2.0))), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        if shown.text.is_empty() {
            let hint = Rect::new(area.x, if multiline { area.y } else { area.y + (area.h - line_height) / 2.0 }, area.w, line_height);
            text(r, placeholder, &TextStyle { color: Ink::Dim, wrap: false, lines: 1, ..style }, hint, theme.ink_dim.fade(alpha));
        }
        if visual.focused && !shown.selection.is_empty() {
            let color = if theme.active { theme.accent.alpha(0.35) } else { theme.fill_strong };
            for piece in r.text.ranges(&shown.text, &style, width, shown.selection.clone()) {
                fill(r, piece.offset(origin.x, origin.y), 2.0, color.fade(alpha));
            }
        }
        if !shown.text.is_empty()
            && let Some(laid) = r.text.layout(&shown.text, &style, width)
        {
            unsafe {
                r.dc.DrawTextLayout(vec(origin), &laid.layout, r.ink(theme.ink.fade(alpha)), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
        }
        if !shown.composing.is_empty() {
            for piece in r.text.ranges(&shown.text, &style, width, shown.composing.clone()) {
                let y = origin.y + piece.bottom() - 1.0;
                line(r, Point::new(origin.x + piece.x, y), Point::new(origin.x + piece.right(), y), theme.ink.fade(alpha), 1.0);
            }
        }
        if visual.focused && theme.active && shown.selection.is_empty() {
            let caret = r.text.caret(&shown.text, &style, width, shown.caret);
            let x = crate::geometry::snap(origin.x + caret.x, scale);
            fill(r, Rect::new(x, origin.y + caret.y + 1.0, 1.5, (caret.h - 2.0).max(1.0)), 0.0, theme.accent.fade(alpha));
        }
        unsafe { r.dc.PopAxisAlignedClip() };
        Ok(())
    }

    fn thumb(&self, r: &mut Renderer, item: &Item) {
        let visual = self.engine.visual(item);
        let wide = if visual.hover || visual.pressed { 7.0 } else { 5.0 };
        if item.is_horizontal() {
            let Some(thumb) = thumb_x(item) else { return };
            let bar = Rect::new(thumb.x + 2.0, thumb.bottom() - wide - 1.0, (thumb.w - 4.0).max(8.0), wide);
            fill(r, bar, wide / 2.0, self.theme.ink_faint.fade(item.opacity));
            return;
        }
        let Some(thumb) = thumb(item) else { return };
        let bar = Rect::new(thumb.right() - wide - 1.0, thumb.y + 2.0, wide, thumb.h - 4.0);
        fill(r, bar, wide / 2.0, self.theme.ink_faint.fade(item.opacity));
    }

    fn ring(&self, r: &mut Renderer, item: &Item) {
        let rect = item.rect.snap(self.options.scale);
        let radius = match &item.node.kind {
            Kind::Button { kind: ButtonKind::Toolbar, .. } | Kind::Segmented { .. } | Kind::Popup { .. } => rect.h / 2.0,
            Kind::Toggle { .. } => 11.0,
            Kind::Field { kind: FieldKind::Search, .. } => rect.h / 2.0,
            Kind::Field { kind: FieldKind::Bare(_), .. } => return,
            _ => item.node.radius.max(7.0),
        };
        stroke(r, rect.shrink(-1.5), radius + 1.5, self.theme.accent.alpha(0.6), 3.0);
    }
}
