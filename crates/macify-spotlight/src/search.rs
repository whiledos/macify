//! What Spotlight finds: apps, actions, files in Desktop, Documents and Downloads, copied texts and sums.

use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};

use macify_files::{
    places::{desktop, documents, downloads},
    search::{self, Query},
};

use crate::{apps::App, calc, score::score};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Apps,
    Files,
    Actions,
    Clipboard,
}

impl Scope {
    pub const ALL: [Scope; 5] = [Scope::All, Scope::Apps, Scope::Files, Scope::Actions, Scope::Clipboard];

    pub fn title(self) -> &'static str {
        match self {
            Scope::All => "All",
            Scope::Apps => "Apps",
            Scope::Files => "Files",
            Scope::Actions => "Actions",
            Scope::Clipboard => "Clipboard",
        }
    }

    fn wants(self, other: Scope) -> bool {
        self == Scope::All || self == other
    }
}

/// Something Spotlight can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    Sleep,
    Restart,
    ShutDown,
    Settings,
    Finder,
    Appearance,
}

impl Action {
    pub const ALL: [Action; 7] = [Action::Lock, Action::Sleep, Action::Restart, Action::ShutDown, Action::Settings, Action::Finder, Action::Appearance];

    pub fn title(self) -> &'static str {
        match self {
            Action::Lock => "Lock Screen",
            Action::Sleep => "Sleep",
            Action::Restart => "Restart\u{2026}",
            Action::ShutDown => "Shut Down\u{2026}",
            Action::Settings => "Macify Settings",
            Action::Finder => "Finder",
            Action::Appearance => "Toggle Dark Mode",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Action::Lock => "Lock this PC",
            Action::Sleep => "Put this PC to sleep",
            Action::Restart => "Restart this PC",
            Action::ShutDown => "Shut down this PC",
            Action::Settings => "Open Settings",
            Action::Finder => "Open a Finder window",
            Action::Appearance => "Switch between Light and Dark",
        }
    }

    /// Asked about first: unsaved work would be lost.
    pub fn confirmed(self) -> bool {
        matches!(self, Action::Restart | Action::ShutDown)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    App { name: String, target: String },
    File { name: String, path: String, folder: bool },
    Action(Action),
    /// A text copied earlier.
    Clip(String),
    /// A sum's result, and what was typed.
    Calc { value: String, typed: String },
}

/// The first line of a copied text, shortened.
pub fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("").trim();
    if line.chars().count() > max { format!("{}\u{2026}", line.chars().take(max).collect::<String>()) } else { line.to_owned() }
}

/// What a search looks through besides the files.
pub struct Sources<'a> {
    pub apps: &'a [App],
    /// Copied texts matching the query, newest first.
    pub clips: Vec<String>,
    pub search_files: bool,
}

/// Matches in the given folders, best first.
fn files(roots: &[PathBuf], text: &str, cancel: &AtomicBool) -> Vec<(u32, Hit)> {
    let roots: Vec<&PathBuf> = roots.iter().filter(|root| root.is_dir()).collect();
    let budget = Duration::from_millis(250 / roots.len().max(1) as u64 + 40);
    let mut hits = Vec::new();
    for root in roots {
        let found = search::search(root, &Query { text, show_hidden: false, limit: 6, budget }, cancel);
        for entry in found.entries {
            let rank = score(text, &entry.name).unwrap_or(50);
            hits.push((rank, Hit::File { folder: entry.is_dir, name: entry.name, path: entry.path }));
        }
    }
    hits.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    hits.truncate(6);
    hits
}

/// The folder a found file is in.
pub fn folder_of(path: &str) -> String {
    Path::new(path).parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The results for `query` in `scope`, best first (the sum first of all). May take a few hundred milliseconds when it
/// looks through files; `cancel` stops that early.
pub fn search(query: &str, scope: Scope, sources: &Sources, cancel: &AtomicBool) -> Vec<Hit> {
    search_in(query, scope, sources, &[desktop(), documents(), downloads()], cancel)
}

fn search_in(query: &str, scope: Scope, sources: &Sources, roots: &[PathBuf], cancel: &AtomicBool) -> Vec<Hit> {
    let text = query.trim();
    if scope == Scope::Clipboard {
        return sources.clips.iter().cloned().map(Hit::Clip).collect();
    }
    if text.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(u32, Hit)> = Vec::new();
    if scope.wants(Scope::Apps) {
        let mut found: Vec<(u32, Hit)> = sources
            .apps
            .iter()
            .filter_map(|app| score(text, &app.name).map(|rank| (rank + 50, Hit::App { name: app.name.clone(), target: app.target() })))
            .collect();
        found.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
        found.truncate(if scope == Scope::Apps { 12 } else { 5 });
        ranked.extend(found);
    }
    if scope.wants(Scope::Actions) {
        ranked.extend(Action::ALL.iter().filter_map(|&action| score(text, action.title()).map(|rank| (rank, Hit::Action(action)))));
    }
    if scope.wants(Scope::Files) && sources.search_files && text.chars().count() >= 2 {
        ranked.extend(files(roots, text, cancel));
    }
    if scope == Scope::All {
        // stable: equal ranks keep apps before actions before files
        ranked.sort_by_key(|(rank, _)| std::cmp::Reverse(*rank));
    }
    let mut hits: Vec<Hit> = ranked.into_iter().map(|(_, hit)| hit).collect();
    if scope.wants(Scope::Actions)
        && let Some(value) = calc::evaluate(text)
    {
        hits.insert(0, Hit::Calc { value: calc::show(value), typed: text.to_owned() });
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Vec<App> {
        ["Notepad", "Notepad++", "Calculator", "Settings", "Snipping Tool"].iter().map(|name| App { name: (*name).into(), id: format!("{name}.exe") }).collect()
    }

    fn run(query: &str, scope: Scope, search_files: bool, roots: &[PathBuf]) -> Vec<Hit> {
        let apps = apps();
        let sources = Sources { apps: &apps, clips: vec!["copied text".into()], search_files };
        search_in(query, scope, &sources, roots, &AtomicBool::new(false))
    }

    fn titles(hits: &[Hit]) -> Vec<String> {
        hits.iter()
            .map(|hit| match hit {
                Hit::App { name, .. } | Hit::File { name, .. } => name.clone(),
                Hit::Action(action) => action.title().into(),
                Hit::Clip(text) => text.clone(),
                Hit::Calc { value, .. } => format!("={value}"),
            })
            .collect()
    }

    #[test]
    fn apps_and_actions_are_ranked_together() {
        assert_eq!(titles(&run("note", Scope::All, false, &[])), ["Notepad", "Notepad++"]);
        let settings = titles(&run("sett", Scope::All, false, &[]));
        assert_eq!(settings[0], "Settings", "an app wins over an action of the same rank: {settings:?}");
        assert!(settings.contains(&"Macify Settings".to_owned()));
        assert_eq!(titles(&run("sett", Scope::Actions, false, &[])), ["Macify Settings"]);
        assert!(run("", Scope::All, false, &[]).is_empty());
    }

    #[test]
    fn sums_come_first_where_actions_are() {
        assert_eq!(titles(&run("2*21", Scope::All, false, &[])), ["=42"]);
        assert_eq!(titles(&run("2*21", Scope::Actions, false, &[])), ["=42"]);
        assert!(run("2*21", Scope::Apps, false, &[]).is_empty());
    }

    #[test]
    fn the_clipboard_scope_shows_copied_texts_even_without_a_query() {
        assert_eq!(run("", Scope::Clipboard, false, &[]), [Hit::Clip("copied text".into())]);
    }

    #[test]
    fn files_are_found_when_searching_them_is_on() {
        let root = std::env::temp_dir().join(format!("macify-spotlight-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Holiday photos")).unwrap();
        std::fs::write(root.join("holiday plan.txt"), b"x").unwrap();
        let roots = [root.clone()];
        let found = run("holiday", Scope::Files, true, &roots);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().any(|hit| matches!(hit, Hit::File { folder: true, .. })));
        assert!(run("holiday", Scope::Files, false, &roots).is_empty());
        assert!(run("h", Scope::Files, true, &roots).is_empty(), "one letter is not searched for");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_copied_text_is_titled_by_its_first_line() {
        assert_eq!(first_line("\n  Hello world  \nsecond", 90), "Hello world");
        assert_eq!(first_line("abcdef", 3), "abc…");
    }
}
