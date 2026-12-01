//! What an app is to the engine: it builds its view from its state and hears what the user did.

use std::any::Any;

use crate::{geometry::Size, i18n::Lang, node::Node, theme::Theme};

/// Something the user did, or the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Click { id: String },
    Toggle { id: String, on: bool },
    /// A slider or stepper (sent while it is dragged).
    Value { id: String, value: f32 },
    /// A segmented control, pop-up menu or swatches.
    Select { id: String, index: usize },
    Text { id: String, text: String },
    /// Enter in a one-line field.
    Submit { id: String },
    /// A list row: `clicks` 0 for the keyboard moving the selection, 1 a click, 2 a double click or Enter.
    Row { list: String, index: usize, clicks: u32 },
    /// The context menu was asked for on a node (right click or the menu key).
    Menu { id: String, row: Option<usize>, x: f32, y: f32 },
    /// A key nothing else used.
    Key { key: Key, mods: Mods },
    /// A click on nothing (a panel dismisses itself).
    Outside,
    /// The pointer came onto a node that asks to be told ([`crate::Node::tells_hover`]).
    Hover { id: String },
    /// A draggable node was dragged: how far from where it was pressed.
    Drag { id: String, dx: f32, dy: f32 },
    /// A drag ended.
    Released { id: String },
    /// The window came to the front, or left it.
    Active(bool),
    /// The close button, Alt+F4 or Ctrl+W: the app answers with [`Cx::close`] or keeps its window.
    CloseRequested,
    /// The window is about to appear (the first time and after being hidden): refresh what may be old.
    Shown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    Enter,
    Escape,
    Space,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    /// A letter or digit, upper case.
    Char(char),
    Function(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
    pub const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
    pub const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };
    pub const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };
}

/// What an app asks the window to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Close,
    Minimize,
    ToggleMaximize,
    Hide,
    Focus(String),
    /// Bring row `index` of a list into view.
    Reveal { list: String, index: usize },
    ScrollTop(String),
    /// Scroll what holds a node until it shows.
    Show(String),
    /// The window's size in DIP (panels that fit their content).
    Resize(Size),
    Title(String),
    Quit,
}

/// Given to [`App::event`] and [`App::message`].
#[derive(Default)]
pub struct Cx {
    pub requests: Vec<Request>,
    /// Which node has the keyboard.
    pub focused: Option<String>,
    pub size: Size,
}

impl Cx {
    pub fn request(&mut self, request: Request) {
        self.requests.push(request);
    }
    pub fn close(&mut self) {
        self.request(Request::Close);
    }
    pub fn hide(&mut self) {
        self.request(Request::Hide);
    }
    pub fn focus(&mut self, id: impl Into<String>) {
        self.request(Request::Focus(id.into()));
    }
    pub fn reveal(&mut self, list: impl Into<String>, index: usize) {
        self.request(Request::Reveal { list: list.into(), index });
    }
    pub fn scroll_top(&mut self, id: impl Into<String>) {
        self.request(Request::ScrollTop(id.into()));
    }
    pub fn show(&mut self, id: impl Into<String>) {
        self.request(Request::Show(id.into()));
    }
}

/// What the view is built for.
pub struct ViewCx<'a> {
    pub size: Size,
    pub theme: &'a Theme,
    pub lang: Lang,
    pub focused: Option<&'a str>,
    /// How far the node `id` is scrolled (0 when it is not a scroller).
    pub scroll: &'a dyn Fn(&str) -> f32,
}

impl ViewCx<'_> {
    /// A text in the window's language.
    pub fn t<'t>(&self, english: &'t str) -> &'t str {
        self.lang.text(english)
    }

    /// How much room there is, by width (PLAN.md section 7).
    pub fn breakpoint(&self) -> Breakpoint {
        Breakpoint::of(self.size.w)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Breakpoint {
    /// Under 600: one area at a time.
    Narrow,
    /// 600 to 999: a compact sidebar and the content.
    Compact,
    /// 1000 to 1599.
    Regular,
    /// 1600 and more.
    Wide,
}

impl Breakpoint {
    pub fn of(width: f32) -> Self {
        match width {
            w if w < 600.0 => Breakpoint::Narrow,
            w if w < 1000.0 => Breakpoint::Compact,
            w if w < 1600.0 => Breakpoint::Regular,
            _ => Breakpoint::Wide,
        }
    }
}

/// Pixels for [`crate::node::Kind::Image`]: premultiplied BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub trait App {
    /// The whole window.
    fn view(&mut self, cx: &ViewCx) -> Node;

    /// Row `index` of the list `list`, built only while it is visible.
    fn row(&mut self, _list: &str, _index: usize, _cx: &ViewCx) -> Node {
        Node::stack()
    }

    fn event(&mut self, _event: Event, _cx: &mut Cx) {}

    /// A message another thread posted to the window (results of background work, settings changes).
    fn message(&mut self, _message: Box<dyn Any + Send>, _cx: &mut Cx) {}

    /// The pixels for an image key; asked again until it gives them (they may be loaded in the background).
    fn image(&mut self, _key: &str) -> Option<Pixels> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_choose_the_layout() {
        let at = Breakpoint::of;
        assert_eq!((at(599.9), at(600.0), at(999.0), at(1000.0), at(1600.0)), (Breakpoint::Narrow, Breakpoint::Compact, Breakpoint::Compact, Breakpoint::Regular, Breakpoint::Wide));
    }
}
