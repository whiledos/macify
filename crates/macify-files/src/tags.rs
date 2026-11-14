//! Finder tags: a colour per tag, kept in `%APPDATA%\Macify\tags.json` (NTFS has no tag attribute).
//! The store follows renames and moves made through the Finder; changes made elsewhere are not seen.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::Serialize;

use crate::listing::Entry;

/// The seven tags every Finder starts with: id and display name.
pub const TAGS: [(&str, &str); 7] =
    [("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("blue", "Blue"), ("purple", "Purple"), ("gray", "Gray")];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tag {
    pub id: &'static str,
    pub name: &'static str,
}

pub fn all() -> Vec<Tag> {
    TAGS.iter().map(|(id, name)| Tag { id, name }).collect()
}

fn is_tag(id: &str) -> bool {
    TAGS.iter().any(|(known, _)| *known == id)
}

/// Windows paths are case-insensitive: one key per file whatever the spelling.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

pub struct TagStore {
    file: PathBuf,
    /// key -> (path as last seen, tag ids)
    items: BTreeMap<String, (String, Vec<String>)>,
}

impl TagStore {
    pub fn open(file: PathBuf) -> TagStore {
        let items = fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<BTreeMap<String, Vec<String>>>(&text).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(path, tags)| (key(Path::new(&path)), (path, tags)))
            .collect();
        TagStore { file, items }
    }

    fn save(&self) {
        let plain: BTreeMap<&String, &Vec<String>> = self.items.values().map(|(path, tags)| (path, tags)).collect();
        let Ok(text) = serde_json::to_string_pretty(&plain) else { return };
        let write = || -> io::Result<()> {
            if let Some(parent) = self.file.parent() {
                fs::create_dir_all(parent)?;
            }
            let temp = self.file.with_extension("json.tmp");
            fs::write(&temp, text)?;
            fs::rename(&temp, &self.file)
        };
        if let Err(error) = write() {
            macify_core::log::warn(format!("could not save the tags: {error}"));
        }
    }

    pub fn tags_of(&self, path: &Path) -> Vec<String> {
        self.items.get(&key(path)).map(|(_, tags)| tags.clone()).unwrap_or_default()
    }

    /// Replace the tags of a file. Unknown ids are dropped; no tags removes the entry.
    pub fn set(&mut self, path: &Path, tags: &[String]) {
        let mut clean: Vec<String> = Vec::new();
        for tag in tags {
            if is_tag(tag) && !clean.contains(tag) {
                clean.push(tag.clone());
            }
        }
        if clean.is_empty() {
            self.items.remove(&key(path));
        } else {
            self.items.insert(key(path), (path.to_string_lossy().into_owned(), clean));
        }
        self.save();
    }

    /// Add the tag when the file lacks it, remove it when present. Returns whether it is set now.
    pub fn toggle(&mut self, path: &Path, tag: &str) -> bool {
        let mut tags = self.tags_of(path);
        let now = if let Some(at) = tags.iter().position(|have| have == tag) {
            tags.remove(at);
            false
        } else {
            tags.push(tag.to_owned());
            true
        };
        self.set(path, &tags);
        now && is_tag(tag)
    }

    /// Every file carrying `tag`, that still exists.
    pub fn paths_with(&self, tag: &str) -> Vec<PathBuf> {
        self.items
            .values()
            .filter(|(_, tags)| tags.iter().any(|have| have == tag))
            .map(|(path, _)| PathBuf::from(path))
            .filter(|path| path.exists())
            .collect()
    }

    /// A file or folder moved or was renamed: it and everything below it keep their tags.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let (from_key, to_text) = (key(from), to.to_string_lossy().into_owned());
        let below = format!("{from_key}\\");
        let affected: Vec<String> = self.items.keys().filter(|k| **k == from_key || k.starts_with(&below)).cloned().collect();
        if affected.is_empty() {
            return;
        }
        for old in affected {
            let (path, tags) = self.items.remove(&old).expect("just listed");
            // Keep the spelling of the part below the moved folder.
            let rest = path.get(from.to_string_lossy().trim_end_matches('\\').len()..).unwrap_or("");
            let now = format!("{}{rest}", to_text.trim_end_matches('\\'));
            self.items.insert(key(Path::new(&now)), (now, tags));
        }
        self.save();
    }

    /// A file or folder was deleted: forget it and everything below it.
    pub fn removed(&mut self, path: &Path) {
        let (this, below) = (key(path), format!("{}\\", key(path)));
        let before = self.items.len();
        self.items.retain(|k, _| *k != this && !k.starts_with(&below));
        if self.items.len() != before {
            self.save();
        }
    }

    pub fn fill(&self, entries: &mut [Entry]) {
        if self.items.is_empty() {
            return;
        }
        for entry in entries {
            entry.tags = self.tags_of(Path::new(&entry.path));
        }
    }
}

/// The user's store, opened on first use.
pub fn global() -> &'static Mutex<TagStore> {
    static STORE: OnceLock<Mutex<TagStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(TagStore::open(macify_core::paths::config_dir().join("tags.json"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    fn store(scratch: &Scratch) -> TagStore {
        TagStore::open(scratch.0.join("tags.json"))
    }

    #[test]
    fn tags_are_set_toggled_and_survive_a_restart() {
        let scratch = Scratch::new("tags");
        let mut tags = store(&scratch);
        let file = Path::new(r"C:\Users\me\a.txt");
        assert!(tags.tags_of(file).is_empty());
        assert!(tags.toggle(file, "red"));
        assert!(tags.toggle(file, "blue"));
        assert!(!tags.toggle(file, "red"));
        assert!(!tags.toggle(file, "not-a-tag"), "unknown tags are refused");
        assert_eq!(tags.tags_of(file), ["blue"]);
        // case does not matter on Windows
        assert_eq!(tags.tags_of(Path::new(r"c:\users\ME\A.TXT")), ["blue"]);

        let reopened = store(&scratch);
        assert_eq!(reopened.tags_of(file), ["blue"]);
    }

    #[test]
    fn a_moved_folder_takes_the_tags_of_its_contents_along() {
        let scratch = Scratch::new("tags-move");
        let mut tags = store(&scratch);
        tags.set(Path::new(r"C:\a\Folder"), &["green".into()]);
        tags.set(Path::new(r"C:\a\Folder\inner.txt"), &["red".into()]);
        tags.set(Path::new(r"C:\a\Folder2\other.txt"), &["red".into()]);
        tags.moved(Path::new(r"C:\a\Folder"), Path::new(r"C:\b\Renamed"));
        assert_eq!(tags.tags_of(Path::new(r"C:\b\Renamed")), ["green"]);
        assert_eq!(tags.tags_of(Path::new(r"C:\b\Renamed\inner.txt")), ["red"]);
        assert!(tags.tags_of(Path::new(r"C:\a\Folder")).is_empty());
        assert_eq!(tags.tags_of(Path::new(r"C:\a\Folder2\other.txt")), ["red"], "a folder with a longer name is not below it");
    }

    #[test]
    fn deleting_forgets_the_folder_and_everything_in_it() {
        let scratch = Scratch::new("tags-delete");
        let mut tags = store(&scratch);
        tags.set(Path::new(r"C:\a\Folder\x.txt"), &["red".into()]);
        tags.set(Path::new(r"C:\a\Folder"), &["red".into()]);
        tags.set(Path::new(r"C:\a\Folder2"), &["red".into()]);
        tags.removed(Path::new(r"C:\a\Folder"));
        assert!(tags.tags_of(Path::new(r"C:\a\Folder\x.txt")).is_empty());
        assert_eq!(tags.tags_of(Path::new(r"C:\a\Folder2")), ["red"]);
    }

    #[test]
    fn a_tag_lists_its_files_that_still_exist() {
        let scratch = Scratch::new("tags-list");
        let real = scratch.file("real.txt", "x");
        let mut tags = store(&scratch);
        tags.set(&real, &["purple".into()]);
        tags.set(Path::new(r"C:\gone\ghost.txt"), &["purple".into()]);
        assert_eq!(tags.paths_with("purple"), [real]);
    }
}
