//! Every app the Start menu knows, classic and Store, from the shell's `AppsFolder`.

use serde::Serialize;
use windows::Win32::{
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree},
    UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN_DESKTOPABSOLUTEPARSING,
        SIGDN_NORMALDISPLAY,
    },
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct App {
    pub name: String,
    /// What to put after `shell:AppsFolder\` to start it (a path or an AppUserModelID).
    pub id: String,
}

impl App {
    /// The shell path that starts the app and that the shell can draw an icon for.
    pub fn target(&self) -> String {
        format!("shell:AppsFolder\\{}", self.id)
    }
}

unsafe fn text(item: &IShellItem, kind: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
    unsafe {
        let raw = item.GetDisplayName(kind).ok()?;
        let owned = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as _));
        owned
    }
}

/// All apps, sorted by name. Needs COM on the calling thread (this initialises it).
pub fn installed() -> Vec<App> {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut found: Vec<App> = Vec::new();
    unsafe {
        let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return found };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return found };
        loop {
            let mut one: [Option<IShellItem>; 1] = [None];
            let mut got = 0u32;
            if items.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let (Some(name), Some(id)) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_DESKTOPABSOLUTEPARSING)) else { continue };
            // The shell path of an AppsFolder child: strip the folder part when present.
            let id = id.rsplit_once("AppsFolder\\").map_or(id.clone(), |(_, rest)| rest.to_owned());
            if name.trim().is_empty() || name.to_lowercase().contains("uninstall") {
                continue;
            }
            found.push(App { name, id });
        }
    }
    found.sort_by_key(|app| app.name.to_lowercase());
    found.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.id == b.id);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_has_apps_with_names_and_launch_targets() {
        let apps = installed();
        assert!(apps.len() >= 5, "only {} apps", apps.len());
        assert!(apps.iter().all(|app| !app.name.trim().is_empty() && !app.id.is_empty()));
        assert!(apps.windows(2).all(|pair| pair[0].name.to_lowercase() <= pair[1].name.to_lowercase()), "sorted");
        assert!(apps[0].target().starts_with("shell:AppsFolder\\"));
    }
}
