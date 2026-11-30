//! The pieces every Macify window is made of, so they look the same everywhere (PLAN.md section 12): grouped rows,
//! sidebar items, the toolbar and its glass capsules.

use crate::{
    geometry::Insets,
    icons::Symbol,
    node::{Align, Glass, Ink, Justify, Len, Node, Paint, Role, TextStyle},
    theme::Color,
};

/// The height of a window's toolbar.
pub const TOOLBAR: f32 = 52.0;
/// The widest a column of settings or text gets (PLAN.md section 7: forms keep a comfortable width).
pub const PAGE_WIDTH: f32 = 680.0;

/// Rows in one rounded card, hairlines between them.
pub fn group(rows: impl IntoIterator<Item = Node>) -> Node {
    let mut card = Node::column().paint(Paint::Card).radius(12.0).role(Role::Group);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(Node::column().padding(Insets::new(14.0, 0.0, 14.0, 0.0)).child(Node::divider().h(1.0)));
        }
        card = card.child(row);
    }
    card
}

pub fn group_title(text: impl Into<String>) -> Node {
    Node::column().padding(Insets::new(14.0, 0.0, 14.0, 6.0)).child(Node::text(text, TextStyle::new(12.0, 700).color(Ink::Dim)))
}

/// A label (and help below it) on the left, a control on the right.
pub fn form_row(label: impl Into<String>, help: Option<String>, control: Node) -> Node {
    let label = label.into();
    let mut text = Node::column().gap(2.0).fill_width().child(Node::text(label.clone(), TextStyle::label().wrapping()));
    if let Some(help) = help {
        text = text.child(Node::text(help, TextStyle::help().size(11.5)));
    }
    let control = if control.name.is_none() { control.name(label) } else { control };
    Node::row().padding(Insets::xy(14.0, 10.0)).gap(14.0).min_height(44.0).child(text).child(control)
}

/// A label on the left, a value on the right (About, details).
pub fn value_row(label: impl Into<String>, value: impl Into<String>) -> Node {
    let (label, value) = (label.into(), value.into());
    Node::row()
        .padding(Insets::xy(14.0, 11.0))
        .gap(14.0)
        .child(Node::text(label, TextStyle::body().color(Ink::Dim)))
        .child(Node::text(value, TextStyle::body().align(Align::End).lines(2)).fill_width())
}

pub fn sidebar_title(text: impl Into<String>) -> Node {
    Node::column().padding(Insets::new(8.0, 12.0, 8.0, 4.0)).child(Node::text(text, TextStyle::new(11.0, 700).color(Ink::Dim)))
}

/// A row of a sidebar: a coloured symbol and a name.
pub fn sidebar_item(id: impl Into<String>, symbol: Symbol, color: Color, label: impl Into<String>, selected: bool, compact: bool) -> Node {
    let label = label.into();
    let mut row = Node::row().gap(9.0).padding(Insets::xy(6.0, 0.0)).height(Len::Fill(1.0)).child(Node::tile(symbol, 20.0, color));
    if !compact {
        row = row.child(Node::text(label.clone(), TextStyle::label()).fill_width());
    } else {
        row = row.justify(Justify::Center);
    }
    Node::pressable(id).h(30.0).radius(8.0).hover(Paint::Fill).selected(selected).role(Role::TabItem).name(label).child(row)
}

/// A glass capsule holding toolbar controls, which lose their own backgrounds inside it.
pub fn capsule(children: impl IntoIterator<Item = Node>) -> Node {
    Node::row().h(36.0).radius(18.0).glass(Glass::regular()).children(children.into_iter().map(Node::flat))
}

/// The toolbar's search field: a capsule of its own.
pub fn search_capsule(id: impl Into<String>, value: impl Into<String>, placeholder: impl Into<String>, width: f32) -> Node {
    let field = Node::search(id, value, placeholder).fill_width().height(Len::Fill(1.0));
    capsule([field]).w(width)
}

/// The window's toolbar over the content: drag to move the window. While content is scrolled under it, it gets the
/// solid strip of macOS 27 (not a second layer of glass).
pub fn toolbar(children: impl IntoIterator<Item = Node>, scrolled: bool, strip: Color) -> Node {
    let bar = Node::row()
        .id("toolbar")
        .h(TOOLBAR)
        .padding(Insets::xy(12.0, 8.0))
        .gap(8.0)
        .drag_region()
        .paint(if scrolled { Paint::Solid(strip.alpha(0.92)) } else { Paint::None })
        .children(children);
    if scrolled {
        Node::column().child(bar).child(Node::divider().h(1.0))
    } else {
        Node::column().child(bar)
    }
}

/// Macify's badge: a window with a Dock, on the Golden Gate colors.
pub fn badge(size: f32) -> Node {
    Node::stack()
        .w(size)
        .h(size)
        .radius(size * 0.26)
        .paint(Paint::Gradient(Color::rgb(111, 132, 201), Color::rgb(42, 35, 70)))
        .align(Align::Center)
        .justify(Justify::Center)
        .child(Node::icon(Symbol::Macify, size * 0.64, Ink::Custom(Color::white(1.0))).self_align(Align::Center))
}

/// What a screen shows when it has nothing: a symbol and a sentence.
pub fn empty_state(symbol: Symbol, text: impl Into<String>) -> Node {
    Node::column()
        .gap(10.0)
        .padding(24.0)
        .align(Align::Center)
        .child(Node::icon(symbol, 32.0, Ink::Faint))
        .child(Node::text(text, TextStyle::body().color(Ink::Dim).align(Align::Center).wrapping()))
}
