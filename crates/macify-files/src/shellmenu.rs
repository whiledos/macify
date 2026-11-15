//! "Show more options": the shell's own context menu for some files, with every handler the user's
//! system has installed (Open with, Send to, archivers, ...), shown at a point on screen.
//!
//! Must run on the thread that owns `owner` (the menu is modal on it). Items that need the menu's
//! owner-draw messages (the "Send to" and "Open with" sub-menus fill in lazily) can appear empty:
//! the Finder window does not forward `WM_INITMENUPOPUP` to `IContextMenu2`.

use std::path::PathBuf;

use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::CoTaskMemFree,
        UI::{
            Shell::{
                BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, IContextMenu, IShellItemArray, SHCreateShellItemArrayFromIDLists,
                SHParseDisplayName,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, DestroyMenu, HMENU, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
            },
        },
    },
    core::{HSTRING, PCSTR},
};

use crate::ensure_com;

const FIRST_COMMAND: u32 = 1;
const LAST_COMMAND: u32 = 0x7FFF;

/// The shell's `IContextMenu` for `paths` (they may be in different folders), with its menu already filled.
fn build(paths: &[PathBuf], extended: bool) -> Result<(IContextMenu, HMENU), String> {
    ensure_com();
    if paths.is_empty() {
        return Err("nothing selected".into());
    }
    unsafe {
        let mut lists = Vec::new();
        for path in paths {
            let mut list = std::ptr::null_mut();
            let parsed = SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut list, 0, None);
            if parsed.is_err() || list.is_null() {
                for done in lists {
                    CoTaskMemFree(Some(done as *const _));
                }
                return Err(format!("{} cannot be found", path.display()));
            }
            lists.push(list as *const windows::Win32::UI::Shell::Common::ITEMIDLIST);
        }
        let array: Result<IShellItemArray, _> = SHCreateShellItemArrayFromIDLists(&lists);
        for list in &lists {
            CoTaskMemFree(Some(*list as *const _));
        }
        let array = array.map_err(|error| error.message())?;
        let context: IContextMenu = array.BindToHandler(None, &BHID_SFUIObject).map_err(|error| error.message())?;
        let menu = CreatePopupMenu().map_err(|error| error.message())?;
        let flags = if extended { CMF_NORMAL | windows::Win32::UI::Shell::CMF_EXTENDEDVERBS } else { CMF_NORMAL };
        let queried = context.QueryContextMenu(menu, 0, FIRST_COMMAND, LAST_COMMAND, flags);
        if queried.is_err() {
            let _ = DestroyMenu(menu);
            return Err(queried.message());
        }
        Ok((context, menu))
    }
}

/// Show the menu at screen point (`x`, `y`) and run the command the user picks. Blocks until the menu closes.
pub fn show(owner: HWND, paths: &[PathBuf], x: i32, y: i32, extended: bool) -> Result<(), String> {
    let (context, menu) = build(paths, extended)?;
    unsafe {
        // Without this the menu does not close when the user clicks elsewhere.
        let _ = SetForegroundWindow(owner);
        let picked = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, owner, None);
        let result = if picked.0 > 0 {
            let info = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: owner,
                // The command id minus the offset we gave QueryContextMenu, as a fake string pointer.
                lpVerb: PCSTR((picked.0 as u32 - FIRST_COMMAND) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            context.InvokeCommand(&info).map_err(|error| error.message())
        } else {
            Ok(())
        };
        let _ = DestroyMenu(menu);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;

    #[test]
    fn the_shell_fills_a_menu_for_a_real_file_without_showing_anything() {
        let file = std::env::temp_dir().join(format!("macify-menu-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let built = build(std::slice::from_ref(&file), false);
        let _ = std::fs::remove_file(&file);
        let (_context, menu) = built.expect("the shell builds a context menu");
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        unsafe { DestroyMenu(menu).unwrap() };
        assert!(count > 3, "a text file has Open, Edit, Copy... in its menu; got {count} items");
    }

    #[test]
    fn a_missing_file_is_an_error_not_a_crash() {
        assert!(build(&[PathBuf::from(r"C:\no\such\file.txt")], false).is_err());
        assert!(build(&[], false).is_err());
    }
}
