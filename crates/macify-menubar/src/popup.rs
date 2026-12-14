use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ROUNDED_RECT},
            DirectWrite::IDWriteTextLayout,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{
                EnableWindow, GetCapture, ReleaseCapture, SetCapture, TME_LEAVE,
                TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_DOWN, VK_END, VK_ESCAPE,
                VK_HOME, VK_RETURN, VK_SPACE, VK_UP,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};
use windows_numerics::Vector2;

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, ICON_FONT, Lens, TEXT_FONT, color, rect, live_change, sift},
    look,
};
use macify_winshell::shell::{self, Entry, Menu, Reply};

// The context menu of the Tahoe design files ("Light/Dark Context", large size): 244 pt wide, radius 12
// (continuous corners), 5 pt padding, 24 pt rows, an 11 pt separator cell with a 1 pt line inset 10.67 pt,
// text 12.5 pt from the edge, shortcuts 14.5 pt from the right, the hovered row a capsule of #0069F9.
const ROW: f32 = 24.0;
const RULE: f32 = 11.0;
const PAD: f32 = 5.0;
const INDENT: f32 = 7.5;
const RULE_INSET: f32 = 10.67;
const KEYS_INSET: f32 = 14.5;
const MIN_WIDTH: f32 = 244.0;
const GUTTER: f32 = 19.0;
const RADIUS: f32 = 12.0;
const MARGIN: f32 = 32.0;
const ACCENT: [f32; 3] = [0.0, 0.412, 0.976];
const BACKDROP_TIMER: usize = 6;

type Text = (IDWriteTextLayout, Vector2);

enum Heading<'a> {
    Title(&'a str),
    Section(&'a str),
    None,
}

/// A status menu's title or section heading (`Entry::title`, `Entry::section`), without its mark.
fn heading(label: &str) -> Heading<'_> {
    if let Some(text) = label.strip_prefix(shell::TITLE) {
        Heading::Title(text)
    } else if let Some(text) = label.strip_prefix(shell::SECTION) {
        Heading::Section(text)
    } else {
        Heading::None
    }
}

struct Row {
    top: f32,
    height: f32,
    label: Option<Text>,
    keys: Option<Text>,
}

/// Scroll just enough to show the selected row, including the menu's outer padding.
fn reveal_row(scroll: f32, height: f32, row: &Row, pad: f32) -> f32 {
    scroll.min(row.top - pad).max(row.top + row.height + pad - height)
}

// Exact integration of a damped spring keeps the response consistent across
// frame rates. This is our tuning, not a recovered Apple animation curve.
struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
}

impl Spring {
    fn new() -> Self {
        Self { value: 0.0, velocity: 0.0, target: 1.0 }
    }

    fn settle(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    fn moving(&self) -> bool {
        (self.value - self.target).abs() > 0.001 || self.velocity.abs() > 0.02
    }

    fn advance(&mut self, dt: f32) -> bool {
        if !self.moving() {
            self.settle();
            return false;
        }
        let dt = dt.clamp(0.0, 0.25);
        let (omega, damping): (f32, f32) = if self.target > 0.5 { (27.0, 0.76) } else { (34.0, 0.90) };
        let frequency = omega * (1.0 - damping * damping).sqrt();
        let decay = (-damping * omega * dt).exp();
        let (sine, cosine) = (frequency * dt).sin_cos();
        let offset = self.value - self.target;
        let velocity = self.velocity;
        self.value = self.target + decay *
            (offset * cosine + (velocity + damping * omega * offset) / frequency * sine);
        self.velocity = decay *
            (velocity * cosine - (damping * omega * velocity + omega * omega * offset) / frequency * sine);
        if !self.moving() {
            self.settle();
        }
        self.moving()
    }
}

#[derive(Default)]
struct PointerLatch {
    button: Option<u32>,
}

impl PointerLatch {
    fn press(&mut self, button: u32) {
        self.button = Some(button);
    }

    fn release(&mut self, button: u32) -> bool {
        if self.button == Some(button) {
            self.button = None;
            true
        } else {
            false
        }
    }

    fn clear(&mut self) {
        self.button = None;
    }
}

pub struct Popup {
    pub hwnd: HWND,
    pub area: RECT,
    pub front: HWND,
    canvas: Canvas,
    lens: Lens,
    entries: Vec<Entry>,
    rows: Vec<Row>,
    tick: Text,
    panel: (f32, f32, f32, f32),
    scroll: f32,
    max_scroll: f32,
    gutter: f32,
    hot: Option<usize>,
    tracking: bool,
    dpi: f32,
    dark: bool,
    stale: bool,
    /// When this surface last drew its glass (see `live_change`).
    drawn_at: std::time::Instant,
    motion: Spring,
    origin: Vector2,
    above: bool,
    closing: bool,
    reduced_motion: bool,
    presentation_dirty: bool,
    pointer: PointerLatch,
    probe_armed: bool,
    probe_due: bool,
}

impl Popup {
    pub fn new(gfx: &Gfx, menu: Menu, front: HWND) -> Result<Self> {
        let display = macify_glass::monitors::at(menu.at);
        let s = display.scale();
        let gutter = if menu.entries.iter().any(|entry| entry.checked) { GUTTER * s } else { 0.0 };
        let mut rows = Vec::new();
        let (mut wide, mut tall) = (MIN_WIDTH * s, PAD * s);
        for entry in &menu.entries {
            let (text, weight, size) = match heading(&entry.label) {
                Heading::Title(text) => (text, 700, 13.0),
                Heading::Section(text) => (text, 600, 11.0),
                Heading::None => (entry.label.as_str(), 500, 13.0),
            };
            let mut parts = text.split('\t');
            let label = match parts.next() {
                Some(text) if !text.is_empty() => Some(gfx.layout(text, TEXT_FONT, weight, size * s)?),
                _ => None,
            };
            let keys = match parts.next() {
                Some(text) => Some(gfx.layout(text, TEXT_FONT, 400, 13.0 * s)?),
                None => None,
            };
            let height = if label.is_some() { ROW } else { RULE } * s;
            let room = label.as_ref().map_or(0.0, |(_, extent)| extent.X)
                + keys.as_ref().map_or(0.0, |(_, extent)| extent.X + 34.0 * s);
            wide = wide.max(room + gutter + (PAD + INDENT + KEYS_INSET) * s);
            rows.push(Row { top: tall, height, label, keys });
            tall += height;
        }
        // A long app menu on a smaller or higher-DPI display needs a scrolling viewport.
        let wide = wide.ceil().min((display.width() - 8).max(1) as f32);
        let full = (tall + PAD * s).ceil();
        let available = if menu.above { menu.at.y - display.rect.top } else { display.rect.bottom - menu.at.y };
        let tall = full.min((available - 4).max(1) as f32);

        unsafe {
            let at = if menu.above {
                POINT { x: menu.at.x - wide as i32 / 2, y: menu.at.y - tall as i32 }
            } else {
                menu.at
            };
            let (pos, area) = crate::panel_bounds(display.rect, at, wide as i32, tall as i32, (MARGIN * s) as i32);

            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                macify_winshell::msg::CLASS,
                w!("Tahoe Menu"),
                WS_POPUP,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Menu);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            let canvas = gfx.canvas(hwnd, (area.right - area.left) as u32, (area.bottom - area.top) as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            let panel = ((pos.x - area.left) as f32, (pos.y - area.top) as f32, wide, tall);
            let origin = Vector2::new(
                ((menu.at.x - area.left) as f32).clamp(panel.0, panel.0 + wide),
                panel.1 + if menu.above { tall } else { 0.0 },
            );
            // Start invisible before showing the HWND, avoiding a one-frame flash.
            canvas.set_presentation(gfx, 0.92, Vector2::new(0.0, 0.0), origin, 0.0)?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            Ok(Self {
                hwnd,
                area,
                front,
                canvas,
                lens,
                entries: menu.entries,
                rows,
                tick: gfx.layout("\u{E73E}", ICON_FONT, 400, 11.0 * s)?,
                panel,
                scroll: 0.0,
                max_scroll: full - tall,
                gutter,
                hot: None,
                tracking: false,
                dpi: s,
                dark: look::current().dark,
                stale: true,
                drawn_at: std::time::Instant::now(),
                motion: Spring::new(),
                origin,
                above: menu.above,
                closing: false,
                reduced_motion: false,
                presentation_dirty: true,
                pointer: PointerLatch::default(),
                probe_armed: false,
                probe_due: false,
            })
        }
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        match sift(dirty, own, self.area) {
            (true, _) => self.stale = true,
            (false, true) if live_change(false, true, self.drawn_at) => self.stale = true,
            (false, true) if !self.probe_armed && !self.closing => {
                // Don't reset a pending deadline on every capture frame.
                // A real background change can be wholly inside this menu.
                self.probe_armed = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None) } != 0;
            }
            _ => {}
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
        if reduced_motion {
            self.motion.settle();
        }
        self.presentation_dirty = true;
    }

    pub fn dismiss(&mut self, reduced_motion: bool) {
        self.closing = true;
        self.pointer.clear();
        self.motion.target = 0.0;
        self.set_reduced_motion(reduced_motion);
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            // Closing popups are visual only and must not accept a second action.
            let _ = EnableWindow(self.hwnd, false);
        }
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    pub fn finished(&self) -> bool {
        self.closing && !self.motion.moving()
    }

    fn presentation(&self) -> (f32, Vector2, f32) {
        let progress = self.motion.value;
        let scale = (0.92 + 0.08 * progress).max(0.01);
        let offset = Vector2::new(0.0, (1.0 - progress) * 4.0 * self.dpi * if self.above { 1.0 } else { -1.0 });
        let opacity = (progress / 0.75).clamp(0.0, 1.0);
        (scale, offset, opacity)
    }

    fn local_point(&self, x: f32, y: f32) -> (f32, f32) {
        let (scale, offset, _) = self.presentation();
        (
            self.origin.X + (x - self.origin.X - offset.X) / scale,
            self.origin.Y + (y - self.origin.Y - offset.Y) / scale,
        )
    }

    fn inside(&self, x: f32, y: f32) -> bool {
        let (left, top, wide, tall) = self.panel;
        x >= left && x < left + wide && y >= top && y < top + tall
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        if self.probe_due {
            self.probe_due = false;
            let (left, top, width, height) = self.panel;
            let focus = RECT { left: left as i32, top: top as i32,
                right: (left + width) as i32, bottom: (top + height) as i32 };
            match self.lens.changed(gfx, capture, self.area, focus)? {
                Some(changed) => { self.stale |= changed; self.probe_armed = false; }
                None => { unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None); } }
            }
        }
        let was_moving = self.motion.moving();
        let moving = if self.reduced_motion {
            self.motion.settle();
            false
        } else {
            self.motion.advance(dt)
        };
        if was_moving || self.presentation_dirty {
            let (scale, offset, opacity) = self.presentation();
            self.canvas.set_presentation(gfx, scale, offset, self.origin, opacity)?;
            self.presentation_dirty = false;
        }
        if !self.stale {
            return Ok(moving);
        }
        self.stale = false;
        let s = self.dpi;
        let (left, top, wide, tall) = self.panel;
        let look = look::current();
        self.dark = look.dark;
        // Text menus need a diffuse backdrop, and their text colour follows the appearance, so
        // the glass does not adapt to the content behind it.
        let scene = Scene::new([self.canvas.width as f32, self.canvas.height as f32], s, look).with(
            Shape::rounded([left + wide / 2.0, top + tall / 2.0], [wide / 2.0, tall / 2.0], RADIUS * s)
                .frost(0.6)
                .adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        self.drawn_at = std::time::Instant::now();
        let tone = if self.dark { 1.0 } else { 0.0 };
        self.canvas.paint(gfx, |dc| unsafe {
            dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: rect(left, top, left + wide, top + tall),
                    radiusX: RADIUS * s, radiusY: RADIUS * s,
                },
                // the design files' panel: #D9D9D9 (luminosity 55 % + 40 %) light, #404040 at 80 % with a
                // 20 % white overlay dark
                gfx.ink(if self.dark { color(0.25, 0.25, 0.25, 0.62) }
                    else { color(0.851, 0.851, 0.851, 0.4) }),
            );
            let pad = PAD * s;
            dc.PushAxisAlignedClip(&rect(left + pad, top + pad, left + wide - pad, top + tall - pad), D2D1_ANTIALIAS_MODE_ALIASED);
            for (index, (row, entry)) in self.rows.iter().zip(&self.entries).enumerate() {
                let above = top + row.top - self.scroll;
                let below = above + row.height;
                if below <= top || above >= top + tall {
                    continue;
                }
                let Some((label, extent)) = &row.label else {
                    // the separator: #E6E6E6 plus-darker (black 10 %) light, #141414 plus-lighter (white 8 %) dark
                    let middle = (above + below) / 2.0;
                    dc.FillRectangle(
                        &rect(left + RULE_INSET * s, middle - 0.5 * s, left + wide - RULE_INSET * s, middle + 0.5 * s),
                        gfx.ink(color(tone, tone, tone, if self.dark { 0.08 } else { 0.1 })),
                    );
                    continue;
                };
                let lit = self.hot == Some(index);
                if lit {
                    dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect(left + PAD * s, above, left + wide - PAD * s, below),
                            radiusX: (below - above) / 2.0,
                            radiusY: (below - above) / 2.0,
                        },
                        gfx.ink(color(ACCENT[0], ACCENT[1], ACCENT[2], 1.0)),
                    );
                }
                let shade = if lit { 1.0 } else { tone };
                // text: #F5F5F5 dark, black at 85 % light; disabled rows a quarter
                let full = if self.dark { 0.96 } else { 0.85 };
                let strength = match heading(&entry.label) {
                    Heading::Title(_) => full,
                    Heading::Section(_) => 0.5,
                    Heading::None if entry.action.is_none() => 0.25,
                    Heading::None => full,
                };
                let start = left + (PAD + INDENT) * s;
                if entry.checked {
                    let at = Vector2::new(start, (above + below - self.tick.1.Y) / 2.0);
                    dc.DrawTextLayout(at, &self.tick.0, gfx.ink(color(shade, shade, shade, strength)), D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                dc.DrawTextLayout(
                    Vector2::new(start + self.gutter, (above + below - extent.Y) / 2.0),
                    label,
                    gfx.ink(color(shade, shade, shade, strength)),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                if let Some((keys, extent)) = &row.keys {
                    dc.DrawTextLayout(
                        Vector2::new(left + wide - KEYS_INSET * s - extent.X, (above + below - extent.Y) / 2.0),
                        keys,
                        // #404040 plus-lighter in the design files: a quarter of the text colour
                        gfx.ink(color(shade, shade, shade, if lit { 0.75 } else { 0.25 })),
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
            dc.PopAxisAlignedClip();
            Ok(())
        })?;
        self.canvas.present(0)?;
        Ok(moving)
    }

    fn live(&self, index: usize) -> bool {
        self.rows[index].label.is_some() && self.entries[index].action.is_some()
    }

    fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        let (_, top, _, tall) = self.panel;
        if !self.inside(x, y) || y < top + PAD * self.dpi || y >= top + tall - PAD * self.dpi {
            return None;
        }
        let y = y + self.scroll;
        (0..self.rows.len()).find(|&index| {
            let row = &self.rows[index];
            self.live(index) && y >= top + row.top && y < top + row.top + row.height
        })
    }

    fn reveal_selection(&mut self) {
        if let Some(row) = self.hot.and_then(|index| self.rows.get(index)) {
            self.scroll = reveal_row(self.scroll, self.panel.3, row, PAD * self.dpi).clamp(0.0, self.max_scroll);
        }
    }

    fn step(&mut self, forward: bool) {
        let count = self.rows.len();
        if count == 0 {
            return;
        }
        let mut index = self.hot.unwrap_or(if forward { count - 1 } else { 0 });
        for _ in 0..count {
            index = if forward { (index + 1) % count } else { (index + count - 1) % count };
            if self.live(index) {
                self.hot = Some(index);
                self.reveal_selection();
                self.stale = true;
                return;
            }
        }
    }

    pub fn message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<Reply> {
        if self.closing {
            return Ok(match msg {
                WM_NCHITTEST => Reply::Done(HTTRANSPARENT as isize),
                WM_ACTIVATE | WM_CLOSE | WM_CANCELMODE | WM_MOUSEMOVE | WM_MOUSELEAVE |
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP |
                WM_KEYDOWN | WM_CAPTURECHANGED => Reply::Done(0),
                _ => Reply::Pass,
            });
        }
        let raw_x = (lparam.0 & 0xFFFF) as i16 as f32;
        let raw_y = (lparam.0 >> 16 & 0xFFFF) as i16 as f32;
        let (x, y) = if matches!(msg, WM_NCHITTEST | WM_MOUSEWHEEL) {
            self.local_point(raw_x - self.area.left as f32, raw_y - self.area.top as f32)
        } else {
            self.local_point(raw_x, raw_y)
        };
        let chosen = |index: Option<usize>| index.and_then(|index| self.entries[index].action.clone());
        Ok(match msg {
            WM_TIMER if wparam.0 == BACKDROP_TIMER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), BACKDROP_TIMER) };
                self.probe_due = true;
                Reply::Done(0)
            }
            WM_NCHITTEST => {
                // Transparent shadow margins must not cover the originating
                // menu-bar button or intercept adjacent-menu hover switching.
                Reply::Done(if self.inside(x, y) { HTCLIENT as isize } else { HTTRANSPARENT as isize })
            }
            WM_MOUSEWHEEL if self.max_scroll > 0.0 && !self.closing => {
                let delta = (wparam.0 >> 16) as i16 as f32 / 120.0;
                self.scroll = (self.scroll - delta * ROW * 3.0 * self.dpi).clamp(0.0, self.max_scroll);
                self.hot = self.row_at(x, y);
                self.stale = true;
                Reply::Done(0)
            }
            WM_ACTIVATE if wparam.0 & 0xFFFF == WA_INACTIVE as usize => Reply::Dismiss(false),
            WM_CANCELMODE | WM_CLOSE => Reply::Dismiss(true),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut track)? };
                }
                let hot = self.row_at(x, y);
                self.stale |= hot != self.hot;
                self.hot = hot;
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.stale |= self.hot.is_some();
                self.hot = None;
                Reply::Done(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                if !self.inside(x, y) {
                    return Ok(Reply::Dismiss(true));
                }
                self.pointer.press(if msg == WM_LBUTTONDOWN { 0 } else { 1 });
                self.hot = self.row_at(x, y);
                self.stale = true;
                unsafe { SetCapture(self.hwnd) };
                Reply::Done(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                // The mouse release from opening a menu belongs to the bar/dock.
                // Only a new press received by this popup can activate a row.
                if !self.pointer.release(if msg == WM_LBUTTONUP { 0 } else { 1 }) {
                    return Ok(Reply::Done(0));
                }
                unsafe {
                    if GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                match chosen(self.row_at(x, y)) {
                    Some(action) => Reply::Act(action),
                    None if self.inside(x, y) => Reply::Done(0),
                    None => Reply::Dismiss(true),
                }
            }
            WM_CAPTURECHANGED => {
                self.pointer.clear();
                Reply::Done(0)
            }
            WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
                VK_ESCAPE => Reply::Dismiss(true),
                VK_RETURN | VK_SPACE => chosen(self.hot).map_or(Reply::Done(0), Reply::Act),
                key @ (VK_DOWN | VK_UP) => {
                    self.step(key == VK_DOWN);
                    Reply::Done(0)
                }
                key @ (VK_HOME | VK_END) => {
                    self.hot = if key == VK_HOME {
                        (0..self.rows.len()).find(|&index| self.live(index))
                    } else {
                        (0..self.rows.len()).rev().find(|&index| self.live(index))
                    };
                    self.reveal_selection();
                    self.stale = true;
                    Reply::Done(0)
                }
                _ => Reply::Done(0),
            },
            _ => Reply::Pass,
        })
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PointerLatch, Spring};

    #[test]
    fn keyboard_navigation_reveals_rows_on_a_short_display() {
        let offset = |scroll, top| {
            let row = super::Row { top, height: 36.0, label: None, keys: None };
            super::reveal_row(scroll, 360.0, &row, 7.5)
        };
        assert_eq!(offset(0.0, 727.5), 411.0);
        assert_eq!(offset(411.0, 500.0), 411.0);
        assert_eq!(offset(411.0, 7.5), 0.0);
    }

    #[test]
    fn delayed_frame_keeps_the_same_animation_wall_time() {
        let mut delayed = Spring::new();
        let mut regular = Spring::new();
        delayed.advance(0.2);
        for _ in 0..12 { regular.advance(1.0 / 60.0); }
        assert!((delayed.value - regular.value).abs() < 0.0001);
        assert!((delayed.velocity - regular.velocity).abs() < 0.001);
    }

    #[test]
    fn opening_release_does_not_select_or_dismiss() {
        let mut latch = PointerLatch::default();
        assert!(!latch.release(0));
        assert!(!latch.release(1));
        latch.press(0);
        assert!(!latch.release(1));
        assert!(latch.release(0));
        assert!(!latch.release(0));
    }

    #[test]
    fn lost_capture_cancels_a_pending_click() {
        let mut latch = PointerLatch::default();
        latch.press(0);
        latch.clear();
        assert!(!latch.release(0));
    }

    #[test]
    fn spring_is_consistent_across_frame_rates() {
        let mut slow = Spring::new();
        let mut fast = Spring::new();
        for _ in 0..6 { slow.advance(1.0 / 30.0); }
        for _ in 0..48 { fast.advance(1.0 / 240.0); }
        assert!((slow.value - fast.value).abs() < 0.0001);
        assert!((slow.velocity - fast.velocity).abs() < 0.001);
        assert!(slow.value.is_finite() && slow.velocity.is_finite());
    }

    #[test]
    fn spring_opens_and_closes_to_rest() {
        let mut spring = Spring::new();
        let mut peak: f32 = 0.0;
        for _ in 0..120 {
            spring.advance(1.0 / 120.0);
            peak = peak.max(spring.value);
        }
        assert!(!spring.moving());
        assert_eq!(spring.value, 1.0);
        assert!(peak > 1.0 && peak < 1.05);
        spring.target = 0.0;
        for _ in 0..120 { spring.advance(1.0 / 120.0); }
        assert!(!spring.moving());
        assert_eq!(spring.value, 0.0);
    }
}
