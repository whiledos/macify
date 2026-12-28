//! Notification banners in the style of macOS Tahoe: a glass card that slides in at the top right,
//! stays a few seconds (longer while the pointer is on it) and slides out. The compositor owns the
//! windows; anything may queue a note with [`push`].

pub mod banner;
pub mod motion;
pub mod dialog;
pub mod sound;
pub mod system;
pub mod volume;

use std::sync::Mutex;

/// What a banner shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// The app the note comes from, as `macify_winshell::apps` knows apps (a path or `shell:AppsFolder\...`);
    /// its icon is drawn. Empty for Macify itself.
    pub app: String,
    pub title: String,
    pub body: String,
    /// The app's icon, found by whoever queued the note (asking the shell for it on the thread that shows banners
    /// froze the Dock for up to a fifth of a second at every notification).
    pub icon: Option<macify_winshell::apps::Pixels>,
}

static QUEUE: Mutex<Vec<Note>> = Mutex::new(Vec::new());

/// A note that has been shown, for the Notification Center.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Seconds since 1970.
    pub time: u64,
    pub app: String,
    pub title: String,
    pub body: String,
}

static HISTORY: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
const HISTORY_LIMIT: usize = 100;

static WAKE: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Register what wakes the compositor when a note has been queued (it sleeps while nothing moves).
pub fn set_waker(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
}

/// Queue a note; the compositor shows it on its next turn. It is also kept in the history.
pub fn push(note: Note) {
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    {
        let mut history = HISTORY.lock().unwrap();
        history.push(Entry { time, app: note.app.clone(), title: note.title.clone(), body: note.body.clone() });
        let extra = history.len().saturating_sub(HISTORY_LIMIT);
        history.drain(..extra);
    }
    QUEUE.lock().unwrap().push(note);
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

/// The notifications shown so far, newest first.
pub fn history() -> Vec<Entry> {
    HISTORY.lock().unwrap().iter().rev().cloned().collect()
}

pub fn clear_history() {
    HISTORY.lock().unwrap().clear();
}

/// Everything queued since the last call.
pub fn drain() -> Vec<Note> {
    std::mem::take(&mut *QUEUE.lock().unwrap())
}

/// Notes that came while a fullscreen program covered every display; their banners wait for a free one.
static HELD: Mutex<Vec<Note>> = Mutex::new(Vec::new());
/// As many as fit on the screen at once; older ones are still in the Notification Center.
const HELD_LIMIT: usize = 4;

/// Put aside what is queued until a display is free. Returns whether there was anything new.
pub fn hold() -> bool {
    let fresh = drain();
    if fresh.is_empty() {
        return false;
    }
    let mut held = HELD.lock().unwrap();
    held.extend(fresh);
    let extra = held.len().saturating_sub(HELD_LIMIT);
    held.drain(..extra);
    true
}

/// The notes put aside by [`hold`], oldest first.
pub fn take_held() -> Vec<Note> {
    std::mem::take(&mut *HELD.lock().unwrap())
}

/// A text that fits a banner:control characters and runs of blanks become single spaces, and it is
/// cut at `max` characters with an ellipsis.
pub fn tidy(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = true;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    let out = out.trim_end().to_owned();
    if out.chars().count() > max { format!("{}\u{2026}", out.chars().take(max.saturating_sub(1)).collect::<String>().trim_end()) } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cleaned_and_cut() {
        assert_eq!(tidy("  a \n\t b  ", 20), "a b");
        assert_eq!(tidy("abcdefghij", 5), "abcd\u{2026}");
        assert_eq!(tidy("", 5), "");
    }

    /// The queue is shared by the whole process, so tests that use it take turns.
    static QUEUE_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    fn notes_wait_while_every_display_is_covered() {
        let _turn = QUEUE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        drain();
        take_held();
        assert!(!hold(), "nothing was queued");
        for title in ["1", "2", "3", "4", "5"] {
            push(Note { app: String::new(), title: title.into(), body: String::new(), icon: None });
            assert!(hold(), "each new note is announced");
        }
        assert!(!hold(), "a waiting note is not announced again");
        assert!(drain().is_empty());
        let titles: Vec<_> = take_held().into_iter().map(|note| note.title).collect();
        assert_eq!(titles, ["2", "3", "4", "5"]);
        assert!(take_held().is_empty());
    }

    #[test]
    fn the_queue_hands_over_everything_once() {
        let _turn = QUEUE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        push(Note { app: String::new(), title: "one".into(), body: String::new(), icon: None });
        push(Note { app: String::new(), title: "two".into(), body: String::new(), icon: None });
        let got = drain();
        assert!(got.iter().any(|n| n.title == "one") && got.iter().any(|n| n.title == "two"));
        assert!(drain().iter().all(|n| n.title != "one" && n.title != "two"));
    }
}
