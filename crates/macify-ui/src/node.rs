//! The view: a tree of nodes an app builds from its state each time something changes. The engine keeps what lives
//! between those trees (scroll offsets, carets, animations) under the nodes' ids.

use crate::{geometry::Insets, icons::Symbol, theme::Color};

/// How big a node is along one axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Len {
    /// As big as its content.
    #[default]
    Auto,
    Px(f32),
    /// A share of the space left, by weight.
    Fill(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    /// The free space goes between the children.
    Between,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Primary,
    Dim,
    Faint,
    Accent,
    OnAccent,
    Danger,
    Custom(Color),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub color: Ink,
    pub align: Align,
    pub wrap: bool,
    /// Most lines shown, the last one ending in "…" (0: all).
    pub lines: u16,
    /// The display face (large titles).
    pub display: bool,
    pub mono: bool,
}

impl TextStyle {
    pub const fn new(size: f32, weight: u16) -> Self {
        Self { size, weight, color: Ink::Primary, align: Align::Start, wrap: false, lines: 1, display: false, mono: false }
    }
    /// 13 pt regular.
    pub const fn body() -> Self {
        Self::new(13.0, 400)
    }
    /// 13 pt medium: control and row labels.
    pub const fn label() -> Self {
        Self::new(13.0, 500)
    }
    /// 15 pt bold: a window's title.
    pub const fn title() -> Self {
        Self::new(15.0, 700)
    }
    /// 22 pt bold display.
    pub const fn large() -> Self {
        Self { display: true, ..Self::new(22.0, 700) }
    }
    /// 11 pt: secondary details.
    pub const fn small() -> Self {
        Self { color: Ink::Dim, ..Self::new(11.0, 400) }
    }
    /// 12 pt dim, wrapping: help text.
    pub const fn help() -> Self {
        Self { color: Ink::Dim, wrap: true, lines: 0, ..Self::new(12.0, 400) }
    }
    pub const fn color(mut self, color: Ink) -> Self {
        self.color = color;
        self
    }
    pub const fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }
    pub const fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
    pub const fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }
    pub const fn wrapping(mut self) -> Self {
        self.wrap = true;
        self.lines = 0;
        self
    }
    pub const fn lines(mut self, lines: u16) -> Self {
        self.wrap = true;
        self.lines = lines;
        self
    }
    pub const fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Paint {
    #[default]
    None,
    Window,
    /// The sidebar material: the system backdrop shows through a veil (opaque without one).
    Sidebar,
    Card,
    Fill,
    FillStrong,
    Selected,
    Accent,
    Danger,
    Solid(Color),
    /// From the top color to the bottom one.
    Gradient(Color, Color),
}

/// Liquid Glass for this node's area: in a window it bends what is under it in the same window; in a panel the shell
/// draws it over the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub clear: bool,
    pub frost: Option<f32>,
    pub adapt: f32,
    /// The Dock's own body (`Shape::dock_body`), for a picture of the Dock inside a window.
    pub dock: bool,
}

impl Glass {
    pub const fn regular() -> Self {
        Self { clear: false, frost: None, adapt: 0.0, dock: false }
    }

    pub const fn frosted(frost: f32, adapt: f32) -> Self {
        Self { clear: false, frost: Some(frost), adapt, dock: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ButtonKind {
    Normal,
    Primary,
    Destructive,
    /// Text only, lit on hover.
    Plain,
    /// In a toolbar capsule: round hover, no fill.
    Toolbar,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Accent,
    /// The rainbow of hues.
    Hue,
    /// White to the color.
    Saturation(Color),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    Line,
    /// With a magnifier and a clear button.
    Search,
    /// Several lines.
    Area,
    /// No box of its own, large text (Spotlight).
    Bare(f32),
}

/// A piece of a drawing in the node's own coordinates (0..1 of its width and height).
#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    Line { from: (f32, f32), to: (f32, f32), width: f32, color: Ink },
    Circle { center: (f32, f32), radius: f32, color: Ink, width: Option<f32> },
}

/// What a screen reader calls a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Group,
    Button,
    CheckBox,
    Slider,
    TabItem,
    ComboBox,
    Edit,
    List,
    ListItem,
    Text,
    Image,
    MenuItem,
    Menu,
    Spinner,
    ProgressBar,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Flex(Direction),
    /// Children on top of each other.
    Stack,
    Text { text: String, style: TextStyle },
    Button { label: String, symbol: Option<Symbol>, kind: ButtonKind },
    /// A container that is pressed as a whole (rows, tiles, cards).
    Pressable,
    Toggle { on: bool },
    Slider { value: f32, min: f32, max: f32, step: f32, track: Track },
    Segmented { options: Vec<String>, selected: usize },
    Popup { options: Vec<String>, selected: usize },
    Stepper { value: f32, min: f32, max: f32, step: f32, text: String },
    Swatches { colors: Vec<Color>, selected: Option<usize> },
    Field { value: String, placeholder: String, kind: FieldKind },
    Icon { symbol: Symbol, size: f32, color: Ink, tile: Option<Color> },
    /// Pixels the app provides under `key` (see `App::image`).
    Image { key: String, size: f32 },
    /// Rows of one height, built only while visible (`App::row`).
    List { count: usize, row_height: f32, selected: Option<usize> },
    /// Children scroll vertically.
    Scroll,
    /// Children scroll horizontally.
    ScrollX,
    /// Children in columns of at least `column` wide, rows `row_height` high.
    Grid { column: f32, row_height: f32 },
    Spacer,
    Divider,
    /// Close, minimize and zoom.
    TrafficLights,
    Progress { fraction: f32 },
    Drawing(Vec<Draw>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: Option<String>,
    pub kind: Kind,
    pub width: Len,
    pub height: Len,
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub padding: Insets,
    pub gap: f32,
    /// How children sit across the main axis (default: stretched in columns, centred in rows).
    pub align: Option<Align>,
    pub justify: Justify,
    pub self_align: Option<Align>,
    pub paint: Paint,
    /// Fill while the pointer is over it (pressable nodes).
    pub hover: Paint,
    pub radius: f32,
    pub border: bool,
    pub shadow: bool,
    pub glass: Option<Glass>,
    pub selected: bool,
    pub enabled: bool,
    pub focusable: Option<bool>,
    /// Dragging here moves the window.
    pub drag: bool,
    /// Skip this node and its children when hit testing (decoration).
    pub passive: bool,
    /// A control without a background of its own: it sits in something that already has one (a glass capsule).
    pub flat: bool,
    /// Lies over everything else and keeps the keyboard and the wheel to itself (a sheet's scrim).
    pub modal: bool,
    /// While this has the keyboard, Tab goes to the app instead of moving the focus.
    pub keeps_tab: bool,
    /// The app hears when the pointer comes onto it ([`crate::Event::Hover`]).
    pub tells_hover: bool,
    /// Dragging it sends [`crate::Event::Drag`].
    pub draggable: bool,
    /// Moved from where the layout put it, DIP.
    pub offset: (f32, f32),
    /// The window takes the height this node needs (a panel that fits its content). Only on the root.
    pub fits: bool,
    pub name: Option<String>,
    pub role: Option<Role>,
    pub opacity: f32,
    pub children: Vec<Node>,
}

impl Default for Node {
    fn default() -> Self {
        Self::new(Kind::Stack)
    }
}

impl Node {
    pub fn new(kind: Kind) -> Self {
        Self {
            id: None,
            kind,
            width: Len::Auto,
            height: Len::Auto,
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            padding: Insets::default(),
            gap: 0.0,
            align: None,
            justify: Justify::Start,
            self_align: None,
            paint: Paint::None,
            hover: Paint::None,
            radius: 0.0,
            border: false,
            shadow: false,
            glass: None,
            selected: false,
            enabled: true,
            focusable: None,
            drag: false,
            passive: false,
            flat: false,
            modal: false,
            keeps_tab: false,
            tells_hover: false,
            draggable: false,
            offset: (0.0, 0.0),
            fits: false,
            name: None,
            role: None,
            opacity: 1.0,
            children: Vec::new(),
        }
    }

    pub fn row() -> Self {
        Self::new(Kind::Flex(Direction::Row))
    }
    pub fn column() -> Self {
        Self::new(Kind::Flex(Direction::Column))
    }
    pub fn stack() -> Self {
        Self::new(Kind::Stack)
    }
    pub fn text(text: impl Into<String>, style: TextStyle) -> Self {
        Self::new(Kind::Text { text: text.into(), style })
    }
    pub fn button(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(Kind::Button { label: label.into(), symbol: None, kind: ButtonKind::Normal }).id(id)
    }
    pub fn symbol_button(id: impl Into<String>, symbol: Symbol, name: impl Into<String>) -> Self {
        Self::new(Kind::Button { label: String::new(), symbol: Some(symbol), kind: ButtonKind::Toolbar }).id(id).name(name)
    }
    pub fn pressable(id: impl Into<String>) -> Self {
        Self::new(Kind::Pressable).id(id)
    }
    pub fn toggle(id: impl Into<String>, on: bool) -> Self {
        Self::new(Kind::Toggle { on }).id(id)
    }
    pub fn slider(id: impl Into<String>, value: f32, min: f32, max: f32, step: f32) -> Self {
        Self::new(Kind::Slider { value, min, max, step, track: Track::Accent }).id(id)
    }
    pub fn segmented(id: impl Into<String>, options: Vec<String>, selected: usize) -> Self {
        Self::new(Kind::Segmented { options, selected }).id(id)
    }
    pub fn popup(id: impl Into<String>, options: Vec<String>, selected: usize) -> Self {
        Self::new(Kind::Popup { options, selected }).id(id)
    }
    pub fn stepper(id: impl Into<String>, value: f32, min: f32, max: f32, step: f32, text: impl Into<String>) -> Self {
        Self::new(Kind::Stepper { value, min, max, step, text: text.into() }).id(id)
    }
    pub fn swatches(id: impl Into<String>, colors: Vec<Color>, selected: Option<usize>) -> Self {
        Self::new(Kind::Swatches { colors, selected }).id(id)
    }
    pub fn field(id: impl Into<String>, value: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::new(Kind::Field { value: value.into(), placeholder: placeholder.into(), kind: FieldKind::Line }).id(id)
    }
    pub fn search(id: impl Into<String>, value: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::new(Kind::Field { value: value.into(), placeholder: placeholder.into(), kind: FieldKind::Search }).id(id)
    }
    pub fn icon(symbol: Symbol, size: f32, color: Ink) -> Self {
        Self::new(Kind::Icon { symbol, size, color, tile: None })
    }
    /// A white symbol on a coloured squircle, as the sidebar of System Settings shows them.
    pub fn tile(symbol: Symbol, size: f32, tile: Color) -> Self {
        Self::new(Kind::Icon { symbol, size, color: Ink::Custom(Color::white(1.0)), tile: Some(tile) })
    }
    pub fn image(key: impl Into<String>, size: f32) -> Self {
        Self::new(Kind::Image { key: key.into(), size })
    }
    /// Aspect-preserving image fitted to the node's own bounds (set `.w()` / `.h()` or `.fill_*()`).
    pub fn picture(key: impl Into<String>) -> Self {
        Self::new(Kind::Image { key: key.into(), size: 0.0 })
    }
    pub fn list(id: impl Into<String>, count: usize, row_height: f32, selected: Option<usize>) -> Self {
        Self::new(Kind::List { count, row_height, selected }).id(id).width(Len::Fill(1.0)).height(Len::Fill(1.0))
    }
    pub fn scroll(id: impl Into<String>) -> Self {
        Self::new(Kind::Scroll).id(id).width(Len::Fill(1.0)).height(Len::Fill(1.0))
    }
    pub fn scroll_x(id: impl Into<String>) -> Self {
        Self::new(Kind::ScrollX).id(id).width(Len::Fill(1.0)).height(Len::Fill(1.0))
    }
    pub fn grid(column: f32, row_height: f32) -> Self {
        Self::new(Kind::Grid { column, row_height })
    }
    /// Takes up the free space.
    pub fn spacer() -> Self {
        Self::new(Kind::Spacer).width(Len::Fill(1.0)).height(Len::Fill(1.0))
    }
    pub fn space(size: f32) -> Self {
        Self::new(Kind::Spacer).width(Len::Px(size)).height(Len::Px(size))
    }
    pub fn divider() -> Self {
        Self::new(Kind::Divider)
    }
    pub fn traffic_lights() -> Self {
        Self::new(Kind::TrafficLights).id("window")
    }
    pub fn progress(fraction: f32) -> Self {
        Self::new(Kind::Progress { fraction })
    }
    pub fn drawing(draw: Vec<Draw>) -> Self {
        Self::new(Kind::Drawing(draw))
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }
    pub fn width(mut self, width: Len) -> Self {
        self.width = width;
        self
    }
    pub fn height(mut self, height: Len) -> Self {
        self.height = height;
        self
    }
    pub fn w(self, width: f32) -> Self {
        self.width(Len::Px(width))
    }
    pub fn h(self, height: f32) -> Self {
        self.height(Len::Px(height))
    }
    pub fn fill_width(self) -> Self {
        self.width(Len::Fill(1.0))
    }
    pub fn fill_height(self) -> Self {
        self.height(Len::Fill(1.0))
    }
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }
    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = width;
        self
    }
    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height;
        self
    }
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = padding.into();
        self
    }
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    pub fn align(mut self, align: Align) -> Self {
        self.align = Some(align);
        self
    }
    pub fn justify(mut self, justify: Justify) -> Self {
        self.justify = justify;
        self
    }
    pub fn self_align(mut self, align: Align) -> Self {
        self.self_align = Some(align);
        self
    }
    pub fn paint(mut self, paint: Paint) -> Self {
        self.paint = paint;
        self
    }
    pub fn hover(mut self, paint: Paint) -> Self {
        self.hover = paint;
        self
    }
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }
    pub fn border(mut self) -> Self {
        self.border = true;
        self
    }
    pub fn shadow(mut self) -> Self {
        self.shadow = true;
        self
    }
    pub fn glass(mut self, glass: Glass) -> Self {
        self.glass = Some(glass);
        self
    }
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = Some(focusable);
        self
    }
    pub fn drag_region(mut self) -> Self {
        self.drag = true;
        self
    }
    pub fn passive(mut self) -> Self {
        self.passive = true;
        self
    }
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }
    pub fn modal(mut self) -> Self {
        self.modal = true;
        self
    }
    pub fn keeps_tab(mut self) -> Self {
        self.keeps_tab = true;
        self
    }
    pub fn tells_hover(mut self) -> Self {
        self.tells_hover = true;
        self
    }
    pub fn draggable(mut self) -> Self {
        self.draggable = true;
        self
    }
    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = (x, y);
        self
    }
    pub fn fits(mut self) -> Self {
        self.fits = true;
        self
    }
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    pub fn role(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
    pub fn button_kind(mut self, kind: ButtonKind) -> Self {
        if let Kind::Button { kind: current, .. } = &mut self.kind {
            *current = kind;
        }
        self
    }
    pub fn with_symbol(mut self, symbol: Symbol) -> Self {
        if let Kind::Button { symbol: current, .. } = &mut self.kind {
            *current = Some(symbol);
        }
        self
    }
    pub fn track(mut self, track: Track) -> Self {
        if let Kind::Slider { track: current, .. } = &mut self.kind {
            *current = track;
        }
        self
    }
    pub fn field_kind(mut self, kind: FieldKind) -> Self {
        if let Kind::Field { kind: current, .. } = &mut self.kind {
            *current = kind;
        }
        self
    }
    pub fn child(mut self, child: Node) -> Self {
        self.children.push(child);
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = Node>) -> Self {
        self.children.extend(children);
        self
    }

    /// Whether the keyboard can reach it, and clicks act on it.
    pub fn interactive(&self) -> bool {
        if self.enabled && self.draggable {
            return true;
        }
        self.enabled
            && matches!(
                self.kind,
                Kind::Button { .. }
                    | Kind::Pressable
                    | Kind::Toggle { .. }
                    | Kind::Slider { .. }
                    | Kind::Segmented { .. }
                    | Kind::Popup { .. }
                    | Kind::Stepper { .. }
                    | Kind::Swatches { .. }
                    | Kind::Field { .. }
                    | Kind::List { .. }
                    | Kind::TrafficLights
            )
    }

    /// Whether Tab stops on it.
    pub fn takes_focus(&self) -> bool {
        self.enabled && self.focusable.unwrap_or_else(|| self.interactive() && !matches!(self.kind, Kind::TrafficLights))
    }
}
