//! The notifications of other programs, taken over. Windows keeps every notification it shows in a small
//! database (`wpndatabase.db`); a watcher reads the new ones there and shows each as a Macify banner. To
//! keep Windows' own banner from appearing as well, "Show notification banner" is switched off for the
//! program (the notification still lands in Windows' list); what was changed is written down and put back
//! when the feature is turned off or Macify quits.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime},
};

use rusqlite::{Connection, types::ValueRef};
use winreg::{RegKey, enums::*};

use crate::{Note, push, tidy};

const SETTINGS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

/// `&amp;` and the like, and numeric references.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';').filter(|&end| end <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let replaced = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|number| number.parse().ok()))
                .and_then(char::from_u32),
        };
        match replaced {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The title and the text of a toast's XML: the first line of text is the title, the rest is the body.
/// A line marked as attribution ("via ...") is left out.
pub fn parse_toast(xml: &str) -> Option<(String, String)> {
    let mut texts = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<text") {
        let after = &rest[start + 5..];
        if !after.starts_with([' ', '>', '/', '\t', '\r', '\n']) {
            rest = after;
            continue;
        }
        let tag_end = after.find('>')?;
        let attributes = &after[..tag_end];
        if attributes.ends_with('/') {
            rest = &after[tag_end + 1..];
            continue;
        }
        let inner = &after[tag_end + 1..];
        let close = inner.find("</text>")?;
        let text = decode(&inner[..close]);
        if !attributes.contains("placement=\"attribution\"") && !text.trim().is_empty() {
            texts.push(text.trim().to_owned());
        }
        rest = &inner[close + 7..];
    }
    let mut texts = texts.into_iter();
    let title = texts.next()?;
    Some((title, texts.collect::<Vec<_>>().join("\n")))
}

/// A payload column as text (UTF-8 or UTF-16).
fn payload_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.iter().skip(1).step_by(2).take(16).all(|&b| b == 0) && bytes.len() > 4 {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units).trim_start_matches('\u{FEFF}').to_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications").join("wpndatabase.db"))
}

fn stamp(path: &Path) -> Option<SystemTime> {
    let main = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let log = std::fs::metadata(path.with_extension("db-wal")).and_then(|m| m.modified()).ok();
    main.max(log)
}

/// A readable copy of the database (the notification service keeps the original open).
fn copy_of(path: &Path) -> Option<PathBuf> {
    let folder = std::env::temp_dir().join("macify-wpn");
    std::fs::create_dir_all(&folder).ok()?;
    let target = folder.join("wpn.db");
    let _ = std::fs::remove_file(folder.join("wpn.db-shm"));
    let _ = std::fs::remove_file(folder.join("wpn.db-wal"));
    std::fs::copy(path, &target).ok()?;
    if let Ok(wal) = std::fs::metadata(path.with_extension("db-wal")) {
        if wal.len() > 0 {
            let _ = std::fs::copy(path.with_extension("db-wal"), folder.join("wpn.db-wal"));
        }
    }
    Some(target)
}

struct Toast {
    id: i64,
    app: Option<String>,
    title: String,
    body: String,
}

/// The toasts newer than `after`, and the newest id there is.
fn read(copy: &Path, after: Option<i64>) -> rusqlite::Result<(Vec<Toast>, i64)> {
    let db = Connection::open(copy)?;
    let newest: i64 = db.query_row("SELECT COALESCE(MAX(Id), 0) FROM Notification", [], |row| row.get(0))?;
    let Some(after) = after else { return Ok((Vec::new(), newest)) };
    let mut statement = db.prepare(
        "SELECT n.Id, n.Type, n.Payload, h.PrimaryId FROM Notification n \
         LEFT JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id > ?1 ORDER BY n.Id",
    )?;
    let mut found = Vec::new();
    let mut rows = statement.query([after])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        if !kind.eq_ignore_ascii_case("toast") {
            continue;
        }
        let bytes = match row.get_ref(2)? {
            ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.to_vec(),
            _ => continue,
        };
        let Some((title, body)) = parse_toast(&payload_text(&bytes)) else { continue };
        found.push(Toast { id: row.get(0)?, app: row.get::<_, Option<String>>(3)?, title, body });
    }
    Ok((found, newest))
}

fn state_file() -> PathBuf {
    macify_core::paths::state_dir().join("notification-banners.txt")
}

/// Switch Windows' own banner off for one program, writing down what it was.
fn suppress(app: &str) {
    let settings = RegKey::predef(HKEY_CURRENT_USER);
    let Ok((key, _)) = settings.create_subkey(format!(r"{SETTINGS_KEY}\{app}")) else { return };
    let before = key.get_value::<u32, _>("ShowBanner").ok();
    if before == Some(0) {
        return;
    }
    let mut known = std::fs::read_to_string(state_file()).unwrap_or_default();
    if !known.lines().any(|line| line.split('\t').next() == Some(app)) {
        known.push_str(&format!("{app}\t{}\n", before.map_or("-".to_owned(), |v| v.to_string())));
        let _ = std::fs::create_dir_all(macify_core::paths::state_dir());
        let _ = std::fs::write(state_file(), known);
    }
    let _ = key.set_value("ShowBanner", &0u32);
}

/// Put every banner setting back as it was.
pub fn restore_banners() {
    let Ok(known) = std::fs::read_to_string(state_file()) else { return };
    let settings = RegKey::predef(HKEY_CURRENT_USER);
    for line in known.lines() {
        let Some((app, before)) = line.split_once('\t') else { continue };
        let Ok(key) = settings.open_subkey_with_flags(format!(r"{SETTINGS_KEY}\{app}"), KEY_SET_VALUE) else { continue };
        match before.parse::<u32>() {
            Ok(value) => {
                let _ = key.set_value("ShowBanner", &value);
            }
            Err(_) => {
                let _ = key.delete_value("ShowBanner");
            }
        }
    }
    let _ = std::fs::remove_file(state_file());
}

fn suppress_all_known() {
    let Ok(settings) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(SETTINGS_KEY) else { return };
    let names: Vec<String> = settings.enum_keys().flatten().collect();
    for name in names {
        suppress(&name);
    }
}

fn run() {
    let (mut last_id, mut last_stamp, mut applied) = (None::<i64>, None::<SystemTime>, false);
    let mut reported = HashSet::new();
    loop {
        std::thread::sleep(Duration::from_millis(700));
        if !macify_core::settings::get().general.replace_system_notifications {
            if applied {
                restore_banners();
                applied = false;
            }
            continue;
        }
        if !applied {
            suppress_all_known();
            applied = true;
        }
        let Some(path) = database() else { continue };
        let now = stamp(&path);
        if now.is_none() || now == last_stamp {
            continue;
        }
        let Some(copy) = copy_of(&path) else { continue };
        match read(&copy, last_id) {
            Ok((toasts, newest)) => {
                last_stamp = now;
                last_id = Some(newest);
                for toast in toasts {
                    if let Some(app) = &toast.app {
                        suppress(app);
                    }
                    let icon = toast.app.as_deref().map(|app| format!("shell:AppsFolder\\{app}")).unwrap_or_default();
                    let pixels = macify_winshell::apps::icon(&icon);
                    push(Note { app: icon, title: tidy(&toast.title, 60), body: tidy(&toast.body, 160), icon: pixels });
                    let _ = toast.id;
                }
            }
            Err(error) => {
                if reported.insert(error.to_string()) {
                    macify_core::log::warn(format!("could not read Windows' notifications: {error}"));
                }
            }
        }
    }
}

/// Start the watcher (once).
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_ok() {
        let _ = std::thread::Builder::new().name("macify-toasts".into()).spawn(run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_gives_its_title_and_its_text() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>PingUA &#183; Check</text><text>Alerts work &amp; this is a test.</text><text placement="attribution">via PingUA</text></binding></visual></toast>"#;
        let (title, body) = parse_toast(xml).unwrap();
        assert_eq!(title, "PingUA \u{B7} Check");
        assert_eq!(body, "Alerts work & this is a test.");
    }

    #[test]
    fn a_single_line_is_a_title_and_a_toast_without_text_is_nothing() {
        assert_eq!(parse_toast("<toast><binding><text id=\"1\">Hi</text></binding></toast>"), Some(("Hi".into(), String::new())));
        assert_eq!(parse_toast("<toast><binding><image src=\"a\"/></binding></toast>"), None);
        assert_eq!(parse_toast("<toast><textBox id=\"x\"/><text>Real</text></toast>"), Some(("Real".into(), String::new())));
    }

    #[test]
    fn payloads_come_as_utf8_or_utf16() {
        let utf16: Vec<u8> = "<toast/>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(payload_text(&utf16), "<toast/>");
        assert_eq!(payload_text(b"<toast/>"), "<toast/>");
    }
}
