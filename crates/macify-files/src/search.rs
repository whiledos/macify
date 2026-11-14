//! Search inside a folder tree: every word of the query must occur in the name.
//!
//! This walks the folders itself, shallow matches first, with a result limit and a deadline. Windows
//! Search (the index) would be faster over a whole drive; it is not used yet.

use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::listing::Entry;

pub struct Query<'a> {
    pub text: &'a str,
    pub show_hidden: bool,
    /// Stop after this many matches.
    pub limit: usize,
    /// Stop after this long, however much is left.
    pub budget: Duration,
}

#[derive(Debug, Default, Serialize)]
pub struct Found {
    pub entries: Vec<Entry>,
    /// False when the limit, the deadline or a cancel cut the search short.
    pub complete: bool,
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

pub fn matches(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    !words.is_empty() && words.iter().all(|word| name.contains(word.as_str()))
}

pub fn search(root: &Path, query: &Query, cancel: &AtomicBool) -> Found {
    let words = words(query.text);
    let mut found = Found { entries: Vec::new(), complete: true };
    if words.is_empty() {
        return found;
    }
    let deadline = Instant::now() + query.budget;
    let mut queue: VecDeque<PathBuf> = VecDeque::from([root.to_path_buf()]);
    let mut checked = 0u32;
    while let Some(dir) = queue.pop_front() {
        let Ok(items) = fs::read_dir(&dir) else { continue };
        for item in items.flatten() {
            checked += 1;
            if checked % 256 == 0 && (cancel.load(Ordering::Relaxed) || Instant::now() > deadline) {
                found.complete = false;
                return found;
            }
            let Some(entry) = Entry::of(&item.path(), item.metadata().ok()) else { continue };
            if entry.hidden && !query.show_hidden {
                continue;
            }
            if entry.is_dir && !entry.is_link {
                queue.push_back(item.path());
            }
            if matches(&entry.name, &words) {
                found.entries.push(entry);
                if found.entries.len() >= query.limit {
                    found.complete = false;
                    return found;
                }
            }
        }
    }
    // Names that start with the query first; the walk order (shallow first) decides among equals.
    let first = words[0].clone();
    found.entries.sort_by_key(|entry| !entry.name.to_lowercase().starts_with(&first));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    fn run(root: &Path, text: &str, limit: usize) -> Found {
        search(root, &Query { text, show_hidden: false, limit, budget: Duration::from_secs(5) }, &AtomicBool::new(false))
    }

    fn names(found: &Found) -> Vec<&str> {
        found.entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn every_word_must_match_and_case_is_ignored() {
        let scratch = Scratch::new("search");
        scratch.file("Holiday Photos 2024.txt", "");
        scratch.file("photos.txt", "");
        scratch.file("sub/deep/My Photos.md", "");
        scratch.file("unrelated.txt", "");
        let found = run(&scratch.0, "PHOTOS", 50);
        assert!(found.complete);
        // "photos.txt" starts with the query, so it leads; the rest in walk order (shallow first)
        assert_eq!(names(&found), ["photos.txt", "Holiday Photos 2024.txt", "My Photos.md"]);
        assert_eq!(names(&run(&scratch.0, "photos 2024", 50)), ["Holiday Photos 2024.txt"]);
        assert!(run(&scratch.0, "   ", 50).entries.is_empty());
    }

    #[test]
    fn the_limit_stops_the_walk_and_says_so() {
        let scratch = Scratch::new("search-limit");
        for n in 0..10 {
            scratch.file(&format!("match{n}.txt"), "");
        }
        let found = run(&scratch.0, "match", 3);
        assert_eq!(found.entries.len(), 3);
        assert!(!found.complete);
    }

    #[test]
    fn a_cancelled_search_returns_what_it_has() {
        let scratch = Scratch::new("search-cancel");
        for n in 0..600 {
            scratch.file(&format!("match{n}.txt"), "");
        }
        let cancel = AtomicBool::new(true);
        let found = search(&scratch.0, &Query { text: "match", show_hidden: false, limit: 10_000, budget: Duration::from_secs(5) }, &cancel);
        assert!(!found.complete);
        assert!(found.entries.len() < 600);
    }
}
