//! The Notification Center at the right edge of the screen: the notifications Macify has shown, and widgets (the
//! date, a clock, the month and a quick note).

use std::{any::Any, collections::HashMap, f32::consts::TAU};

use macify_ui::{Align, App, ButtonKind, Color, Cx, Draw, Event, FieldKind, Glass, Ink, Insets, Justify, Key, Node, Paint, Pixels, Role, Symbol, TextStyle, ViewCx};

pub const WIDTH: f32 = 392.0;
/// The quick note keeps this many characters.
pub const NOTE_LIMIT: usize = 20_000;
const SIDE: f32 = 8.0;
const GAP: f32 = 10.0;

/// A notification as the center shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Seconds since 1970.
    pub time: u64,
    /// The program's path or app id, for its icon ("" for Macify's own).
    pub app: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    /// The date, for one older than a day.
    pub date: String,
}

/// The local time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub year: i32,
    /// 1 .. 12
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// Seconds since 1970.
    pub unix: u64,
}

/// Names in the user's language, from Windows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    pub months: [String; 12],
    /// Monday first.
    pub weekdays: [String; 7],
    pub weekdays_short: [String; 7],
}

/// What the center asks of the program showing it.
pub trait Backend {
    /// Look at the notifications (and the time) every second and answer, or stop.
    fn watch(&mut self, watching: bool);
    fn clear(&mut self);
    /// Keep the note (written after a moment of no typing).
    fn save_note(&mut self, text: &str);
    /// Answer with [`Message::Icon`].
    fn icon(&mut self, app: &str);
}

pub enum Message {
    /// About to be shown.
    Open { now: Now, names: Box<Names>, note: String },
    Tick(Now),
    History(Vec<Entry>),
    Icon { app: String, pixels: Pixels },
}

/// Days since 1970-01-01 of a date (Howard Hinnant's algorithm).
fn days_from(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month = i64::from(month);
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + day_of_era - 719_468
}

fn date_of(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = (of_year - (153 * shifted + 2) / 5 + 1) as u32;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 } as u32;
    ((year_of_era + era * 400 + i64::from(month <= 2)) as i32, month, day)
}

/// 0 = Monday.
fn weekday(days: i64) -> usize {
    // 1970-01-01 was a Thursday
    (days + 3).rem_euclid(7) as usize
}

/// The days a month's grid shows, Monday first: (day of the month, belongs to it, is `today`).
pub fn month_grid(year: i32, month: u32, today: (i32, u32, u32)) -> Vec<(u32, bool, bool)> {
    let first = days_from(year, month, 1);
    let start = first - weekday(first) as i64;
    let mut days = Vec::new();
    for index in 0..42 {
        let date = date_of(start + index);
        if index >= 35 && date.1 != month {
            break;
        }
        days.push((date.2, date.1 == month, date == today));
    }
    days
}

pub struct Center {
    now: Now,
    names: Names,
    /// The month in the calendar.
    shown: (i32, u32),
    note: String,
    history: Vec<Entry>,
    icons: HashMap<String, Option<Pixels>>,
    backend: Box<dyn Backend>,
}

impl Center {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Self { now: Now { year: 1970, month: 1, day: 1, ..Now::default() }, names: Names::default(), shown: (1970, 1), note: String::new(), history: Vec::new(), icons: HashMap::new(), backend }
    }

    fn turn(&mut self, forward: bool) {
        let (year, month) = self.shown;
        self.shown = match (forward, month) {
            (true, 12) => (year + 1, 1),
            (true, _) => (year, month + 1),
            (false, 1) => (year - 1, 12),
            (false, _) => (year, month - 1),
        };
    }

    fn hide(&mut self, cx: &mut Cx) {
        self.backend.watch(false);
        cx.hide();
    }

    fn red(cx: &ViewCx) -> Color {
        if cx.theme.dark { Color::rgb(255, 69, 58) } else { Color::rgb(255, 59, 48) }
    }

    fn ago(&self, cx: &ViewCx, entry: &Entry) -> String {
        match self.now.unix.saturating_sub(entry.time) {
            seconds if seconds < 60 => cx.t("now").to_owned(),
            seconds if seconds < 3600 => format!("{} {}", seconds / 60, cx.t("min")),
            seconds if seconds < 86_400 => format!("{} {}", seconds / 3600, cx.t("h")),
            _ => entry.date.clone(),
        }
    }

    fn card(&self, cx: &ViewCx, index: usize, entry: &Entry) -> Node {
        let picture = if entry.app.is_empty() {
            Node::stack().w(38.0).h(38.0).radius(9.0).paint(Paint::FillStrong).align(Align::Center).justify(Justify::Center).child(Node::icon(Symbol::Bell, 20.0, Ink::Primary).self_align(Align::Center))
        } else {
            Node::image(entry.app.clone(), 38.0)
        };
        let mut text = Node::column()
            .fill_width()
            .gap(2.0)
            .child(
                Node::row()
                    .gap(8.0)
                    .child(Node::text(entry.app_name.to_uppercase(), TextStyle::new(10.5, 700).color(Ink::Dim)).fill_width())
                    .child(Node::text(self.ago(cx, entry), TextStyle::new(11.0, 500).color(Ink::Dim))),
            )
            .child(Node::text(entry.title.clone(), TextStyle::new(13.0, 700)));
        if !entry.body.is_empty() {
            text = text.child(Node::text(entry.body.clone(), TextStyle::new(12.5, 500).lines(3)));
        }
        tile()
            .id(format!("note:{index}"))
            .role(Role::ListItem)
            .name(format!("{}, {}. {}", entry.app_name, entry.title, entry.body))
            .child(Node::row().gap(11.0).align(Align::Start).padding(Insets::new(12.0, 12.0, 14.0, 13.0)).child(picture).child(text))
    }

    fn date_tile(&self, cx: &ViewCx, size: f32) -> Node {
        let today = weekday(days_from(self.now.year, self.now.month, self.now.day));
        let month = &self.names.months[(self.now.month.clamp(1, 12) - 1) as usize];
        tile().w(size).h(size).justify(Justify::Center).padding(Insets::xy(15.0, 13.0)).name(format!("{} {month} {}", self.now.day, self.now.year)).role(Role::Group)
            .child(Node::text(self.names.weekdays[today].to_uppercase(), TextStyle::new(12.0, 700).color(Ink::Custom(Self::red(cx)))))
            .child(Node::text(self.now.day.to_string(), TextStyle::new(64.0, 200)).h(76.0))
            .child(Node::text(format!("{month} {}", self.now.year), TextStyle::new(12.5, 600).color(Ink::Dim)))
    }

    fn clock(&self, cx: &ViewCx, size: f32) -> Node {
        let face = size - 24.0;
        // the drawing's coordinates run 0..1 across the face; `unit` is one hundredth of it in DIP
        let unit = face / 100.0;
        let at = |angle: f32, radius: f32| (0.5 + radius / 100.0 * angle.sin(), 0.5 - radius / 100.0 * angle.cos());
        let mut parts = Vec::with_capacity(70);
        for tick in 0..60 {
            let big = tick % 5 == 0;
            let angle = tick as f32 / 60.0 * TAU;
            let ink = if big { Ink::Primary } else { Ink::Faint };
            parts.push(Draw::Line { from: at(angle, if big { 40.0 } else { 44.0 }), to: at(angle, 47.0), width: if big { 1.8 } else { 1.0 } * unit, color: ink });
        }
        let seconds = self.now.second as f32;
        let minutes = self.now.minute as f32 + seconds / 60.0;
        let hours = (self.now.hour % 12) as f32 + minutes / 60.0;
        let red = Ink::Custom(Self::red(cx));
        let centre = (0.5, 0.5);
        parts.push(Draw::Line { from: centre, to: at(hours / 12.0 * TAU, 22.0), width: 3.2 * unit, color: Ink::Primary });
        parts.push(Draw::Line { from: centre, to: at(minutes / 60.0 * TAU, 34.0), width: 3.2 * unit, color: Ink::Primary });
        let swing = seconds / 60.0 * TAU;
        parts.push(Draw::Line { from: at(swing + TAU / 2.0, 6.0), to: at(swing, 38.0), width: 1.3 * unit, color: red });
        parts.push(Draw::Circle { center: centre, radius: 0.026, color: red, width: None });
        tile()
            .w(size)
            .h(size)
            .padding(12.0)
            .role(Role::Image)
            .name(format!("{:02}:{:02}", self.now.hour, self.now.minute))
            .child(Node::drawing(parts).w(face).h(face))
    }

    fn calendar(&self, cx: &ViewCx, width: f32) -> Node {
        let (year, month) = self.shown;
        let cell = ((width - 30.0) / 7.0).floor();
        let title = format!("{} {year}", self.names.months[(month.clamp(1, 12) - 1) as usize]);
        let arrows = Node::row()
            .gap(2.0)
            .child(Node::symbol_button("prev", Symbol::ChevronLeft, cx.t("Previous month")).w(26.0).h(24.0))
            .child(Node::symbol_button("next", Symbol::ChevronRight, cx.t("Next month")).w(26.0).h(24.0));
        let head = Node::row().h(26.0).child(Node::text(title, TextStyle::new(13.0, 700).color(Ink::Custom(Self::red(cx)))).fill_width()).child(arrows);
        let day = |text: String, style: TextStyle, today: bool| {
            let mut node = Node::stack().w(cell).h(24.0).align(Align::Center).justify(Justify::Center);
            if today {
                node = node.child(Node::stack().w(24.0).h(24.0).radius(12.0).paint(Paint::Solid(Self::red(cx))).self_align(Align::Center));
            }
            node.child(Node::text(text, style.align(Align::Center)).w(cell).self_align(Align::Center))
        };
        let mut grid = Node::column().gap(2.0).child(Node::row().children(self.names.weekdays_short.iter().map(|name| day(name.clone(), TextStyle::new(11.0, 700).color(Ink::Faint), false))));
        let days = month_grid(year, month, (self.now.year, self.now.month, self.now.day));
        for week in days.chunks(7) {
            grid = grid.child(Node::row().children(week.iter().map(|&(number, inside, today)| {
                let ink = if today { Ink::Custom(Color::white(1.0)) } else if inside { Ink::Primary } else { Ink::Faint };
                day(number.to_string(), TextStyle::new(11.5, if today { 700 } else { 600 }).color(ink), today)
            })));
        }
        tile().padding(Insets::xy(15.0, 13.0)).gap(6.0).child(head).child(grid)
    }
}

/// A glass tile.
fn tile() -> Node {
    Node::column().radius(24.0).glass(Glass::frosted(0.3, 0.12))
}

fn section(title: &str, trailing: Option<Node>) -> Node {
    let mut row = Node::row().h(40.0).padding(Insets::xy(8.0, 6.0)).child(Node::text(title, TextStyle::new(15.0, 700)).fill_width());
    if let Some(trailing) = trailing {
        row = row.child(trailing);
    }
    row
}

impl App for Center {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let width = cx.size.w - 6.0 - SIDE;
        let clear = (!self.history.is_empty()).then(|| Node::button("clear", cx.t("Clear")).button_kind(ButtonKind::Normal).radius(12.0).h(24.0));
        let mut column = Node::column().gap(8.0).child(section(cx.t("Notifications"), clear));
        if self.history.is_empty() {
            column = column.child(tile().padding(Insets::xy(10.0, 26.0)).child(Node::text(cx.t("No notifications"), TextStyle::new(13.0, 600).color(Ink::Dim).align(Align::Center))));
        }
        for (index, entry) in self.history.iter().enumerate() {
            column = column.child(self.card(cx, index, entry));
        }
        let half = (width - GAP) / 2.0;
        column = column
            .child(section(cx.t("Widgets"), None))
            .child(Node::row().gap(GAP).h(half).child(self.date_tile(cx, half)).child(self.clock(cx, half)))
            .child(self.calendar(cx, width))
            .child(
                tile().padding(Insets::xy(15.0, 13.0)).gap(6.0).child(Node::text(cx.t("Notes"), TextStyle::new(13.0, 700))).child(
                    Node::field("note", self.note.clone(), cx.t("Write something…")).field_kind(FieldKind::Area).flat().h(96.0).name(cx.t("Notes")),
                ),
            );
        Node::scroll("center").padding(Insets::new(6.0, 2.0, SIDE, 14.0)).child(column)
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } => match id.as_str() {
                "clear" => {
                    self.history.clear();
                    self.backend.clear();
                }
                "prev" => self.turn(false),
                "next" => self.turn(true),
                _ => {}
            },
            Event::Text { id, mut text } if id == "note" => {
                if let Some((end, _)) = text.char_indices().nth(NOTE_LIMIT) {
                    text.truncate(end);
                }
                self.note = text;
                self.backend.save_note(&self.note);
            }
            Event::Key { key: Key::Escape, .. } | Event::Outside | Event::CloseRequested => self.hide(cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, cx: &mut Cx) {
        let Ok(message) = message.downcast::<Message>() else { return };
        match *message {
            Message::Open { now, names, note } => {
                self.now = now;
                self.names = *names;
                self.shown = (now.year, now.month);
                self.note = note;
                self.backend.watch(true);
                cx.scroll_top("center");
            }
            Message::Tick(now) => {
                // the calendar follows a month that changes while it is open
                if self.shown == (self.now.year, self.now.month) {
                    self.shown = (now.year, now.month);
                }
                self.now = now;
            }
            Message::History(history) => self.history = history,
            Message::Icon { app, pixels } => {
                self.icons.insert(app, Some(pixels));
            }
        }
    }

    fn image(&mut self, key: &str) -> Option<Pixels> {
        if let Some(found) = self.icons.get(key) {
            return found.clone();
        }
        self.icons.insert(key.to_owned(), None);
        self.backend.icon(key);
        None
    }
}

#[cfg(test)]
mod tests;
