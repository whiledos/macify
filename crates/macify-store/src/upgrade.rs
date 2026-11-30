//! The first start of 2.0 on a machine that ran 1.5: a copy of its settings is made before anything is changed.
//! The originals are never moved or deleted, and running this again never overwrites the copy.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::files::write_atomic;

/// The folders of Macify's files.
pub struct Dirs {
    /// `%APPDATA%\Macify`
    pub config: PathBuf,
    /// `%LOCALAPPDATA%\Macify`
    pub state: PathBuf,
}

impl Dirs {
    pub fn system() -> Self {
        Self { config: macify_core::paths::config_dir(), state: macify_core::paths::state_dir() }
    }
}

/// What 1.5 kept that 2.0 may rewrite: file name and whether it is in the state folder. (Custom icons are the
/// user's own files and are only ever read.)
const FILES: &[(&str, bool)] = &[("settings.json", false), ("pins.txt", false), ("logo.png", false), ("tags.json", false), ("notes.txt", true)];

/// Written once the question "was there anything to keep?" is answered, so it is asked only on the first start.
const MARKER: &str = "upgrade-2.0.json";
const BACKUP: &str = "backup-1.5";

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    /// The files that were copied into the backup folder; empty on a new install.
    pub copied: Vec<String>,
}

/// Copy 1.5's files into `backup-1.5` unless that was done (or there was nothing) before. Returns the backup folder
/// when it was made now. On an error nothing is marked, so the next start tries again.
pub fn back_up_1_5(dirs: &Dirs) -> io::Result<Option<PathBuf>> {
    let marker = dirs.config.join(MARKER);
    if marker.exists() {
        return Ok(None);
    }
    let present: Vec<(&str, PathBuf)> = FILES
        .iter()
        .map(|&(name, state)| (name, if state { dirs.state.join(name) } else { dirs.config.join(name) }))
        .filter(|(_, path)| path.is_file())
        .collect();
    let folder = dirs.config.join(BACKUP);
    let mut made = None;
    // a finished copy from a start that ended before the marker was written is left as it is
    if !present.is_empty() && !folder.exists() {
        // copied aside and renamed when complete: the backup folder is never half made
        let partial = dirs.config.join(format!("{BACKUP}.part"));
        remove_folder(&partial)?;
        fs::create_dir_all(&partial)?;
        for (name, path) in &present {
            fs::copy(path, partial.join(name))?;
        }
        fs::rename(&partial, &folder)?;
        made = Some(folder);
    }
    let record = Marker { copied: present.iter().map(|(name, _)| (*name).to_owned()).collect() };
    write_atomic(&marker, &serde_json::to_vec_pretty(&record).map_err(io::Error::other)?)?;
    Ok(made)
}

fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Scratch;

    fn dirs(scratch: &Scratch) -> Dirs {
        let dirs = Dirs { config: scratch.0.join("roaming"), state: scratch.0.join("local") };
        fs::create_dir_all(&dirs.config).unwrap();
        fs::create_dir_all(&dirs.state).unwrap();
        dirs
    }

    #[test]
    fn the_files_of_1_5_are_copied_once() {
        let scratch = Scratch::new("upgrade");
        let dirs = dirs(&scratch);
        fs::write(dirs.config.join("settings.json"), "{\"v\":1}").unwrap();
        fs::write(dirs.state.join("notes.txt"), "quick note").unwrap();
        let backup = back_up_1_5(&dirs).unwrap().expect("made now");
        assert_eq!(fs::read_to_string(backup.join("settings.json")).unwrap(), "{\"v\":1}");
        assert_eq!(fs::read_to_string(backup.join("notes.txt")).unwrap(), "quick note");
        assert!(dirs.config.join("settings.json").exists(), "the original stays");
        // 2.0 changes the settings; a later start must not copy those over the 1.5 ones
        fs::write(dirs.config.join("settings.json"), "{\"v\":2}").unwrap();
        assert_eq!(back_up_1_5(&dirs).unwrap(), None);
        assert_eq!(fs::read_to_string(backup.join("settings.json")).unwrap(), "{\"v\":1}");
    }

    #[test]
    fn a_new_install_is_marked_and_never_backed_up_later() {
        let scratch = Scratch::new("fresh");
        let dirs = dirs(&scratch);
        assert_eq!(back_up_1_5(&dirs).unwrap(), None);
        fs::write(dirs.config.join("settings.json"), "from 2.0").unwrap();
        assert_eq!(back_up_1_5(&dirs).unwrap(), None);
        assert!(!dirs.config.join(BACKUP).exists());
    }

    #[test]
    fn an_interrupted_copy_is_made_again_and_a_finished_one_is_kept() {
        let scratch = Scratch::new("interrupted");
        let dirs = dirs(&scratch);
        fs::write(dirs.config.join("settings.json"), "mine").unwrap();
        // half a copy left behind by a start that was cut off
        fs::create_dir_all(dirs.config.join("backup-1.5.part")).unwrap();
        fs::write(dirs.config.join("backup-1.5.part").join("junk"), "x").unwrap();
        let backup = back_up_1_5(&dirs).unwrap().unwrap();
        assert_eq!(fs::read_dir(&backup).unwrap().count(), 1);
        // a finished copy, but the marker was lost: the copy is not overwritten
        fs::remove_file(dirs.config.join(MARKER)).unwrap();
        fs::write(dirs.config.join("settings.json"), "newer").unwrap();
        assert_eq!(back_up_1_5(&dirs).unwrap(), None);
        assert_eq!(fs::read_to_string(backup.join("settings.json")).unwrap(), "mine");
        assert!(dirs.config.join(MARKER).exists());
    }
}
