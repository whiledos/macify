use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND, LPARAM, SIZE, WPARAM},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{
                BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
                GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
            },
        },
        Storage::{
            EnhancedStorage::{PKEY_FileDescription, PKEY_Link_TargetParsingPath},
            Packaging::Appx::GetApplicationUserModelId,
        },
        System::{
            Com::CoTaskMemFree,
            Threading::{
                GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
            },
        },
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{
                IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
                SHGetImageList, SHGetStockIconInfo, SHQueryRecycleBinW,
                SHGSI_ICON, SHGSI_LARGEICON, SHGSI_SYSICONINDEX, SHIL_JUMBO,
                SHQUERYRBINFO, SHSTOCKICONINFO, SIGDN_NORMALDISPLAY, SIID_RECYCLER,
                SIID_RECYCLERFULL, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, ShellExecuteW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, PWSTR, w},
};

use crate::shell::class;

pub const TRASH: &str = "shell:RecycleBinFolder";

/// The "app" of Finder windows: the dock groups them under its Finder icon.
pub const FINDER_APP: &str = "macify:finder";

/// The "app" of the Settings window: an app of its own in the Dock and the App Switcher (the settings icon,
/// "Settings"), like System Settings on a Mac, instead of a second Macify.
pub const SETTINGS_APP: &str = "macify:settings";

/// Marks a window of this process as a real document window: the dock, Alt+Tab, Mission Control and
/// the minimize effect see it like any other app window. `finder` windows go under the Finder icon.
pub fn mark_own(hwnd: HWND, finder: bool) {
    unsafe {
        let _ = SetPropW(hwnd, w!("Macify.Window"), Some(HANDLE(if finder { 1 } else { 2 } as *mut _)));
    }
}

/// Marks the Settings window: a document window of the `SETTINGS_APP`.
pub fn mark_settings(hwnd: HWND) {
    unsafe {
        let _ = SetPropW(hwnd, w!("Macify.Window"), Some(HANDLE(3 as *mut _)));
    }
}

/// 0 = not one of ours, 1 = Finder window, 2 = other document window, 3 = Settings.
/// Reading a property sends no message, so it is safe across our own threads.
fn own_kind(hwnd: HWND) -> usize {
    unsafe { GetPropW(hwnd, w!("Macify.Window")).0 as usize }
}

/// The other processes of Macify that only show surfaces of its own (the island, the host of the web windows). Their
/// windows are not apps, unless marked as document windows, and are treated like this process's own.
static SURFACES: std::sync::RwLock<Vec<u32>> = std::sync::RwLock::new(Vec::new());

/// Say which processes those are now.
pub fn set_surface_processes(processes: &[u32]) {
    *SURFACES.write().unwrap_or_else(PoisonError::into_inner) = processes.to_vec();
}

fn is_surface_process(pid: u32) -> bool {
    pid != 0 && SURFACES.read().unwrap_or_else(PoisonError::into_inner).contains(&pid)
}

/// Whether the process `pid` is Macify: this process, or one of its surface processes.
pub fn is_macify_process(pid: u32) -> bool {
    pid == std::process::id() || is_surface_process(pid)
}

fn process_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// A window of this process that lives on another thread: asking it for text sends it a message,
/// which can block this thread for as long as that one waits for us.
fn foreign_thread_own(hwnd: HWND) -> bool {
    let mut owner = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
    owner == std::process::id() && thread != unsafe { GetCurrentThreadId() }
}

fn title_length(hwnd: HWND) -> usize {
    if foreign_thread_own(hwnd) {
        let mut text = [0u16; 8];
        // InternalGetWindowText reads the caption straight from the window, without a message.
        unsafe { InternalGetWindowText(hwnd, &mut text) as usize }
    } else {
        unsafe { GetWindowTextLengthW(hwnd) as usize }
    }
}

pub struct Win {
    pub hwnd: HWND,
    pub app: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub fn key(app: &str) -> String {
    let lower = app.to_lowercase();
    let path = Path::new(&lower);
    if let (Some(folder), Some(file)) = (path.parent(), path.file_name())
        && folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with("app-"))
        && let Some(root) = folder.parent()
    {
        return root.join(file).to_string_lossy().into_owned();
    }
    lower
}

pub fn title(hwnd: HWND) -> String {
    let mut text = [0u16; 256];
    let len = if foreign_thread_own(hwnd) { unsafe { InternalGetWindowText(hwnd, &mut text) } } else { unsafe { GetWindowTextW(hwnd, &mut text) } };
    String::from_utf16_lossy(&text[..len as usize])
}

unsafe extern "system" fn hosted(child: HWND, out: LPARAM) -> BOOL {
    unsafe {
        let pid = out.0 as *mut u32;
        let mut owner = 0;
        GetWindowThreadProcessId(child, Some(&mut owner));
        if owner == *pid {
            return true.into();
        }
        *pid = owner;
        false.into()
    }
}

/// The process behind a window: for a UWP frame the app inside it, not the frame's host.
fn app_process(hwnd: HWND) -> u32 {
    let mut pid = process_of(hwnd);
    if class(hwnd) == "ApplicationFrameWindow" {
        let host = pid;
        let _ = unsafe { EnumChildWindows(Some(hwnd), Some(hosted), LPARAM(&mut pid as *mut u32 as isize)) };
        if pid == host {
            return 0;
        }
    }
    pid
}

/// "End Task": kill the processes behind these windows without asking them. The Windows shell (every
/// File Explorer window lives in it) and Macify itself are only asked to close their windows.
pub fn end_task(windows: &[HWND]) {
    let shell = process_of(unsafe { GetShellWindow() });
    // looked up first: once a process dies its windows are gone
    let found: Vec<(HWND, u32)> = windows.iter().map(|&hwnd| (hwnd, app_process(hwnd))).collect();
    let mut ended = HashSet::new();
    for (hwnd, pid) in found {
        if pid == 0 || pid == shell || is_macify_process(pid) {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        } else if ended.insert(pid) {
            unsafe {
                // an elevated process refuses; there is nothing more to do about it from here
                match OpenProcess(PROCESS_TERMINATE, false, pid) {
                    Ok(process) => {
                        if let Err(error) = TerminateProcess(process, 1) {
                            eprintln!("end task: {pid}: {error}");
                        }
                        let _ = CloseHandle(process);
                    }
                    Err(error) => eprintln!("end task: {pid}: {error}"),
                }
            }
        }
    }
}

/// What `app_of` found out, per (window, process). Finding it out costs three calls into the system (open the
/// process, ask for its package, ask for its image path) and it was done for every window on every shell
/// event; a window never changes its process, so the answer is kept. `windows` drops the entries of windows that
/// are gone.
static KNOWN: LazyLock<Mutex<HashMap<(isize, u32), String>>> = LazyLock::new(Default::default);

fn known() -> MutexGuard<'static, HashMap<(isize, u32), String>> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn app_of(hwnd: HWND) -> Option<String> {
    unsafe {
        match own_kind(hwnd) {
            1 => return Some(FINDER_APP.to_owned()),
            3 => return Some(SETTINGS_APP.to_owned()),
            _ => {}
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        // the app inside a UWP frame can change, so a frame is looked at every time
        let frame = class(hwnd) == "ApplicationFrameWindow";
        let key = (hwnd.0 as isize, pid);
        if !frame && let Some(app) = known().get(&key) {
            return Some(app.clone());
        }
        if frame {
            let _ = EnumChildWindows(Some(hwnd), Some(hosted), LPARAM(&mut pid as *mut u32 as isize));
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = [0u16; 1024];
        let mut len = text.len() as u32;
        let app = if GetApplicationUserModelId(process, &mut len, Some(PWSTR(text.as_mut_ptr()))) == ERROR_SUCCESS {
            Some(format!("shell:AppsFolder\\{}", String::from_utf16_lossy(&text[..len as usize - 1])))
        } else {
            len = text.len() as u32;
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len)
                .ok()
                .map(|_| String::from_utf16_lossy(&text[..len as usize]))
        };
        let _ = CloseHandle(process);
        if !frame && let Some(app) = &app {
            known().insert(key, app.clone());
        }
        app
    }
}

unsafe fn listed(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || title_length(hwnd) == 0 {
            return false;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if style.contains(WS_EX_TOOLWINDOW) {
            return false;
        }
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
        if !style.contains(WS_EX_APPWINDOW) && (owned || style.contains(WS_EX_NOACTIVATE)) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        (cloaked == 0 || !GetPropW(hwnd, w!("TahoeMotion.Active.v1")).is_invalid())
            && !matches!(class(hwnd).as_str(), "Progman" | "Windows.UI.Core.CoreWindow")
    }
}

unsafe extern "system" fn collect(hwnd: HWND, out: LPARAM) -> BOOL {
    unsafe {
        let wins = &mut *(out.0 as *mut Vec<Win>);
        // Windows this process created on *other* threads, and those of Macify's surface processes (the
        // island, the web windows), are not apps unless they are marked document windows. This
        // process's own are read without sending them a message (`title_length`): a message would
        // block this thread whenever theirs is busy or waiting for us.
        if (foreign_thread_own(hwnd) || is_surface_process(process_of(hwnd))) && own_kind(hwnd) == 0 {
            return true.into();
        }
        if listed(hwnd)
            && let Some(app) = app_of(hwnd)
        {
            wins.push(Win { hwnd, app });
        }
        true.into()
    }
}

pub fn windows() -> Vec<Win> {
    let mut wins: Vec<Win> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut wins as *mut _ as isize));
    }
    let open: HashSet<isize> = wins.iter().map(|win| win.hwnd.0 as isize).collect();
    known().retain(|(hwnd, _), _| open.contains(hwnd));
    wins
}

unsafe fn take(text: PWSTR) -> String {
    unsafe {
        let owned = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as _));
        owned
    }
}

/// The program's own name, from its path or its AppUserModelID: `C:\...\firefox.exe` -> `firefox`,
/// `shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App` -> `WindowsTerminal`,
/// `shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude` -> `Claude`. (A plain file stem cut the Terminal's ID at its
/// last dot and called it "Microsoft".)
pub fn stem(app: &str) -> String {
    const APPS: &str = "shell:AppsFolder\\";
    if let Some(id) = app.get(..APPS.len()).filter(|head| head.eq_ignore_ascii_case(APPS)).map(|_| &app[APPS.len()..]) {
        let package = id.split('!').next().unwrap_or(id);
        // the package family name ends in `_<publisher hash>`; its last dotted part is the product
        let family = package.split('_').next().unwrap_or(package);
        let product = family.rsplit('.').next().unwrap_or(family);
        if !product.is_empty() {
            return product.to_owned();
        }
    }
    Path::new(app).file_stem().map_or(app.into(), |stem| stem.to_string_lossy().into_owned())
}

/// Windows' File Explorer, as `app_of` names its windows' program.
pub fn explorer() -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{windows}\explorer.exe")
}

/// Whether this program is File Explorer (by path, or by its `Microsoft.Windows.Explorer` app ID).
pub fn is_explorer(app: &str) -> bool {
    stem(app).eq_ignore_ascii_case("explorer")
}

pub fn name(app: &str) -> String {
    if app == FINDER_APP {
        return "Finder".into();
    }
    if app == SETTINGS_APP {
        return "Settings".into();
    }
    let stem = || stem(app);
    let app = resolve(app);
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(app.as_str()), None) else {
            return stem();
        };
        let described = item.GetString(&PKEY_FileDescription).map(|text| take(text)).unwrap_or_default();
        if !described.trim().is_empty() {
            return described.trim().into();
        }
        item.GetDisplayName(SIGDN_NORMALDISPLAY)
            .map(|text| take(text).trim_end_matches(".exe").into())
            .unwrap_or_else(|_| stem())
    }
}

/// `Google Chrome` -> `google-chrome`, `Notepad++` -> `notepad-plus-plus`: how an app's name becomes a file name.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().replace('+', "-plus-").chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

/// The macOS-style icons the user installed in `%LOCALAPPDATA%\Macify\icons\apps\<app-name>.png`,
/// longest names first (so `roblox-studio` wins over `roblox`). Read once.
fn custom_icons() -> &'static [(String, std::path::PathBuf)] {
    static ICONS: std::sync::OnceLock<Vec<(String, std::path::PathBuf)>> = std::sync::OnceLock::new();
    ICONS.get_or_init(|| {
        let folder = macify_core::paths::state_dir().join("icons").join("apps");
        let mut found: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")))
            .filter_map(|entry| Some((slug(&entry.path().file_stem()?.to_string_lossy()), entry.path())))
            .collect();
        found.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        found
    })
}

/// Programs whose file is not named like the icon sets name them.
const ALIASES: &[(&str, &str)] = &[("explorer", "file-explorer"), ("windows-explorer", "file-explorer")];

/// Which of the installed icon files (slugs, longest first) belongs to an app with this name and stem (slugs):
/// an exact name, an alias, then a file name contained in the app's name. `-dark` files are variants of the
/// others, never an icon of their own.
fn pick(files: &[&str], named: &str, stem: &str) -> Option<usize> {
    let base = |file: &str| !file.ends_with("-dark");
    let alias = ALIASES.iter().find(|(from, _)| *from == named || *from == stem).map(|(_, to)| *to);
    files
        .iter()
        .position(|&file| base(file) && (file == named || file == stem))
        .or_else(|| alias.and_then(|alias| files.iter().position(|&file| file == alias)))
        .or_else(|| files.iter().position(|&file| base(file) && file.len() >= 4 && (named.contains(file) || stem.contains(file))))
}

/// An icon the user chose for this app: by its name or its file's name, exactly or contained in it.
fn custom_icon(app: &str) -> Option<Pixels> {
    let icons = custom_icons();
    if icons.is_empty() {
        return None;
    }
    // Which icon an app gets does not change while Macify runs, and finding out costs a shell call:
    // remember it.
    static CHOSEN: std::sync::Mutex<Option<std::collections::HashMap<String, Option<usize>>>> = std::sync::Mutex::new(None);
    let cached = CHOSEN.lock().ok().and_then(|map| map.as_ref().and_then(|map| map.get(app).copied()));
    let index = match cached {
        Some(index) => index,
        None => {
            let files: Vec<&str> = icons.iter().map(|(file, _)| file.as_str()).collect();
            let found = pick(&files, &slug(&name(app)), &slug(&stem(app)));
            if let Ok(mut map) = CHOSEN.lock() {
                map.get_or_insert_with(Default::default).insert(app.to_owned(), found);
            }
            found
        }
    };
    let index = index?;
    if DARK.load(std::sync::atomic::Ordering::Relaxed) {
        let dark = format!("{}-dark", icons[index].0);
        if let Some((_, path)) = icons.iter().find(|(file, _)| *file == dark) {
            return png_pixels(path);
        }
    }
    png_pixels(&icons[index].1)
}

static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The current look: with the dark theme an installed `<name>-dark.png` is used where there is one.
pub fn set_dark(dark: bool) {
    DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
}

/// The PNG file of the installed icon with exactly this name (`folder`), as it is.
pub fn custom_png(wanted: &str) -> Option<Vec<u8>> {
    custom_icons().iter().find(|(file, _)| file == wanted).and_then(|(_, path)| std::fs::read(path).ok())
}

/// The installed icon with exactly this name (`trash`, `trash-full`).
fn custom_named(wanted: &str) -> Option<Pixels> {
    custom_icons().iter().find(|(file, _)| file == wanted).and_then(|(_, path)| png_pixels(path))
}

/// A PNG file as premultiplied BGRA pixels.
fn png_pixels(path: &std::path::Path) -> Option<Pixels> {
    let image = image::load_from_memory_with_format(&std::fs::read(path).ok()?, image::ImageFormat::Png).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    let mut data = Vec::with_capacity(image.as_raw().len());
    for px in image.pixels() {
        let [r, g, b, a] = px.0;
        let premultiply = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
        data.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a]);
    }
    Some(Pixels { width, height, data })
}

pub fn icon(app: &str) -> Option<Pixels> {
    if app == FINDER_APP {
        return icon(&std::env::current_exe().ok()?.to_string_lossy());
    }
    if app == SETTINGS_APP {
        // the installed settings icon (it is named "Settings"), else Macify's own
        return custom_icon(app).or_else(|| icon(&std::env::current_exe().ok()?.to_string_lossy()));
    }
    if app.eq_ignore_ascii_case(TRASH) {
        let full = recycle_bin_full();
        return custom_trash(full == Some(true)).or_else(|| full.and_then(recycle_bin_icon));
    }
    if let Some(chosen) = custom_icon(app) {
        return Some(chosen);
    }
    let app = resolve(app);
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(app.as_str()), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY).ok()?;
        let pixels = bitmap_pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

pub fn picture(path: &std::path::Path) -> Option<Pixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let bitmap = factory.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let pixels = bitmap_pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

/// What the shell is asked for in [`shell_image`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    /// The file-type or folder icon.
    Icon,
    /// The preview of the content, if the file has one (photos, videos, documents).
    Thumbnail,
    /// A thumbnail when there is one, the icon otherwise.
    Any,
}

/// The shell's image of any file or folder, `size` pixels square at most, premultiplied BGRA,
/// not cropped (unlike [`icon`], which trims the transparent margin for the dock).
/// COM must be initialised on the calling thread.
pub fn shell_image(path: &Path, size: i32, kind: ImageKind) -> Option<Pixels> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let flags = match kind {
            ImageKind::Icon => SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            ImageKind::Thumbnail => SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
            ImageKind::Any => SIIGBF_BIGGERSIZEOK,
        };
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let pixels = bitmap_raw(bitmap);
        let _ = DeleteObject(bitmap.into());
        pixels
    }
}

/// `%APPDATA%\Macify`: `pins.txt`, `logo.png` (copied from `%APPDATA%\Tahoe` on first run).
pub fn folder() -> PathBuf {
    macify_core::paths::config_dir()
}

pub fn recycle_bin_full() -> Option<bool> {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // A null root queries every drive. A failed query is unknown, not empty.
    unsafe { SHQueryRecycleBinW(None, &mut info).ok()?; }
    Some(info.i64NumItems > 0)
}

/// A macOS-style trash can the user installed (`trash`, `trash-full`, and their `-dark` files in the dark theme).
fn custom_trash(full: bool) -> Option<Pixels> {
    let base = if full { "trash-full" } else { "trash" };
    if DARK.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(dark) = custom_named(&format!("{base}-dark"))
    {
        return Some(dark);
    }
    custom_named(base)
}

/// The Dock's trash can: the installed one if there is one, else Windows' own Recycle Bin icon.
pub fn recycle_bin_art(full: bool) -> Option<Pixels> {
    custom_trash(full).or_else(|| recycle_bin_icon(full))
}

pub fn recycle_bin_icon(full: bool) -> Option<Pixels> {
    unsafe {
        // Resolve a specific stock icon instead of the cached Recycle Bin shell
        // item image, which can keep returning its previous full/empty state.
        let id = if full { SIID_RECYCLERFULL } else { SIID_RECYCLER };
        let mut stock = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_LARGEICON | SHGSI_SYSICONINDEX, &mut stock).ok()?;
        // Prefer 256px artwork so magnification remains sharp, with the large
        // stock icon as a fallback when the jumbo image list is unavailable.
        let pixels = SHGetImageList::<IImageList>(SHIL_JUMBO as i32).ok()
            .and_then(|images| images.GetIcon(stock.iSysImageIndex, ILD_TRANSPARENT.0).ok())
            .and_then(|icon| {
                let pixels = icon_pixels(icon);
                let _ = DestroyIcon(icon);
                pixels
            })
            .or_else(|| icon_pixels(stock.hIcon));
        let _ = DestroyIcon(stock.hIcon);
        pixels
    }
}

unsafe fn icon_pixels(icon: HICON) -> Option<Pixels> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let pixels = bitmap_pixels(info.hbmColor);
        // GetIconInfo creates both bitmaps; neither belongs to the image list.
        if !info.hbmColor.is_invalid() { let _ = DeleteObject(info.hbmColor.into()); }
        if !info.hbmMask.is_invalid() { let _ = DeleteObject(info.hbmMask.into()); }
        pixels
    }
}

// Reads a borrowed bitmap and trims its transparent margin. Its caller retains responsibility for DeleteObject.
unsafe fn bitmap_pixels(bitmap: HBITMAP) -> Option<Pixels> {
    unsafe {
        let Pixels { width, height, data } = bitmap_raw(bitmap)?;
        let (width, height) = (width as usize, height as usize);
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for y in 0..height {
            for x in 0..width {
                if data[(y * width + x) * 4 + 3] > 12 {
                    left = left.min(x);
                    right = right.max(x + 1);
                    top = top.min(y);
                    bottom = bottom.max(y + 1);
                }
            }
        }
        if right <= left {
            return None;
        }
        let mut trimmed = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for y in top..bottom {
            trimmed.extend_from_slice(&data[(y * width + left) * 4..(y * width + right) * 4]);
        }
        Some(Pixels { width: (right - left) as u32, height: (bottom - top) as u32, data: trimmed })
    }
}

// Reads a borrowed bitmap as top-down 32-bit BGRA. Its caller retains responsibility for DeleteObject.
unsafe fn bitmap_raw(bitmap: HBITMAP) -> Option<Pixels> {
    unsafe {
        let mut shape = BITMAP::default();
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut shape as *mut _ as _)) == 0
            || shape.bmWidth <= 0 || shape.bmHeight <= 0
        {
            return None;
        }
        let (width, height) = (shape.bmWidth as usize, shape.bmHeight as usize);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
        let screen = GetDC(None);
        if screen.is_invalid() { return None; }
        let rows = GetDIBits(screen, bitmap, 0, height as u32, Some(data.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        if rows != height as i32 { return None; }
        Some(Pixels { width: width as u32, height: height as u32, data })
    }
}

pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            // posted, not sent: Macify's own windows (Finder, Settings) live on another thread of this process,
            // and a sent ShowWindow waits for that thread, which may be waiting for us
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Minimise a window without waiting for its thread (see `activate`).
pub fn minimize(hwnd: HWND) {
    let _ = unsafe { ShowWindowAsync(hwnd, SW_MINIMIZE) };
}

/// Open an app, a file or a link, without waiting: starting a program can take the shell a third of a second, and
/// the Dock (whose thread calls this) froze meanwhile, its bounce starting late.
pub fn open(target: &str) {
    let target = target.to_owned();
    let started = std::thread::Builder::new().name("macify-open".into()).spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        open_now(&target);
    });
    if let Err(error) = started {
        macify_core::log::error(format!("could not start a thread to open something: {error}"));
    }
}

fn open_now(target: &str) {
    // An app that updates itself the Squirrel way (Discord, Slack, ...) deletes the folder of its old version: the
    // path the Dock remembered no longer exists, and a click only bounced the icon. Its own launcher starts the
    // version installed now (and shows the window of a copy already running in the tray).
    // (A taskbar shortcut of such an app points at `Update.exe` itself, which does nothing without its arguments.)
    if (!Path::new(target).exists() || target.to_lowercase().ends_with("\\update.exe"))
        && let Some((root, exe)) = squirrel(target)
    {
        let update = root.join("Update.exe");
        let arguments = format!("--processStart \"{exe}\"");
        unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(update.as_os_str()), &HSTRING::from(arguments), None, SW_SHOWNORMAL) };
        return;
    }
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
}

/// A Squirrel-installed app: `<root>\app-<version>\<exe>` (or the root itself, or its `Update.exe`), with the
/// launcher `<root>\Update.exe`. Gives the root and the program's file name. For `Update.exe` itself (what a
/// taskbar shortcut of such an app points at) the program is the one named like the root folder.
fn squirrel(app: &str) -> Option<(PathBuf, String)> {
    let (root, exe) = squirrel_parts(app)?;
    root.join("Update.exe").is_file().then_some((root, exe))
}

/// The pure part of `squirrel`: where the root would be and the program's file name.
fn squirrel_parts(app: &str) -> Option<(PathBuf, String)> {
    let path = Path::new(app);
    let file = path.file_name()?.to_string_lossy().into_owned();
    if !file.to_lowercase().ends_with(".exe") {
        return None;
    }
    let parent = path.parent()?;
    let versioned = parent.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("app-"));
    let root = if versioned { parent.parent()? } else { parent }.to_path_buf();
    let exe = if file.eq_ignore_ascii_case("update.exe") { format!("{}.exe", root.file_name()?.to_string_lossy()) } else { file };
    Some((root, exe))
}

/// The newest `app-<version>` folder's copy of a Squirrel app's program, if there is one.
fn squirrel_current(root: &Path, exe: &str) -> Option<PathBuf> {
    let mut found: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = name.get(..4).filter(|head| head.eq_ignore_ascii_case("app-")).map(|_| version_of(&name[4..]))?;
            let program = entry.path().join(exe);
            program.is_file().then_some((version, program))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, program)| program)
}

/// `1.0.9213` -> [1, 0, 9213]: versions compare part by part, not as text (`1.0.10` is newer than `1.0.9`).
pub fn version_of(text: &str) -> Vec<u64> {
    text.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map_while(|part| part.parse().ok()).collect()
}

/// The program file that really exists for `app` now: the app itself, or for a Squirrel app whose remembered
/// version folder is gone (or its `Update.exe`), the program in its newest version folder.
pub fn resolve(app: &str) -> String {
    if app.starts_with("shell:") || app.starts_with("macify:") || Path::new(app).is_file() && !app.to_lowercase().ends_with("\\update.exe") {
        return app.to_owned();
    }
    squirrel(app)
        .and_then(|(root, exe)| squirrel_current(&root, &exe))
        .map_or_else(|| app.to_owned(), |program| program.to_string_lossy().into_owned())
}

fn roaming() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA is set for every user session"))
}

/// A remembered app as the Dock should keep it: a Squirrel app's `Update.exe` becomes its program, so the icon
/// is the app's and its running windows gather under it.
fn kept(app: &str) -> String {
    if app.to_lowercase().ends_with("\\update.exe") { resolve(app) } else { app.to_owned() }
}

pub fn load_pins() -> Vec<String> {
    if let Ok(saved) = std::fs::read_to_string(folder().join("pins.txt")) {
        return saved.lines().filter(|line| !line.is_empty()).map(kept).collect();
    }
    let windir = std::env::var("WINDIR").expect("WINDIR is set for every user session");
    let mut pins = vec![format!("{windir}\\explorer.exe")];
    let taskbar = roaming().join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    for link in std::fs::read_dir(taskbar).into_iter().flatten().flatten() {
        let target = unsafe {
            SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(link.path().as_os_str()), None)
                .and_then(|item| item.GetString(&PKEY_Link_TargetParsingPath))
                .map(|text| take(text))
        };
        if let Ok(target) = target.map(|target| kept(&target))
            && target.to_lowercase().ends_with(".exe")
            && !pins.iter().any(|pin| key(pin) == key(&target))
        {
            pins.push(target);
        }
    }
    pins
}

pub fn save_pins(pins: &[String]) -> std::io::Result<()> {
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("pins.txt"), pins.join("\n"))
}

/// Recently used apps that are not pinned, most recent first (`recents.txt`).
pub fn load_recents() -> Vec<String> {
    std::fs::read_to_string(folder().join("recents.txt"))
        .map(|saved| saved.lines().filter(|line| !line.is_empty()).map(kept).collect())
        .unwrap_or_default()
}

pub fn save_recents(recents: &[String]) -> std::io::Result<()> {
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("recents.txt"), recents.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_part_by_part() {
        assert_eq!(version_of("1.0.9213"), vec![1, 0, 9213]);
        assert_eq!(version_of("v1.1.2"), vec![1, 1, 2]);
        assert!(version_of("1.0.10") > version_of("1.0.9"));
        assert!(version_of("1.2") < version_of("1.2.1"));
    }

    #[test]
    fn a_squirrel_app_is_found_from_any_of_its_paths() {
        let root = PathBuf::from(r"C:\Users\x\AppData\Local\Discord");
        let parts = |app: &str| squirrel_parts(app).map(|(root, exe)| (root, exe.to_lowercase()));
        assert_eq!(parts(r"C:\Users\x\AppData\Local\Discord\app-1.0.9001\Discord.exe"), Some((root.clone(), "discord.exe".into())));
        assert_eq!(parts(r"C:\Users\x\AppData\Local\Discord\Update.exe"), Some((root.clone(), "discord.exe".into())), "a taskbar shortcut's target");
        assert_eq!(parts(r"C:\Users\x\AppData\Local\Discord\Discord.exe"), Some((root, "discord.exe".into())));
        assert_eq!(parts("shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), None);
    }

    #[test]
    fn a_squirrel_app_whose_old_version_is_gone_opens_its_newest() {
        let root = std::env::temp_dir().join(format!("macify-squirrel-{}", std::process::id())).join("Discord");
        let _ = std::fs::remove_dir_all(&root);
        for version in ["app-1.0.9", "app-1.0.10"] {
            std::fs::create_dir_all(root.join(version)).unwrap();
            std::fs::write(root.join(version).join("Discord.exe"), b"").unwrap();
        }
        std::fs::write(root.join("Update.exe"), b"").unwrap();
        let newest = root.join("app-1.0.10").join("Discord.exe").to_string_lossy().into_owned();
        let gone = root.join("app-1.0.8").join("Discord.exe").to_string_lossy().into_owned();
        assert_eq!(resolve(&gone), newest, "the deleted version's path");
        assert_eq!(resolve(&root.join("Update.exe").to_string_lossy()), newest, "the launcher");
        assert_eq!(resolve(&newest), newest, "a path that exists stays");
        assert_eq!(key(&gone), key(&newest), "one Dock icon for every version");
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn store_apps_are_named_by_their_product_not_their_publisher() {
        assert_eq!(stem(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), "WindowsTerminal");
        assert_eq!(stem(r"shell:appsfolder\Claude_pzs8sxrjxfjjc!Claude"), "Claude");
        assert_eq!(stem(r"shell:AppsFolder\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "SpotifyMusic");
        assert_eq!(stem(r"C:\Program Files\Mozilla Firefox\firefox.exe"), "firefox");
        assert_eq!(stem(r"C:\Windows\explorer.exe"), "explorer");
    }

    #[test]
    fn file_explorer_is_recognised() {
        assert!(is_explorer(r"C:\Windows\explorer.exe"));
        assert!(is_explorer(r"C:\WINDOWS\Explorer.EXE"));
        assert!(is_explorer(r"shell:AppsFolder\Microsoft.Windows.Explorer"));
        assert!(is_explorer(&explorer()));
        assert!(!is_explorer(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert!(!is_explorer(r"C:\Tools\explorer-plus.exe"));
    }

    // longest first, as `custom_icons` sorts them
    const FILES: &[&str] = &["file-explorer-dark", "file-explorer", "terminal-dark", "firefox-dark", "terminal", "firefox", "discord", "claude"];

    fn picked(app: &str, name: &str) -> Option<&'static str> {
        pick(FILES, &slug(name), &slug(&stem(app))).map(|index| FILES[index])
    }

    #[test]
    fn the_pinned_apps_find_their_icons() {
        assert_eq!(picked(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal"), Some("terminal"));
        // without a display name (the shell lookup failed) the product name still finds it
        assert_eq!(picked(r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "WindowsTerminal"), Some("terminal"));
        assert_eq!(picked(r"C:\Windows\explorer.exe", "Windows Explorer"), Some("file-explorer"));
        assert_eq!(picked(r"C:\Windows\explorer.exe", "explorer"), Some("file-explorer"));
        assert_eq!(picked(r"C:\Program Files\Mozilla Firefox\firefox.exe", "Firefox"), Some("firefox"));
        assert_eq!(picked(r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude", "Claude"), Some("claude"));
        assert_eq!(picked(r"C:\Tools\notes.exe", "Notes"), None);
    }
}
