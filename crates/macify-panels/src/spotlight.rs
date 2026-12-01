//! Spotlight and the Apps view: a glass search bar with its results under it, or every app in a grid.

use std::{any::Any, collections::HashMap};

use macify_core::settings::Settings;
use macify_spotlight::{
    apps::App as Installed,
    search::{Action, Hit, Scope, first_line, folder_of},
};
use macify_ui::{Align, App, ButtonKind, Cx, Event, FieldKind, Glass, Ink, Insets, Justify, Key, Len, Mods, Node, Paint, Pixels, Role, Size, Symbol, TextStyle, ViewCx};

/// The window's size for search, and for the Apps view, DIP.
pub const SEARCH_SIZE: Size = Size::new(720.0, 540.0);
pub const APPS_SIZE: Size = Size::new(940.0, 660.0);

const PADDING: Insets = Insets::new(18.0, 14.0, 18.0, 14.0);
const BAR: f32 = 58.0;
const CHIPS: f32 = 32.0;
const HEAD: f32 = 26.0;
const ROW: f32 = 46.0;
const SUM_ROW: f32 = 58.0;
const TILE: (f32, f32) = (104.0, 102.0);
/// More icons than this and the oldest are asked for again.
const ICONS: usize = 800;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Search,
    Apps,
}

impl Mode {
    pub fn size(self) -> Size {
        match self {
            Mode::Search => SEARCH_SIZE,
            Mode::Apps => APPS_SIZE,
        }
    }
}

/// What Spotlight asks of the program showing it. Searching, listing apps and reading icons happen in the background.
pub trait Backend {
    /// Search, and answer with [`Message::Found`] carrying `token`.
    fn search(&mut self, token: u64, query: &str, scope: Scope);
    /// Answer with [`Message::Apps`].
    fn apps(&mut self);
    /// Answer with [`Message::Icon`] for the key.
    fn icon(&mut self, key: &str);
    /// Do what a result says.
    fn run(&mut self, hit: Hit);
}

pub enum Message {
    /// About to be shown in this mode, fresh.
    Open(Mode),
    Found { token: u64, hits: Vec<Hit> },
    Apps(Vec<Installed>),
    Icon { key: String, pixels: Pixels },
    Settings(Box<Settings>),
}

/// The image key for the icon of a path drawn `size` DIP large.
fn icon_key(size: u32, path: &str) -> String {
    format!("{size}:{path}")
}

pub struct Spotlight {
    mode: Mode,
    query: String,
    scope: Scope,
    hits: Vec<Hit>,
    selected: usize,
    /// The search whose results are wanted.
    token: u64,
    /// The results shown belong to the query.
    answered: bool,
    apps: Vec<Installed>,
    /// A restart or shutdown waiting to be confirmed.
    confirm: Option<Action>,
    icons: HashMap<String, Option<Pixels>>,
    clipboard_on: bool,
    /// Columns of the Apps grid as last laid out.
    columns: usize,
    backend: Box<dyn Backend>,
}

impl Spotlight {
    pub fn new(settings: &Settings, backend: Box<dyn Backend>) -> Self {
        Self {
            mode: Mode::Search,
            query: String::new(),
            scope: Scope::All,
            hits: Vec::new(),
            selected: 0,
            token: 0,
            answered: true,
            apps: Vec::new(),
            confirm: None,
            icons: HashMap::new(),
            clipboard_on: settings.spotlight.clipboard_history,
            columns: 1,
            backend,
        }
    }

    fn open(&mut self, mode: Mode, cx: &mut Cx) {
        self.mode = mode;
        self.query.clear();
        self.scope = Scope::All;
        self.hits.clear();
        self.selected = 0;
        self.token += 1;
        self.answered = true;
        self.confirm = None;
        self.backend.apps();
        cx.scroll_top("results");
        cx.scroll_top("apps");
        cx.focus("q");
    }

    /// Search for what is typed now.
    fn ask(&mut self, cx: &mut Cx) {
        self.selected = 0;
        self.token += 1;
        cx.scroll_top("results");
        cx.scroll_top("apps");
        if self.mode == Mode::Apps {
            return;
        }
        if self.query.trim().is_empty() && self.scope != Scope::Clipboard {
            self.hits.clear();
            self.answered = true;
            return;
        }
        self.answered = false;
        self.backend.search(self.token, &self.query, self.scope);
    }

    fn scope(&mut self, scope: Scope, cx: &mut Cx) {
        if scope != self.scope {
            self.scope = scope;
            self.hits.clear();
            self.ask(cx);
        }
        cx.focus("q");
    }

    /// The apps the Apps view shows.
    fn matching(&self) -> Vec<&Installed> {
        let query = self.query.trim().to_lowercase();
        self.apps.iter().filter(|app| query.is_empty() || app.name.to_lowercase().contains(&query)).collect()
    }

    fn run(&mut self, hit: Hit, cx: &mut Cx) {
        if let Hit::Action(action) = hit
            && action.confirmed()
        {
            self.confirm = Some(action);
            cx.focus("confirm-cancel");
            return;
        }
        cx.hide();
        self.backend.run(hit);
    }

    fn run_selected(&mut self, cx: &mut Cx) {
        let hit = match self.mode {
            Mode::Search => self.hits.get(self.selected).cloned(),
            Mode::Apps => self.matching().get(self.selected).map(|app| Hit::App { name: app.name.clone(), target: app.target() }),
        };
        if let Some(hit) = hit {
            self.run(hit, cx);
        }
    }

    fn step(&mut self, down: bool, cx: &mut Cx) {
        match self.mode {
            Mode::Search => {
                let count = self.hits.len();
                if count > 0 {
                    self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
                    cx.show(format!("hit:{}", self.selected));
                }
            }
            Mode::Apps => {
                let count = self.matching().len();
                if count > 0 {
                    let columns = self.columns.max(1);
                    self.selected = if down { (self.selected + columns).min(count - 1) } else { self.selected.saturating_sub(columns) };
                    cx.show(format!("app:{}", self.selected));
                }
            }
        }
    }

    fn key(&mut self, key: Key, mods: Mods, cx: &mut Cx) {
        match key {
            Key::Escape if self.confirm.is_some() => {
                self.confirm = None;
                cx.focus("q");
            }
            Key::Escape if !self.query.is_empty() => {
                self.query.clear();
                self.ask(cx);
            }
            Key::Escape => cx.hide(),
            Key::Down | Key::Up if self.confirm.is_none() => self.step(key == Key::Down, cx),
            Key::Tab if self.mode == Mode::Search => {
                let at = Scope::ALL.iter().position(|&scope| scope == self.scope).unwrap_or(0);
                let next = (at + if mods.shift { Scope::ALL.len() - 1 } else { 1 }) % Scope::ALL.len();
                self.scope(Scope::ALL[next], cx);
            }
            Key::Char(digit @ '1'..='5') if mods.ctrl && self.mode == Mode::Search => self.scope(Scope::ALL[digit as usize - '1' as usize], cx),
            _ => {}
        }
    }

    fn bar(&self, cx: &ViewCx) -> Node {
        let placeholder = cx.t(if self.mode == Mode::Apps { "Search Apps" } else { "Spotlight Search" });
        Node::row()
            .id("bar")
            .h(BAR)
            .radius(BAR / 2.0)
            .glass(Glass::frosted(0.5, 0.6))
            .padding(Insets::xy(20.0, 0.0))
            .gap(12.0)
            .child(Node::icon(Symbol::Search, 22.0, Ink::Dim))
            .child(Node::field("q", self.query.clone(), placeholder).field_kind(FieldKind::Bare(22.0)).keeps_tab().fill_width().name(placeholder.to_owned()))
    }

    fn chips(&self, cx: &ViewCx) -> Node {
        Node::row().h(CHIPS).gap(4.0).padding(Insets::new(4.0, 2.0, 4.0, 6.0)).children(Scope::ALL.iter().enumerate().map(|(index, &scope)| {
            let chosen = scope == self.scope;
            let title = cx.t(scope.title()).to_owned();
            Node::pressable(format!("chip:{index}"))
                .focusable(false)
                .radius(12.0)
                .paint(if chosen { Paint::FillStrong } else { Paint::None })
                .hover(Paint::Fill)
                .selected(chosen)
                .role(Role::TabItem)
                .name(title.clone())
                .child(Node::row().padding(Insets::xy(11.0, 0.0)).height(Len::Fill(1.0)).child(Node::text(title, TextStyle::new(12.0, 500).color(if chosen { Ink::Primary } else { Ink::Dim }))))
        }))
    }

    /// The heading a result belongs under.
    fn heading(hit: &Hit) -> &'static str {
        match hit {
            Hit::App { .. } => "Applications",
            Hit::File { folder: true, .. } => "Folders",
            Hit::File { .. } => "Files",
            Hit::Action(_) => "Actions",
            Hit::Clip(_) => "Clipboard",
            Hit::Calc { .. } => "Calculator",
        }
    }

    fn result(&self, index: usize, hit: &Hit, cx: &ViewCx) -> Node {
        let chosen = index == self.selected;
        let (title, sub, image, symbol) = match hit {
            Hit::App { name, target } => (name.clone(), cx.t("Application").to_owned(), Some(icon_key(30, target)), Symbol::Grid),
            Hit::File { name, path, folder } => (name.clone(), folder_of(path), Some(icon_key(30, path)), if *folder { Symbol::Folder } else { Symbol::Document }),
            Hit::Action(action) => (cx.t(action.title()).to_owned(), cx.t(action.about()).to_owned(), None, Symbol::Gear),
            Hit::Clip(text) => (first_line(text, 90), format!("{} {}", text.chars().count(), cx.t("characters")), None, Symbol::Clipboard),
            Hit::Calc { value, typed } => (value.clone(), format!("{typed} — {}", cx.t("press Enter to copy")), None, Symbol::Calculator),
        };
        let sum = matches!(hit, Hit::Calc { .. });
        let lead = match image {
            Some(key) => Node::image(key, 30.0),
            None => Node::stack()
                .w(30.0)
                .h(30.0)
                .radius(8.0)
                .paint(if chosen { Paint::Solid(cx.theme.on_accent.alpha(0.2)) } else { Paint::FillStrong })
                .align(Align::Center)
                .justify(Justify::Center)
                .child(Node::icon(symbol, 18.0, if chosen { Ink::OnAccent } else { Ink::Primary }).self_align(Align::Center)),
        };
        let ink = if chosen { Ink::OnAccent } else { Ink::Primary };
        let dim = if chosen { Ink::Custom(cx.theme.on_accent.alpha(0.8)) } else { Ink::Dim };
        let title_style = if sum { TextStyle::new(26.0, 300) } else { TextStyle::new(14.0, 500) };
        let mut row = Node::row()
            .gap(12.0)
            .padding(Insets::xy(12.0, 0.0))
            .height(Len::Fill(1.0))
            .child(lead)
            .child(Node::column().fill_width().gap(1.0).child(Node::text(title.clone(), title_style.color(ink))).child(Node::text(sub.clone(), TextStyle::new(11.5, 400).color(dim))));
        if chosen {
            row = row.child(Node::icon(Symbol::Return, 14.0, dim));
        }
        Node::pressable(format!("hit:{index}"))
            .focusable(false)
            .tells_hover()
            .h(if sum { SUM_ROW } else { ROW })
            .radius(12.0)
            .paint(if chosen { Paint::Accent } else { Paint::None })
            .role(Role::ListItem)
            .selected(chosen)
            .name(format!("{title}, {sub}"))
            .child(row)
    }

    fn results(&self, cx: &ViewCx, room: f32) -> Node {
        if self.hits.is_empty() {
            let query = self.query.trim();
            let message = if !self.answered {
                return Node::column().h(ROW);
            } else if self.scope == Scope::Clipboard && !self.clipboard_on {
                cx.t("Clipboard history is off. Turn it on in Settings › Spotlight.").to_owned()
            } else if self.scope == Scope::Clipboard && query.is_empty() {
                cx.t("Nothing copied yet").to_owned()
            } else {
                format!("{} “{query}”", cx.t("No results for"))
            };
            return Node::column().padding(28.0).child(Node::text(message, TextStyle::body().color(Ink::Dim).align(Align::Center).wrapping()));
        }
        let mut rows = Vec::new();
        let mut height = 0.0;
        let mut last = "";
        for (index, hit) in self.hits.iter().enumerate() {
            let group = Self::heading(hit);
            if self.scope == Scope::All && group != last {
                let title = cx.t(if index == 0 { "Top Hit" } else { group }).to_owned();
                rows.push(Node::column().h(HEAD).padding(Insets::new(12.0, 8.0, 12.0, 0.0)).child(Node::text(title, TextStyle::new(11.0, 700).color(Ink::Dim))));
                height += HEAD;
                last = group;
            }
            height += if matches!(hit, Hit::Calc { .. }) { SUM_ROW } else { ROW };
            rows.push(self.result(index, hit, cx));
        }
        Node::scroll("results").h(height.min(room)).child(Node::column().children(rows))
    }

    fn grid(&mut self, cx: &ViewCx, width: f32) -> Node {
        self.columns = ((width + 4.0) / (TILE.0 + 4.0)).floor().max(1.0) as usize;
        let selected = self.selected;
        let shown = self.matching();
        if shown.is_empty() {
            let message = if self.apps.is_empty() { cx.t("Reading…").to_owned() } else { format!("{} “{}”", cx.t("No apps match"), self.query.trim()) };
            return Node::column().padding(28.0).fill_height().child(Node::text(message, TextStyle::body().color(Ink::Dim).align(Align::Center)));
        }
        let tiles: Vec<Node> = shown
            .iter()
            .enumerate()
            .map(|(index, app)| {
                let chosen = index == selected;
                Node::pressable(format!("app:{index}"))
                    .focusable(false)
                    .tells_hover()
                    .radius(14.0)
                    .paint(if chosen { Paint::FillStrong } else { Paint::None })
                    .selected(chosen)
                    .role(Role::ListItem)
                    .name(app.name.clone())
                    .child(
                        Node::column()
                            .align(Align::Center)
                            .gap(6.0)
                            .padding(Insets::new(4.0, 10.0, 4.0, 0.0))
                            .child(Node::image(icon_key(56, &app.target()), 56.0))
                            .child(Node::text(app.name.clone(), TextStyle::new(12.0, 500).align(Align::Center).lines(2)).fill_width()),
                    )
            })
            .collect();
        Node::scroll("apps").padding(6.0).child(Node::grid(TILE.0, TILE.1).gap(4.0).children(tiles))
    }

    fn question(&self, cx: &ViewCx, action: Action) -> Node {
        let title = cx.t(action.title()).trim_end_matches('…').to_owned();
        Node::column()
            .padding(18.0)
            .gap(8.0)
            .align(Align::Center)
            .role(Role::Group)
            .name(title.clone())
            .child(Node::text(title.clone(), TextStyle::new(15.0, 700).align(Align::Center)))
            .child(Node::text(cx.t("Unsaved work in open apps will be lost."), TextStyle::body().color(Ink::Dim).align(Align::Center).wrapping()))
            .child(
                Node::row()
                    .gap(10.0)
                    .padding(Insets::new(0.0, 8.0, 0.0, 0.0))
                    .child(Node::button("confirm-cancel", cx.t("Cancel")).w(140.0))
                    .child(Node::button("confirm-ok", title).button_kind(ButtonKind::Primary).w(140.0)),
            )
    }
}

impl App for Spotlight {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let mut root = Node::column().padding(PADDING).gap(10.0).child(self.bar(cx));
        let panel = |children: Vec<Node>| Node::column().id("panel").radius(22.0).glass(Glass::frosted(0.55, 0.6)).padding(8.0).children(children);
        let inner = cx.size.w - PADDING.horizontal() - 16.0;
        if let Some(action) = self.confirm {
            root = root.child(panel(vec![self.question(cx, action)]));
        } else if self.mode == Mode::Apps {
            let grid = self.grid(cx, inner - 12.0);
            root = root.child(panel(vec![grid]).fill_height());
        } else if !self.query.trim().is_empty() || self.scope == Scope::Clipboard {
            let room = (cx.size.h - PADDING.vertical() - BAR - 10.0 - 16.0 - CHIPS).max(ROW);
            root = root.child(panel(vec![self.chips(cx), self.results(cx, room)]));
        }
        root
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        let index = |id: &str, prefix: &str| id.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok());
        match event {
            Event::Text { id, text } if id == "q" => {
                self.query = text;
                self.confirm = None;
                self.ask(cx);
            }
            Event::Submit { id } if id == "q" => self.run_selected(cx),
            Event::Click { id } => {
                if let Some(chip) = index(&id, "chip:") {
                    self.scope(Scope::ALL[chip.min(Scope::ALL.len() - 1)], cx);
                } else if let Some(at) = index(&id, "hit:").or_else(|| index(&id, "app:")) {
                    self.selected = at;
                    self.run_selected(cx);
                } else if id == "confirm-cancel" {
                    self.confirm = None;
                    cx.focus("q");
                } else if id == "confirm-ok"
                    && let Some(action) = self.confirm.take()
                {
                    cx.hide();
                    self.backend.run(Hit::Action(action));
                }
            }
            Event::Hover { id } => {
                if let Some(at) = index(&id, "hit:").or_else(|| index(&id, "app:")) {
                    self.selected = at;
                }
            }
            Event::Key { key, mods } => self.key(key, mods, cx),
            // a click beside the panel, or another window in front
            Event::Outside | Event::CloseRequested => cx.hide(),
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, cx: &mut Cx) {
        let Ok(message) = message.downcast::<Message>() else { return };
        match *message {
            Message::Open(mode) => self.open(mode, cx),
            Message::Found { token, hits } => {
                if token == self.token {
                    self.hits = hits;
                    self.selected = 0;
                    self.answered = true;
                }
            }
            Message::Apps(apps) => {
                self.apps = apps;
                self.selected = self.selected.min(self.apps.len().saturating_sub(1));
            }
            Message::Icon { key, pixels } => {
                self.icons.insert(key, Some(pixels));
            }
            Message::Settings(settings) => self.clipboard_on = settings.spotlight.clipboard_history,
        }
    }

    fn image(&mut self, key: &str) -> Option<Pixels> {
        if let Some(found) = self.icons.get(key) {
            return found.clone();
        }
        if self.icons.len() >= ICONS {
            self.icons.clear();
        }
        self.icons.insert(key.to_owned(), None);
        self.backend.icon(key);
        None
    }
}

#[cfg(test)]
mod tests;
