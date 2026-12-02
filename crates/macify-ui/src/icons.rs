//! Macify's own interface symbols, drawn on a 24 × 24 grid. A symbol is a list of strokes and fills: SVG path data
//! (the subset M L H V C Q A Z), circles and rounded rectangles. They are Macify's own drawings, not Apple's symbols.

/// One piece of a symbol, in grid units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Stroke(&'static str),
    Fill(&'static str),
    /// Centre, radius, filled.
    Circle(f32, f32, f32, bool),
    /// Left, top, width, height, corner radius, filled.
    Rect(f32, f32, f32, f32, f32, bool),
}

use Part::{Circle, Fill, Rect, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    Gear,
    Appearance,
    Bell,
    Accessibility,
    Dock,
    MenuBar,
    Island,
    Windows,
    Mission,
    Switcher,
    Finder,
    Search,
    Info,
    Speaker,
    SpeakerMuted,
    Headphones,
    Display,
    Controller,
    Microphone,
    MicrophoneMuted,
    Check,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    ChevronUpDown,
    Close,
    Plus,
    Minus,
    Folder,
    Document,
    Clipboard,
    Calculator,
    Power,
    Moon,
    Lock,
    Restart,
    Wifi,
    Bluetooth,
    Network,
    Battery,
    Picture,
    Keyboard,
    Mouse,
    Printer,
    Person,
    Hand,
    Focus,
    Calendar,
    Clock,
    Trash,
    Macify,
    Grid,
    Return,
    SidebarToggle,
    Sparkle,
    Drag,
    Message,
    Compass,
    Music,
    ViewIcons,
    ViewList,
    ViewColumns,
    ViewGallery,
    NewFolder,
    Sort,
    Tag,
    Inspector,
    Copy,
    More,
    Drive,
    Usb,
    Cloud,
    Home,
    Desktop,
    Download,
    Star,
    External,
    Terminal,
}

impl Symbol {
    pub const ALL: [Symbol; 78] = [
        Symbol::Gear,
        Symbol::Appearance,
        Symbol::Bell,
        Symbol::Accessibility,
        Symbol::Dock,
        Symbol::MenuBar,
        Symbol::Island,
        Symbol::Windows,
        Symbol::Mission,
        Symbol::Switcher,
        Symbol::Finder,
        Symbol::Search,
        Symbol::Info,
        Symbol::Speaker,
        Symbol::SpeakerMuted,
        Symbol::Headphones,
        Symbol::Display,
        Symbol::Controller,
        Symbol::Microphone,
        Symbol::MicrophoneMuted,
        Symbol::Check,
        Symbol::ChevronLeft,
        Symbol::ChevronRight,
        Symbol::ChevronDown,
        Symbol::ChevronUpDown,
        Symbol::Close,
        Symbol::Plus,
        Symbol::Minus,
        Symbol::Folder,
        Symbol::Document,
        Symbol::Clipboard,
        Symbol::Calculator,
        Symbol::Power,
        Symbol::Moon,
        Symbol::Lock,
        Symbol::Restart,
        Symbol::Wifi,
        Symbol::Bluetooth,
        Symbol::Network,
        Symbol::Battery,
        Symbol::Picture,
        Symbol::Keyboard,
        Symbol::Mouse,
        Symbol::Printer,
        Symbol::Person,
        Symbol::Hand,
        Symbol::Focus,
        Symbol::Calendar,
        Symbol::Clock,
        Symbol::Trash,
        Symbol::Macify,
        Symbol::Grid,
        Symbol::Return,
        Symbol::SidebarToggle,
        Symbol::Sparkle,
        Symbol::Drag,
        Symbol::Message,
        Symbol::Compass,
        Symbol::Music,
        Symbol::ViewIcons,
        Symbol::ViewList,
        Symbol::ViewColumns,
        Symbol::ViewGallery,
        Symbol::NewFolder,
        Symbol::Sort,
        Symbol::Tag,
        Symbol::Inspector,
        Symbol::Copy,
        Symbol::More,
        Symbol::Drive,
        Symbol::Usb,
        Symbol::Cloud,
        Symbol::Home,
        Symbol::Desktop,
        Symbol::Download,
        Symbol::Star,
        Symbol::External,
        Symbol::Terminal,
    ];

    pub fn parts(self) -> &'static [Part] {
        match self {
            Symbol::Gear => &[
                Circle(12.0, 12.0, 3.2, false),
                Circle(12.0, 12.0, 6.6, false),
                Stroke("M12 3.2v2.6M12 18.2v2.6M3.2 12h2.6M18.2 12h2.6M5.8 5.8l1.8 1.8M16.4 16.4l1.8 1.8M5.8 18.2l1.8-1.8M16.4 7.6l1.8-1.8"),
            ],
            Symbol::Appearance => &[Circle(12.0, 12.0, 7.6, false), Fill("M12 4.4A7.6 7.6 0 0 1 12 19.6Z")],
            Symbol::Bell => &[Stroke("M6.5 16.5V11A5.5 5.5 0 0 1 17.5 11V16.5L19.1 18.3H4.9Z"), Stroke("M10 20.2A2.1 2.1 0 0 0 14 20.2")],
            Symbol::Accessibility => &[
                Circle(12.0, 5.3, 1.6, true),
                Stroke("M5.5 8.6L12 10.2L18.5 8.6M12 10.2V14.5M12 14.5L8.8 20.3M12 14.5L15.2 20.3"),
            ],
            Symbol::Dock => &[
                Rect(3.0, 14.5, 18.0, 5.0, 2.2, false),
                Rect(5.5, 9.5, 3.6, 3.6, 1.0, false),
                Rect(10.2, 9.5, 3.6, 3.6, 1.0, false),
                Rect(14.9, 9.5, 3.6, 3.6, 1.0, false),
            ],
            Symbol::MenuBar => &[Rect(3.0, 4.5, 18.0, 15.0, 2.5, false), Stroke("M3 8.5H21M6 6.5H6.5M15 6.5H18")],
            Symbol::Island => &[Rect(5.0, 8.5, 14.0, 7.0, 3.5, true)],
            Symbol::Windows => &[Rect(3.0, 5.0, 11.0, 9.0, 1.8, false), Rect(10.0, 10.0, 11.0, 9.0, 1.8, false)],
            Symbol::Mission => &[
                Rect(3.0, 4.0, 8.0, 6.5, 1.4, false),
                Rect(13.0, 4.0, 8.0, 6.5, 1.4, false),
                Rect(3.0, 13.5, 8.0, 6.5, 1.4, false),
                Rect(13.0, 13.5, 8.0, 6.5, 1.4, false),
            ],
            Symbol::Switcher => &[Stroke(
                "M9 9H15V15H9ZM9 9V7.2A2.2 2.2 0 1 0 6.8 9.4H9M15 9V7.2A2.2 2.2 0 1 1 17.2 9.4H15M9 15V16.8A2.2 2.2 0 1 1 6.8 14.6H9M15 15V16.8A2.2 2.2 0 1 0 17.2 14.6H15",
            )],
            Symbol::Finder => &[
                Rect(4.0, 4.0, 16.0, 16.0, 3.5, false),
                Stroke("M12.2 4C10.8 7.6 10.6 13.2 12 20M8.6 9.3V11.2M15.4 9.3V11.2M8 15.3C10.6 16.9 13.4 16.9 16 15.3"),
            ],
            Symbol::Search => &[Circle(10.5, 10.5, 6.0, false), Stroke("M15 15L20 20")],
            Symbol::Info => &[Circle(12.0, 12.0, 8.5, false), Stroke("M12 11V16.5"), Circle(12.0, 7.8, 1.1, true)],
            Symbol::Speaker => &[Fill("M4 9.5H7.5L12 6V18L7.5 14.5H4Z"), Stroke("M15.5 9.2A4 4 0 0 1 15.5 14.8M18 6.8A7.4 7.4 0 0 1 18 17.2")],
            Symbol::SpeakerMuted => &[Fill("M4 9.5H7.5L12 6V18L7.5 14.5H4Z"), Stroke("M16 9.5L21 14.5M21 9.5L16 14.5")],
            Symbol::Headphones => &[
                Stroke("M4.5 15.5V12.5A7.5 7.5 0 0 1 19.5 12.5V15.5"),
                Rect(3.5, 14.0, 4.2, 6.0, 1.6, true),
                Rect(16.3, 14.0, 4.2, 6.0, 1.6, true),
            ],
            Symbol::Display => &[Rect(3.5, 4.5, 17.0, 11.5, 2.0, false), Stroke("M9 20H15M12 16V20")],
            Symbol::Controller => &[
                Stroke("M7.5 8H16.5A4 4 0 0 1 20.4 12.8L19.5 17A2 2 0 0 1 16.1 17.9L14.5 16H9.5L7.9 17.9A2 2 0 0 1 4.5 17L3.6 12.8A4 4 0 0 1 7.5 8Z"),
                Stroke("M8 11V14M6.5 12.5H9.5"),
            ],
            Symbol::Microphone => &[Rect(9.0, 3.5, 6.0, 11.0, 3.0, true), Stroke("M5.8 11.5A6.2 6.2 0 0 0 18.2 11.5M12 17.7V21")],
            Symbol::MicrophoneMuted => &[Rect(9.0, 3.5, 6.0, 11.0, 3.0, false), Stroke("M5.8 11.5A6.2 6.2 0 0 0 18.2 11.5M12 17.7V21M4 4L20 20")],
            Symbol::Check => &[Stroke("M5 12.5L9.5 17L19 7.5")],
            Symbol::ChevronLeft => &[Stroke("M15 5L8 12L15 19")],
            Symbol::ChevronRight => &[Stroke("M9 5L16 12L9 19")],
            Symbol::ChevronDown => &[Stroke("M5 9L12 16L19 9")],
            Symbol::ChevronUpDown => &[Stroke("M7.5 9.5L12 5L16.5 9.5M7.5 14.5L12 19L16.5 14.5")],
            Symbol::Close => &[Stroke("M6 6L18 18M18 6L6 18")],
            Symbol::Plus => &[Stroke("M12 5V19M5 12H19")],
            Symbol::Minus => &[Stroke("M5 12H19")],
            Symbol::Folder => &[Stroke("M3.5 7.5A2 2 0 0 1 5.5 5.5H9L11 7.5H18.5A2 2 0 0 1 20.5 9.5V16.5A2 2 0 0 1 18.5 18.5H5.5A2 2 0 0 1 3.5 16.5Z")],
            Symbol::Document => &[Stroke("M6.5 3.5H13.5L18 8V20.5H6.5ZM13 3.8V8.5H17.8M9 12.5H15M9 15.5H15")],
            Symbol::Clipboard => &[Rect(5.5, 5.0, 13.0, 15.5, 2.2, false), Rect(9.0, 3.0, 6.0, 3.8, 1.4, true), Stroke("M8.5 11.5H15.5M8.5 15H13.5")],
            Symbol::Calculator => &[Rect(5.0, 3.5, 14.0, 17.0, 2.5, false), Stroke("M8 7.5H16M8.5 12H8.6M12 12H12.1M15.5 12H15.6M8.5 16H8.6M12 16H12.1M15.5 16H15.6")],
            Symbol::Power => &[Stroke("M12 3.5V11.5M7.3 6.4A8 8 0 1 0 16.7 6.4")],
            Symbol::Moon => &[Stroke("M18.5 14.8A7.5 7.5 0 0 1 9.2 5.5A7.5 7.5 0 1 0 18.5 14.8Z")],
            Symbol::Lock => &[Rect(5.5, 10.5, 13.0, 9.5, 2.2, false), Stroke("M8.5 10.5V8A3.5 3.5 0 0 1 15.5 8V10.5")],
            Symbol::Restart => &[Stroke("M18.5 9A7 7 0 1 0 19 12M19 4.5V9.3H14.2")],
            Symbol::Wifi => &[Stroke("M3.5 9.5A12 12 0 0 1 20.5 9.5M6.5 12.8A8 8 0 0 1 17.5 12.8M9.5 16A4 4 0 0 1 14.5 16"), Circle(12.0, 19.0, 1.2, true)],
            Symbol::Bluetooth => &[Stroke("M7 8L17 16.5L12 21V3L17 7.5L7 16")],
            Symbol::Network => &[Circle(12.0, 12.0, 8.5, false), Stroke("M3.5 12H20.5M12 3.5C7 8.5 7 15.5 12 20.5C17 15.5 17 8.5 12 3.5Z")],
            Symbol::Battery => &[Rect(3.0, 8.0, 16.0, 8.0, 2.2, false), Rect(5.0, 10.0, 9.0, 4.0, 1.0, true), Stroke("M21 10.8V13.2")],
            Symbol::Picture => &[Rect(3.5, 5.0, 17.0, 14.0, 2.5, false), Circle(8.8, 10.0, 1.6, false), Stroke("M5 17.5L10 13L13.5 16L16 14L20 17.5")],
            Symbol::Keyboard => &[Rect(3.0, 6.5, 18.0, 11.0, 2.2, false), Stroke("M6 10H6.2M9.5 10H9.7M13 10H13.2M16.5 10H16.7M7.5 14H16.5")],
            Symbol::Mouse => &[Rect(7.0, 3.5, 10.0, 17.0, 5.0, false), Stroke("M12 7V10")],
            Symbol::Printer => &[Stroke("M7 9V4H17V9"), Rect(4.0, 9.0, 16.0, 7.5, 2.0, false), Stroke("M7 14H17V20H7Z")],
            Symbol::Person => &[Circle(12.0, 8.5, 4.0, false), Stroke("M4.5 20A7.5 6.5 0 0 1 19.5 20")],
            Symbol::Hand => &[Stroke(
                "M8.5 12.5V6A1.4 1.4 0 0 1 11.3 6V11M11.3 11V4.8A1.4 1.4 0 0 1 14.1 4.8V11M14.1 11V6.2A1.4 1.4 0 0 1 16.9 6.2V14C16.9 18 14.4 20.5 11.8 20.5C9 20.5 7.6 18.8 5 14A1.5 1.5 0 0 1 7.4 12.2L8.5 13.5",
            )],
            Symbol::Focus => &[Fill("M17.5 15.5A7.5 7.5 0 0 1 8.5 6.5A7.5 7.5 0 1 0 17.5 15.5Z")],
            Symbol::Calendar => &[Rect(4.0, 5.0, 16.0, 15.0, 2.5, false), Stroke("M4 9.5H20M8 3.5V6.5M16 3.5V6.5")],
            Symbol::Clock => &[Circle(12.0, 12.0, 8.5, false), Stroke("M12 7V12L15.5 14")],
            Symbol::Trash => &[Stroke("M4.5 6.5H19.5M9 6.5V4.5H15V6.5M6.5 6.5L7.5 20H16.5L17.5 6.5M10 10V16.5M14 10V16.5")],
            Symbol::Macify => &[Rect(3.0, 4.0, 18.0, 13.0, 2.6, false), Stroke("M3 7.5H21"), Rect(6.0, 18.3, 12.0, 2.6, 1.3, true)],
            Symbol::Grid => &[
                Rect(4.0, 4.0, 4.4, 4.4, 1.2, true),
                Rect(9.8, 4.0, 4.4, 4.4, 1.2, true),
                Rect(15.6, 4.0, 4.4, 4.4, 1.2, true),
                Rect(4.0, 9.8, 4.4, 4.4, 1.2, true),
                Rect(9.8, 9.8, 4.4, 4.4, 1.2, true),
                Rect(15.6, 9.8, 4.4, 4.4, 1.2, true),
                Rect(4.0, 15.6, 4.4, 4.4, 1.2, true),
                Rect(9.8, 15.6, 4.4, 4.4, 1.2, true),
                Rect(15.6, 15.6, 4.4, 4.4, 1.2, true),
            ],
            Symbol::Return => &[Stroke("M19 6V13H6M9.5 9.5L6 13L9.5 16.5")],
            Symbol::SidebarToggle => &[Rect(3.5, 5.0, 17.0, 14.0, 3.0, false), Stroke("M9.5 5V19")],
            Symbol::Sparkle => &[Fill("M12 3C13 8.5 15.5 11 21 12C15.5 13 13 15.5 12 21C11 15.5 8.5 13 3 12C8.5 11 11 8.5 12 3Z")],
            Symbol::Drag => &[Circle(9.0, 7.0, 1.4, true), Circle(15.0, 7.0, 1.4, true), Circle(9.0, 12.0, 1.4, true), Circle(15.0, 12.0, 1.4, true), Circle(9.0, 17.0, 1.4, true), Circle(15.0, 17.0, 1.4, true)],
            Symbol::Message => &[Fill("M12 5C16.4 5 20 7.8 20 11.3C20 14.8 16.4 17.6 12 17.6C11.1 17.6 10.2 17.5 9.4 17.2L5.6 19L6.6 15.8C5 14.6 4 13 4 11.3C4 7.8 7.6 5 12 5Z")],
            Symbol::Compass => &[Circle(12.0, 12.0, 7.5, false), Fill("M15.2 8.8L13.2 13.2L8.8 15.2L10.8 10.8Z")],
            Symbol::Music => &[Stroke("M10 17.5V7.2L18 5.5V15.3"), Circle(8.0, 17.5, 2.0, true), Circle(16.0, 15.3, 2.0, true)],
            Symbol::ViewIcons => &[
                Rect(3.5, 3.5, 7.2, 7.2, 1.8, false),
                Rect(13.3, 3.5, 7.2, 7.2, 1.8, false),
                Rect(3.5, 13.3, 7.2, 7.2, 1.8, false),
                Rect(13.3, 13.3, 7.2, 7.2, 1.8, false),
            ],
            Symbol::ViewList => &[Stroke("M4 6.5H6M9 6.5H20M4 12H6M9 12H20M4 17.5H6M9 17.5H20")],
            Symbol::ViewColumns => &[Rect(3.0, 4.5, 18.0, 15.0, 2.5, false), Stroke("M9 4.5V19.5M15 4.5V19.5")],
            Symbol::ViewGallery => &[
                Rect(4.0, 3.5, 16.0, 11.5, 2.0, false),
                Rect(4.0, 17.2, 4.2, 3.2, 0.8, false),
                Rect(9.9, 17.2, 4.2, 3.2, 0.8, false),
                Rect(15.8, 17.2, 4.2, 3.2, 0.8, false),
            ],
            Symbol::NewFolder => &[
                Stroke("M3.5 7.5A2 2 0 0 1 5.5 5.5H9.5L11.5 7.8H18.5A2 2 0 0 1 20.5 9.8V17.5A2 2 0 0 1 18.5 19.5H5.5A2 2 0 0 1 3.5 17.5Z"),
                Stroke("M12 11V16.5M9.25 13.75H14.75"),
            ],
            Symbol::Sort => &[Stroke("M8 5V19M8 19L5 16M8 19L11 16M16 19V5M16 5L13 8M16 5L19 8")],
            Symbol::Tag => &[
                Stroke("M4.5 12.2V5.5A1 1 0 0 1 5.5 4.5H12.2L19.5 11.8A1.4 1.4 0 0 1 19.5 13.8L13.8 19.5A1.4 1.4 0 0 1 11.8 19.5Z"),
                Circle(8.5, 8.5, 1.3, true),
            ],
            Symbol::Inspector => &[Rect(3.5, 5.0, 17.0, 14.0, 3.0, false), Stroke("M14.5 5V19")],
            Symbol::Copy => &[
                Rect(8.0, 8.0, 12.0, 12.0, 2.2, false),
                Stroke("M15.5 8V6A2 2 0 0 0 13.5 4H6A2 2 0 0 0 4 6V13.5A2 2 0 0 0 6 15.5H8"),
            ],
            Symbol::More => &[Circle(6.0, 12.0, 1.5, true), Circle(12.0, 12.0, 1.5, true), Circle(18.0, 12.0, 1.5, true)],
            Symbol::Drive => &[Rect(3.5, 6.0, 17.0, 12.0, 2.8, false), Stroke("M3.5 13.5H20.5"), Circle(16.5, 15.8, 0.9, true)],
            Symbol::Usb => &[Rect(7.5, 8.5, 9.0, 11.5, 2.0, false), Stroke("M9.5 8.5V4.5H14.5V8.5M10.8 6.5H11.3M12.7 6.5H13.2")],
            Symbol::Cloud => &[Stroke("M7.5 18.5H17A3.8 3.8 0 0 0 17.5 11A5 5 0 0 0 7.8 9.6A4.2 4.2 0 0 0 7.5 18.5Z")],
            Symbol::Home => &[Stroke("M4 11L12 4.5L20 11M6.5 9.2V19.5H17.5V9.2")],
            Symbol::Desktop => &[Rect(3.5, 4.5, 17.0, 12.0, 2.2, false), Stroke("M8.5 19.5H15.5M12 16.5V19.5")],
            Symbol::Download => &[Stroke("M12 4.5V14.5M8 10.5L12 14.5L16 10.5M4.5 16.5V18.5A1.5 1.5 0 0 0 6 20H18A1.5 1.5 0 0 0 19.5 18.5V16.5")],
            Symbol::Star => &[Stroke("M12 3.8L14.5 9L20.2 9.8L16 13.8L17 19.5L12 16.8L7 19.5L8 13.8L3.8 9.8L9.5 9Z")],
            Symbol::External => &[Stroke("M14 4.5H19.5V10M19.5 4.5L11 13M10.5 6.5H6A1.5 1.5 0 0 0 4.5 8V18A1.5 1.5 0 0 0 6 19.5H16A1.5 1.5 0 0 0 17.5 18V13.5")],
            Symbol::Terminal => &[Rect(3.5, 5.0, 17.0, 14.0, 2.6, false), Stroke("M7.5 9.5L10.5 12L7.5 14.5M12 14.5H16.5")],
        }
    }
}

/// A drawing command of path data, with absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    /// Two control points and the end.
    Cubic(f32, f32, f32, f32, f32, f32),
    /// Control point and end.
    Quad(f32, f32, f32, f32),
    /// Radii, rotation in degrees, large arc, clockwise (SVG sweep), end.
    Arc(f32, f32, f32, bool, bool, f32, f32),
    Close,
}

/// SVG path data (absolute and relative M L H V C Q A Z) as absolute segments; `None` when it cannot be read.
pub fn parse(path: &str) -> Option<Vec<Segment>> {
    let mut out = Vec::new();
    let bytes = path.as_bytes();
    let mut at = 0;
    let mut command = 0u8;
    let (mut x, mut y, mut start) = (0.0f32, 0.0f32, (0.0f32, 0.0f32));
    let skip = |at: &mut usize| {
        while *at < bytes.len() && (bytes[*at].is_ascii_whitespace() || bytes[*at] == b',') {
            *at += 1;
        }
    };
    let number = |at: &mut usize| -> Option<f32> {
        skip(at);
        let from = *at;
        if *at < bytes.len() && (bytes[*at] == b'-' || bytes[*at] == b'+') {
            *at += 1;
        }
        let mut dot = false;
        while *at < bytes.len() && (bytes[*at].is_ascii_digit() || bytes[*at] == b'.' && !dot) {
            dot |= bytes[*at] == b'.';
            *at += 1;
        }
        path.get(from..*at)?.parse().ok()
    };
    loop {
        skip(&mut at);
        if at >= bytes.len() {
            return Some(out);
        }
        if bytes[at].is_ascii_alphabetic() {
            command = bytes[at];
            at += 1;
        } else if command == 0 || command.eq_ignore_ascii_case(&b'Z') {
            return None;
        }
        let relative = command.is_ascii_lowercase();
        let (bx, by) = if relative { (x, y) } else { (0.0, 0.0) };
        match command.to_ascii_uppercase() {
            b'M' => {
                (x, y) = (bx + number(&mut at)?, by + number(&mut at)?);
                start = (x, y);
                out.push(Segment::Move(x, y));
                // further pairs are lines
                command = if relative { b'l' } else { b'L' };
            }
            b'L' => {
                (x, y) = (bx + number(&mut at)?, by + number(&mut at)?);
                out.push(Segment::Line(x, y));
            }
            b'H' => {
                x = bx + number(&mut at)?;
                out.push(Segment::Line(x, y));
            }
            b'V' => {
                y = by + number(&mut at)?;
                out.push(Segment::Line(x, y));
            }
            b'C' => {
                let (x1, y1) = (bx + number(&mut at)?, by + number(&mut at)?);
                let (x2, y2) = (bx + number(&mut at)?, by + number(&mut at)?);
                (x, y) = (bx + number(&mut at)?, by + number(&mut at)?);
                out.push(Segment::Cubic(x1, y1, x2, y2, x, y));
            }
            b'Q' => {
                let (x1, y1) = (bx + number(&mut at)?, by + number(&mut at)?);
                (x, y) = (bx + number(&mut at)?, by + number(&mut at)?);
                out.push(Segment::Quad(x1, y1, x, y));
            }
            b'A' => {
                let (rx, ry, rotation) = (number(&mut at)?, number(&mut at)?, number(&mut at)?);
                let large = number(&mut at)? != 0.0;
                let sweep = number(&mut at)? != 0.0;
                (x, y) = (bx + number(&mut at)?, by + number(&mut at)?);
                out.push(Segment::Arc(rx, ry, rotation, large, sweep, x, y));
            }
            b'Z' => {
                out.push(Segment::Close);
                (x, y) = start;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_has_readable_parts_inside_the_grid() {
        for symbol in Symbol::ALL {
            assert!(!symbol.parts().is_empty(), "{symbol:?}");
            for part in symbol.parts() {
                match *part {
                    Stroke(path) | Fill(path) => {
                        let segments = parse(path).unwrap_or_else(|| panic!("{symbol:?}: {path}"));
                        assert!(matches!(segments.first(), Some(Segment::Move(..))), "{symbol:?}");
                        for segment in segments {
                            let end = match segment {
                                Segment::Move(x, y) | Segment::Line(x, y) | Segment::Cubic(.., x, y) | Segment::Quad(.., x, y) | Segment::Arc(.., x, y) => (x, y),
                                Segment::Close => continue,
                            };
                            assert!((0.0..=24.0).contains(&end.0) && (0.0..=24.0).contains(&end.1), "{symbol:?}: {end:?}");
                        }
                    }
                    Circle(x, y, r, _) => assert!(x - r >= 0.0 && x + r <= 24.0 && y - r >= 0.0 && y + r <= 24.0, "{symbol:?}"),
                    Rect(x, y, w, h, _, _) => assert!(x >= 0.0 && y >= 0.0 && x + w <= 24.0 && y + h <= 24.0, "{symbol:?}"),
                }
            }
        }
    }

    #[test]
    fn path_data_is_read_with_relative_and_repeated_commands() {
        assert_eq!(
            parse("M1 2l3 0 0 4h-2v.5z m1,1 L5-1").unwrap(),
            [
                Segment::Move(1.0, 2.0),
                Segment::Line(4.0, 2.0),
                Segment::Line(4.0, 6.0),
                Segment::Line(2.0, 6.0),
                Segment::Line(2.0, 6.5),
                Segment::Close,
                Segment::Move(2.0, 3.0),
                Segment::Line(5.0, -1.0),
            ]
        );
        assert_eq!(parse("M0 0a2 3 10 0 1 4 4").unwrap()[1], Segment::Arc(2.0, 3.0, 10.0, false, true, 4.0, 4.0));
        assert_eq!(parse("5 5"), None);
        assert_eq!(parse("M0 0 X"), None);
        assert_eq!(parse("M0"), None);
    }
}
