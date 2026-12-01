//! Macify's Settings app (PLAN.md section 9.11), laid out like System Settings of macOS 27: a sidebar of sections with
//! coloured symbols, search in three languages, and grouped rows. Macify's own settings come from `panels.json`;
//! Windows' pages show their current state and open Windows Settings.
//!
//! The app only describes what is shown. The program hosting it (`macify-apps`) gives it a [`Backend`]: the shell
//! owns the settings, so changes go there and come back as [`Message::Settings`].

pub mod model;
pub mod system;
mod view;

use std::{any::Any, collections::HashMap, time::Instant};

use macify_core::settings::Settings;
use macify_ui::{App, Cx, Event, Key, Node, ViewCx};
use macify_winshell::pc::SystemInfo;
use serde_json::Value;

/// The window's size and smallest size, DIP.
pub const SIZE: (f32, f32) = (900.0, 640.0);
pub const MIN_SIZE: (f32, f32) = (480.0, 420.0);

/// What the app asks of its program.
pub trait Backend {
    /// Change one setting.
    fn set(&mut self, path: &str, value: Value);
    /// Put a section back to its defaults.
    fn reset(&mut self, section: &str);
    /// Open a page of Windows Settings.
    fn open(&mut self, target: &str);
    /// Read a Windows page in the background and answer with [`Message::Status`].
    fn status(&mut self, page: &'static str);
}

/// What the program tells the app ([`App::message`]).
pub enum Message {
    /// The settings as they are now.
    Settings(Box<Settings>),
    /// Show this panel.
    Goto(String),
    Status { page: &'static str, facts: system::Facts },
    /// The Windows pages this PC has something for.
    Available(Vec<&'static str>),
}

/// How long the app keeps its own value of a setting it just changed, so that an older answer on its way back does
/// not move a dragged slider.
const OWN: std::time::Duration = std::time::Duration::from_millis(400);

pub struct SettingsApp {
    pub(crate) settings: Value,
    pub(crate) current: String,
    pub(crate) query: String,
    pub(crate) back: Vec<String>,
    pub(crate) forward: Vec<String>,
    /// The section a confirmation sheet asks about: (section, button label, question).
    pub(crate) confirm: Option<(String, String, String)>,
    /// In a narrow window: showing a panel rather than the list of them.
    pub(crate) opened: bool,
    pub(crate) available: Vec<&'static str>,
    pub(crate) status: HashMap<&'static str, system::Facts>,
    pub(crate) about: Option<SystemInfo>,
    /// What was typed into the colour field, while it is not yet a colour.
    pub(crate) hex: Option<String>,
    changed: HashMap<String, Instant>,
    pub(crate) backend: Box<dyn Backend>,
}

impl SettingsApp {
    pub fn new(settings: &Settings, backend: Box<dyn Backend>) -> Self {
        Self {
            settings: serde_json::to_value(settings).unwrap_or_default(),
            current: "general".into(),
            query: String::new(),
            back: Vec::new(),
            forward: Vec::new(),
            confirm: None,
            opened: false,
            // until the program says what there is: what every PC has
            available: system::PAGES.iter().map(|page| page.id).filter(|id| !["wifi", "bluetooth", "battery"].contains(id)).collect(),
            status: HashMap::new(),
            about: None,
            hex: None,
            changed: HashMap::new(),
            backend,
        }
    }

    pub fn current(&self) -> &str {
        &self.current
    }

    pub(crate) fn exists(&self, panel: &str) -> bool {
        model::panel(panel).is_some() || self.available.contains(&panel)
    }

    /// Show a panel, remembering where the user was.
    fn open(&mut self, panel: &str, cx: &mut Cx) {
        if !self.exists(panel) {
            return;
        }
        if panel != self.current {
            self.back.push(std::mem::replace(&mut self.current, panel.to_owned()));
            self.forward.clear();
        }
        self.show(cx);
    }

    /// The current panel was just chosen.
    fn show(&mut self, cx: &mut Cx) {
        self.query.clear();
        self.hex = None;
        self.opened = true;
        cx.scroll_top(view::scroll_id(&self.current));
        self.refresh();
    }

    /// Read what a Windows page or About shows.
    fn refresh(&mut self) {
        if let Some(page) = system::find(&self.current) {
            self.backend.status(page.id);
        }
        if self.current == "about" {
            self.about = Some(macify_winshell::pc::system_info());
        }
    }

    fn go_back(&mut self, cx: &mut Cx) {
        match self.back.pop() {
            Some(panel) => {
                self.forward.push(std::mem::replace(&mut self.current, panel));
                self.show(cx);
            }
            // a narrow window goes back to the list
            None => self.opened = false,
        }
    }

    fn go_forward(&mut self, cx: &mut Cx) {
        if let Some(panel) = self.forward.pop() {
            self.back.push(std::mem::replace(&mut self.current, panel));
            self.show(cx);
        }
    }

    pub(crate) fn value(&self, path: &str) -> Option<&Value> {
        model::get(&self.settings, path)
    }

    fn change(&mut self, path: &str, value: Value) {
        if self.value(path) == Some(&value) {
            return;
        }
        model::set(&mut self.settings, path, value.clone());
        self.changed.insert(path.to_owned(), Instant::now());
        self.backend.set(path, value);
    }

    /// Take the settings the shell sent, except for values changed here a moment ago.
    fn adopt(&mut self, settings: &Settings) {
        let Ok(mut next) = serde_json::to_value(settings) else { return };
        self.changed.retain(|_, at| at.elapsed() < OWN);
        for path in self.changed.keys() {
            if let Some(own) = model::get(&self.settings, path) {
                model::set(&mut next, path, own.clone());
            }
        }
        self.settings = next;
    }

    fn click(&mut self, id: &str, cx: &mut Cx) {
        if let Some(panel) = id.strip_prefix("nav:").or_else(|| id.strip_prefix("go:")) {
            let panel = panel.to_owned();
            self.open(&panel, cx);
        } else if let Some(section) = id.strip_prefix("reset:") {
            let row = model::description()
                .panels
                .iter()
                .flat_map(|panel| panel.groups.iter().flat_map(|group| &group.rows))
                .find(|row| row.section.as_deref() == Some(section));
            if let Some(row) = row {
                self.confirm = Some((section.to_owned(), row.label.clone(), row.confirm.clone().unwrap_or_default()));
                // the safe button has the keyboard
                cx.focus("sheet-cancel");
            }
        } else if let Some(rest) = id.strip_prefix("icon:") {
            if let Some((path, value)) = rest.rsplit_once(':') {
                let (path, value) = (path.to_owned(), Value::from(value));
                self.change(&path, value);
            }
        } else if let Some(target) = id.strip_prefix("open:") {
            let target = target.to_owned();
            self.backend.open(&target);
        } else {
            match id {
                "back" => self.go_back(cx),
                "forward" => self.go_forward(cx),
                "sheet-cancel" => self.confirm = None,
                "sheet-ok" => {
                    if let Some((section, _, _)) = self.confirm.take() {
                        // the answer replaces every value of the section
                        self.changed.clear();
                        self.backend.reset(&section);
                    }
                }
                _ => {}
            }
        }
    }

    fn select(&mut self, path: &str, index: usize) {
        let row = model::description()
            .panels
            .iter()
            .flat_map(|panel| panel.groups.iter().flat_map(|group| &group.rows))
            .find(|row| row.path.as_deref() == Some(path));
        let Some(row) = row else { return };
        let value = match row.control {
            model::Control::Color => view::PRESETS.get(index).map(|preset| preset.0),
            _ => row.options.get(index).map(|option| option.0.as_str()),
        };
        if let Some(value) = value {
            if row.control == model::Control::Color {
                self.hex = None;
            }
            self.change(path, Value::from(value));
        }
    }

    fn key(&mut self, key: Key, ctrl: bool, alt: bool, cx: &mut Cx) {
        match key {
            Key::Escape if self.confirm.is_some() => self.confirm = None,
            Key::Escape if !self.query.is_empty() => self.query.clear(),
            Key::Char('F') if ctrl => {
                self.opened = false;
                cx.focus("search");
            }
            Key::Left if alt => self.go_back(cx),
            Key::Right if alt => self.go_forward(cx),
            _ => {}
        }
    }
}

/// `#rrggbb` from what was typed (with or without the `#`).
pub(crate) fn color_text(typed: &str) -> Option<String> {
    let digits = typed.trim().trim_start_matches('#');
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("#{}", digits.to_ascii_lowercase()))
}

impl App for SettingsApp {
    fn view(&mut self, cx: &ViewCx) -> Node {
        view::window(self, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } => self.click(&id, cx),
            Event::Toggle { id, on } => {
                if let Some(path) = id.strip_prefix("set:") {
                    self.change(path, Value::Bool(on));
                }
            }
            Event::Value { id, value } => {
                if let Some(path) = id.strip_prefix("set:") {
                    self.change(path, model::number(value));
                }
            }
            Event::Select { id, index } => {
                if let Some(path) = id.strip_prefix("set:") {
                    self.select(path, index);
                }
            }
            Event::Text { id, text } if id == "search" => {
                if self.query.is_empty() && !text.trim().is_empty() {
                    cx.scroll_top(view::scroll_id("search"));
                }
                self.query = text;
                self.opened |= !self.query.trim().is_empty();
            }
            Event::Text { id, text } => {
                if let Some(path) = id.strip_prefix("hex:") {
                    if let Some(color) = color_text(&text) {
                        self.change(path, Value::from(color));
                    }
                    self.hex = Some(text);
                }
            }
            Event::Key { key, mods } => self.key(key, mods.ctrl, mods.alt, cx),
            // Windows' own state may have changed while the window was behind
            Event::Active(true) | Event::Shown => self.refresh(),
            Event::CloseRequested => cx.close(),
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, cx: &mut Cx) {
        let Ok(message) = message.downcast::<Message>() else { return };
        match *message {
            Message::Settings(settings) => self.adopt(&settings),
            Message::Goto(panel) => {
                self.confirm = None;
                self.open(&panel, cx);
            }
            Message::Status { page, facts } => {
                self.status.insert(page, facts);
            }
            Message::Available(pages) => {
                self.available = pages;
                if !self.exists(&self.current) {
                    "general".clone_into(&mut self.current);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
