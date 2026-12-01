//! The Sound panel under the menu bar's Volume icon: the output's level, which output and microphone Windows uses,
//! the microphone's level, and a level for every app that plays sound. It looks again twice a second while it is
//! open, so changes made elsewhere show up.

use std::{
    any::Any,
    collections::HashMap,
    time::{Duration, Instant},
};

use macify_audio::{App as Playing, Device, Kind, State};
use macify_ui::{Align, App, Color, Cx, Event, Glass, Ink, Insets, Justify, Key, Len, Node, Paint, Pixels, Role, Symbol, TextStyle, ViewCx};

pub const WIDTH: f32 = 340.0;
const APP_ROW: f32 = 32.0;
const APPS_ROOM: f32 = 196.0;
/// A value just changed here is not moved back by an older look.
const OWN: Duration = Duration::from_millis(800);
const GREEN: Color = Color::rgb(48, 209, 88);
const RED: Color = Color::rgb(255, 69, 58);

/// A change to make to Windows' sound.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Default(String),
    Volume { level: f32, input: bool },
    Mute { muted: bool, input: bool },
    AppVolume { key: String, level: f32 },
    AppMute { key: String, muted: bool },
}

/// What the panel asks of the program showing it.
pub trait Backend {
    /// Look at the sound twice a second and answer with [`Message::State`] (or stop).
    fn watch(&mut self, watching: bool);
    fn command(&mut self, command: Command);
    /// Answer with [`Message::Icon`] for a program's path.
    fn icon(&mut self, path: &str);
    /// Open Windows' sound settings.
    fn settings(&mut self);
}

pub enum Message {
    /// About to be shown: closed up and looking again.
    Open,
    State(State),
    Icon { path: String, pixels: Pixels },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Output,
    Input,
}

pub struct Sound {
    state: State,
    /// Which device list is open.
    open: Option<Pick>,
    all: bool,
    /// Controls changed here a moment ago.
    changed: HashMap<String, Instant>,
    icons: HashMap<String, Option<Pixels>>,
    backend: Box<dyn Backend>,
}

fn percent(level: f32) -> String {
    format!("{}%", (level * 100.0).round())
}

fn device_symbol(kind: Kind) -> Symbol {
    match kind {
        Kind::Speaker => Symbol::Speaker,
        Kind::Headphones => Symbol::Headphones,
        Kind::Display => Symbol::Display,
        Kind::Controller => Symbol::Controller,
        Kind::Microphone => Symbol::Microphone,
    }
}

/// Apps shown without "All": what plays now, or was muted or turned down.
fn notable(app: &Playing) -> bool {
    app.active || app.muted || app.volume < 0.995
}

impl Sound {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Self { state: State::default(), open: None, all: false, changed: HashMap::new(), icons: HashMap::new(), backend }
    }

    fn touch(&mut self, id: impl Into<String>) {
        self.changed.insert(id.into(), Instant::now());
    }

    fn ours(&self, id: &str) -> bool {
        self.changed.get(id).is_some_and(|at| at.elapsed() < OWN)
    }

    /// Take a new look at the sound, keeping what was changed here a moment ago.
    fn adopt(&mut self, mut next: State) {
        if self.ours("volume") {
            next.volume = self.state.volume;
            next.muted = self.state.muted;
        }
        if self.ours("mic") {
            next.mic_volume = self.state.mic_volume;
            next.mic_muted = self.state.mic_muted;
        }
        for app in &mut next.apps {
            if self.ours(&format!("app:{}", app.key))
                && let Some(own) = self.state.apps.iter().find(|own| own.key == app.key)
            {
                app.volume = own.volume;
                app.muted = own.muted;
            }
        }
        for (list, id) in [(&mut next.outputs, "pick:output"), (&mut next.inputs, "pick:input")] {
            if self.changed.get(id).is_some_and(|at| at.elapsed() < OWN)
                && let Some(chosen) = self.state.outputs.iter().chain(&self.state.inputs).find(|device| device.default && list.iter().any(|d| d.id == device.id))
            {
                let chosen = chosen.id.clone();
                for device in list.iter_mut() {
                    device.default = device.id == chosen;
                }
            }
        }
        self.state = next;
    }

    fn listed(&self) -> Vec<&Playing> {
        self.state.apps.iter().filter(|app| self.all || notable(app)).collect()
    }

    fn volume(&mut self, level: f32, input: bool) {
        if input {
            self.state.mic_volume = Some(level);
            self.state.mic_muted &= level <= 0.0;
            self.touch("mic");
        } else {
            self.state.volume = Some(level);
            self.state.muted &= level <= 0.0;
            self.touch("volume");
        }
        self.backend.command(Command::Volume { level, input });
    }

    fn mute(&mut self, input: bool) {
        let muted = if input { &mut self.state.mic_muted } else { &mut self.state.muted };
        *muted = !*muted;
        let muted = *muted;
        self.touch(if input { "mic" } else { "volume" });
        self.backend.command(Command::Mute { muted, input });
    }

    fn choose(&mut self, input: bool, index: usize) {
        let list = if input { &mut self.state.inputs } else { &mut self.state.outputs };
        let Some(id) = list.get(index).filter(|device| !device.default).map(|device| device.id.clone()) else { return };
        // the choice shows at once; the next look confirms it
        for device in list.iter_mut() {
            device.default = device.id == id;
        }
        self.open = None;
        self.touch(if input { "pick:input" } else { "pick:output" });
        self.backend.command(Command::Default(id));
    }

    fn click(&mut self, id: &str, cx: &mut Cx) {
        if let Some(index) = id.strip_prefix("out:").and_then(|n| n.parse().ok()) {
            self.choose(false, index);
        } else if let Some(index) = id.strip_prefix("in:").and_then(|n| n.parse().ok()) {
            self.choose(true, index);
        } else if let Some(key) = id.strip_prefix("app-mute:") {
            if let Some(app) = self.state.apps.iter_mut().find(|app| app.key == key) {
                app.muted = !app.muted;
                let muted = app.muted;
                self.touch(format!("app:{key}"));
                self.backend.command(Command::AppMute { key: key.to_owned(), muted });
            }
        } else {
            match id {
                "settings" => {
                    self.hide(cx);
                    self.backend.settings();
                }
                "mute" => self.mute(false),
                "mic-mute" => self.mute(true),
                "pick:output" | "pick:input" => {
                    let pick = if id == "pick:output" { Pick::Output } else { Pick::Input };
                    // one list open at a time
                    self.open = (self.open != Some(pick)).then_some(pick);
                }
                "all" => self.all = !self.all,
                _ => {}
            }
        }
    }

    fn hide(&mut self, cx: &mut Cx) {
        self.backend.watch(false);
        cx.hide();
    }

    fn level(&self, cx: &ViewCx, id: &str, input: bool) -> Node {
        let (volume, muted) = if input { (self.state.mic_volume, self.state.mic_muted) } else { (self.state.volume, self.state.muted) };
        let shown = if muted { 0.0 } else { volume.unwrap_or(0.0) };
        let value = if muted { cx.t("Muted").to_owned() } else { volume.map_or_else(String::new, percent) };
        let symbol = match (input, muted) {
            (false, false) => Symbol::Speaker,
            (false, true) => Symbol::SpeakerMuted,
            (true, false) => Symbol::Microphone,
            (true, true) => Symbol::MicrophoneMuted,
        };
        let size = if input { 24.0 } else { 28.0 };
        let button = Node::pressable(if input { "mic-mute" } else { "mute" })
            .w(size)
            .h(size)
            .radius(size / 2.0)
            .paint(if muted { Paint::Solid(RED) } else { Paint::FillStrong })
            .selected(muted)
            .name(cx.t("Mute"))
            .align(Align::Center)
            .justify(Justify::Center)
            .child(Node::icon(symbol, 15.0, if muted { Ink::Custom(Color::white(1.0)) } else { Ink::Primary }).self_align(Align::Center));
        Node::row()
            .gap(8.0)
            .h(28.0)
            .child(button)
            .child(Node::slider(id, shown, 0.0, 1.0, 0.01).fill_width().name(cx.t(if input { "Microphone level" } else { "Volume" })))
            .child(Node::text(value, TextStyle::new(11.0, 500).color(Ink::Dim).align(Align::End)).w(38.0))
    }

    /// The round symbol of a device row.
    fn dot(symbol: Symbol, lit: bool) -> Node {
        Node::stack()
            .w(24.0)
            .h(24.0)
            .radius(12.0)
            .paint(if lit { Paint::Accent } else { Paint::FillStrong })
            .align(Align::Center)
            .justify(Justify::Center)
            .child(Node::icon(symbol, 14.0, if lit { Ink::OnAccent } else { Ink::Primary }).self_align(Align::Center))
    }

    fn pick(&self, cx: &ViewCx, input: bool) -> Node {
        let (list, pick, id) = if input { (&self.state.inputs, Pick::Input, "pick:input") } else { (&self.state.outputs, Pick::Output, "pick:output") };
        let open = self.open == Some(pick);
        let used = list.iter().find(|device| device.default);
        let name = used.map_or_else(|| cx.t(if input { "No microphone" } else { "No output device" }).to_owned(), |device| device.name.clone());
        let symbol = used.map_or(if input { Symbol::Microphone } else { Symbol::Speaker }, |device| device_symbol(device.kind));
        let row = |id: String, name: String, child: Node| Node::pressable(id).h(30.0).radius(10.0).hover(Paint::Fill).name(name).child(child);
        let line = |children: Vec<Node>| Node::row().gap(9.0).height(Len::Fill(1.0)).padding(Insets::new(2.0, 0.0, 6.0, 0.0)).children(children);
        let mut column = Node::column().child(row(
            id.to_owned(),
            format!("{name}, {}", cx.t(if input { "Input" } else { "Output" })),
            line(vec![
                Self::dot(symbol, true),
                Node::text(name.clone(), TextStyle::new(12.5, 600)).fill_width(),
                Node::text(cx.t(if input { "Input" } else { "Output" }), TextStyle::new(11.0, 500).color(Ink::Dim)),
                Node::icon(if open { Symbol::ChevronDown } else { Symbol::ChevronRight }, 12.0, Ink::Dim),
            ]),
        ));
        if open {
            let mut choices = Node::column().padding(Insets::new(10.0, 0.0, 0.0, 0.0));
            for (index, device) in list.iter().enumerate() {
                let mut children = vec![Self::dot(device_symbol(device.kind), device.default), Node::text(device.name.clone(), TextStyle::new(12.5, 500)).fill_width()];
                if device.default {
                    children.push(Node::icon(Symbol::Check, 13.0, Ink::Accent));
                }
                let prefix = if input { "in" } else { "out" };
                choices = choices.child(row(format!("{prefix}:{index}"), device.name.clone(), line(children)).selected(device.default).role(Role::MenuItem).paint(Paint::Solid(Color::default())));
            }
            if input && self.state.mic_volume.is_some() {
                choices = choices.child(Node::column().padding(Insets::new(0.0, 4.0, 0.0, 2.0)).child(self.level(cx, "mic", true)));
            }
            column = column.child(choices);
        }
        column
    }

    fn app_row(&self, cx: &ViewCx, app: &Playing) -> Node {
        let name = if app.key.is_empty() { cx.t("System Sounds").to_owned() } else { app.name.clone() };
        let picture = if app.key.is_empty() { Node::icon(Symbol::Check, 16.0, Ink::Primary) } else { Node::image(app.key.clone(), 22.0) };
        let mut icon = Node::stack().w(22.0).h(22.0).align(Align::Center).justify(Justify::Center).child(picture.self_align(Align::Center));
        if app.muted {
            icon = icon.child(
                Node::stack()
                    .w(22.0)
                    .h(22.0)
                    .radius(6.0)
                    .paint(Paint::Solid(Color::black(0.55)))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(Node::icon(Symbol::SpeakerMuted, 13.0, Ink::Custom(Color::white(1.0))).self_align(Align::Center)),
            );
        }
        let peak = app.peak.clamp(0.0, 1.0);
        let meter = Node::row().h(2.0).w(84.0).radius(1.0).paint(Paint::FillStrong).child(Node::stack().w(84.0 * peak).h(2.0).radius(1.0).paint(Paint::Solid(GREEN)));
        Node::row()
            .h(APP_ROW)
            .gap(8.0)
            .child(Node::pressable(format!("app-mute:{}", app.key)).w(22.0).h(22.0).radius(6.0).selected(app.muted).name(format!("{} {name}", cx.t("Mute"))).paint(Paint::Solid(Color::default())).child(icon))
            .child(
                Node::column()
                    .w(84.0)
                    .gap(3.0)
                    .child(Node::text(name.clone(), TextStyle::new(12.0, 600).color(if app.active { Ink::Primary } else { Ink::Dim })))
                    .child(meter),
            )
            .child(Node::slider(format!("app:{}", app.key), app.volume, 0.0, 1.0, 0.01).fill_width().name(name))
            .child(Node::text(percent(app.volume), TextStyle::new(11.0, 500).color(Ink::Dim).align(Align::End)).w(34.0))
    }
}

/// A piece of the panel: a glass tile.
fn piece(children: Vec<Node>) -> Node {
    Node::column().radius(22.0).glass(Glass::frosted(0.8, 0.0)).padding(Insets::new(12.0, 9.0, 12.0, 10.0)).gap(4.0).children(children)
}

fn head(title: &str, trailing: Option<Node>) -> Node {
    let mut row = Node::row().h(22.0).gap(8.0).padding(Insets::new(2.0, 0.0, 0.0, 0.0)).child(Node::text(title, TextStyle::new(13.0, 700)).fill_width());
    if let Some(trailing) = trailing {
        row = row.child(trailing);
    }
    row
}

impl App for Sound {
    fn view(&mut self, cx: &ViewCx) -> Node {
        let gear = Node::symbol_button("settings", Symbol::Gear, cx.t("Sound Settings…")).w(24.0).h(24.0);
        let mut sound = vec![head(cx.t("Sound"), Some(gear)), self.level(cx, "volume", false), self.pick(cx, false)];
        if !self.state.inputs.is_empty() {
            sound.push(self.pick(cx, true));
        }
        let listed = self.listed();
        let hidden = self.state.apps.len() - listed.len();
        let more = (self.all || hidden > 0).then(|| {
            let label = if self.all { cx.t("Fewer").to_owned() } else { format!("{} ({})", cx.t("All"), self.state.apps.len()) };
            Node::button("all", label).button_kind(macify_ui::ButtonKind::Plain).h(20.0)
        });
        let rows: Vec<Node> = listed.iter().map(|app| self.app_row(cx, app)).collect();
        let list = if rows.is_empty() {
            Node::column().padding(Insets::new(6.0, 4.0, 6.0, 2.0)).child(Node::text(cx.t("No app is playing sound."), TextStyle::new(12.0, 500).color(Ink::Dim).wrapping()))
        } else {
            let height = (rows.len() as f32 * APP_ROW + (rows.len() - 1) as f32 * 2.0).min(APPS_ROOM);
            Node::scroll("apps").h(height).child(Node::column().gap(2.0).children(rows))
        };
        Node::column()
            .fits()
            .padding(Insets::new(6.0, 2.0, 6.0, 10.0))
            .gap(7.0)
            .child(piece(sound))
            .child(piece(vec![head(cx.t("Apps"), more), list]))
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } => self.click(&id, cx),
            Event::Value { id, value } => match id.as_str() {
                "volume" => self.volume(value, false),
                "mic" => self.volume(value, true),
                _ => {
                    if let Some(key) = id.strip_prefix("app:")
                        && let Some(app) = self.state.apps.iter_mut().find(|app| app.key == key)
                    {
                        app.volume = value;
                        app.muted &= value <= 0.0;
                        self.touch(id.clone());
                        self.backend.command(Command::AppVolume { key: key.to_owned(), level: value });
                    }
                }
            },
            Event::Key { key: Key::Escape, .. } | Event::Outside | Event::CloseRequested => self.hide(cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, _: &mut Cx) {
        let Ok(message) = message.downcast::<Message>() else { return };
        match *message {
            Message::Open => {
                self.open = None;
                self.all = false;
                self.changed.clear();
                self.backend.watch(true);
            }
            Message::State(state) => self.adopt(state),
            Message::Icon { path, pixels } => {
                self.icons.insert(path, Some(pixels));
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

/// The devices of a test or a snapshot.
#[doc(hidden)]
pub fn sample() -> State {
    let device = |id: &str, name: &str, default: bool, kind: Kind| Device { id: id.into(), name: name.into(), default, kind };
    let app = |key: &str, name: &str, volume: f32, peak: f32, active: bool| Playing { key: key.into(), name: name.into(), volume, muted: false, peak, active };
    State {
        outputs: vec![device("a", "Speakers (Realtek)", true, Kind::Speaker), device("b", "Headphones (USB)", false, Kind::Headphones)],
        inputs: vec![device("m", "Microphone (USB)", true, Kind::Microphone)],
        volume: Some(0.62),
        muted: false,
        peak: 0.3,
        mic_volume: Some(0.8),
        mic_muted: false,
        apps: vec![app("C:\\music.exe", "Music", 1.0, 0.45, true), app("C:\\game.exe", "Game", 0.4, 0.1, true), app("C:\\chat.exe", "Chat", 1.0, 0.0, false), app("", "System Sounds", 1.0, 0.0, false)],
    }
}

#[cfg(test)]
mod tests;
