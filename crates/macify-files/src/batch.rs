//! Batch renaming for multiple selected files and folders.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use windows::Win32::Foundation::HWND;

use crate::ops::{Ui, Undo, check_name, remember, rename_inner};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexFormat {
    /// `base 1`, `base 2`, ...
    Index,
    /// `base 00001`, `base 00002`, ...
    Counter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchMode {
    Replace { find: String, replace: String },
    Add { text: String, at_end: bool },
    Format { base: String, format: IndexFormat, start: u32, at_end: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchPreview {
    pub old: String,
    pub new: String,
    pub error: Option<String>,
}

/// Split `name` into `(stem, ext_with_dot)` unless `is_dir` or leading dot with no extension.
fn split_name(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    }
}

/// Compute the candidate name for each item (preserving extensions for files) and check validity/clashes.
pub fn plan(items: &[&str], is_dirs: &[bool], folder_names: &[&str], mode: &BatchMode) -> Vec<BatchPreview> {
    let mut raw: Vec<String> = Vec::with_capacity(items.len());
    for (idx, (&old, &is_dir)) in items.iter().zip(is_dirs.iter()).enumerate() {
        let (stem, ext) = split_name(old, is_dir);
        let new_stem = match mode {
            BatchMode::Replace { find, replace } => {
                if find.is_empty() {
                    stem.to_owned()
                } else {
                    stem.replace(find, replace)
                }
            }
            BatchMode::Add { text, at_end } => {
                if *at_end {
                    format!("{stem}{text}")
                } else {
                    format!("{text}{stem}")
                }
            }
            BatchMode::Format { base, format, start, at_end } => {
                let n = start.saturating_add(idx as u32);
                let num = match format {
                    IndexFormat::Index => n.to_string(),
                    IndexFormat::Counter => format!("{n:05}"),
                };
                if *at_end {
                    if base.is_empty() { num } else { format!("{base} {num}") }
                } else if base.is_empty() {
                    num
                } else {
                    format!("{num} {base}")
                }
            }
        };
        raw.push(format!("{new_stem}{ext}"));
    }

    let selected_old: HashSet<String> = items.iter().map(|s| s.to_lowercase()).collect();
    let unselected: HashSet<String> = folder_names.iter().map(|s| s.to_lowercase()).filter(|s| !selected_old.contains(s)).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut dupes: HashSet<String> = HashSet::new();
    for name in &raw {
        let key = name.to_lowercase();
        if !seen.insert(key.clone()) {
            dupes.insert(key);
        }
    }

    items
        .iter()
        .zip(raw)
        .map(|(&old, new)| {
            let key = new.to_lowercase();
            let error = if new == old {
                None
            } else if let Err(msg) = check_name(&new) {
                Some(msg.to_owned())
            } else if dupes.contains(&key) || unselected.contains(&key) {
                Some("An item with this name already exists".into())
            } else {
                None
            };
            BatchPreview { old: old.to_owned(), new, error }
        })
        .collect()
}

/// Rename every item at once; one Undo gives all the old names back.
pub fn apply(paths: &[PathBuf], new_names: &[String], ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>, String> {
    let renamed = rename_all(paths, new_names, ui, owner)?;
    let pairs: Vec<(PathBuf, PathBuf)> = paths.iter().cloned().zip(renamed.iter().cloned()).filter(|(from, to)| from != to).collect();
    if !pairs.is_empty() {
        remember("Rename", Undo::Renames { pairs });
    }
    Ok(renamed)
}

/// The renaming itself, all or nothing: the names are checked before anything is touched, and if one rename
/// still fails, those already done are taken back.
pub(crate) fn rename_all(paths: &[PathBuf], new_names: &[String], ui: Ui, owner: Option<HWND>) -> Result<Vec<PathBuf>, String> {
    if paths.len() != new_names.len() {
        return Err("Mismatched rename count".into());
    }
    // Windows names ignore case.
    let key = |path: &Path| path.to_string_lossy().to_lowercase();
    let targets: Vec<Option<PathBuf>> = paths
        .iter()
        .zip(new_names)
        .map(|(path, name)| (path.file_name().is_none_or(|old| old.to_string_lossy() != name.as_str())).then(|| path.with_file_name(name)))
        .collect();
    let leaving: HashSet<String> = paths.iter().zip(&targets).filter(|(_, target)| target.is_some()).map(|(path, _)| key(path)).collect();
    let mut claimed = HashSet::new();
    for (target, name) in targets.iter().zip(new_names) {
        let Some(target) = target else { continue };
        check_name(name)?;
        if !claimed.insert(key(target)) || (target.exists() && !leaving.contains(&key(target))) {
            return Err(format!("A file named \u{201c}{name}\u{201d} already exists here"));
        }
    }

    // (where it was, where it is now), in the order done
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut step = |from: &Path, name: &str| -> Result<PathBuf, String> {
        let to = rename_inner(from, name, ui, owner, false)?;
        done.push((from.to_path_buf(), to.clone()));
        Ok(to)
    };
    let mut run = || -> Result<Vec<PathBuf>, String> {
        // Whoever holds a name another item wants steps aside under a temporary one first.
        let mut current = paths.to_vec();
        for (index, path) in paths.iter().enumerate() {
            let wanted = targets.iter().enumerate().any(|(other, target)| other != index && target.as_ref().is_some_and(|t| key(t) == key(path)));
            if targets[index].is_some() && wanted {
                current[index] = step(path, &format!(".macify-batch-{}-{index}.tmp", std::process::id()))?;
            }
        }
        for (index, target) in targets.iter().enumerate() {
            if target.is_some() {
                current[index] = step(&current[index], &new_names[index])?;
            }
        }
        Ok(current)
    };
    let outcome = run();
    if let Err(error) = &outcome {
        let mut stuck = Vec::new();
        for (was, now) in done.iter().rev() {
            let name = was.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            if rename_inner(now, &name, ui, owner, false).is_err() {
                stuck.push(now.display().to_string());
            }
        }
        if !stuck.is_empty() {
            return Err(format!("{error}. Could not take back: {}", stuck.join(", ")));
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::testing::Scratch;

    #[test]
    fn replace_add_and_format_preserve_extensions_and_detect_clashes() {
        let items = ["IMG_001.jpg", "IMG_002.jpg", "Notes"];
        let dirs = [false, false, true];

        let replaced = plan(&items, &dirs, &items, &BatchMode::Replace { find: "IMG".into(), replace: "Photo".into() });
        assert_eq!(replaced[0].new, "Photo_001.jpg");
        assert_eq!(replaced[2].new, "Notes");
        assert!(replaced.iter().all(|p| p.error.is_none()));

        let added = plan(&items, &dirs, &items, &BatchMode::Add { text: "_draft".into(), at_end: true });
        assert_eq!(added[0].new, "IMG_001_draft.jpg");
        assert_eq!(added[2].new, "Notes_draft");

        let formatted = plan(&items, &dirs, &items, &BatchMode::Format { base: "Trip".into(), format: IndexFormat::Counter, start: 1, at_end: true });
        assert_eq!(formatted[0].new, "Trip 00001.jpg");
        assert_eq!(formatted[1].new, "Trip 00002.jpg");
        assert_eq!(formatted[2].new, "Trip 00003");

        let clash = plan(&["a.txt", "b.txt"], &[false, false], &["a.txt", "b.txt", "c.txt"], &BatchMode::Replace { find: "a".into(), replace: "b".into() });
        assert!(clash[0].error.is_some() && clash[1].error.is_none());
        let sibling_clash = plan(&["a.txt", "b.txt"], &[false, false], &["a.txt", "b.txt", "c.txt"], &BatchMode::Replace { find: "a".into(), replace: "c".into() });
        assert!(sibling_clash[0].error.is_some() && sibling_clash[1].error.is_none());
    }

    #[test]
    fn batch_apply_renames_on_disk() {
        let scratch = Scratch::new("batch");
        let a = scratch.file("one.txt", "1");
        let b = scratch.file("two.txt", "2");
        // (unrecorded: the undo stack is global and tests run in parallel)
        let renamed = rename_all(&[a, b], &["two.txt".into(), "one.txt".into()], Ui::Silent, None).unwrap();
        assert_eq!(renamed[0].file_name().unwrap(), "two.txt");
        assert_eq!(renamed[1].file_name().unwrap(), "one.txt");
        assert_eq!(std::fs::read_to_string(&renamed[0]).unwrap(), "1");
        assert_eq!(std::fs::read_to_string(&renamed[1]).unwrap(), "2");
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 2, "no temporary names stay behind");
    }

    #[test]
    fn a_batch_that_cannot_finish_leaves_every_name_as_it_was() {
        let scratch = Scratch::new("batch-back");
        let a = scratch.file("a.txt", "A");
        let b = scratch.file("b.txt", "B");
        let taken = scratch.file("taken.txt", "T");
        let missing = scratch.0.join("missing.txt");

        // an occupied name is found before anything is touched
        let names = ["new.txt".to_owned(), "taken.txt".to_owned()];
        assert!(rename_all(&[a.clone(), b.clone()], &names, Ui::Silent, None).is_err());
        assert!(a.exists() && b.exists() && !scratch.0.join("new.txt").exists());

        // two items asking for one name, in any case
        let names = ["same.txt".to_owned(), "SAME.txt".to_owned()];
        assert!(rename_all(&[a.clone(), b.clone()], &names, Ui::Silent, None).is_err());
        assert!(a.exists() && b.exists());

        // a failure half way takes back what was done, including a temporary name
        let names = ["b.txt".to_owned(), "c.txt".to_owned(), "d.txt".to_owned()];
        assert!(rename_all(&[a.clone(), b.clone(), missing], &names, Ui::Silent, None).is_err());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "T");
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 3);
    }
}
