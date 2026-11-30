//! What the processes say to each other. A message this build does not know is answered (when it asks for an
//! answer) or skipped; it never ends a process.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::apps::AppId;

/// The version of this protocol. Processes of different versions do not talk: they come from one setup and are
/// replaced together, so a mismatch means a leftover process of an older install.
pub const PROTOCOL: u32 = 1;

/// What a connecting process is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// `macify-island.exe`: the Dynamic Island.
    Island,
    /// `macify-web.exe`: the host of the windows that are still web pages (until they are native).
    Web,
    /// `macify-apps.exe --app <id>`: one native app.
    App,
}

/// The first message of a child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub protocol: u32,
    pub role: Role,
    /// Checked against the process at the other end of the pipe.
    pub pid: u32,
    pub version: String,
    #[serde(default)]
    pub app: Option<AppId>,
}

/// Which view Spotlight opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpotlightMode {
    Search,
    /// The grid of apps.
    Apps,
}

impl SpotlightMode {
    pub fn id(self) -> &'static str {
        match self {
            SpotlightMode::Search => "search",
            SpotlightMode::Apps => "apps",
        }
    }

    /// `apps` is the grid; everything else is the search field.
    pub fn from_id(id: &str) -> Self {
        if id == "apps" { SpotlightMode::Apps } else { SpotlightMode::Search }
    }
}

/// A window of the web window host the shell asks for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Window {
    /// A Finder window: the one already open comes forward; `path` opens a new one there.
    Finder { path: Option<String> },
    /// Settings, at a panel.
    Settings { panel: Option<String> },
    /// Spotlight, or hidden again if it is on screen.
    Spotlight { mode: SpotlightMode },
    /// Show or hide the Notification Center.
    NotificationCenter,
    /// Show or hide the Sound panel with its top right corner at this point (screen pixels).
    Sound { x: i32, y: i32 },
    GlassLab,
}

/// What the shell tells a child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    /// The settings changed.
    Settings { settings: Value },
    Open { window: Window },
    /// Start the island's timer, or cancel it with 0.
    IslandTimer { seconds: u32 },
    /// Keep the child's window `window` (a raw handle) out of screen capture while the shell draws glass under it,
    /// or let it back in. Only the process that owns a window can do that.
    Exclude { window: i64, excluded: bool },
    /// Save and leave.
    Quit,
}

/// Something a child asks the shell for; it is answered with a [`Message::Reply`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Call {
    /// Change one setting by its dotted path; the answer is the settings as they now are.
    SettingsSet { path: String, value: Value },
    /// Put one section back to its defaults; the answer is the settings.
    SettingsReset { section: String },
    /// The clipboard history the shell keeps, matching `query`.
    ClipboardRecent { query: String },
    /// The notifications Macify has shown, newest first.
    NotificationHistory,
    ClearNotifications,
}

/// One area of glass a web page asks for, in the page's CSS pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Glass {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub radius: f32,
    /// "regular" (default) or "clear"
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub frost: Option<f32>,
    #[serde(default)]
    pub adapt: Option<f32>,
    #[serde(default)]
    pub opacity: Option<f32>,
}

/// The most glass shapes one window may ask for.
pub const MAX_REGIONS: usize = 256;

/// Something a child reports; nothing is answered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// Draw glass under the child's window `window` (a raw handle). No regions takes it away.
    GlassRegions { window: i64, scale: f32, regions: Vec<Glass> },
    /// Show a banner.
    Notify { app: String, title: String, body: String },
    /// How many windows the web window host has on screen or minimized; with none for a while it is closed.
    Surfaces { open: u32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Message {
    // child to shell
    Hello(Hello),
    Call { id: u64, call: Call },
    Event { event: Event },
    // shell to child
    Welcome { protocol: u32, version: String, settings: Value },
    Reject { reason: String },
    Command { command: Command },
    Reply { id: u64, result: Result<Value, String> },
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        // every field is plain data; this cannot fail
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// A frame that arrived.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    Message(Box<Message>),
    /// Valid JSON this build cannot read: `id` when it waits for an answer.
    Unknown { id: Option<u64>, kind: String },
    /// Not a message at all: the connection is broken.
    Garbage,
}

pub fn decode(bytes: &[u8]) -> Incoming {
    if let Ok(message) = serde_json::from_slice(bytes) {
        return Incoming::Message(Box::new(message));
    }
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(bytes) else { return Incoming::Garbage };
    let Some(kind) = object.get("type").and_then(Value::as_str) else { return Incoming::Garbage };
    let id = (kind == "call").then(|| object.get("id").and_then(Value::as_u64)).flatten();
    // only the type's name is kept: the rest may hold anything
    Incoming::Unknown { id, kind: kind.chars().take(40).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round_trip(message: Message) {
        let bytes = message.encode();
        assert_eq!(decode(&bytes), Incoming::Message(Box::new(message)), "{}", String::from_utf8_lossy(&bytes));
    }

    #[test]
    fn every_message_survives_the_wire() {
        round_trip(Message::Hello(Hello { protocol: PROTOCOL, role: Role::App, pid: 7, version: "2".into(), app: Some(AppId::Notes) }));
        round_trip(Message::Call { id: 3, call: Call::SettingsSet { path: "dock.size".into(), value: json!(1.2) } });
        round_trip(Message::Call { id: 4, call: Call::NotificationHistory });
        round_trip(Message::Event { event: Event::GlassRegions { window: 0x1234, scale: 1.5, regions: vec![Glass { x: 1.0, y: 2.0, width: 3.0, height: 4.0, radius: 5.0, variant: Some("clear".into()), frost: None, adapt: Some(0.5), opacity: None }] } });
        round_trip(Message::Welcome { protocol: PROTOCOL, version: "2".into(), settings: json!({ "dock": {} }) });
        round_trip(Message::Reject { reason: "no".into() });
        for window in [
            Window::Finder { path: Some(r"C:\Users".into()) },
            Window::Settings { panel: None },
            Window::Spotlight { mode: SpotlightMode::Apps },
            Window::NotificationCenter,
            Window::Sound { x: -5, y: 10 },
            Window::GlassLab,
        ] {
            round_trip(Message::Command { command: Command::Open { window } });
        }
        round_trip(Message::Command { command: Command::Quit });
        round_trip(Message::Reply { id: 9, result: Ok(json!(["a"])) });
        round_trip(Message::Reply { id: 9, result: Err("bad".into()) });
    }

    #[test]
    fn what_this_build_does_not_know_is_named_not_fatal() {
        let newer = br#"{ "type": "call", "id": 12, "call": { "name": "makeCoffee" } }"#;
        assert_eq!(decode(newer), Incoming::Unknown { id: Some(12), kind: "call".into() });
        let newer = br#"{ "type": "command", "command": { "name": "dance" } }"#;
        assert_eq!(decode(newer), Incoming::Unknown { id: None, kind: "command".into() });
        assert_eq!(decode(br#"{ "type": "weather", "id": 1 }"#), Incoming::Unknown { id: None, kind: "weather".into() });
    }

    #[test]
    fn nonsense_is_garbage() {
        for bytes in [&b""[..], b"not json", b"[1,2]", b"{}", br#"{"type":5}"#] {
            assert_eq!(decode(bytes), Incoming::Garbage, "{}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn spotlight_modes_have_the_page_names() {
        assert_eq!(SpotlightMode::from_id("apps"), SpotlightMode::Apps);
        assert_eq!(SpotlightMode::from_id("anything"), SpotlightMode::Search);
        assert_eq!(SpotlightMode::Apps.id(), "apps");
    }
}
