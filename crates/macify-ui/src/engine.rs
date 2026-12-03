//! The engine of one window: builds the app's view, places it, keeps what lives between builds (scroll offsets,
//! carets, animations, focus) and turns input into events. It knows nothing of Win32, so all of it is tested.

use std::{any::Any, collections::HashMap, path::PathBuf};

use crate::{
    app::{App, Cx, Event, Key, MenuItem, Mods, Request, ViewCx},
    edit::TextEditor,
    geometry::{Insets, Point, Rect, Size},
    i18n::Lang,
    icons::Symbol,
    layout::{Item, Layout, Placer},
    node::{FieldKind, Glass, Ink, Kind, Len, Node, Paint, Role, TextStyle},
    spring::{Spring, motions},
    text::Measure,
    theme::Theme,
};

/// Input from the window, in DIP.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMove(Point),
    /// `clicks`: 1 for a click, 2 for a double click, 3 for a triple click.
    PointerDown { at: Point, right: bool, clicks: u32, mods: Mods },
    PointerUp(Point),
    MiddleClick(Point),
    PointerLeave,
    /// Positive scrolls down. `precise` for touchpads (no easing).
    Wheel { at: Point, delta: f32, precise: bool },
    /// Positive scrolls right.
    WheelX { at: Point, delta: f32, precise: bool },
    Key { key: Key, mods: Mods },
    Char(char),
    /// The IME is composing; the caret is after `cursor` characters.
    Composition { text: String, cursor: usize },
    /// The IME's result.
    Commit(String),
    CompositionEnd,
    Active(bool),
    ExternalDrag { over: bool, at: Point, copy: bool },
    ExternalDrop { paths: Vec<PathBuf>, at: Point, copy: bool },
}

pub trait Clipboard {
    fn get(&mut self) -> Option<String>;
    fn set(&mut self, text: &str);
}

/// A clipboard of its own (tests, and until the window gives the system one).
#[derive(Default)]
pub struct PrivateClipboard(pub Option<String>);

impl Clipboard for PrivateClipboard {
    fn get(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn set(&mut self, text: &str) {
        self.0 = Some(text.to_owned());
    }
}

/// What an item shows besides its node: for painting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Visual {
    pub hover: bool,
    pub pressed: bool,
    pub focused: bool,
    /// Draw the focus ring (the focus came from the keyboard, or it is a text field).
    pub ring: bool,
    /// Toggle knob 0..1, segment position, popup appearance...
    pub animation: f32,
    /// The part under the pointer (segment, swatch, stepper button, traffic light).
    pub part: Option<usize>,
}

#[derive(Default)]
struct Widget {
    editor: Option<TextEditor>,
    /// The value the view last gave the field.
    given: String,
    scroll: Option<Spring>,
    animation: Option<Spring>,
    /// How far a text field's content is scrolled (x for one line, y for an area).
    field_scroll: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum Grab {
    /// Pressed on a control; released on it, it acts.
    Control,
    Slider,
    Field,
    /// A scroll thumb, held this far from its top.
    Scrollbar(f32),
    Popup,
    /// A draggable node, pressed here.
    Drag(Point),
}

#[derive(Clone, Debug)]
struct Press {
    id: String,
    grab: Grab,
    part: Option<usize>,
}

#[derive(Clone, Debug)]
enum PopupAnchor {
    Owner(String),
    At(Point),
}

#[derive(Clone, Debug)]
enum PopupContent {
    Select { options: Vec<String>, selected: usize },
    Menu { items: Vec<MenuItem> },
}

#[derive(Clone, Debug)]
enum PopupAction {
    Select(usize),
    Menu { id: String, enabled: bool },
}

struct Popup {
    anchor: PopupAnchor,
    content: PopupContent,
    actions: Vec<PopupAction>,
    highlighted: Option<usize>,
    appear: Spring,
}

impl Popup {
    fn entry_enabled(&self, index: usize) -> bool {
        match self.actions.get(index) {
            Some(PopupAction::Select(_)) => true,
            Some(PopupAction::Menu { enabled, .. }) => *enabled,
            None => false,
        }
    }
}

const POPUP: &str = "popup";
const ROW: f32 = 24.0;
/// Width of the zone at a scroller's right edge that grabs its thumb.
const THUMB_ZONE: f32 = 12.0;

pub struct Engine {
    app: Box<dyn App>,
    pub theme: Theme,
    pub lang: Lang,
    size: Size,
    layout: Layout,
    /// The view must be built again.
    stale: bool,
    widgets: HashMap<String, Widget>,
    focus: Option<String>,
    focus_from_keyboard: bool,
    hover: Option<(String, Option<usize>)>,
    hover_row: Option<(String, usize)>,
    pointer: Option<Point>,
    press: Option<Press>,
    popup: Option<Popup>,
    /// A panel appearing or leaving, 0 .. 1.
    appear: Option<Spring>,
    /// It is on its way out: it stays faded when the spring comes to rest.
    leaving: bool,
    /// What the window should do.
    requests: Vec<Request>,
    mods: Mods,
    clipboard: Box<dyn Clipboard>,
}

impl Engine {
    pub fn new(app: Box<dyn App>, theme: Theme, lang: Lang, size: Size) -> Self {
        Self {
            app,
            theme,
            lang,
            size,
            layout: Layout::default(),
            stale: true,
            widgets: HashMap::new(),
            focus: None,
            focus_from_keyboard: false,
            hover: None,
            hover_row: None,
            pointer: None,
            press: None,
            popup: None,
            appear: None,
            leaving: false,
            requests: Vec::new(),
            mods: Mods::NONE,
            clipboard: Box::new(PrivateClipboard::default()),
        }
    }

    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.clipboard = clipboard;
    }

    pub fn app(&mut self) -> &mut dyn App {
        self.app.as_mut()
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn resize(&mut self, size: Size) {
        if size != self.size {
            self.size = size;
            self.popup = None;
            self.stale = true;
        }
    }

    pub fn set_theme(&mut self, theme: Theme, lang: Lang) {
        let active = self.theme.active;
        self.theme = theme;
        self.theme.active = active;
        self.lang = lang;
        self.stale = true;
    }

    /// Build the view again at the next frame.
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// A panel is appearing: it fades in and settles from just above.
    pub fn appear(&mut self) {
        self.leaving = false;
        self.appear = (!self.theme.reduce_motion).then(|| {
            let mut spring = Spring::new(0.0, motions::PANEL);
            spring.to(1.0);
            spring
        });
        self.stale = true;
    }

    /// A panel is closing: it fades out, back up the way it came. False when it is to go at once (Reduce Motion).
    pub fn disappear(&mut self) -> bool {
        if self.theme.reduce_motion {
            return false;
        }
        let mut spring = Spring::new(self.appear.map_or(1.0, |spring| spring.value.clamp(0.0, 1.0)), motions::LEAVE);
        spring.to(0.0);
        self.appear = Some(spring);
        self.leaving = true;
        self.stale = true;
        true
    }

    pub fn focused(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// The popup menu's highlighted row, while one is open.
    pub fn popup_highlight(&self) -> Option<usize> {
        self.popup.as_ref().and_then(|popup| popup.highlighted)
    }

    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The placed view, built if anything changed.
    pub fn frame(&mut self, measure: &mut dyn Measure) -> &Layout {
        if self.stale {
            self.build(measure);
        }
        &self.layout
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    fn offsets(&self) -> HashMap<String, f32> {
        self.widgets.iter().filter_map(|(id, widget)| widget.scroll.map(|spring| (id.clone(), spring.value))).collect()
    }

    fn build(&mut self, measure: &mut dyn Measure) {
        self.stale = false;
        let offsets = self.offsets();
        let offset = |id: &str| offsets.get(id).copied().unwrap_or(0.0);
        let size = self.size;
        let theme = self.theme.clone();
        let lang = self.lang;
        let focused = self.focus.clone();
        let mut layout = Layout::default();
        {
            let app = &mut self.app;
            let mut root = app.view(&ViewCx { size, theme: &theme, lang, focused: focused.as_deref(), scroll: &offset });
            let shown = self.appear.map_or(1.0, |spring| spring.value.clamp(0.0, 1.0));
            root.opacity *= shown;
            if root.fits {
                let mut none = |_: &str, _: usize| Node::stack();
                let wanted = Placer { measure: &mut *measure, rows: &mut none, offset: &offset }.measure(&root, size.w).h.round();
                let asked = Request::Resize(Size::new(size.w, wanted));
                if (wanted - size.h).abs() >= 1.0 && !self.requests.contains(&asked) {
                    self.requests.push(asked);
                }
            }
            let mut rows = |list: &str, index: usize| {
                app.row(list, index, &ViewCx { size, theme: &theme, lang, focused: focused.as_deref(), scroll: &offset })
            };
            let bounds = Rect::new(0.0, (shown - 1.0) * 10.0, size.w, size.h);
            Placer { measure: &mut *measure, rows: &mut rows, offset: &offset }.place(root, bounds, false, &mut layout);
            if let Some(popup) = &self.popup {
                let anchor = match &popup.anchor {
                    PopupAnchor::Owner(owner) => layout.item(owner).map(|item| (item.rect, true)),
                    PopupAnchor::At(at) => Some((Rect::new(at.x, at.y, 1.0, 1.0), false)),
                };
                match anchor {
                    Some((owner, align_right)) => {
                        let (menu, at) = popup_menu(popup, owner, align_right, size, measure, &theme);
                        let mut none = |_: &str, _: usize| Node::stack();
                        Placer { measure: &mut *measure, rows: &mut none, offset: &offset }.place(menu, at, true, &mut layout);
                    }
                    None => self.popup = None,
                }
            }
        }
        self.layout = layout;
        self.sync_widgets(measure);
    }

    /// Bring the per-node state up to the new view.
    fn sync_widgets(&mut self, measure: &mut dyn Measure) {
        let reduce = self.theme.reduce_motion;
        for item in &self.layout.items {
            match &item.node.kind {
                Kind::Toggle { on } => {
                    let target = f32::from(u8::from(*on));
                    animate(self.widgets.entry(item.id.clone()).or_default(), target, motions::TOGGLE, reduce);
                }
                Kind::Segmented { selected, .. } => {
                    animate(self.widgets.entry(item.id.clone()).or_default(), *selected as f32, motions::SELECTION, reduce);
                }
                Kind::Field { value, kind, .. } => {
                    let widget = self.widgets.entry(item.id.clone()).or_default();
                    let multiline = *kind == FieldKind::Area;
                    match &mut widget.editor {
                        Some(editor) if editor.multiline() == multiline => {
                            // the app changed the value (not an echo of what the user typed)
                            if *value != widget.given && value != editor.text() {
                                editor.reset(value);
                            }
                        }
                        _ => widget.editor = Some(TextEditor::new(value, multiline).with_limit(1 << 20)),
                    }
                    widget.given = value.clone();
                }
                Kind::Scroll | Kind::ScrollX | Kind::List { .. } => {
                    let widget = self.widgets.entry(item.id.clone()).or_default();
                    // the content shrank under the scroll position
                    let reach = item.reach();
                    if let Some(scroll) = &mut widget.scroll
                        && scroll.target > reach
                    {
                        scroll.snap(reach);
                    }
                }
                _ => {}
            }
        }
        if let Some(focus) = &self.focus
            && self.layout.find(focus).is_none()
        {
            self.focus = None;
        }
        self.follow_caret(measure);
    }

    /// Scroll the focused field so its caret shows.
    fn follow_caret(&mut self, measure: &mut dyn Measure) {
        let Some(id) = self.focus.clone() else { return };
        let Some(item) = self.layout.item(&id) else { return };
        let Kind::Field { kind, .. } = item.node.kind else { return };
        let area = field_text_area(item.rect, kind);
        let Some(widget) = self.widgets.get_mut(&id) else { return };
        let Some(editor) = &widget.editor else { return };
        let shown = editor.shown();
        let style = field_style(kind);
        if kind == FieldKind::Area {
            let caret = measure.caret(&shown.text, &style, area.w, shown.caret);
            widget.field_scroll = widget.field_scroll.min(caret.y).max(caret.bottom() - area.h).max(0.0);
        } else {
            let caret = measure.caret(&shown.text, &style, f32::INFINITY, shown.caret);
            let width = measure.size(&shown.text, &style, f32::INFINITY).w;
            let room = (area.w - 2.0).max(1.0);
            widget.field_scroll = widget.field_scroll.min(caret.x).max(caret.x - room).min((width - room).max(0.0)).max(0.0);
        }
    }

    /// Whether the item is the node of a list row (not something inside it).
    pub fn is_row(&self, item: &Item) -> bool {
        item.row.as_ref().is_some_and(|(list, _)| item.parent.is_some_and(|parent| self.layout.items[parent].id == *list))
    }

    pub fn visual(&self, item: &Item) -> Visual {
        let id = &item.id;
        let hovered = self.hover.as_ref().is_some_and(|(hover, _)| hover == id) || item.row == self.hover_row && self.is_row(item);
        let focused = self.focus.as_deref() == Some(id.as_str());
        let field = matches!(item.node.kind, Kind::Field { .. });
        Visual {
            hover: hovered,
            pressed: self.press.as_ref().is_some_and(|press| press.id == *id) && (hovered || !matches!(item.node.kind, Kind::Button { .. } | Kind::Pressable)),
            focused,
            ring: focused && (self.focus_from_keyboard || field),
            animation: self.widgets.get(id).and_then(|widget| widget.animation).map_or(0.0, |spring| spring.value),
            part: self.hover.as_ref().filter(|(hover, _)| hover == id).and_then(|(_, part)| *part),
        }
    }

    /// The editor of a field and how far it is scrolled.
    pub fn editor(&self, id: &str) -> Option<(&TextEditor, f32)> {
        let widget = self.widgets.get(id)?;
        Some((widget.editor.as_ref()?, widget.field_scroll))
    }

    /// Advance the animations. Returns whether anything still moves.
    pub fn tick(&mut self, seconds: f32) -> bool {
        let mut moving = false;
        for widget in self.widgets.values_mut() {
            if let Some(spring) = &mut widget.scroll
                && !spring.settled()
            {
                moving |= spring.advance(seconds);
                self.stale = true;
            }
            if let Some(spring) = &mut widget.animation {
                moving |= spring.advance(seconds);
            }
        }
        if let Some(popup) = &mut self.popup {
            moving |= popup.appear.advance(seconds);
        }
        if let Some(appear) = &mut self.appear {
            let still = appear.advance(seconds);
            moving |= still;
            self.stale = true;
            if !still && !self.leaving {
                self.appear = None;
            }
        }
        moving
    }

    pub fn animating(&self) -> bool {
        self.widgets.values().any(|widget| widget.scroll.is_some_and(|s| !s.settled()) || widget.animation.is_some_and(|s| !s.settled()))
            || self.popup.as_ref().is_some_and(|popup| !popup.appear.settled())
            || self.appear.is_some_and(|spring| !self.leaving || !spring.settled())
    }

    pub fn popup_appearance(&self) -> f32 {
        self.popup.as_ref().map_or(1.0, |popup| popup.appear.value)
    }

    /// Tell the app, then do what it asks.
    fn emit(&mut self, event: Event, measure: &mut dyn Measure) {
        let mut cx = Cx { requests: Vec::new(), focused: self.focus.clone(), size: self.size, mods: self.mods };
        self.app.event(event, &mut cx);
        self.stale = true;
        self.handle(cx.requests, measure);
    }

    pub fn message(&mut self, message: Box<dyn Any + Send>, measure: &mut dyn Measure) {
        let mut cx = Cx { requests: Vec::new(), focused: self.focus.clone(), size: self.size, mods: self.mods };
        self.app.message(message, &mut cx);
        self.stale = true;
        self.handle(cx.requests, measure);
    }

    /// Tell the app about a window event (shown, close asked).
    pub fn notify(&mut self, event: Event, measure: &mut dyn Measure) {
        self.emit(event, measure);
    }

    fn handle(&mut self, requests: Vec<Request>, measure: &mut dyn Measure) {
        for request in requests {
            match request {
                Request::Focus(id) => {
                    self.focus = Some(id);
                    self.focus_from_keyboard = false;
                    self.stale = true;
                    // the field may be new: build it so typing reaches it at once
                    self.frame(measure);
                }
                Request::FocusRange { id, start, end } => {
                    self.focus = Some(id.clone());
                    self.focus_from_keyboard = false;
                    self.stale = true;
                    self.frame(measure);
                    if let Some(editor) = self.widgets.get_mut(&id).and_then(|w| w.editor.as_mut()) {
                        editor.select_range(start, end);
                    }
                    self.follow_caret(measure);
                }
                Request::Reveal { list, index } => {
                    self.frame(measure);
                    self.reveal(&list, index);
                }
                Request::ScrollTop(id) => {
                    if let Some(widget) = self.widgets.get_mut(&id)
                        && let Some(scroll) = &mut widget.scroll
                    {
                        scroll.snap(0.0);
                        self.stale = true;
                    }
                }
                Request::ScrollEnd(id) => {
                    self.frame(measure);
                    if let Some(item) = self.layout.item(&id) {
                        let reach = item.reach();
                        self.scroll_to(&id, reach, false);
                    }
                }
                Request::Show(id) => {
                    self.frame(measure);
                    self.scroll_into_view(&id);
                }
                Request::Menu { owner, at, items } => {
                    self.open_menu(owner, at, items);
                }
                other => self.requests.push(other),
            }
        }
    }

    fn reveal(&mut self, list: &str, index: usize) {
        let Some(item) = self.layout.item(list) else { return };
        let Kind::List { row_height, .. } = item.node.kind else { return };
        let view = item.rect.inset(item.node.padding).h;
        let top = index as f32 * row_height;
        let now = self.widgets.get(list).and_then(|widget| widget.scroll).map_or(0.0, |s| s.target);
        let target = if top < now {
            top
        } else if top + row_height > now + view {
            top + row_height - view
        } else {
            return;
        };
        let reach = item.reach();
        self.scroll_to(list, target.clamp(0.0, reach), false);
    }

    fn scroll_to(&mut self, id: &str, target: f32, precise: bool) {
        let reduce = self.theme.reduce_motion;
        let widget = self.widgets.entry(id.to_owned()).or_default();
        let spring = widget.scroll.get_or_insert_with(|| Spring::new(0.0, motions::SCROLL));
        if precise || reduce {
            spring.snap(target);
        } else {
            spring.to(target);
        }
        self.stale = true;
    }

    fn scroll_target(&self, id: &str) -> f32 {
        self.widgets.get(id).and_then(|widget| widget.scroll).map_or(0.0, |s| s.target)
    }

    /// Handle input. Returns whether the window must be drawn again.
    pub fn input(&mut self, input: Input, measure: &mut dyn Measure) -> bool {
        self.frame(measure);
        match input {
            Input::PointerMove(at) => self.pointer_move(at, measure),
            Input::PointerDown { at, right, clicks, mods } => {
                self.mods = mods;
                self.pointer_down(at, right, clicks, mods, measure);
                true
            }
            Input::PointerUp(at) => {
                self.pointer_up(at, measure);
                true
            }
            Input::MiddleClick(at) => {
                self.close_popup();
                let hit = self.layout.hit(at);
                let id = hit.target.map(|i| self.layout.items[i].id.clone()).unwrap_or_default();
                let row = hit.row.map(|(_, r)| r);
                self.emit(Event::MiddleClick { id, row }, measure);
                true
            }
            Input::PointerLeave => {
                self.pointer = None;
                let changed = self.hover.is_some() || self.hover_row.is_some();
                (self.hover, self.hover_row) = (None, None);
                changed
            }
            Input::Wheel { at, delta, precise } => self.wheel(at, delta, precise, false),
            Input::WheelX { at, delta, precise } => self.wheel(at, delta, precise, true),
            Input::Key { key, mods } => {
                self.mods = mods;
                self.key(key, mods, measure);
                true
            }
            Input::Char(c) => {
                if !c.is_control() {
                    self.edit(measure, |editor, _| editor.insert(c.encode_utf8(&mut [0; 4])));
                }
                true
            }
            Input::Composition { text, cursor } => {
                self.edit(measure, |editor, _| {
                    editor.compose(&text, cursor);
                    false
                });
                true
            }
            Input::Commit(text) => {
                self.edit(measure, |editor, _| editor.commit(&text));
                true
            }
            Input::CompositionEnd => {
                self.edit(measure, |editor, _| {
                    editor.cancel_composition();
                    false
                });
                true
            }
            Input::Active(active) => {
                if self.theme.active != active {
                    self.theme.active = active;
                    if !active {
                        self.popup = None;
                        self.press = None;
                    }
                    self.emit(Event::Active(active), measure);
                }
                true
            }
            Input::ExternalDrag { over, at, copy } => {
                let target = if over {
                    self.layout.hit(at).target.map(|i| self.layout.items[i].id.clone())
                } else {
                    None
                };
                self.emit(Event::ExternalDrag { over, target, copy }, measure);
                true
            }
            Input::ExternalDrop { paths, at, copy } => {
                self.close_popup();
                let target = self.layout.hit(at).target.map(|i| self.layout.items[i].id.clone());
                self.emit(Event::ExternalDrop { paths, target, copy }, measure);
                true
            }
        }
    }

    /// Change the focused field's text; `change` returns whether it changed.
    fn edit(&mut self, measure: &mut dyn Measure, change: impl FnOnce(&mut TextEditor, &mut dyn Clipboard) -> bool) -> bool {
        let Some(id) = self.focus.clone() else { return false };
        if !self.layout.item(&id).is_some_and(|item| matches!(item.node.kind, Kind::Field { .. }) && item.node.enabled) {
            return false;
        }
        let Some(editor) = self.widgets.get_mut(&id).and_then(|widget| widget.editor.as_mut()) else { return false };
        let changed = change(editor, self.clipboard.as_mut());
        if changed {
            let text = editor.text().to_owned();
            if let Some(widget) = self.widgets.get_mut(&id) {
                widget.given = text.clone();
            }
            self.emit(Event::Text { id, text }, measure);
        } else {
            self.stale = true;
        }
        true
    }

    fn pointer_move(&mut self, at: Point, measure: &mut dyn Measure) -> bool {
        self.pointer = Some(at);
        if let Some(press) = self.press.clone() {
            match press.grab {
                Grab::Slider => {
                    self.slide(&press.id, at, measure);
                    return true;
                }
                Grab::Field => {
                    self.caret_at(&press.id, at, true, measure);
                    return true;
                }
                Grab::Scrollbar(held) => {
                    self.drag_thumb(&press.id, at, held);
                    return true;
                }
                Grab::Drag(start) => {
                    self.emit(Event::Drag { id: press.id, dx: at.x - start.x, dy: at.y - start.y }, measure);
                    return true;
                }
                Grab::Control | Grab::Popup => {}
            }
        }
        let hit = self.layout.hit(at);
        let hover = hit.target.map(|index| {
            let item = &self.layout.items[index];
            (item.id.clone(), part_at(item, at))
        });
        if let (Some(popup), Some(target)) = (&mut self.popup, hit.target) {
            let item = &self.layout.items[target];
            if item.overlay {
                let idx = item.id.strip_prefix("popup/").and_then(|n| n.parse().ok());
                popup.highlighted = idx.filter(|&i| popup.entry_enabled(i));
            }
        }
        let changed = hover != self.hover || hit.row != self.hover_row;
        let came = hover.as_ref().filter(|(id, _)| self.hover.as_ref().is_none_or(|(before, _)| before != id)).map(|(id, _)| id.clone());
        self.hover = hover;
        self.hover_row = hit.row;
        if let Some(id) = came
            && self.layout.item(&id).is_some_and(|item| item.node.tells_hover)
        {
            self.emit(Event::Hover { id }, measure);
        }
        changed
    }

    fn pointer_down(&mut self, at: Point, right: bool, clicks: u32, mods: Mods, measure: &mut dyn Measure) {
        self.focus_from_keyboard = false;
        self.pointer = Some(at);
        let hit = self.layout.hit(at);
        if self.popup.is_some() {
            let inside = hit.target.map_or_else(|| hit.covered && self.layout.items.iter().any(|i| i.overlay && i.rect.contains(at)), |i| self.layout.items[i].overlay);
            if inside {
                if let Some(index) = hit.target {
                    self.press = Some(Press { id: self.layout.items[index].id.clone(), grab: Grab::Popup, part: None });
                }
            } else {
                self.close_popup();
            }
            return;
        }
        if right {
            if let Some(index) = hit.target {
                let item = &self.layout.items[index];
                let (id, row) = (item.id.clone(), hit.row.as_ref().map(|r| r.1));
                if let Some((list, row)) = &hit.row
                    && *list == id
                {
                    self.focus = Some(list.clone());
                    self.emit(Event::Row { list: list.clone(), index: *row, clicks: 1 }, measure);
                }
                self.emit(Event::Menu { id, row, x: at.x, y: at.y }, measure);
            } else {
                let id = self
                    .layout
                    .scroller(at)
                    .or_else(|| self.layout.scroller_x(at))
                    .map(|index| self.layout.items[index].id.clone())
                    .unwrap_or_default();
                self.emit(Event::Menu { id, row: None, x: at.x, y: at.y }, measure);
            }
            return;
        }
        // the thumb of a scroller under the pointer's right or bottom edge
        if let Some(index) = self.layout.scroller(at) {
            let item = &self.layout.items[index];
            let thumb = thumb(item);
            if at.x >= item.rect.right() - THUMB_ZONE && thumb.is_some_and(|thumb| at.y >= thumb.y && at.y < thumb.bottom()) {
                let held = at.y - thumb.map_or(at.y, |t| t.y);
                self.press = Some(Press { id: item.id.clone(), grab: Grab::Scrollbar(held), part: None });
                return;
            }
        }
        if let Some(index) = self.layout.scroller_x(at) {
            let item = &self.layout.items[index];
            let thumb = thumb_x(item);
            if at.y >= item.rect.bottom() - THUMB_ZONE && thumb.is_some_and(|thumb| at.x >= thumb.x && at.x < thumb.right()) {
                let held = at.x - thumb.map_or(at.x, |t| t.x);
                self.press = Some(Press { id: item.id.clone(), grab: Grab::Scrollbar(held), part: None });
                return;
            }
        }
        let Some(index) = hit.target else {
            if !hit.drag {
                if self.focus.take().is_some() {
                    self.stale = true;
                }
                if !hit.covered {
                    self.emit(Event::Outside, measure);
                }
            }
            return;
        };
        let item = &self.layout.items[index];
        // a row pressed itself (not a control inside it) belongs to its list
        if let Some((list, row)) = hit.row.clone()
            && self.is_row(item)
        {
            let row_id = item.id.clone();
            let draggable = item.node.draggable;
            let part = part_at(item, at);
            self.focus = Some(list.clone());
            self.stale = true;
            self.emit(Event::Row { list, index: row, clicks }, measure);
            if draggable && clicks == 1 {
                self.press = Some(Press { id: row_id, grab: Grab::Drag(at), part });
            }
            return;
        }
        let item = &self.layout.items[index];
        let id = item.id.clone();
        let part = part_at(item, at);
        if item.node.draggable {
            // a tile inside a list row: the list takes the keyboard, as it does for a row
            if let Some((list, _)) = hit.row {
                self.focus = Some(list);
                self.stale = true;
            }
            self.press = Some(Press { id: id.clone(), grab: Grab::Drag(at), part });
            self.emit(Event::Pressed { id, clicks }, measure);
            return;
        }
        match item.node.kind {
            Kind::Slider { .. } => {
                self.press = Some(Press { id: id.clone(), grab: Grab::Slider, part });
                self.slide(&id, at, measure);
            }
            Kind::Field { kind, .. } => {
                let area = field_text_area(item.rect, kind);
                let clear = kind == FieldKind::Search && at.x > area.right() && self.widgets.get(&id).and_then(|w| w.editor.as_ref()).is_some_and(|e| !e.text().is_empty());
                self.focus = Some(id.clone());
                self.stale = true;
                if clear {
                    self.edit(measure, |editor, _| {
                        editor.select_all();
                        editor.insert("")
                    });
                    return;
                }
                self.press = Some(Press { id: id.clone(), grab: Grab::Field, part: None });
                self.caret_at(&id, at, mods.shift, measure);
                if let Some(editor) = self.widgets.get_mut(&id).and_then(|w| w.editor.as_mut()) {
                    let caret = editor.caret();
                    match clicks {
                        2 => editor.select_word(caret),
                        n if n >= 3 => editor.select_line(caret),
                        _ => {}
                    }
                }
            }
            Kind::List { .. } => {
                self.focus = Some(id.clone());
                self.stale = true;
                if let Some((list, row)) = hit.row
                    && list == id
                {
                    self.emit(Event::Row { list, index: row, clicks }, measure);
                }
            }
            _ => {
                self.press = Some(Press { id, grab: Grab::Control, part });
            }
        }
    }

    fn pointer_up(&mut self, at: Point, measure: &mut dyn Measure) {
        let Some(press) = self.press.take() else { return };
        if matches!(press.grab, Grab::Drag(_)) {
            self.emit(Event::Released { id: press.id }, measure);
            return;
        }
        let hit = self.layout.hit(at);
        let on = hit.target.map(|index| &self.layout.items[index]).filter(|item| item.id == press.id);
        let Some(item) = on else { return };
        match press.grab {
            Grab::Popup => {
                if let Some(index) = press.id.strip_prefix("popup/").and_then(|n| n.parse::<usize>().ok()) {
                    self.choose(index, measure);
                }
            }
            Grab::Control => {
                let part = part_at(item, at);
                if part != press.part {
                    return;
                }
                let (id, node) = (item.id.clone(), item.node.clone());
                self.activate(id, node, part, measure);
            }
            Grab::Slider | Grab::Field | Grab::Scrollbar(_) | Grab::Drag(_) => {}
        }
    }

    /// Do what a press of the control does.
    fn activate(&mut self, id: String, node: Node, part: Option<usize>, measure: &mut dyn Measure) {
        match node.kind {
            Kind::Button { .. } | Kind::Pressable => self.emit(Event::Click { id }, measure),
            Kind::Toggle { on } => self.emit(Event::Toggle { id, on: !on }, measure),
            Kind::Popup { options, selected } => self.open_popup(id, options, selected),
            Kind::Segmented { options, selected } => {
                let index = part.unwrap_or_else(|| (selected + 1) % options.len().max(1));
                if index < options.len() {
                    self.emit(Event::Select { id, index }, measure);
                }
            }
            Kind::Swatches { colors, .. } => {
                if let Some(index) = part.filter(|&i| i < colors.len()) {
                    self.emit(Event::Select { id, index }, measure);
                }
            }
            Kind::Stepper { value, min, max, step, .. } => {
                let direction = match part {
                    Some(0) => -1.0,
                    Some(1) => 1.0,
                    _ => return,
                };
                let value = stepped(value + direction * step, min, max, step);
                self.emit(Event::Value { id, value }, measure);
            }
            Kind::TrafficLights => match part {
                Some(0) => self.emit(Event::CloseRequested, measure),
                Some(1) => self.requests.push(Request::Minimize),
                Some(2) => self.requests.push(Request::ToggleMaximize),
                _ => {}
            },
            _ => {}
        }
    }

    fn open_popup(&mut self, owner: String, options: Vec<String>, selected: usize) {
        let mut appear = Spring::new(0.0, motions::POPUP);
        if self.theme.reduce_motion {
            appear.snap(1.0);
        } else {
            appear.to(1.0);
        }
        let actions = (0..options.len()).map(PopupAction::Select).collect();
        self.popup = Some(Popup {
            anchor: PopupAnchor::Owner(owner),
            content: PopupContent::Select { options, selected },
            actions,
            highlighted: Some(selected),
            appear,
        });
        self.stale = true;
    }

    fn open_menu(&mut self, owner: Option<String>, at: Point, items: Vec<MenuItem>) {
        if items.is_empty() {
            self.close_popup();
            return;
        }
        let mut appear = Spring::new(0.0, motions::POPUP);
        if self.theme.reduce_motion {
            appear.snap(1.0);
        } else {
            appear.to(1.0);
        }
        let mut actions = Vec::new();
        for item in &items {
            match item {
                MenuItem::Action { id, enabled, .. } => {
                    actions.push(PopupAction::Menu { id: id.clone(), enabled: *enabled });
                }
                MenuItem::Dots(dots) => {
                    for (id, _, _, _) in dots {
                        actions.push(PopupAction::Menu { id: id.clone(), enabled: true });
                    }
                }
                MenuItem::Header(_) | MenuItem::Separator => {}
            }
        }
        let anchor = match owner {
            Some(id) => PopupAnchor::Owner(id),
            None => PopupAnchor::At(at),
        };
        let highlighted = actions.iter().position(|a| !matches!(a, PopupAction::Menu { enabled: false, .. }));
        self.popup = Some(Popup {
            anchor,
            content: PopupContent::Menu { items },
            actions,
            highlighted,
            appear,
        });
        self.stale = true;
    }

    fn close_popup(&mut self) {
        if self.popup.take().is_some() {
            self.press = None;
            self.stale = true;
        }
    }

    fn choose(&mut self, index: usize, measure: &mut dyn Measure) {
        let Some(popup) = self.popup.as_ref() else { return };
        if !popup.entry_enabled(index) {
            return;
        }
        let popup = self.popup.take().unwrap();
        self.stale = true;
        match popup.actions.get(index).cloned() {
            Some(PopupAction::Select(chosen)) => {
                if let PopupAnchor::Owner(owner) = popup.anchor {
                    self.emit(Event::Select { id: owner, index: chosen }, measure);
                }
            }
            Some(PopupAction::Menu { id, enabled: true }) => {
                self.emit(Event::MenuAction { id }, measure);
            }
            _ => {}
        }
    }

    fn slide(&mut self, id: &str, at: Point, measure: &mut dyn Measure) {
        let Some(item) = self.layout.item(id) else { return };
        let Kind::Slider { value, min, max, step, .. } = item.node.kind else { return };
        let track = slider_track(item.rect);
        let t = ((at.x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0);
        let next = stepped(min + t * (max - min), min, max, step);
        if next != value {
            self.emit(Event::Value { id: id.to_owned(), value: next }, measure);
        }
    }

    fn caret_at(&mut self, id: &str, at: Point, extend: bool, measure: &mut dyn Measure) {
        let Some(item) = self.layout.item(id) else { return };
        let Kind::Field { kind, .. } = item.node.kind else { return };
        let area = field_text_area(item.rect, kind);
        let Some(widget) = self.widgets.get_mut(id) else { return };
        let Some(editor) = &mut widget.editor else { return };
        let (local, width) = if kind == FieldKind::Area {
            (Point::new(at.x - area.x, at.y - area.y + widget.field_scroll), area.w)
        } else {
            (Point::new(at.x - area.x + widget.field_scroll, 1.0), f32::INFINITY)
        };
        let offset = measure.hit(editor.text(), &field_style(kind), width, local);
        editor.move_to(offset, extend);
        self.follow_caret(measure);
    }

    fn drag_thumb(&mut self, id: &str, at: Point, held: f32) {
        let Some(item) = self.layout.item(id) else { return };
        let view = item.rect.inset(item.node.padding);
        let reach = item.reach();
        let t = if item.is_horizontal() {
            let Some(thumb) = thumb_x(item) else { return };
            let travel = (view.w - thumb.w).max(1.0);
            ((at.x - held - view.x) / travel).clamp(0.0, 1.0)
        } else {
            let Some(thumb) = thumb(item) else { return };
            let travel = (view.h - thumb.h).max(1.0);
            ((at.y - held - view.y) / travel).clamp(0.0, 1.0)
        };
        self.scroll_to(id, t * reach, true);
    }

    fn wheel(&mut self, at: Point, delta: f32, precise: bool, horizontal: bool) -> bool {
        let target_scroller = if horizontal {
            self.layout.scroller_x(at)
        } else {
            self.layout.scroller(at).or_else(|| self.layout.scroller_x(at))
        };
        if let Some(index) = target_scroller {
            let item = &self.layout.items[index];
            let (id, reach, overlay) = (item.id.clone(), item.reach(), item.overlay);
            if self.popup.is_some() && !overlay {
                self.close_popup();
            }
            let now = self.scroll_target(&id).min(reach);
            let target = (now + delta).clamp(0.0, reach);
            if target != now {
                self.scroll_to(&id, target, precise);
                return true;
            }
        } else if self.popup.is_some() {
            self.close_popup();
            return true;
        }
        false
    }

    fn move_focus(&mut self, backwards: bool) {
        let order: Vec<String> = self.layout.focus_order().into_iter().map(str::to_owned).collect();
        if order.is_empty() {
            return;
        }
        let at = self.focus.as_ref().and_then(|focus| order.iter().position(|id| id == focus));
        let next = match (at, backwards) {
            (Some(at), false) => (at + 1) % order.len(),
            (Some(at), true) => (at + order.len() - 1) % order.len(),
            (None, false) => 0,
            (None, true) => order.len() - 1,
        };
        let id = order[next].clone();
        if let Some(editor) = self.widgets.get_mut(&id).and_then(|w| w.editor.as_mut())
            && !editor.multiline()
        {
            editor.select_all();
        }
        self.focus = Some(id.clone());
        self.scroll_into_view(&id);
        self.stale = true;
    }

    /// Scroll the scrollers around a node so that it shows.
    fn scroll_into_view(&mut self, id: &str) {
        let Some(index) = self.layout.find(id) else { return };
        let rect = self.layout.items[index].rect;
        let mut parent = self.layout.items[index].parent;
        while let Some(at) = parent {
            let item = &self.layout.items[at];
            if matches!(item.node.kind, Kind::Scroll | Kind::ScrollX) {
                let view = item.rect.inset(item.node.padding);
                let move_by = if item.is_horizontal() {
                    if rect.x < view.x { rect.x - view.x - 8.0 } else if rect.right() > view.right() { rect.right() - view.right() + 8.0 } else { 0.0 }
                } else if rect.y < view.y {
                    rect.y - view.y - 8.0
                } else if rect.bottom() > view.bottom() {
                    rect.bottom() - view.bottom() + 8.0
                } else {
                    0.0
                };
                if move_by != 0.0 {
                    let (id, reach) = (item.id.clone(), item.reach());
                    let target = (self.scroll_target(&id) + move_by).clamp(0.0, reach);
                    self.scroll_to(&id, target, false);
                }
                return;
            }
            parent = item.parent;
        }
    }

    fn key(&mut self, key: Key, mods: Mods, measure: &mut dyn Measure) {
        self.focus_from_keyboard = true;
        if self.popup.is_some() {
            let step = |popup: &Popup, from: Option<usize>, dir: isize| -> Option<usize> {
                let len = popup.actions.len();
                if len == 0 {
                    return None;
                }
                let mut cur = match (from, dir > 0) {
                    (Some(i), true) => (i as isize + 1).min(len as isize - 1) as usize,
                    (Some(i), false) => i.saturating_sub(1),
                    (None, true) => 0,
                    (None, false) => len - 1,
                };
                for _ in 0..len {
                    if popup.entry_enabled(cur) {
                        return Some(cur);
                    }
                    let next = cur as isize + dir;
                    if next < 0 || next >= len as isize {
                        break;
                    }
                    cur = next as usize;
                }
                from
            };
            let picked = match key {
                Key::Down => {
                    let popup = self.popup.as_mut().unwrap();
                    popup.highlighted = step(popup, popup.highlighted, 1);
                    None
                }
                Key::Up => {
                    let popup = self.popup.as_mut().unwrap();
                    popup.highlighted = step(popup, popup.highlighted, -1);
                    None
                }
                Key::Home => {
                    let popup = self.popup.as_mut().unwrap();
                    popup.highlighted = step(popup, None, 1);
                    None
                }
                Key::End => {
                    let popup = self.popup.as_mut().unwrap();
                    popup.highlighted = step(popup, None, -1);
                    None
                }
                Key::Enter | Key::Space => self.popup.as_ref().and_then(|p| p.highlighted),
                Key::Escape | Key::Tab => {
                    self.close_popup();
                    None
                }
                _ => None,
            };
            if let Some(at) = picked {
                self.choose(at, measure);
            }
            self.stale = true;
            return;
        }
        let keeps_tab = self.focus.as_ref().and_then(|id| self.layout.item(id)).is_some_and(|item| item.node.keeps_tab);
        if key == Key::Tab && !mods.ctrl && !mods.alt && !keeps_tab {
            self.move_focus(mods.shift);
            return;
        }
        if mods.ctrl && key == Key::Char('W') && !self.app.handles_ctrl_w() {
            self.emit(Event::CloseRequested, measure);
            return;
        }
        let focused = self.focus.as_ref().and_then(|id| self.layout.item(id)).map(|item| (item.id.clone(), item.node.clone(), item.rect));
        if let Some((id, node, rect)) = focused
            && node.enabled
            && self.control_key(id, node, rect, key, mods, measure)
        {
            return;
        }
        self.emit(Event::Key { key, mods }, measure);
    }

    /// Whether the focused control used the key.
    fn control_key(&mut self, id: String, node: Node, rect: Rect, key: Key, mods: Mods, measure: &mut dyn Measure) -> bool {
        match node.kind {
            Kind::Field { kind, .. } => return self.field_key(id, kind, key, mods, measure),
            Kind::Button { .. } | Kind::Pressable | Kind::Toggle { .. } if matches!(key, Key::Enter | Key::Space) => {
                self.activate(id, node, None, measure);
                return true;
            }
            Kind::Popup { .. } if matches!(key, Key::Enter | Key::Space | Key::Down | Key::Up) => {
                self.activate(id, node, None, measure);
                return true;
            }
            Kind::Slider { value, min, max, step, .. } | Kind::Stepper { value, min, max, step, .. } => {
                let big = ((max - min) / 10.0).max(step);
                let next = match key {
                    Key::Left | Key::Down => value - step.max((max - min) / 100.0),
                    Key::Right | Key::Up => value + step.max((max - min) / 100.0),
                    Key::PageDown => value - big,
                    Key::PageUp => value + big,
                    Key::Home => min,
                    Key::End => max,
                    _ => return false,
                };
                let next = stepped(next, min, max, step);
                if next != value {
                    self.emit(Event::Value { id, value: next }, measure);
                }
                return true;
            }
            Kind::Segmented { ref options, selected } => {
                let count = options.len();
                let next = match key {
                    Key::Left => selected.saturating_sub(1),
                    Key::Right => (selected + 1).min(count.saturating_sub(1)),
                    _ => return false,
                };
                if next != selected {
                    self.emit(Event::Select { id, index: next }, measure);
                }
                return true;
            }
            Kind::Swatches { ref colors, selected } => {
                let at = selected.unwrap_or(0);
                let next = match key {
                    Key::Left => at.saturating_sub(1),
                    Key::Right => (at + 1).min(colors.len().saturating_sub(1)),
                    Key::Enter | Key::Space => at,
                    _ => return false,
                };
                self.emit(Event::Select { id, index: next }, measure);
                return true;
            }
            Kind::List { count, row_height, selected } => {
                if count == 0 {
                    return false;
                }
                let page = ((rect.h / row_height.max(1.0)).floor() as usize).max(1);
                let last = count - 1;
                let next = match (key, selected) {
                    (Key::Down, Some(at)) => (at + 1).min(last),
                    (Key::Down | Key::Home, _) => 0,
                    (Key::Up, Some(at)) => at.saturating_sub(1),
                    (Key::Up | Key::End, _) => last,
                    (Key::PageDown, at) => at.map_or(page, |at| at + page).min(last),
                    (Key::PageUp, at) => at.map_or(0, |at| at.saturating_sub(page)),
                    (Key::Enter, Some(at)) if self.app.row_enter_opens() => {
                        self.emit(Event::Row { list: id, index: at.min(last), clicks: 2 }, measure);
                        return true;
                    }
                    (Key::Enter, _) => return false,
                    _ => return false,
                };
                self.emit(Event::Row { list: id.clone(), index: next, clicks: 0 }, measure);
                self.frame(measure);
                self.reveal(&id, next);
                return true;
            }
            _ => {}
        }
        false
    }

    fn field_key(&mut self, id: String, kind: FieldKind, key: Key, mods: Mods, measure: &mut dyn Measure) -> bool {
        let multiline = kind == FieldKind::Area;
        let composing = self.widgets.get(&id).and_then(|w| w.editor.as_ref()).is_some_and(TextEditor::composing);
        if composing {
            // the IME owns the keys until it is done
            return true;
        }
        let extend = mods.shift;
        match key {
            Key::Char(c) if mods.ctrl && !mods.alt => {
                return match c {
                    'A' => self.edit(measure, |e, _| {
                        e.select_all();
                        false
                    }),
                    'C' => self.edit(measure, |e, clipboard| {
                        if !e.selection().is_empty() {
                            clipboard.set(e.selected());
                        }
                        false
                    }),
                    'X' => self.edit(measure, |e, clipboard| match e.cut() {
                        Some(text) => {
                            clipboard.set(&text);
                            true
                        }
                        None => false,
                    }),
                    'V' => self.edit(measure, |e, clipboard| clipboard.get().is_some_and(|text| e.insert(&text))),
                    'Z' if mods.shift => self.edit(measure, |e, _| e.redo()),
                    'Z' => self.edit(measure, |e, _| e.undo()),
                    'Y' => self.edit(measure, |e, _| e.redo()),
                    _ => false,
                };
            }
            // typed characters arrive as `Input::Char`
            Key::Char(_) if !mods.ctrl && !mods.alt => return true,
            Key::Space => return true,
            Key::Backspace => return self.edit(measure, |e, _| e.backspace(mods.ctrl)),
            Key::Delete => return self.edit(measure, |e, _| e.delete(mods.ctrl)),
            Key::Left => {
                return self.edit(measure, |e, _| {
                    e.left(extend, mods.ctrl);
                    false
                });
            }
            Key::Right => {
                return self.edit(measure, |e, _| {
                    e.right(extend, mods.ctrl);
                    false
                });
            }
            Key::Home => {
                return self.edit(measure, |e, _| {
                    e.home(extend, mods.ctrl);
                    false
                });
            }
            Key::End => {
                return self.edit(measure, |e, _| {
                    e.end(extend, mods.ctrl);
                    false
                });
            }
            Key::Up | Key::Down if multiline => {
                let Some(item) = self.layout.item(&id) else { return true };
                let width = field_text_area(item.rect, kind).w;
                self.stale = true;
                return self.vertical(&id, key == Key::Down, extend, width, measure);
            }
            Key::Enter if multiline => return self.edit(measure, |e, _| e.insert("\n")),
            Key::Enter => {
                self.emit(Event::Submit { id }, measure);
                return true;
            }
            _ => {}
        }
        false
    }

    /// Move the caret of an area one visual line up or down.
    fn vertical(&mut self, id: &str, down: bool, extend: bool, width: f32, measure: &mut dyn Measure) -> bool {
        let Some(editor) = self.widgets.get_mut(id).and_then(|w| w.editor.as_mut()) else { return true };
        let style = field_style(FieldKind::Area);
        let caret = measure.caret(editor.text(), &style, width, editor.caret());
        let y = if down { caret.bottom() + caret.h / 2.0 } else { caret.y - caret.h / 2.0 };
        let target = if y < 0.0 {
            0
        } else if y > measure.size(editor.text(), &style, width).h.max(caret.bottom()) {
            editor.text().len()
        } else {
            measure.hit(editor.text(), &style, width, Point::new(caret.x, y))
        };
        editor.move_to(target, extend);
        self.follow_caret(measure);
        true
    }

    // ---- accessibility: the same actions a screen reader asks for -----------------------------------------

    /// Press the control `id` as a click does.
    pub fn invoke(&mut self, id: &str, measure: &mut dyn Measure) {
        self.frame(measure);
        if let Some(index) = id.strip_prefix("popup/").and_then(|n| n.parse::<usize>().ok()) {
            self.choose(index, measure);
            return;
        }
        if let Some(item) = self.layout.item(id)
            && item.node.enabled
        {
            if let Some((list, row)) = item.row.clone()
                && self.is_row(item)
            {
                self.emit(Event::Row { list, index: row, clicks: 2 }, measure);
                return;
            }
            let (id, node) = (item.id.clone(), item.node.clone());
            self.activate(id, node, None, measure);
        }
    }

    /// Press one part of a control (a traffic light).
    pub fn invoke_part(&mut self, id: &str, part: usize, measure: &mut dyn Measure) {
        self.frame(measure);
        if let Some(item) = self.layout.item(id)
            && item.node.enabled
        {
            let node = item.node.clone();
            self.activate(id.to_owned(), node, Some(part), measure);
        }
    }

    pub fn set_value(&mut self, id: &str, value: f32, measure: &mut dyn Measure) {
        self.frame(measure);
        if let Some(item) = self.layout.item(id)
            && item.node.enabled
            && let Kind::Slider { min, max, step, .. } | Kind::Stepper { min, max, step, .. } = item.node.kind
        {
            let value = stepped(value, min, max, step);
            self.emit(Event::Value { id: id.to_owned(), value }, measure);
        }
    }

    pub fn set_text(&mut self, id: &str, text: &str, measure: &mut dyn Measure) {
        self.frame(measure);
        let before = self.focus.replace(id.to_owned());
        self.edit(measure, |editor, _| {
            editor.select_all();
            editor.insert(text)
        });
        self.focus = before;
    }

    /// Choose one of a segmented control, swatches or a popup.
    pub fn select(&mut self, id: &str, index: usize, measure: &mut dyn Measure) {
        self.frame(measure);
        if self.layout.item(id).is_some_and(|item| item.node.enabled) {
            self.emit(Event::Select { id: id.to_owned(), index }, measure);
        }
    }

    pub fn focus_on(&mut self, id: &str) {
        self.focus = Some(id.to_owned());
        self.focus_from_keyboard = true;
        self.scroll_into_view(id);
        self.stale = true;
    }

    /// Where the caret of the focused field is, for the IME's candidate window.
    pub fn caret_rect(&self, measure: &mut dyn Measure) -> Option<Rect> {
        let id = self.focus.as_ref()?;
        let item = self.layout.item(id)?;
        let Kind::Field { kind, .. } = item.node.kind else { return None };
        let area = field_text_area(item.rect, kind);
        let (editor, scroll) = self.editor(id)?;
        let shown = editor.shown();
        let style = field_style(kind);
        Some(if kind == FieldKind::Area {
            measure.caret(&shown.text, &style, area.w, shown.caret).offset(area.x, area.y - scroll)
        } else {
            let caret = measure.caret(&shown.text, &style, f32::INFINITY, shown.caret);
            Rect::new(area.x + caret.x - scroll, area.y + (area.h - caret.h) / 2.0, 1.0, caret.h)
        })
    }

    /// Whether a text field has the keyboard (the IME is on only then).
    pub fn editing(&self) -> bool {
        self.focus.as_ref().and_then(|id| self.layout.item(id)).is_some_and(|item| matches!(item.node.kind, Kind::Field { .. }))
    }
}


fn animate(widget: &mut Widget, target: f32, motion: crate::spring::Motion, reduce: bool) {
    match &mut widget.animation {
        Some(spring) if !reduce => spring.to(target),
        Some(spring) => spring.snap(target),
        // a first appearance starts where it is
        None => widget.animation = Some(Spring::new(target, motion)),
    }
}

/// `value` on the step grid within the range.
fn stepped(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let value = if step > 0.0 { min + ((value - min) / step).round() * step } else { value };
    // decimals such as 0.05 pick up float noise
    ((value * 10_000.0).round() / 10_000.0).clamp(min, max)
}

pub fn field_style(kind: FieldKind) -> TextStyle {
    match kind {
        FieldKind::Bare(size) => TextStyle::new(size, 300),
        FieldKind::Area => TextStyle::body().wrapping(),
        _ => TextStyle::body(),
    }
}

/// Where a field's text goes inside it.
pub fn field_text_area(rect: Rect, kind: FieldKind) -> Rect {
    match kind {
        FieldKind::Search => rect.inset(Insets::new(30.0, 5.0, 24.0, 5.0)),
        FieldKind::Line => rect.inset(Insets::xy(8.0, 5.0)),
        FieldKind::Area => rect.inset(Insets::xy(8.0, 6.0)),
        FieldKind::Bare(_) => rect,
    }
}

/// The line of a slider: the knob's centre travels along it.
pub fn slider_track(rect: Rect) -> Rect {
    let knob = 20.0;
    Rect::new(rect.x + knob / 2.0, rect.center().y - 2.0, (rect.w - knob).max(0.0), 4.0)
}

/// Which part of a compound control a point is on.
pub fn part_at(item: &Item, at: Point) -> Option<usize> {
    let rect = item.rect;
    match &item.node.kind {
        Kind::Segmented { options, .. } if !options.is_empty() => {
            let each = (rect.w - 4.0) / options.len() as f32;
            Some((((at.x - rect.x - 2.0) / each.max(1.0)).floor().max(0.0) as usize).min(options.len() - 1))
        }
        Kind::Swatches { colors, .. } => {
            let index = ((at.x - rect.x + 4.0) / 28.0).floor();
            (index >= 0.0 && (index as usize) < colors.len()).then_some(index as usize)
        }
        Kind::Stepper { .. } => {
            let from_right = rect.right() - at.x;
            if from_right < 28.0 {
                Some(1)
            } else if from_right < 56.0 {
                Some(0)
            } else {
                None
            }
        }
        Kind::TrafficLights => {
            let index = ((at.x - rect.x + 4.0) / 20.0).floor();
            (0.0..3.0).contains(&index).then_some(index as usize)
        }
        _ => None,
    }
}

/// The scroll thumb of a scroller with something to scroll.
pub fn thumb(item: &Item) -> Option<Rect> {
    let view = item.rect.inset(item.node.padding);
    let content = item.content.h;
    if !item.scrolls() || item.is_horizontal() || content <= view.h + 0.5 || view.h <= 0.0 {
        return None;
    }
    let height = (view.h * view.h / content).max(28.0).min(view.h);
    let t = (item.scroll / (content - view.h)).clamp(0.0, 1.0);
    Some(Rect::new(item.rect.right() - 9.0, view.y + t * (view.h - height), 7.0, height))
}

pub fn thumb_x(item: &Item) -> Option<Rect> {
    let view = item.rect.inset(item.node.padding);
    let content = item.content.w;
    if !item.is_horizontal() || content <= view.w + 0.5 || view.w <= 0.0 {
        return None;
    }
    let width = (view.w * view.w / content).max(28.0).min(view.w);
    let t = (item.scroll / (content - view.w)).clamp(0.0, 1.0);
    Some(Rect::new(view.x + t * (view.w - width), item.rect.bottom() - 9.0, width, 7.0))
}

fn popup_menu(popup: &Popup, owner: Rect, align_right: bool, window: Size, measure: &mut dyn Measure, theme: &Theme) -> (Node, Rect) {
    let mut rows = Vec::new();
    let mut widest = 0.0f32;
    let mut full = 10.0f32;
    match &popup.content {
        PopupContent::Select { options, selected } => {
            for (index, option) in options.iter().enumerate() {
                widest = widest.max(measure.size(option, &TextStyle::body(), f32::INFINITY).w + 52.0);
                full += ROW;
                let lit = popup.highlighted == Some(index);
                let ink = if lit { Ink::OnAccent } else { Ink::Primary };
                let check = if index == *selected {
                    Node::icon(Symbol::Check, 14.0, ink)
                } else {
                    Node::space(14.0)
                };
                rows.push(
                    Node::pressable(format!("{POPUP}/{index}"))
                        .h(ROW)
                        .radius(6.0)
                        .paint(if lit { Paint::Accent } else { Paint::Solid(crate::theme::Color::black(0.0)) })
                        .role(Role::MenuItem)
                        .name(option.clone())
                        .selected(index == *selected)
                        .child(Node::row().gap(6.0).padding(Insets::xy(6.0, 0.0)).height(Len::Px(ROW)).child(check).child(Node::text(option.clone(), TextStyle::body().color(ink)))),
                );
            }
        }
        PopupContent::Menu { items } => {
            let mut action_index = 0usize;
            for item in items {
                match item {
                    MenuItem::Action { label, shortcut, checked, enabled, symbol, destructive, .. } => {
                        let idx = action_index;
                        action_index += 1;
                        let lit = *enabled && popup.highlighted == Some(idx);
                        let label_w = measure.size(label, &TextStyle::body(), f32::INFINITY).w;
                        let raw_key_w = if shortcut.is_empty() { 0.0 } else { measure.size(shortcut, &TextStyle::small(), f32::INFINITY).w.ceil() + 6.0 };
                        let key_w = if shortcut.is_empty() { 0.0 } else { raw_key_w + 18.0 };
                        widest = widest.max(label_w + key_w + 88.0);
                        full += ROW;
                        let ink = if !*enabled {
                            Ink::Faint
                        } else if lit {
                            Ink::OnAccent
                        } else if *destructive {
                            Ink::Danger
                        } else {
                            Ink::Primary
                        };
                        let key_ink = if lit { Ink::OnAccent } else { Ink::Faint };
                        let leading = if *checked {
                            Node::icon(Symbol::Check, 13.5, ink)
                        } else if let Some(sym) = symbol {
                            Node::icon(*sym, 13.5, ink)
                        } else {
                            Node::space(13.5)
                        };
                        let mut line = Node::row()
                            .gap(7.0)
                            .padding(Insets::xy(7.0, 0.0))
                            .height(Len::Px(ROW))
                            .child(leading)
                            .child(Node::text(label.clone(), TextStyle::body().color(ink)).fill_width());
                        if !shortcut.is_empty() {
                            line = line.child(Node::text(shortcut.clone(), TextStyle::small().color(key_ink).align(crate::node::Align::End)).w(raw_key_w));
                        }
                        rows.push(
                            Node::pressable(format!("{POPUP}/{idx}"))
                                .h(ROW)
                                .radius(6.0)
                                .enabled(*enabled)
                                .paint(if lit { Paint::Accent } else { Paint::Solid(crate::theme::Color::black(0.0)) })
                                .role(Role::MenuItem)
                                .name(label.clone())
                                .selected(*checked)
                                .child(line),
                        );
                    }
                    MenuItem::Header(text) => {
                        let style = TextStyle::new(11.0, 600).color(Ink::Dim);
                        widest = widest.max(measure.size(text, &style, f32::INFINITY).w + 28.0);
                        full += 22.0;
                        rows.push(
                            Node::row()
                                .h(22.0)
                                .padding(Insets::new(8.0, 4.0, 8.0, 0.0))
                                .child(Node::text(text.clone(), style)),
                        );
                    }
                    MenuItem::Separator => {
                        full += 9.0;
                        rows.push(Node::row().h(9.0).padding(Insets::xy(6.0, 4.0)).child(Node::divider().fill_width()));
                    }
                    MenuItem::Dots(dots) => {
                        widest = widest.max(dots.len() as f32 * 24.0 + 24.0);
                        full += 28.0;
                        let mut strip = Node::row().h(28.0).gap(4.0).padding(Insets::xy(6.0, 2.0));
                        for (_, color, active, name) in dots {
                            let idx = action_index;
                            action_index += 1;
                            let lit = popup.highlighted == Some(idx);
                            let ring_paint = if *active {
                                Paint::Solid(theme.ink_dim)
                            } else if lit {
                                Paint::Solid(theme.hover)
                            } else {
                                Paint::None
                            };
                            strip = strip.child(
                                Node::pressable(format!("{POPUP}/{idx}"))
                                    .w(20.0)
                                    .h(20.0)
                                    .radius(10.0)
                                    .paint(ring_paint)
                                    .padding(2.5)
                                    .role(Role::MenuItem)
                                    .name(name.clone())
                                    .selected(*active)
                                    .child(Node::stack().w(15.0).h(15.0).radius(7.5).paint(Paint::Solid(*color)).border()),
                            );
                        }
                        rows.push(strip);
                    }
                }
            }
        }
    }
    let width = widest.max(owner.w).max(150.0).min(window.w - 16.0);
    let height = full.min(window.h - 16.0);
    let mut y = if align_right { owner.bottom() + 4.0 } else { owner.y };
    if y + height > window.h - 8.0 {
        y = if align_right { owner.y - 4.0 - height } else { window.h - height - 8.0 };
    }
    let y = y.clamp(8.0, (window.h - height - 8.0).max(8.0));
    let x = if align_right {
        (owner.right() - width).clamp(8.0, (window.w - width - 8.0).max(8.0))
    } else {
        owner.x.clamp(8.0, (window.w - width - 8.0).max(8.0))
    };
    let scroll = Node::scroll("popup/list").children(rows);
    let mut menu = Node::column().id(POPUP).role(Role::Menu).paint(Paint::Card).radius(10.0).padding(5.0).border().shadow().child(scroll);
    if !theme.reduce_transparency {
        menu = menu.glass(Glass::frosted(0.9, 0.0));
    }
    (menu, Rect::new(x, y, width, height))
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
