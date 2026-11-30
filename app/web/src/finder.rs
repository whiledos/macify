//! The Finder window's commands (PLAN.md phase 8). All the logic is in `macify-files`; this file
//! only moves it across the Tauri boundary. Anything that touches the disk or the shell runs on a
//! blocking thread (a sync command would run on the UI thread and freeze every window while a
//! network drive answers).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use macify_core::settings;
use macify_files::{
    clipboard, icons, info, listing,
    listing::Entry,
    ops::{self, Ui},
    places::{self, Crumb, Places},
    preview::{self, Preview},
    search::{self, Query},
    sort::{self, Group, GroupBy, Sort},
    tags::{self, Tag},
};
use macify_winshell::apps::ImageKind;
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::HWND;

/// Where a window that has not asked yet should start (set when it is opened with a path).
static START: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        macify_files::ensure_com();
        work()
    })
    .await
    .map_err(|error| error.to_string())
}

fn owner(window: &WebviewWindow) -> isize {
    window.hwnd().map_or(0, |hwnd| hwnd.0 as isize)
}

fn handle(owner: isize) -> Option<HWND> {
    (owner != 0).then_some(HWND(owner as _))
}

fn paths(items: Vec<String>) -> Vec<PathBuf> {
    items.into_iter().map(PathBuf::from).collect()
}

fn strings(items: Vec<PathBuf>) -> Vec<String> {
    items.into_iter().map(|path| path.to_string_lossy().into_owned()).collect()
}

// ---- windows ----------------------------------------------------------------------------------

/// Open a Finder window (at `path`, or the folder Finder Settings names).
pub fn open(app: &AppHandle, path: Option<String>) {
    let app = app.clone();
    // Building a window blocks on the UI thread; do it from another one so the caller can return first.
    std::thread::spawn(move || {
        let label = (1..)
            .map(|n| if n == 1 { "finder".to_owned() } else { format!("finder-{n}") })
            .find(|label| app.get_webview_window(label).is_none())
            .expect("an unbounded range ends");
        if let Some(path) = path {
            START.lock().unwrap().get_or_insert_with(HashMap::new).insert(label.clone(), path);
        }
        let (width, height, x, y) = crate::place::in_work_area(1060.0, 680.0);
        let built = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("finder/index.html".into()))
            .title("Finder")
            .inner_size(width, height)
            .position(x, y)
            .min_inner_size(640.0, 400.0)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            // Items are dragged inside the page (HTML5 drag and drop), which Tauri's own file-drop
            // handler would otherwise swallow on Windows.
            .disable_drag_drop_handler()
            .build();
        match built {
            Ok(window) => {
                if let Ok(hwnd) = window.hwnd() {
                    macify_winshell::apps::mark_own(hwnd, true);
                }
            }
            Err(error) => macify_core::log::error(format!("could not open Finder: {error}")),
        }
    });
}

/// Bring the first Finder window forward, or open one.
pub fn show(app: &AppHandle) {
    match app.get_webview_window("finder") {
        Some(window) => {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        None => open(app, None),
    }
}

#[tauri::command]
pub fn finder_open_window(app: AppHandle, path: Option<String>) {
    open(&app, path);
}

/// The folder this window opens: the one it was asked to open, else the Finder Settings choice.
#[tauri::command]
pub fn finder_start(window: WebviewWindow) -> String {
    if let Some(path) = START.lock().unwrap().as_mut().and_then(|starts| starts.remove(window.label())) {
        return path;
    }
    places::start_folder(settings::get().finder.new_window).to_string_lossy().into_owned()
}

// ---- reading ----------------------------------------------------------------------------------

#[tauri::command]
pub async fn finder_places() -> Result<Places, String> {
    blocking(places::places).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    path: String,
    parent: Option<String>,
    crumbs: Vec<Crumb>,
    entries: Vec<Entry>,
    groups: Vec<Group>,
    free: Option<u64>,
}

fn arrange(mut entries: Vec<Entry>, mut order: Sort, by: GroupBy, now: i64, utc_offset: i64) -> (Vec<Entry>, Vec<Group>) {
    let prefs = settings::get().finder;
    order.folders_first = prefs.folders_on_top;
    macify_files::tags::global().lock().unwrap().fill(&mut entries);
    sort::sort(&mut entries, &order);
    let groups = sort::group(&mut entries, by, now, utc_offset);
    (entries, groups)
}

/// One folder's contents, sorted and grouped. The empty path is "This PC", the drives.
#[tauri::command]
pub async fn finder_list(path: String, order: Sort, group_by: GroupBy, now: i64, utc_offset: i64) -> Result<Listing, String> {
    blocking(move || {
        let folder = PathBuf::from(&path);
        let show_hidden = settings::get().finder.show_hidden;
        let entries = if places::is_root(&path) {
            places::drive_entries()
        } else {
            listing::list_dir(&folder, show_hidden).map_err(|error| match error.kind() {
                std::io::ErrorKind::PermissionDenied => format!("You don\u{2019}t have permission to open \u{201c}{}\u{201d}", folder.display()),
                std::io::ErrorKind::NotFound => format!("\u{201c}{}\u{201d} cannot be found", folder.display()),
                _ => error.to_string(),
            })?
        };
        let (entries, groups) = arrange(entries, order, group_by, now, utc_offset);
        Ok(Listing {
            parent: places::parent(&folder).map(|parent| parent.to_string_lossy().into_owned()),
            crumbs: places::breadcrumbs(&folder),
            free: (!places::is_root(&path)).then(|| places::free_space(&folder)).flatten(),
            path,
            entries,
            groups,
        })
    })
    .await?
}

/// Everything carrying one tag (the sidebar's tag items).
#[tauri::command]
pub async fn finder_tagged(tag: String, order: Sort, group_by: GroupBy, now: i64, utc_offset: i64) -> Result<Listing, String> {
    blocking(move || {
        let found: Vec<PathBuf> = tags::global().lock().unwrap().paths_with(&tag);
        let entries: Vec<Entry> = found.iter().filter_map(|path| Entry::of(path, None)).collect();
        let (entries, groups) = arrange(entries, order, group_by, now, utc_offset);
        Listing { path: String::new(), parent: None, crumbs: Vec::new(), entries, groups, free: None }
    })
    .await
}

#[tauri::command]
pub fn finder_tags() -> Vec<Tag> {
    tags::all()
}

static SEARCH: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// Search below `root`. A newer search (or `finder_search_cancel`) stops an older one.
#[tauri::command]
pub async fn finder_search(root: String, text: String, order: Sort, now: i64, utc_offset: i64) -> Result<SearchResult, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(previous) = SEARCH.lock().unwrap().replace(cancel.clone()) {
        previous.store(true, Ordering::Relaxed);
    }
    blocking(move || {
        let query = Query { text: &text, show_hidden: settings::get().finder.show_hidden, limit: 1000, budget: Duration::from_secs(6) };
        let found = search::search(Path::new(&root), &query, &cancel);
        let cancelled = cancel.load(Ordering::Relaxed);
        let (entries, groups) = arrange(found.entries, order, GroupBy::None, now, utc_offset);
        SearchResult { entries, groups, complete: found.complete && !cancelled, cancelled }
    })
    .await
}

#[derive(Serialize)]
pub struct SearchResult {
    entries: Vec<Entry>,
    groups: Vec<Group>,
    complete: bool,
    cancelled: bool,
}

#[tauri::command]
pub fn finder_search_cancel() {
    if let Some(running) = SEARCH.lock().unwrap().take() {
        running.store(true, Ordering::Relaxed);
    }
}

/// An icon or thumbnail as a PNG data URL (`kind`: "icon", "thumb" or "any").
#[tauri::command]
pub async fn finder_icon(path: String, size: u32, kind: String) -> Result<Option<String>, String> {
    let kind = match kind.as_str() {
        "thumb" => ImageKind::Thumbnail,
        "any" => ImageKind::Any,
        _ => ImageKind::Icon,
    };
    blocking(move || icons::data_url(Path::new(&path), size, kind)).await
}

#[tauri::command]
pub async fn finder_preview(path: String) -> Result<Preview, String> {
    blocking(move || preview::preview(Path::new(&path))).await
}

#[tauri::command]
pub async fn finder_info(path: String) -> Result<info::Info, String> {
    blocking(move || {
        let mut result = info::info(Path::new(&path), Duration::from_secs(4), &AtomicBool::new(false)).map_err(|error| error.to_string())?;
        result.entry.tags = tags::global().lock().unwrap().tags_of(Path::new(&path));
        Ok(result)
    })
    .await?
}

// ---- doing ------------------------------------------------------------------------------------

/// Open a file with its default app (folders are opened by the page itself).
#[tauri::command]
pub fn finder_open(path: String) {
    ops::open(Path::new(&path));
}

#[tauri::command]
pub fn finder_reveal(path: String) {
    ops::reveal(Path::new(&path));
}

/// A terminal in this folder: Windows Terminal when it is installed, PowerShell in a console otherwise.
#[tauri::command]
pub fn finder_open_terminal(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let folder = Path::new(&path);
    if !folder.is_dir() {
        return Err(format!("“{path}” is not a folder"));
    }
    if Command::new("wt.exe").arg("-d").arg(folder).current_dir(folder).spawn().is_ok() {
        return Ok(());
    }
    Command::new("powershell.exe")
        .arg("-NoExit")
        .current_dir(folder)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open a terminal: {error}"))
}

#[tauri::command]
pub async fn finder_rename(window: WebviewWindow, path: String, name: String) -> Result<String, String> {
    let hwnd = owner(&window);
    blocking(move || ops::rename(Path::new(&path), &name, Ui::System, handle(hwnd)).map(|path| path.to_string_lossy().into_owned())).await?
}

#[tauri::command]
pub async fn finder_new_folder(window: WebviewWindow, dir: String) -> Result<String, String> {
    let hwnd = owner(&window);
    blocking(move || ops::new_folder(Path::new(&dir), Ui::System, handle(hwnd)).map(|path| path.to_string_lossy().into_owned())).await?
}

#[tauri::command]
pub async fn finder_copy(window: WebviewWindow, items: Vec<String>, dir: String) -> Result<Vec<String>, String> {
    let hwnd = owner(&window);
    blocking(move || ops::copy_to(&paths(items), Path::new(&dir), Ui::System, handle(hwnd)).map(strings)).await?
}

#[tauri::command]
pub async fn finder_move(window: WebviewWindow, items: Vec<String>, dir: String) -> Result<Vec<String>, String> {
    let hwnd = owner(&window);
    blocking(move || ops::move_to(&paths(items), Path::new(&dir), Ui::System, handle(hwnd)).map(strings)).await?
}

#[tauri::command]
pub async fn finder_duplicate(window: WebviewWindow, items: Vec<String>) -> Result<Vec<String>, String> {
    let hwnd = owner(&window);
    blocking(move || ops::duplicate(&paths(items), Ui::System, handle(hwnd)).map(strings)).await?
}

#[tauri::command]
pub async fn finder_trash(window: WebviewWindow, items: Vec<String>) -> Result<(), String> {
    let hwnd = owner(&window);
    blocking(move || ops::trash(&paths(items), Ui::System, handle(hwnd))).await?
}

/// Undo the last rename, move, copy, duplicate or new folder. Returns what was undone.
#[tauri::command]
pub async fn finder_undo(window: WebviewWindow) -> Result<String, String> {
    let hwnd = owner(&window);
    blocking(move || ops::undo(Ui::System, handle(hwnd))).await?
}

#[tauri::command]
pub fn finder_undo_label() -> Option<String> {
    ops::undo_label()
}

/// Toggle a tag on every item. Returns whether the tag is now set (on the first item).
#[tauri::command]
pub fn finder_tag(items: Vec<String>, tag: String) -> bool {
    let mut store = tags::global().lock().unwrap();
    // One answer for the whole selection: if the first has the tag take it off everywhere, else put it on everywhere.
    let remove = items.first().is_some_and(|first| store.tags_of(Path::new(first)).contains(&tag));
    for item in &items {
        let has = store.tags_of(Path::new(item)).contains(&tag);
        if has == remove {
            store.toggle(Path::new(item), &tag);
        }
    }
    !remove
}

#[tauri::command]
pub fn finder_clipboard_set(items: Vec<String>, cut: bool) -> Result<(), String> {
    clipboard::set_files(&paths(items), cut)
}

#[derive(Serialize)]
pub struct Clipboard {
    items: Vec<String>,
    cut: bool,
}

#[tauri::command]
pub fn finder_clipboard_get() -> Option<Clipboard> {
    clipboard::get_files().map(|(files, cut)| Clipboard { items: strings(files), cut })
}

/// "Show more options": the shell's own context menu at the pointer. Runs on the UI thread, which
/// owns the window and so the menu.
#[tauri::command]
pub fn finder_shell_menu(window: WebviewWindow, items: Vec<String>) -> Result<(), String> {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.map_err(|error| error.to_string())?;
    macify_files::shellmenu::show(hwnd, &paths(items), at.x, at.y, false)
}
