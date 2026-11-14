//! The real menus of other applications. A classic Win32 window has a menu bar (`HMENU`) that can
//! be read from outside the process and driven with `WM_COMMAND`; the menu bar shows those instead
//! of its stand-in File / Edit / View menus. Windows without an `HMENU` (WinUI, Electron, Qt, ...)
//! keep the stand-ins; reading those needs UI Automation, which is a later step.

use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GetMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW, MENU_ITEM_STATE, MFS_CHECKED, MFS_DISABLED,
        MFS_GRAYED, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU,
    },
};
use windows::core::PWSTR;

/// A menu bar never has this many top-level titles or entries in a drop-down worth showing.
const MAX_TOP: usize = 12;
const MAX_ITEMS: usize = 80;
const MAX_DEPTH: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// The `WM_COMMAND` id; 0 for separators and sub-menus.
    pub id: u32,
    pub label: String,
    pub shortcut: Option<String>,
    pub enabled: bool,
    pub checked: bool,
    pub separator: bool,
    pub children: Vec<MenuItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopMenu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

/// `"Save &As...\tCtrl+Shift+S"` -> (`"Save As..."`, `Some("Ctrl+Shift+S")`). `&x` marks a
/// mnemonic and is dropped; `&&` is a literal ampersand.
pub fn split_label(raw: &str) -> (String, Option<String>) {
    let (text, shortcut) = match raw.split_once('\t') {
        Some((text, shortcut)) => (text, Some(shortcut.trim().to_owned()).filter(|shortcut| !shortcut.is_empty())),
        None => (raw, None),
    };
    let mut label = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                label.push('&');
                chars.next();
            }
        } else {
            label.push(c);
        }
    }
    (label, shortcut)
}

fn read_item(menu: HMENU, index: u32, depth: usize) -> Option<MenuItem> {
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_STRING | MIIM_SUBMENU,
        ..Default::default()
    };
    // The first call reports the text length, the second fetches the text.
    unsafe { GetMenuItemInfoW(menu, index, true, &mut info) }.ok()?;
    let mut buffer = vec![0u16; info.cch as usize + 1];
    info.dwTypeData = PWSTR(buffer.as_mut_ptr());
    info.cch += 1;
    unsafe { GetMenuItemInfoW(menu, index, true, &mut info) }.ok()?;
    let (label, shortcut) = split_label(&String::from_utf16_lossy(&buffer[..(info.cch as usize).min(buffer.len())]));
    let state = |flag: MENU_ITEM_STATE| info.fState.0 & flag.0 != 0;
    let separator = info.fType.0 & MFT_SEPARATOR.0 != 0;
    let children = if !info.hSubMenu.is_invalid() && depth < MAX_DEPTH { read_menu(info.hSubMenu, depth + 1) } else { Vec::new() };
    Some(MenuItem {
        id: info.wID,
        label,
        shortcut,
        enabled: !state(MFS_DISABLED) && !state(MFS_GRAYED),
        checked: state(MFS_CHECKED),
        separator,
        children,
    })
}

fn read_menu(menu: HMENU, depth: usize) -> Vec<MenuItem> {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    (0..count.clamp(0, MAX_ITEMS as i32) as u32).filter_map(|index| read_item(menu, index, depth)).collect()
}

/// The menu bar of `hwnd`, if it has one that is worth showing.
pub fn read(hwnd: HWND) -> Option<Vec<TopMenu>> {
    let bar = unsafe { GetMenu(hwnd) };
    if bar.is_invalid() {
        return None;
    }
    let tops: Vec<TopMenu> = read_menu(bar, 0)
        .into_iter()
        .filter(|item| !item.separator && !item.label.is_empty() && !item.children.is_empty())
        .take(MAX_TOP)
        .map(|item| TopMenu { title: item.label, items: item.children })
        .collect();
    (!tops.is_empty()).then_some(tops)
}

#[cfg(test)]
mod tests {
    use super::{read, split_label};
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::*,
        },
        core::w,
    };

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    /// A real window with a real menu bar, read back through the same calls used on other apps.
    #[test]
    fn reads_the_menu_bar_of_a_real_window() {
        unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let class = w!("MacifyAppMenuTest");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance.into(), lpszClassName: class, ..Default::default() });
            let file = CreatePopupMenu().unwrap();
            AppendMenuW(file, MF_STRING, 101, w!("&New\tCtrl+N")).unwrap();
            AppendMenuW(file, MF_STRING | MF_CHECKED, 102, w!("Wrap && Fit")).unwrap();
            AppendMenuW(file, MF_SEPARATOR, 0, None).unwrap();
            AppendMenuW(file, MF_STRING | MF_GRAYED, 103, w!("Save")).unwrap();
            let recent = CreatePopupMenu().unwrap();
            AppendMenuW(recent, MF_STRING, 201, w!("one.txt")).unwrap();
            AppendMenuW(file, MF_POPUP, recent.0 as usize, w!("Open &Recent")).unwrap();
            let bar = CreateMenu().unwrap();
            AppendMenuW(bar, MF_POPUP, file.0 as usize, w!("&File")).unwrap();
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("t"), WS_OVERLAPPED, 0, 0, 100, 100, None, Some(bar), Some(instance.into()), None).unwrap();

            let menus = read(hwnd).expect("the window has a menu bar");
            DestroyWindow(hwnd).unwrap();

            assert_eq!(menus.len(), 1);
            assert_eq!(menus[0].title, "File");
            let items = &menus[0].items;
            assert_eq!((items[0].id, items[0].label.as_str(), items[0].shortcut.as_deref()), (101, "New", Some("Ctrl+N")));
            assert!(items[1].checked && items[1].label == "Wrap & Fit");
            assert!(items[2].separator);
            assert!(!items[3].enabled, "a grayed item cannot be run");
            assert_eq!(items[4].label, "Open Recent");
            assert_eq!(items[4].children.len(), 1);
            assert_eq!((items[4].children[0].id, items[4].children[0].label.as_str()), (201, "one.txt"));
        }
    }

    #[test]
    fn a_window_without_a_menu_bar_has_none() {
        unsafe { assert!(read(GetDesktopWindow()).is_none()) };
    }

    #[test]
    fn mnemonics_are_dropped_and_shortcuts_split_off() {
        assert_eq!(split_label("&File"), ("File".into(), None));
        assert_eq!(split_label("Save &As...\tCtrl+Shift+S"), ("Save As...".into(), Some("Ctrl+Shift+S".into())));
        assert_eq!(split_label("Fish && Chips"), ("Fish & Chips".into(), None));
        assert_eq!(split_label("E&xit\t"), ("Exit".into(), None), "an empty shortcut is no shortcut");
        assert_eq!(split_label(""), (String::new(), None));
        assert_eq!(split_label("Trailing &"), ("Trailing ".into(), None));
    }
}
