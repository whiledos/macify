//! One folder's contents as the Finder's list.

use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::text::kind_label;

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// File name with its extension.
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// A symbolic link or junction (it shows with an arrow in the Finder).
    pub is_link: bool,
    /// Hidden or system attribute.
    pub hidden: bool,
    /// Lower-case, without the dot; empty for folders and files without one.
    pub ext: String,
    /// Bytes; 0 for folders.
    pub size: u64,
    /// Unix seconds; 0 when unknown.
    pub modified: i64,
    pub created: i64,
    pub kind: String,
    /// Tag ids (`red`, `blue`, ...), filled in by the caller from the tag store.
    pub tags: Vec<String>,
}

fn unix(time: io::Result<SystemTime>) -> i64 {
    match time {
        Ok(time) => match time.duration_since(UNIX_EPOCH) {
            Ok(after) => after.as_secs() as i64,
            Err(before) => -(before.duration().as_secs() as i64),
        },
        Err(_) => 0,
    }
}

impl Entry {
    /// `None` when the item vanished or cannot be looked at.
    pub fn of(path: &Path, metadata: Option<fs::Metadata>) -> Option<Entry> {
        let metadata = match metadata {
            Some(metadata) => metadata,
            None => fs::symlink_metadata(path).ok()?,
        };
        let attributes = metadata.file_attributes();
        let is_link = attributes & REPARSE_POINT != 0;
        // A directory link counts as a folder: it opens like one.
        let is_dir = if is_link { fs::metadata(path).map(|target| target.is_dir()).unwrap_or(false) } else { metadata.is_dir() };
        let name = path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |name| name.to_string_lossy().into_owned());
        let ext = if is_dir {
            String::new()
        } else {
            path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default()
        };
        Some(Entry {
            kind: kind_label(&ext, is_dir),
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir,
            is_link,
            hidden: attributes & (HIDDEN | SYSTEM) != 0,
            ext,
            size: if is_dir { 0 } else { metadata.len() },
            modified: unix(metadata.modified()),
            created: unix(metadata.created()),
            tags: Vec::new(),
        })
    }
}

/// Everything in `dir`. Items that cannot be read are left out; a folder that cannot be opened is an error.
pub fn list_dir(dir: &Path, show_hidden: bool) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let Some(entry) = Entry::of(&item.path(), item.metadata().ok()) else { continue };
        if entry.hidden && !show_hidden {
            continue;
        }
        entries.push(entry);
    }
    Ok(entries)
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;

    /// A fresh empty folder under the temp directory, removed on drop.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("macify-files-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }

        pub fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, text).unwrap();
            path
        }

        pub fn dir(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::Scratch, *};

    #[test]
    fn a_folder_lists_its_files_and_folders_with_their_facts() {
        let scratch = Scratch::new("listing");
        scratch.file("Report.TXT", "twelve bytes");
        scratch.dir("Photos");
        let mut entries = list_dir(&scratch.0, false).unwrap();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(entries.len(), 2);

        let folder = &entries[0];
        assert_eq!((folder.name.as_str(), folder.is_dir, folder.size, folder.kind.as_str()), ("Photos", true, 0, "Folder"));
        let file = &entries[1];
        assert_eq!((file.name.as_str(), file.ext.as_str(), file.size, file.kind.as_str()), ("Report.TXT", "txt", 12, "Plain text"));
        assert!(file.modified > 1_600_000_000, "modified time {}", file.modified);
    }

    #[test]
    fn hidden_files_only_show_when_asked() {
        let scratch = Scratch::new("hidden");
        let path = scratch.file("secret.txt", "x");
        scratch.file("plain.txt", "x");
        // attrib +h
        let status = std::process::Command::new("attrib").arg("+h").arg(&path).status().unwrap();
        assert!(status.success());
        assert_eq!(list_dir(&scratch.0, false).unwrap().len(), 1);
        let all = list_dir(&scratch.0, true).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|entry| entry.name == "secret.txt" && entry.hidden));
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert!(list_dir(Path::new(r"C:\definitely\not\here"), false).is_err());
    }
}
