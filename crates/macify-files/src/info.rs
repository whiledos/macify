//! Get Info: everything about one item, with the size of a folder summed up to a deadline.

use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, UNIX_EPOCH},
};

use serde::Serialize;

use crate::{listing::Entry, text::format_size};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub entry: Entry,
    /// The folder it is in.
    pub location: String,
    /// "4.2 MB (4,200,000 bytes)" for a file, the sum for a folder.
    pub size_text: String,
    /// Files and folders directly inside (folders only).
    pub items: Option<u64>,
    pub accessed: i64,
    pub read_only: bool,
    /// False when the sum of a folder was cut short.
    pub complete: bool,
}

/// Bytes and number of files below `path`. Links are not followed. Stops at `deadline` or on `cancel`.
pub fn folder_size(path: &Path, deadline: Instant, cancel: &AtomicBool) -> (u64, u64, bool) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut stack = vec![path.to_path_buf()];
    let mut seen = 0u32;
    while let Some(dir) = stack.pop() {
        let Ok(items) = fs::read_dir(&dir) else { continue };
        for item in items.flatten() {
            seen += 1;
            if seen % 256 == 0 && (cancel.load(Ordering::Relaxed) || Instant::now() > deadline) {
                return (bytes, files, false);
            }
            let Ok(metadata) = item.metadata() else { continue };
            if metadata.file_attributes() & 0x400 != 0 {
                continue; // a link: its target is counted where it lives
            }
            if metadata.is_dir() {
                stack.push(item.path());
            } else {
                bytes += metadata.len();
                files += 1;
            }
        }
    }
    (bytes, files, true)
}

/// Digits grouped by thousands: 4200000 -> "4,200,000".
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn info(path: &Path, budget: Duration, cancel: &AtomicBool) -> io::Result<Info> {
    let metadata = fs::symlink_metadata(path)?;
    let entry = Entry::of(path, Some(metadata.clone())).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))?;
    let (size_text, items, complete) = if entry.is_dir {
        let (bytes, files, complete) = folder_size(path, Instant::now() + budget, cancel);
        let direct = fs::read_dir(path).map(|dir| dir.count() as u64).ok();
        let text = format!("{}{} ({} bytes) for {} file{}", if complete { "" } else { "at least " }, format_size(bytes), grouped(bytes), files, if files == 1 { "" } else { "s" });
        (text, direct, complete)
    } else {
        let text = if entry.size < 1000 { format_size(entry.size) } else { format!("{} ({} bytes)", format_size(entry.size), grouped(entry.size)) };
        (text, None, true)
    };
    let accessed = metadata.accessed().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(0, |after| after.as_secs() as i64);
    Ok(Info {
        location: path.parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default(),
        read_only: metadata.permissions().readonly(),
        entry,
        size_text,
        items,
        accessed,
        complete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(4_200_000), "4,200,000");
    }

    #[test]
    fn a_folder_is_summed_up_with_everything_below_it() {
        let scratch = Scratch::new("info");
        scratch.file("a.txt", "12345");
        scratch.file("sub/b.txt", "1234567890");
        scratch.file("sub/deep/c.txt", "x");
        let cancel = AtomicBool::new(false);
        let (bytes, files, complete) = folder_size(&scratch.0, Instant::now() + Duration::from_secs(5), &cancel);
        assert_eq!((bytes, files, complete), (16, 3, true));

        let info = info(&scratch.0, Duration::from_secs(5), &cancel).unwrap();
        assert_eq!(info.items, Some(2)); // a.txt and sub
        assert!(info.size_text.contains("16 bytes") && info.size_text.contains("3 files"), "{}", info.size_text);
        assert!(info.complete);
    }

    #[test]
    fn a_file_reports_its_size_and_place() {
        let scratch = Scratch::new("info-file");
        let file = scratch.file("note.txt", "hello");
        let info = info(&file, Duration::from_secs(1), &AtomicBool::new(false)).unwrap();
        assert_eq!(info.size_text, "5 bytes");
        assert_eq!(info.location, scratch.0.to_string_lossy());
        assert!(!info.read_only);
        assert!(info.items.is_none());
    }
}
