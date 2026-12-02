//! Placing a view's nodes: a small flexbox in DIP. Lists build only their visible rows.

use crate::{
    geometry::{Point, Rect, Size},
    node::{Align, Direction, FieldKind, Justify, Kind, Len, Node, Paint},
    text::Measure,
};

/// One placed node. Items are in drawing order: a parent before its children, later ones on top.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    /// The app chose the id (otherwise it is made from the node's place in the tree).
    pub named: bool,
    /// The node without its children.
    pub node: Node,
    pub rect: Rect,
    /// What of it may be seen (scrollers cut it).
    pub clip: Rect,
    pub parent: Option<usize>,
    /// The nearest item (itself or above) that is glass.
    pub glass: Option<usize>,
    /// Part of the popup menu drawn over everything.
    pub overlay: bool,
    /// The list and row this belongs to.
    pub row: Option<(String, usize)>,
    /// What scrolls inside (scrollers and lists).
    pub content: Size,
    pub scroll: f32,
    pub opacity: f32,
}

impl Item {
    pub fn scrolls(&self) -> bool {
        matches!(self.node.kind, Kind::Scroll | Kind::ScrollX | Kind::List { .. })
    }

    pub fn is_horizontal(&self) -> bool {
        matches!(self.node.kind, Kind::ScrollX)
    }

    /// The most it can scroll.
    pub fn reach(&self) -> f32 {
        let view = self.rect.inset(self.node.padding);
        if self.is_horizontal() {
            (self.content.w - view.w).max(0.0)
        } else {
            (self.content.h - view.h).max(0.0)
        }
    }

    /// Whether the pointer stops on it: it draws something or reacts, so what is under it is covered.
    fn solid(&self) -> bool {
        let container = matches!(self.node.kind, Kind::Flex(_) | Kind::Stack | Kind::Grid { .. } | Kind::Spacer);
        !container || self.node.paint != Paint::None || self.node.glass.is_some() || self.node.drag || self.node.interactive()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub items: Vec<Item>,
}

/// What a point of the window is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hit {
    /// The control that reacts.
    pub target: Option<usize>,
    /// The list row under the pointer.
    pub row: Option<(String, usize)>,
    /// An area that moves the window.
    pub drag: bool,
    /// Something is there (a click on nothing dismisses panels).
    pub covered: bool,
}

impl Layout {
    pub fn find(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.find(id).map(|index| &self.items[index])
    }

    /// The item and everything above it.
    pub fn chain(&self, index: usize) -> impl Iterator<Item = &Item> {
        std::iter::successors(Some(&self.items[index]), |item| item.parent.map(|parent| &self.items[parent]))
    }

    pub fn hit(&self, at: Point) -> Hit {
        let passive = |index: usize| self.chain(index).any(|item| item.node.passive);
        let top = (0..self.items.len()).rev().find(|&index| {
            let item = &self.items[index];
            item.rect.contains(at) && item.clip.contains(at) && item.solid() && !passive(index)
        });
        let Some(mut index) = top else { return Hit::default() };
        let row = self.items[index].row.clone();
        let mut drag = false;
        loop {
            let item = &self.items[index];
            if item.node.interactive() {
                return Hit { target: Some(index), row, drag: false, covered: true };
            }
            // a disabled control swallows the click rather than moving the window
            if !item.node.enabled && !matches!(item.node.kind, Kind::Flex(_) | Kind::Stack) {
                return Hit { target: None, row, drag: false, covered: true };
            }
            drag |= item.node.drag;
            match item.parent {
                Some(parent) => index = parent,
                None => return Hit { target: None, row, drag, covered: true },
            }
        }
    }

    /// The innermost vertical scroller under the point that has something to scroll.
    pub fn scroller(&self, at: Point) -> Option<usize> {
        // under a sheet nothing scrolls
        let modal = self.items.iter().any(|item| item.node.modal);
        (0..self.items.len()).rev().find(|&index| {
            let item = &self.items[index];
            item.scrolls() && !item.is_horizontal() && item.reach() > 0.0 && item.rect.contains(at) && item.clip.contains(at) && (!modal || item.overlay)
        })
    }

    /// The innermost horizontal scroller under the point that has something to scroll.
    pub fn scroller_x(&self, at: Point) -> Option<usize> {
        let modal = self.items.iter().any(|item| item.node.modal);
        (0..self.items.len()).rev().find(|&index| {
            let item = &self.items[index];
            item.is_horizontal() && item.reach() > 0.0 && item.rect.contains(at) && item.clip.contains(at) && (!modal || item.overlay)
        })
    }

    /// The ids Tab goes through, in order. A popup that is open keeps the keyboard.
    pub fn focus_order(&self) -> Vec<&str> {
        let overlay = self.items.iter().any(|item| item.overlay && item.node.takes_focus());
        self.items
            .iter()
            .filter(|item| item.node.takes_focus() && item.overlay == overlay && !item.rect.is_empty())
            .map(|item| item.id.as_str())
            .collect()
    }
}

pub struct Placer<'a> {
    pub measure: &'a mut dyn Measure,
    /// Builds row `index` of a list.
    pub rows: &'a mut dyn FnMut(&str, usize) -> Node,
    /// How far a scroller is scrolled.
    pub offset: &'a dyn Fn(&str) -> f32,
}

/// What an item inherits from the one above.
#[derive(Clone)]
struct Inherited {
    clip: Rect,
    parent: Option<usize>,
    glass: Option<usize>,
    overlay: bool,
    row: Option<(String, usize)>,
    enabled: bool,
    opacity: f32,
}

/// Rows built above and below the visible ones, so a fast scroll has them ready.
const OVERSCAN: usize = 1;

impl Placer<'_> {
    /// Place `root` in `bounds` on top of what `layout` already holds.
    pub fn place(&mut self, root: Node, bounds: Rect, overlay: bool, layout: &mut Layout) {
        let id = if overlay { "overlay" } else { "root" };
        let inherited = Inherited { clip: bounds, parent: None, glass: None, overlay, row: None, enabled: true, opacity: 1.0 };
        self.arrange(root, bounds, id.to_owned(), &inherited, layout);
    }

    /// The size a node would like when at most `available` wide.
    pub fn measure(&mut self, node: &Node, available: f32) -> Size {
        let width = match node.width {
            Len::Px(width) => width,
            _ => available.min(node.max_width),
        };
        let inner = (width - node.padding.horizontal()).max(0.0);
        let content = self.content(node, inner);
        let w = match node.width {
            Len::Px(width) => width,
            _ => (content.w + node.padding.horizontal()).max(node.min_width).min(node.max_width),
        };
        let h = match node.height {
            Len::Px(height) => height,
            _ => (content.h + node.padding.vertical()).max(node.min_height),
        };
        Size::new(w, h)
    }

    fn content(&mut self, node: &Node, inner: f32) -> Size {
        match &node.kind {
            Kind::Flex(Direction::Row) => self.row_size(node, inner),
            Kind::ScrollX => self.row_size(node, f32::INFINITY),
            Kind::Flex(Direction::Column) | Kind::Scroll | Kind::Pressable => self.column_size(node, inner),
            Kind::Stack => node.children.iter().fold(Size::default(), |size, child| {
                let child = self.measure(child, inner);
                Size::new(size.w.max(child.w), size.h.max(child.h))
            }),
            Kind::Grid { column, row_height } => {
                let columns = columns(inner, *column, node.gap, node.children.len());
                let rows = node.children.len().div_ceil(columns.max(1));
                let width = if inner.is_finite() { inner } else { columns as f32 * (column + node.gap) - node.gap };
                Size::new(width, (rows as f32 * (row_height + node.gap) - node.gap).max(0.0))
            }
            Kind::Text { text, style } => self.measure.size(text, style, inner),
            Kind::Button { label, symbol, kind } => {
                use crate::node::ButtonKind;
                if label.is_empty() {
                    let side = if *kind == ButtonKind::Toolbar { 36.0 } else { 28.0 };
                    return Size::new(side, side);
                }
                let text = self.measure.size(label, &crate::node::TextStyle::label(), f32::INFINITY).w;
                let symbol = if symbol.is_some() { 22.0 } else { 0.0 };
                let pad = if *kind == ButtonKind::Plain { 16.0 } else { 26.0 };
                let height = match kind {
                    ButtonKind::Plain => 24.0,
                    ButtonKind::Toolbar => 36.0,
                    _ => 28.0,
                };
                Size::new(text + symbol + pad, height)
            }
            Kind::Toggle { .. } => Size::new(38.0, 22.0),
            Kind::Slider { .. } => Size::new(160.0, 22.0),
            Kind::Segmented { options, .. } => {
                let widest = options.iter().map(|option| self.measure.size(option, &crate::node::TextStyle::label(), f32::INFINITY).w).fold(0.0, f32::max);
                Size::new((widest + 22.0) * options.len() as f32 + 4.0, 28.0)
            }
            Kind::Popup { options, .. } => {
                let widest = options.iter().map(|option| self.measure.size(option, &crate::node::TextStyle::label(), f32::INFINITY).w).fold(0.0, f32::max);
                Size::new(widest + 40.0, 26.0)
            }
            Kind::Stepper { text, .. } => {
                let width = self.measure.size(text, &crate::node::TextStyle::label(), f32::INFINITY).w.max(56.0);
                Size::new(width + 60.0, 26.0)
            }
            Kind::Swatches { colors, .. } => Size::new((colors.len() as f32 * 28.0 - 8.0).max(0.0), 20.0),
            Kind::Field { kind, .. } => match kind {
                FieldKind::Line => Size::new(200.0, 28.0),
                FieldKind::Search => Size::new(200.0, 30.0),
                FieldKind::Area => Size::new(240.0, 84.0),
                FieldKind::Bare(size) => Size::new(240.0, size * 1.5),
            },
            Kind::Icon { size, .. } | Kind::Image { size, .. } => Size::new(*size, *size),
            Kind::List { count, row_height, .. } => Size::new(if inner.is_finite() { inner } else { 200.0 }, *count as f32 * row_height),
            Kind::Spacer => Size::default(),
            Kind::Divider => Size::new(1.0, 1.0),
            Kind::TrafficLights => Size::new(52.0, 14.0),
            Kind::Progress { .. } => Size::new(120.0, 6.0),
            Kind::Drawing(_) => Size::new(64.0, 64.0),
        }
    }

    fn column_size(&mut self, node: &Node, inner: f32) -> Size {
        let mut size = Size::default();
        for child in &node.children {
            let child_size = self.measure(child, inner);
            size.w = size.w.max(child_size.w);
            size.h += child_size.h;
        }
        size.h += node.gap * node.children.len().saturating_sub(1) as f32;
        size
    }

    /// The widths of a row's children in `room`: fixed and content widths first, fill children share the rest, and
    /// text and containers give way when it is too narrow.
    fn row_widths(&mut self, node: &Node, room: f32) -> Vec<f32> {
        let gaps = node.gap * node.children.len().saturating_sub(1) as f32;
        let mut widths = vec![0.0; node.children.len()];
        let mut used = gaps;
        let mut weights = 0.0;
        for (index, child) in node.children.iter().enumerate() {
            match child.width {
                Len::Fill(weight) => weights += weight,
                _ => {
                    widths[index] = self.measure(child, room).w;
                    used += widths[index];
                }
            }
        }
        if weights > 0.0 {
            let remaining = if room.is_finite() { (room - used).max(0.0) } else { 0.0 };
            for (index, child) in node.children.iter().enumerate() {
                if let Len::Fill(weight) = child.width {
                    widths[index] = if room.is_finite() {
                        (remaining * weight / weights).max(child.min_width).min(child.max_width)
                    } else {
                        self.measure(child, room).w
                    };
                }
            }
        }
        let excess = widths.iter().sum::<f32>() + gaps - room;
        if excess > 0.5 && room.is_finite() {
            let gives = |child: &Node| child.width == Len::Auto && matches!(child.kind, Kind::Text { .. } | Kind::Flex(_) | Kind::Stack | Kind::Field { .. } | Kind::Slider { .. });
            let spare: f32 = node.children.iter().zip(&widths).filter(|(child, _)| gives(child)).map(|(child, width)| (width - child.min_width).max(0.0)).sum();
            if spare > 0.0 {
                let share = (excess / spare).min(1.0);
                for (child, width) in node.children.iter().zip(widths.iter_mut()) {
                    if gives(child) {
                        *width -= (*width - child.min_width).max(0.0) * share;
                    }
                }
            }
        }
        widths
    }

    fn row_size(&mut self, node: &Node, inner: f32) -> Size {
        let widths = self.row_widths(node, inner);
        let gaps = node.gap * node.children.len().saturating_sub(1) as f32;
        let mut height = 0.0f32;
        let mut natural = gaps;
        for (child, width) in node.children.iter().zip(widths) {
            let size = self.measure(child, width);
            height = height.max(size.h);
            // a fill child counts with what it would like, not with the room it was given
            natural += if matches!(child.width, Len::Fill(_)) { self.measure(child, f32::INFINITY).w.min(inner) } else { width };
        }
        Size::new(natural, height)
    }

    fn arrange(&mut self, mut node: Node, rect: Rect, id: String, inherited: &Inherited, layout: &mut Layout) {
        let rect = rect.offset(node.offset.0, node.offset.1);
        let children = std::mem::take(&mut node.children);
        let named = node.id.is_some();
        let id = node.id.clone().unwrap_or(id);
        node.enabled &= inherited.enabled;
        let overlay = inherited.overlay || node.modal;
        let index = layout.items.len();
        let glass = if node.glass.is_some() { Some(index) } else { inherited.glass };
        let content = rect.inset(node.padding);
        let next = Inherited {
            // a scroller cuts at its edges, not at its padding: content passes under a toolbar the padding makes
            // room for
            clip: if matches!(node.kind, Kind::Scroll | Kind::ScrollX | Kind::List { .. }) { inherited.clip.intersect(rect) } else { inherited.clip },
            parent: Some(index),
            glass,
            overlay,
            row: inherited.row.clone(),
            enabled: node.enabled,
            opacity: inherited.opacity * node.opacity,
        };
        layout.items.push(Item {
            id: id.clone(),
            named,
            node: node.clone(),
            rect,
            clip: inherited.clip,
            parent: inherited.parent,
            glass,
            overlay,
            row: inherited.row.clone(),
            content: Size::new(content.w, content.h),
            scroll: 0.0,
            opacity: next.opacity,
        });
        match node.kind {
            Kind::Flex(Direction::Row) => {
                let holder = Node { children, ..node.clone() };
                self.arrange_row(holder, content, &id, &next, layout);
            }
            Kind::Flex(Direction::Column) | Kind::Pressable => {
                let holder = Node { children, ..node.clone() };
                self.arrange_column(holder, content, &id, &next, layout);
            }
            Kind::Stack => {
                for (child_index, child) in children.into_iter().enumerate() {
                    let size = self.measure(&child, content.w);
                    let align = child.self_align.or(node.align).unwrap_or(Align::Stretch);
                    let w = match child.width {
                        Len::Px(width) => width,
                        Len::Fill(_) => content.w,
                        Len::Auto if align == Align::Stretch => content.w,
                        Len::Auto => size.w.min(content.w),
                    };
                    let h = match child.height {
                        Len::Px(height) => height,
                        Len::Fill(_) => content.h,
                        Len::Auto if node.justify == Justify::Start && align == Align::Stretch => content.h,
                        Len::Auto => size.h.min(content.h),
                    };
                    let x = content.x + offset(align, content.w - w);
                    let y = content.y
                        + match node.justify {
                            Justify::Start | Justify::Between => 0.0,
                            Justify::Center => (content.h - h) / 2.0,
                            Justify::End => content.h - h,
                        };
                    self.arrange(child, Rect::new(x, y, w, h), format!("{id}/{child_index}"), &next, layout);
                }
            }
            Kind::Grid { column, row_height } => {
                let columns = columns(content.w, column, node.gap, children.len()).max(1);
                let cell = (content.w - node.gap * (columns - 1) as f32) / columns as f32;
                for (child_index, child) in children.into_iter().enumerate() {
                    let x = content.x + (child_index % columns) as f32 * (cell + node.gap);
                    let y = content.y + (child_index / columns) as f32 * (row_height + node.gap);
                    self.arrange(child, Rect::new(x, y, cell, row_height), format!("{id}/{child_index}"), &next, layout);
                }
            }
            Kind::Scroll => {
                let holder = Node { children, padding: Default::default(), ..node.clone() };
                let natural = self.column_size(&holder, content.w).h;
                let reach = (natural - content.h).max(0.0);
                let scroll = (self.offset)(&id).clamp(0.0, reach);
                layout.items[index].content = Size::new(content.w, natural);
                layout.items[index].scroll = scroll;
                let area = Rect::new(content.x, content.y - scroll, content.w, natural.max(content.h));
                self.arrange_column(holder, area, &id, &next, layout);
            }
            Kind::ScrollX => {
                let holder = Node { children, padding: Default::default(), ..node.clone() };
                let natural = self.row_size(&holder, f32::INFINITY).w;
                let reach = (natural - content.w).max(0.0);
                let scroll = (self.offset)(&id).clamp(0.0, reach);
                layout.items[index].content = Size::new(natural, content.h);
                layout.items[index].scroll = scroll;
                let area = Rect::new(content.x - scroll, content.y, natural.max(content.w), content.h);
                self.arrange_row(holder, area, &id, &next, layout);
            }
            Kind::List { count, row_height, .. } => {
                let natural = count as f32 * row_height;
                let scroll = (self.offset)(&id).clamp(0.0, (natural - content.h).max(0.0));
                layout.items[index].content = Size::new(content.w, natural);
                layout.items[index].scroll = scroll;
                if row_height <= 0.0 || rect.h <= 0.0 {
                    return;
                }
                // the rows that show anywhere in the list's own rectangle, padding included
                let from = scroll - node.padding.top;
                let first = ((from / row_height).floor().max(0.0) as usize).saturating_sub(OVERSCAN);
                let last = ((((from + rect.h) / row_height).ceil().max(0.0)) as usize + OVERSCAN).min(count);
                for row in first..last {
                    let child = (self.rows)(&id, row);
                    let y = content.y - scroll + row as f32 * row_height;
                    let inside = Inherited { row: Some((id.clone(), row)), ..next.clone() };
                    self.arrange(child, Rect::new(content.x, y, content.w, row_height), format!("{id}#{row}"), &inside, layout);
                }
            }
            _ => {}
        }
    }

    fn arrange_row(&mut self, node: Node, content: Rect, id: &str, next: &Inherited, layout: &mut Layout) {
        let widths = self.row_widths(&node, content.w);
        let used: f32 = widths.iter().sum::<f32>() + node.gap * node.children.len().saturating_sub(1) as f32;
        let free = (content.w - used).max(0.0);
        let (mut x, extra) = match node.justify {
            Justify::Start => (content.x, 0.0),
            Justify::Center => (content.x + free / 2.0, 0.0),
            Justify::End => (content.x + free, 0.0),
            Justify::Between => (content.x, free / node.children.len().saturating_sub(1).max(1) as f32),
        };
        for (index, (child, width)) in node.children.into_iter().zip(widths).enumerate() {
            let align = child.self_align.or(node.align).unwrap_or(Align::Center);
            let height = match child.height {
                Len::Px(height) => height,
                Len::Fill(_) => content.h,
                Len::Auto if align == Align::Stretch => content.h,
                Len::Auto => self.measure(&child, width).h.min(content.h),
            };
            let y = content.y + offset(align, content.h - height);
            self.arrange(child, Rect::new(x, y, width, height), format!("{id}/{index}"), next, layout);
            x += width + node.gap + extra;
        }
    }

    fn arrange_column(&mut self, node: Node, content: Rect, id: &str, next: &Inherited, layout: &mut Layout) {
        let align_default = node.align.unwrap_or(Align::Stretch);
        let mut sizes = Vec::with_capacity(node.children.len());
        let mut used = node.gap * node.children.len().saturating_sub(1) as f32;
        let mut weights = 0.0;
        for child in &node.children {
            let align = child.self_align.unwrap_or(align_default);
            let width = match child.width {
                Len::Px(width) => width,
                Len::Fill(_) => content.w.min(child.max_width),
                Len::Auto if align == Align::Stretch => content.w.min(child.max_width),
                Len::Auto => self.measure(child, content.w).w.min(content.w),
            };
            let height = match child.height {
                Len::Px(height) => height,
                Len::Fill(weight) => {
                    weights += weight;
                    0.0
                }
                Len::Auto => self.measure(child, width).h,
            };
            used += height;
            sizes.push((width, height, align));
        }
        let mut free = (content.h - used).max(0.0);
        if weights > 0.0 {
            for (child, size) in node.children.iter().zip(sizes.iter_mut()) {
                if let Len::Fill(weight) = child.height {
                    size.1 = (free * weight / weights).max(child.min_height);
                }
            }
            free = 0.0;
        }
        let (mut y, extra) = match node.justify {
            Justify::Start => (content.y, 0.0),
            Justify::Center => (content.y + free / 2.0, 0.0),
            Justify::End => (content.y + free, 0.0),
            Justify::Between => (content.y, free / node.children.len().saturating_sub(1).max(1) as f32),
        };
        for (index, (child, (width, height, align))) in node.children.into_iter().zip(sizes).enumerate() {
            // a child narrower than its column (a capped width) sits where the column aligns it, centred if stretched
            let spare = content.w - width;
            let x = content.x + if align == Align::Stretch { spare / 2.0 } else { offset(align, spare) };
            self.arrange(child, Rect::new(x, y, width, height), format!("{id}/{index}"), next, layout);
            y += height + node.gap + extra;
        }
    }
}

fn offset(align: Align, spare: f32) -> f32 {
    match align {
        Align::Start | Align::Stretch => 0.0,
        Align::Center => spare / 2.0,
        Align::End => spare,
    }
}

fn columns(width: f32, column: f32, gap: f32, count: usize) -> usize {
    if !width.is_finite() {
        return count.max(1);
    }
    (((width + gap) / (column + gap).max(1.0)).floor() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{node::TextStyle, text::Fixed};

    fn place(root: Node, w: f32, h: f32) -> Layout {
        place_scrolled(root, w, h, 0.0)
    }

    fn place_scrolled(root: Node, w: f32, h: f32, scroll: f32) -> Layout {
        let mut layout = Layout::default();
        let mut measure = Fixed;
        let mut rows = |_: &str, row: usize| Node::row().child(Node::text(format!("row {row}"), TextStyle::body()));
        let offset = move |_: &str| scroll;
        Placer { measure: &mut measure, rows: &mut rows, offset: &offset }.place(root, Rect::new(0.0, 0.0, w, h), false, &mut layout);
        layout
    }

    fn rect(layout: &Layout, id: &str) -> Rect {
        layout.item(id).unwrap_or_else(|| panic!("no item {id}")).rect
    }

    #[test]
    fn a_sidebar_and_content_share_the_width() {
        let root = Node::row()
            .align(Align::Stretch)
            .child(Node::column().id("side").w(200.0))
            .child(Node::column().id("main").fill_width());
        let layout = place(root, 900.0, 600.0);
        assert_eq!(rect(&layout, "side"), Rect::new(0.0, 0.0, 200.0, 600.0));
        assert_eq!(rect(&layout, "main"), Rect::new(200.0, 0.0, 700.0, 600.0));
    }

    #[test]
    fn rows_centre_their_children_and_text_gives_way() {
        let root = Node::row()
            .padding(10.0)
            .gap(8.0)
            .child(Node::text("a very long label that does not fit", TextStyle::body()).id("label"))
            .child(Node::toggle("on", true));
        let layout = place(root, 120.0, 50.0);
        let toggle = rect(&layout, "on");
        assert_eq!(toggle, Rect::new(72.0, 14.0, 38.0, 22.0));
        assert_eq!(rect(&layout, "label").right(), 64.0, "the text shrinks, the control stays whole");
    }

    #[test]
    fn a_column_fills_and_justifies() {
        let root = Node::column()
            .gap(4.0)
            .child(Node::space(20.0).id("top"))
            .child(Node::stack().id("middle").fill_height())
            .child(Node::space(30.0).id("bottom"));
        let layout = place(root, 100.0, 200.0);
        assert_eq!(rect(&layout, "middle"), Rect::new(0.0, 24.0, 100.0, 142.0));
        assert_eq!(rect(&layout, "bottom").y, 170.0);
        let centred = Node::column().justify(Justify::Center).child(Node::stack().id("card").w(40.0).h(40.0));
        assert_eq!(rect(&place(centred, 100.0, 200.0), "card"), Rect::new(30.0, 80.0, 40.0, 40.0));
        let capped = Node::column().child(Node::stack().id("page").max_width(60.0).h(10.0));
        assert_eq!(rect(&place(capped, 100.0, 20.0), "page"), Rect::new(20.0, 0.0, 60.0, 10.0), "a capped page is centred");
    }

    #[test]
    fn a_list_builds_only_what_shows() {
        let list = Node::list("files", 100_000, 24.0, Some(3));
        let layout = place_scrolled(list, 300.0, 240.0, 24.0 * 5000.0);
        let rows: Vec<usize> = layout.items.iter().filter_map(|item| item.row.as_ref().map(|(_, row)| *row)).collect();
        assert_eq!((rows.first(), rows.last()), (Some(&4999), Some(&5010)));
        assert!(layout.items.len() < 40, "{}", layout.items.len());
        let first = layout.item("files#5000").unwrap();
        assert_eq!(first.rect.y, 0.0);
        assert_eq!(layout.item("files").unwrap().reach(), 100_000.0 * 24.0 - 240.0);
        // clamped to the end
        let end = place_scrolled(Node::list("files", 20, 24.0, None), 300.0, 240.0, 1e9);
        assert_eq!(end.item("files").unwrap().scroll, 240.0);
    }

    #[test]
    fn rows_pass_under_a_toolbar_the_padding_leaves_room_for() {
        let list = Node::list("files", 100, 20.0, None).padding(crate::geometry::Insets::new(0.0, 50.0, 0.0, 0.0));
        let layout = place_scrolled(list, 100.0, 150.0, 60.0);
        let rows: Vec<usize> = layout.items.iter().filter_map(|item| item.row.as_ref().map(|(_, row)| *row)).collect();
        assert_eq!(rows.first(), Some(&0), "rows above the content start still show under the toolbar");
        assert_eq!(layout.item("files#0").unwrap().rect.y, -10.0);
        assert_eq!(layout.item("files#0").unwrap().clip.y, 0.0);
        assert_eq!(layout.item("files").unwrap().reach(), 2000.0 - 100.0);
    }

    #[test]
    fn a_scroller_cuts_and_offsets_its_content() {
        let root = Node::scroll("page").children((0..20).map(|i| Node::space(30.0).id(format!("b{i}"))));
        let layout = place_scrolled(root, 200.0, 100.0, 45.0);
        assert_eq!(rect(&layout, "b1").y, -15.0);
        assert_eq!(layout.item("b1").unwrap().clip.y, 0.0);
        assert_eq!(layout.item("page").unwrap().reach(), 500.0);
    }

    #[test]
    fn a_grid_wraps_by_the_width() {
        let root = Node::grid(100.0, 40.0).gap(10.0).children((0..7).map(|i| Node::stack().id(format!("c{i}"))));
        let layout = place(root, 330.0, 200.0);
        assert_eq!(rect(&layout, "c2"), Rect::new(226.66667, 0.0, 103.333336, 40.0));
        assert_eq!(rect(&layout, "c3").y, 50.0);
    }

    #[test]
    fn hits_find_controls_through_decoration_and_leave_drag_areas() {
        let root = Node::stack()
            .child(Node::column().child(Node::pressable("card").h(60.0).child(Node::text("title", TextStyle::body()))))
            .child(Node::column().child(Node::row().id("bar").drag_region().h(30.0).child(Node::spacer()).child(Node::symbol_button("go", crate::icons::Symbol::Plus, "Add"))));
        let layout = place(root, 200.0, 100.0);
        let target = |x: f32, y: f32| layout.hit(Point::new(x, y)).target.map(|i| layout.items[i].id.clone());
        assert_eq!(target(185.0, 10.0).as_deref(), Some("go"));
        let bar = layout.hit(Point::new(50.0, 10.0));
        assert!(bar.drag && bar.target.is_none() && bar.covered);
        assert_eq!(target(5.0, 45.0).as_deref(), Some("card"), "its text passes the click on");
        assert!(!layout.hit(Point::new(50.0, 90.0)).covered, "empty space");
    }

    #[test]
    fn tab_goes_through_controls_in_order() {
        let root = Node::column()
            .child(Node::toggle("a", true))
            .child(Node::button("b", "B").enabled(false))
            .child(Node::search("c", "", "Search"))
            .child(Node::traffic_lights());
        assert_eq!(place(root, 200.0, 200.0).focus_order(), ["a", "c"]);
    }
}
