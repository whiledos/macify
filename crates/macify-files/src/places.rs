//! The sidebar: Favorites (the user's folders), Locations (drives, Trash), and the path bar.

use std::path::{Component, Path, PathBuf};

use macify_core::settings::FinderStart;
use serde::Serialize;
use windows::{
    Win32::{
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile,
            FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        },
    },
    core::{GUID, HSTRING},
};

/// `shell:RecycleBinFolder`: listing the bin needs the shell's namespace, so it opens in Explorer.
pub const TRASH: &str = "shell:RecycleBinFolder";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub id: String,
    pub name: String,
    pub path: String,
    /// `home`, `desktop`, `documents`, `downloads`, `pictures`, `music`, `videos`, `drive`, `removable`, `network`, `disc`, `trash`
    pub icon: String,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Places {
    pub favorites: Vec<Place>,
    pub locations: Vec<Place>,
}

/// One step of the path bar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Crumb {
    pub name: String,
    pub path: String,
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = text.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(text.0 as _));
        path
    }
}

pub fn home() -> PathBuf {
    known(&FOLDERID_Profile)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

pub fn desktop() -> PathBuf {
    known(&FOLDERID_Desktop).unwrap_or_else(|| home().join("Desktop"))
}

pub fn documents() -> PathBuf {
    known(&FOLDERID_Documents).unwrap_or_else(|| home().join("Documents"))
}

pub fn downloads() -> PathBuf {
    known(&FOLDERID_Downloads).unwrap_or_else(|| home().join("Downloads"))
}

/// The folder a new Finder window opens.
pub fn start_folder(start: FinderStart) -> PathBuf {
    let folder = match start {
        FinderStart::Home => home(),
        FinderStart::Desktop => desktop(),
        FinderStart::Documents => documents(),
        FinderStart::Downloads => downloads(),
    };
    if folder.is_dir() { folder } else { home() }
}

fn place(id: &str, name: &str, icon: &str, path: PathBuf) -> Option<Place> {
    path.is_dir().then(|| Place { id: id.into(), name: name.into(), path: path.to_string_lossy().into_owned(), icon: icon.into(), free: None, total: None })
}

fn drives() -> Vec<Place> {
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const REMOTE: u32 = 4;
    const CDROM: u32 = 5;
    const RAMDISK: u32 = 6;
    let mut found = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for index in 0..26u32 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index as u8) as char;
        let root = format!("{letter}:\\");
        let root_text = HSTRING::from(root.as_str());
        let kind = unsafe { GetDriveTypeW(&root_text) };
        let (icon, default_name) = match kind {
            REMOVABLE => ("removable", "Removable Disk"),
            FIXED | RAMDISK => ("drive", "Local Disk"),
            REMOTE => ("network", "Network Drive"),
            CDROM => ("disc", "Disc Drive"),
            _ => continue,
        };
        // A disconnected network drive can stall these calls for seconds; show it by its letter only.
        let (mut label, mut free, mut total) = (String::new(), None, None);
        if kind != REMOTE {
            let mut name = [0u16; 261];
            if unsafe { GetVolumeInformationW(&root_text, Some(&mut name), None, None, None, None) }.is_ok() {
                let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                label = String::from_utf16_lossy(&name[..end]);
            }
            let (mut available, mut size, mut all_free) = (0u64, 0u64, 0u64);
            if unsafe { GetDiskFreeSpaceExW(&root_text, Some(&mut available), Some(&mut size), Some(&mut all_free)) }.is_ok() && size > 0 {
                free = Some(available);
                total = Some(size);
            }
        }
        let title = if label.is_empty() { default_name.to_owned() } else { label };
        found.push(Place { id: format!("drive-{letter}"), name: format!("{title} ({letter}:)"), path: root, icon: icon.into(), free, total });
    }
    found
}

pub fn places() -> Places {
    let home = home();
    let user = home.file_name().map_or_else(|| "Home".into(), |name| name.to_string_lossy().into_owned());
    let favorites = [
        place("home", &user, "home", home.clone()),
        place("desktop", "Desktop", "desktop", desktop()),
        place("documents", "Documents", "documents", documents()),
        place("downloads", "Downloads", "downloads", downloads()),
        place("pictures", "Pictures", "pictures", known(&FOLDERID_Pictures).unwrap_or_else(|| home.join("Pictures"))),
        place("music", "Music", "music", known(&FOLDERID_Music).unwrap_or_else(|| home.join("Music"))),
        place("videos", "Videos", "videos", known(&FOLDERID_Videos).unwrap_or_else(|| home.join("Videos"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut locations = drives();
    locations.push(Place { id: "trash".into(), name: "Trash".into(), path: TRASH.into(), icon: "trash".into(), free: None, total: None });
    Places { favorites, locations }
}

/// "This PC" is the empty path: the list of drives.
pub fn is_root(path: &str) -> bool {
    path.is_empty()
}

/// Bytes free on the drive that holds `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut available = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(path.as_os_str()), Some(&mut available), None, None) }.ok()?;
    Some(available)
}

/// The drives as list entries, for the "This PC" view.
pub fn drive_entries() -> Vec<crate::listing::Entry> {
    drives()
        .into_iter()
        .map(|drive| crate::listing::Entry {
            kind: match drive.icon.as_str() {
                "removable" => "Removable Disk",
                "network" => "Network Drive",
                "disc" => "Disc Drive",
                _ => "Local Disk",
            }
            .into(),
            name: drive.name,
            path: drive.path,
            is_dir: true,
            is_link: false,
            hidden: false,
            cloud_only: false,
            ext: String::new(),
            size: drive.total.unwrap_or(0),
            modified: 0,
            created: 0,
            tags: Vec::new(),
        })
        .collect()
}

/// The folder above `path`; `Some("")` (This PC) above a drive root, `None` above that.
pub fn parent(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => Some(parent.to_path_buf()),
        _ => Some(PathBuf::new()),
    }
}

/// `C:\Users\me\Docs` -> This PC / C: / Users / me / Docs, each with the path that clicking it opens.
pub fn breadcrumbs(path: &Path) -> Vec<Crumb> {
    let mut crumbs = vec![Crumb { name: "This PC".into(), path: String::new() }];
    let mut so_far = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => {
                so_far.push(prefix.as_os_str());
                crumbs.push(Crumb { name: prefix.as_os_str().to_string_lossy().into_owned(), path: format!("{}\\", so_far.display()) });
            }
            Component::RootDir => so_far.push(std::path::MAIN_SEPARATOR_STR),
            Component::Normal(name) => {
                so_far.push(name);
                crumbs.push(Crumb { name: name.to_string_lossy().into_owned(), path: so_far.to_string_lossy().into_owned() });
            }
            _ => {}
        }
    }
    crumbs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_bar_starts_at_this_pc_and_each_step_opens_its_folder() {
        let crumbs = breadcrumbs(Path::new(r"C:\Users\me\Docs"));
        let shown: Vec<(&str, &str)> = crumbs.iter().map(|crumb| (crumb.name.as_str(), crumb.path.as_str())).collect();
        assert_eq!(
            shown,
            [("This PC", ""), ("C:", r"C:\"), ("Users", r"C:\Users"), ("me", r"C:\Users\me"), ("Docs", r"C:\Users\me\Docs")]
        );
        assert_eq!(breadcrumbs(Path::new("")).len(), 1);
        assert_eq!(breadcrumbs(Path::new(r"D:\")).len(), 2);
    }

    #[test]
    fn up_from_a_drive_is_this_pc_and_up_from_this_pc_is_nothing() {
        assert_eq!(parent(Path::new(r"C:\Users\me")), Some(PathBuf::from(r"C:\Users")));
        assert_eq!(parent(Path::new(r"C:\Users")), Some(PathBuf::from(r"C:\")));
        assert_eq!(parent(Path::new(r"C:\")), Some(PathBuf::new()));
        assert_eq!(parent(Path::new("")), None);
    }

    #[test]
    fn this_machine_has_favorites_and_at_least_one_drive() {
        crate::ensure_com();
        let places = places();
        assert!(places.favorites.iter().any(|place| place.id == "home"), "{:?}", places.favorites);
        assert!(places.locations.iter().any(|place| place.icon == "drive" && place.total.is_some()), "{:?}", places.locations);
        assert_eq!(places.locations.last().unwrap().id, "trash");
        assert!(start_folder(FinderStart::Desktop).is_dir());
    }
}
