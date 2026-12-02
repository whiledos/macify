//! Host process implementation for native Finder (`macify-apps --app finder`).

use std::{
    collections::VecDeque,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use macify_core::{log, paths as app_paths, settings::{self, Settings}};
use macify_files::{
    batch, clipboard, info, listing, ops::{self, Ui as OpUi}, places, preview, search::{self, Query}, shellmenu, smart::SmartFolder, tags, watch::{WatchEvent, Watcher},
};
use macify_finder::{FinderApp, FinderMsg, model::{FinderBackend, PersistedState}};
use macify_ipc::{
    Call, Client, Command, Window,
    client::{Received, Welcomed, leave_soon},
};
use macify_ui::{
    Lang, Pixels, Size, Theme,
    render::Driver,
    window::{Hooks, Proxy, Spec, Ui, WindowId},
};
use macify_winshell::apps::{self, ImageKind};
use serde_json::Value;
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ClientToScreen,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow},
    },
};

const WAIT_FOR_OPEN: Duration = Duration::from_secs(3);
const CF_UNICODETEXT_FMT: u32 = 13;

/// File operations still running. The process stays until they are done, even with every window closed.
static BUSY: AtomicUsize = AtomicUsize::new(0);

struct Busy;

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Run a file operation on a thread of its own, with COM, counted in `BUSY`.
fn file_job(job: impl FnOnce() + Send + 'static) {
    BUSY.fetch_add(1, Ordering::SeqCst);
    thread::spawn(move || {
        let _busy = Busy;
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        job();
    });
}

fn wait_for_jobs() {
    while BUSY.load(Ordering::SeqCst) > 0 {
        thread::sleep(Duration::from_millis(200));
    }
}

/// With no window left: end the process once the file operations are done, unless a window was opened meanwhile.
fn quit_when_idle(ui: &Ui, host: &Arc<Mutex<HostState>>, client: &Arc<Client>) {
    if !host.lock().unwrap_or_else(|p| p.into_inner()).windows.is_empty() {
        return;
    }
    if BUSY.load(Ordering::SeqCst) == 0 {
        client.close();
        ui.quit();
        return;
    }
    let (proxy, host, client) = (ui.proxy(), host.clone(), client.clone());
    thread::spawn(move || {
        wait_for_jobs();
        proxy.run(move |ui| quit_when_idle(ui, &host, &client));
    });
}

enum SettingsJob {
    Set(String, Value),
}

struct IconTask {
    window: WindowId,
    key: String,
    path: String,
    size: u32,
    thumb: bool,
}

#[derive(Clone)]
struct IconQueue {
    inner: Arc<(Mutex<VecDeque<IconTask>>, Condvar)>,
}

impl IconQueue {
    fn start(proxy: Proxy) -> Self {
        let queue = Self { inner: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())) };
        let worker = queue.clone();
        thread::Builder::new()
            .name("finder-icons".into())
            .spawn(move || {
                unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
                loop {
                    let task = {
                        let (lock, cv) = &*worker.inner;
                        let mut guard = lock.lock().unwrap();
                        while guard.is_empty() {
                            guard = cv.wait(guard).unwrap();
                        }
                        guard.pop_back()
                    };
                    let Some(task) = task else { continue };
                    let kind = if task.thumb { ImageKind::Any } else { ImageKind::Icon };
                    let message = match macify_files::icons::pixels_of(Path::new(&task.path), task.size, kind) {
                        Some(px) => FinderMsg::IconLoaded { key: task.key, pixels: Pixels { width: px.width, height: px.height, bgra: px.data } },
                        None => FinderMsg::IconFailed { key: task.key },
                    };
                    proxy.message(task.window, message);
                }
            })
            .ok();
        queue
    }

    /// Queue a picture. Returns the oldest request when it had to make room: its window must hear of that.
    fn push(&self, task: IconTask) -> Option<IconTask> {
        let (lock, cv) = &*self.inner;
        let mut guard = lock.lock().unwrap();
        if guard.iter().any(|t| t.window == task.window && t.key == task.key) {
            return None;
        }
        let dropped = if guard.len() >= 64 { guard.pop_front() } else { None };
        guard.push_back(task);
        cv.notify_one();
        dropped
    }
}

const NO_WINDOW: u32 = u32::MAX;

struct HostState {
    windows: Vec<(WindowId, Arc<AtomicIsize>)>,
    last_settings: Settings,
    smoke: bool,
}

struct RealBackend {
    window: Arc<AtomicU32>,
    hwnd: Arc<AtomicIsize>,
    proxy: Proxy,
    icon_queue: IconQueue,
    settings_tx: mpsc::Sender<SettingsJob>,
    new_window_cb: Rc<dyn Fn(Option<String>)>,
    dir_cancel: Arc<AtomicBool>,
    search_cancel: Arc<AtomicBool>,
    info_cancel: Arc<AtomicBool>,
    watcher: Option<Watcher>,
    watched_path: Option<String>,
}

impl RealBackend {
    fn window_id(&self) -> Option<WindowId> {
        let raw = self.window.load(Ordering::Relaxed);
        (raw != NO_WINDOW).then_some(WindowId(raw))
    }

    fn owner_hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::Relaxed);
        (raw != 0).then_some(HWND(raw as *mut _))
    }

    fn post_op_done(&self, outcome: Result<Done, String>) {
        let Some(window) = self.window_id() else { return };
        self.proxy.message(window, op_done(outcome));
    }

    /// Do a file operation in the background and tell the window how it went.
    fn operate(&self, owner: Owner, job: impl FnOnce(Option<HWND>) -> Result<Done, String> + Send + 'static) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        let hwnd = match owner {
            Owner::Window => self.hwnd.load(Ordering::Relaxed),
            Owner::None => 0,
        };
        file_job(move || {
            let outcome = job((hwnd != 0).then_some(HWND(hwnd as *mut _)));
            proxy.message(window, op_done(outcome));
        });
    }
}

/// Whose the shell's dialogs are. Long operations have no owner: closing the Finder window must not take their
/// progress window with it.
#[derive(Clone, Copy)]
enum Owner {
    Window,
    None,
}

#[derive(Default)]
struct Done {
    message: Option<String>,
    new_folder: Option<String>,
    cut_paths: Option<Vec<String>>,
}

fn op_done(outcome: Result<Done, String>) -> FinderMsg {
    let (done, error) = match outcome {
        Ok(done) => (done, None),
        Err(error) => (Done::default(), Some(error)),
    };
    // also after an error: part of the work may have been done
    FinderMsg::OpDone {
        message: done.message,
        error,
        refresh: true,
        new_folder_path: done.new_folder,
        undo_label: ops::undo_label(),
        cut_paths: done.cut_paths,
    }
}

impl FinderBackend for RealBackend {
    fn places(&mut self) -> places::Places {
        places::places()
    }

    fn list(&mut self, token: u64, tab: u64, path: String, show_hidden: bool) {
        self.dir_cancel.store(true, Ordering::Relaxed);
        let Some(window) = self.window_id() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        self.dir_cancel = cancel.clone();
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if path.is_empty() {
                let entries = places::drive_entries();
                proxy.message(window, FinderMsg::DirLoaded { token, tab, path, entries: Ok(entries), free_space: None });
                return;
            }
            let p = Path::new(&path);
            let free = places::free_space(p);
            let res = match listing::list_dir(p, show_hidden) {
                Ok(mut list) => {
                    if let Ok(store) = tags::global().lock() {
                        store.fill(&mut list);
                    }
                    Ok(list)
                }
                Err(err) => Err(err.to_string()),
            };
            if !cancel.load(Ordering::Relaxed) {
                proxy.message(window, FinderMsg::DirLoaded { token, tab, path, entries: res, free_space: free });
            }
        });
    }

    fn load_subfolder(&mut self, tab: u64, parent: String, show_hidden: bool) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            if let Ok(mut entries) = listing::list_dir(Path::new(&parent), show_hidden) {
                if let Ok(store) = tags::global().lock() {
                    store.fill(&mut entries);
                }
                proxy.message(window, FinderMsg::SubfolderLoaded { tab, parent, entries });
            }
        });
    }

    fn load_columns(&mut self, token: u64, tab: u64, paths: Vec<String>, show_hidden: bool) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let mut columns = Vec::with_capacity(paths.len());
            for (idx, p) in paths.iter().enumerate() {
                let next_selected = paths.get(idx + 1).cloned();
                let mut entries = if p.is_empty() {
                    places::drive_entries()
                } else {
                    listing::list_dir(Path::new(p), show_hidden).unwrap_or_default()
                };
                if let Ok(store) = tags::global().lock() {
                    store.fill(&mut entries);
                }
                columns.push((p.clone(), entries, next_selected));
            }
            proxy.message(window, FinderMsg::ColumnsLoaded { token, tab, columns });
        });
    }

    fn watch(&mut self, path: Option<String>) {
        if self.watched_path == path {
            return;
        }
        let Some(window) = self.window_id() else { return };
        self.watched_path = path.clone();
        self.watcher = None;
        let Some(p) = path.filter(|s| !s.is_empty()) else { return };
        let proxy = self.proxy.clone();
        if let Ok(w) = Watcher::start(Path::new(&p), false, move |ev| {
            proxy.message(window, FinderMsg::DirChanged { overflow: matches!(ev, WatchEvent::Overflow) });
        }) {
            self.watcher = Some(w);
        }
    }

    fn search(&mut self, token: u64, tab: u64, root: String, query: String, show_hidden: bool) {
        self.search_cancel.store(true, Ordering::Relaxed);
        let Some(window) = self.window_id() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel = cancel.clone();
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let roots: Vec<PathBuf> = if root.is_empty() {
                places::drive_entries().into_iter().map(|e| PathBuf::from(e.path)).collect()
            } else {
                vec![PathBuf::from(root)]
            };
            let mut found = Vec::new();
            let mut complete = true;
            for r in roots {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let res = search::search(
                    &r,
                    &Query { text: &query, show_hidden, limit: 400, budget: Duration::from_secs(4) },
                    &cancel,
                );
                found.extend(res.entries);
                complete &= res.complete;
                if found.len() >= 400 {
                    found.truncate(400);
                    complete = false;
                    break;
                }
            }
            if let Ok(store) = tags::global().lock() {
                store.fill(&mut found);
            }
            if !cancel.load(Ordering::Relaxed) {
                proxy.message(window, FinderMsg::SearchUpdated { token, tab, entries: found, complete });
            }
        });
    }

    fn load_smart(&mut self, token: u64, tab: u64, rule: SmartFolder) {
        self.search_cancel.store(true, Ordering::Relaxed);
        let Some(window) = self.window_id() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        self.search_cancel = cancel.clone();
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let res = search::search(
                &rule.scope,
                &Query { text: &rule.query, show_hidden: rule.include_hidden, limit: 600, budget: Duration::from_secs(4) },
                &cancel,
            );
            let mut entries = res.entries;
            if let Ok(store) = tags::global().lock() {
                store.fill(&mut entries);
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            entries.retain(|e| rule.matches(e, now));
            if !cancel.load(Ordering::Relaxed) {
                proxy.message(
                    window,
                    FinderMsg::DirLoaded {
                        token,
                        tab,
                        path: format!("macify://smart/{}", rule.id),
                        entries: Ok(entries),
                        free_space: None,
                    },
                );
            }
        });
    }

    fn load_tag(&mut self, token: u64, tab: u64, tag: String) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let paths = tags::global().lock().map(|s| s.paths_with(&tag)).unwrap_or_default();
            let mut entries: Vec<listing::Entry> = paths
                .into_iter()
                .filter_map(|p| listing::Entry::of(&p, None))
                .collect();
            if let Ok(store) = tags::global().lock() {
                store.fill(&mut entries);
            }
            proxy.message(
                window,
                FinderMsg::DirLoaded { token, tab, path: format!("macify://tag/{tag}"), entries: Ok(entries), free_space: None },
            );
        });
    }

    fn load_recents(&mut self, token: u64, tab: u64, paths: Vec<String>, show_hidden: bool) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let mut entries: Vec<listing::Entry> = paths
                .into_iter()
                .filter_map(|p| listing::Entry::of(Path::new(&p), None))
                .filter(|e| show_hidden || !e.hidden)
                .collect();
            if let Ok(store) = tags::global().lock() {
                store.fill(&mut entries);
            }
            proxy.message(
                window,
                FinderMsg::DirLoaded { token, tab, path: "macify://recents".into(), entries: Ok(entries), free_space: None },
            );
        });
    }

    fn preview(&mut self, token: u64, path: String) {
        let Some(window) = self.window_id() else { return };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
            let pv = preview::native_preview(Path::new(&path));
            proxy.message(window, FinderMsg::PreviewLoaded { token, path, preview: pv });
        });
    }

    fn info(&mut self, token: u64, path: String, fast: bool) {
        if !fast {
            self.info_cancel.store(true, Ordering::Relaxed);
        }
        let Some(window) = self.window_id() else { return };
        let cancel = if fast {
            Arc::new(AtomicBool::new(false))
        } else {
            let c = Arc::new(AtomicBool::new(false));
            self.info_cancel = c.clone();
            c
        };
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let budget = if fast { Duration::from_millis(0) } else { Duration::from_secs(6) };
            if let Ok(data) = info::info(Path::new(&path), budget, &cancel) {
                proxy.message(window, FinderMsg::InfoLoaded { token, path, info: data, final_update: !fast });
            }
        });
    }

    fn request_icon(&mut self, key: String, path: String, size: u32, thumb: bool) {
        let Some(window) = self.window_id() else {
            return;
        };
        if let Some(old) = self.icon_queue.push(IconTask { window, key, path, size, thumb }) {
            self.proxy.message(old.window, FinderMsg::IconDropped { key: old.key });
        }
    }

    fn open(&mut self, path: &Path) {
        ops::open(path);
    }

    fn open_recycle_bin(&mut self) {
        apps::open("shell:RecycleBinFolder");
    }

    fn open_terminal(&mut self, dir: &Path) {
        if std::process::Command::new("wt.exe").arg("-d").arg(dir).spawn().is_err() {
            let _ = std::process::Command::new("powershell.exe").current_dir(dir).spawn();
        }
    }

    fn reveal(&mut self, path: &Path) {
        ops::reveal(path);
    }

    fn shell_menu(&mut self, paths: Vec<PathBuf>, x: f32, y: f32, extended: bool) {
        let raw_hwnd = self.hwnd.load(Ordering::Relaxed);
        if raw_hwnd == 0 || paths.is_empty() {
            return;
        }
        self.proxy.run(move |_| {
            let hwnd = HWND(raw_hwnd as *mut _);
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
            let mut pt = POINT { x: (x * dpi).round() as i32, y: (y * dpi).round() as i32 };
            unsafe { let _ = ClientToScreen(hwnd, &mut pt); }
            let _ = shellmenu::show(hwnd, &paths, pt.x, pt.y, extended);
        });
    }

    fn rename(&mut self, path: PathBuf, new_name: String) {
        self.operate(Owner::Window, move |owner| ops::rename(&path, &new_name, OpUi::System, owner).map(|_| Done::default()));
    }

    fn batch_rename(&mut self, paths: Vec<PathBuf>, new_names: Vec<String>) {
        self.operate(Owner::Window, move |owner| {
            batch::apply(&paths, &new_names, OpUi::System, owner).map(|out| Done { message: Some(format!("Renamed {} items", out.len())), ..Done::default() })
        });
    }

    fn new_folder(&mut self, dir: PathBuf) {
        self.operate(Owner::Window, move |owner| {
            ops::new_folder(&dir, OpUi::System, owner).map(|made| Done { new_folder: Some(made.to_string_lossy().into_owned()), ..Done::default() })
        });
    }

    fn copy_to(&mut self, items: Vec<PathBuf>, dir: PathBuf) {
        self.operate(Owner::None, move |owner| ops::copy_to(&items, &dir, OpUi::System, owner).map(|_| Done::default()));
    }

    fn move_to(&mut self, items: Vec<PathBuf>, dir: PathBuf) {
        self.operate(Owner::None, move |owner| ops::move_to(&items, &dir, OpUi::System, owner).map(|_| Done::default()));
    }

    fn duplicate(&mut self, items: Vec<PathBuf>) {
        self.operate(Owner::None, move |owner| ops::duplicate(&items, OpUi::System, owner).map(|_| Done::default()));
    }

    fn trash(&mut self, items: Vec<PathBuf>) {
        self.operate(Owner::None, move |owner| ops::trash(&items, OpUi::System, owner).map(|()| Done::default()));
    }

    fn undo(&mut self) {
        self.operate(Owner::None, move |owner| {
            ops::undo(OpUi::System, owner).map(|action| Done { message: Some(format!("Undone: {action}")), ..Done::default() })
        });
    }

    fn undo_label(&self) -> Option<String> {
        ops::undo_label()
    }

    fn clipboard_copy(&mut self, items: Vec<PathBuf>, cut: bool) {
        if let Err(err) = clipboard::set_files(&items, cut) {
            self.post_op_done(Err(err));
        }
    }

    fn clipboard_has_files(&self) -> bool {
        clipboard::get_files().is_some_and(|(p, _)| !p.is_empty())
    }

    fn clipboard_paste(&mut self, dir: PathBuf) {
        let Some((items, cut)) = clipboard::get_files() else { return };
        if items.is_empty() {
            return;
        }
        self.operate(Owner::None, move |owner| {
            if !cut {
                return ops::copy_to(&items, &dir, OpUi::System, owner).map(|_| Done::default());
            }
            ops::move_to(&items, &dir, OpUi::System, owner)?;
            let _ = clipboard::set_files(&[], false);
            Ok(Done { cut_paths: Some(Vec::new()), ..Done::default() })
        });
    }

    fn copy_text(&mut self, text: String) {
        let wide: Vec<u16> = OsStr::new(&text).encode_wide().chain(std::iter::once(0)).collect();
        unsafe {
            if OpenClipboard(self.owner_hwnd()).is_ok() {
                let _ = EmptyClipboard();
                if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
                    let dst = GlobalLock(mem);
                    if !dst.is_null() {
                        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst.cast(), wide.len());
                        let _ = GlobalUnlock(mem);
                        let _ = SetClipboardData(CF_UNICODETEXT_FMT, Some(windows::Win32::Foundation::HANDLE(mem.0)));
                    }
                }
                let _ = CloseClipboard();
            }
        }
    }

    fn toggle_tag(&mut self, items: Vec<PathBuf>, tag: String) {
        if let Ok(mut store) = tags::global().lock() {
            for p in items {
                store.toggle(&p, &tag);
            }
        }
        if let Some(window) = self.window_id() {
            self.proxy.message(window, FinderMsg::TagsUpdated);
        }
    }

    fn tags_of(&self, path: &Path) -> Vec<String> {
        tags::global().lock().map(|s| s.tags_of(path)).unwrap_or_default()
    }

    fn set_setting(&mut self, path: &str, value: Value) {
        let _ = self.settings_tx.send(SettingsJob::Set(path.to_owned(), value));
    }

    fn new_window(&mut self, path: Option<String>) {
        (self.new_window_cb)(path);
    }

    fn save_state(&mut self, _state: &PersistedState) {}
}

fn send_settings(client: Arc<Client>, rx: mpsc::Receiver<SettingsJob>) {
    while let Ok(job) = rx.recv() {
        let SettingsJob::Set(path, value) = job;
        if let Err(err) = client.call(Call::SettingsSet { path, value }) {
            log::warn(format!("finder: {err}"));
        }
    }
}

fn state_path() -> PathBuf {
    app_paths::config_dir().join("finder.json")
}

fn open_window(
    ui: &Ui,
    host: &Arc<Mutex<HostState>>,
    icon_queue: &IconQueue,
    settings_tx: &mpsc::Sender<SettingsJob>,
    client: &Arc<Client>,
    start_path: Option<String>,
) -> Result<WindowId, String> {
    let (settings, smoke) = {
        let guard = host.lock().unwrap_or_else(|p| p.into_inner());
        (guard.last_settings.clone(), guard.smoke)
    };
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let win_slot = Arc::new(AtomicU32::new(NO_WINDOW));

    let host_for_new = host.clone();
    let icons_for_new = icon_queue.clone();
    let stx_for_new = settings_tx.clone();
    let client_for_new = client.clone();
    let proxy = ui.proxy();
    let proxy_for_new = proxy.clone();

    let created_hwnd = hwnd_slot.clone();
    let host_for_close = host.clone();
    let win_for_close = win_slot.clone();
    let client_for_close = client.clone();

    let lang = Lang::of(settings.general.language);
    let theme = Theme::current(&settings);

    let mut app = FinderApp::new(
        settings.finder,
        start_path,
        Some(state_path()),
        Box::new(RealBackend {
            window: win_slot.clone(),
            hwnd: hwnd_slot.clone(),
            proxy,
            icon_queue: icon_queue.clone(),
            settings_tx: settings_tx.clone(),
            new_window_cb: Rc::new(move |p| {
                let host = host_for_new.clone();
                let icons = icons_for_new.clone();
                let stx = stx_for_new.clone();
                let cl = client_for_new.clone();
                let p_clone = p.clone();
                proxy_for_new.run(move |ui| {
                    let _ = open_window(ui, &host, &icons, &stx, &cl, p_clone);
                });
            }),
            dir_cancel: Arc::new(AtomicBool::new(false)),
            search_cancel: Arc::new(AtomicBool::new(false)),
            info_cancel: Arc::new(AtomicBool::new(false)),
            watcher: None,
            watched_path: None,
        }),
    );

    // the title is set before the first view is built
    app.lang = lang;

    let mut spec = Spec::window(lang.text("Finder"), Size::new(1060.0, 680.0));
    spec.min = Size::new(640.0, 400.0);

    let hooks = Hooks {
        created: Some(Box::new(move |hwnd| {
            created_hwnd.store(hwnd, Ordering::Relaxed);
            apps::mark_own(HWND(hwnd as *mut _), true);
        })),
        closed: Some(Box::new(move |ui: &Ui| {
            let raw = win_for_close.load(Ordering::Relaxed);
            if raw == NO_WINDOW {
                return;
            }
            let id = WindowId(raw);
            host_for_close.lock().unwrap_or_else(|p| p.into_inner()).windows.retain(|(wid, _)| *wid != id);
            quit_when_idle(ui, &host_for_close, &client_for_close);
        })),
        ..Hooks::default()
    };

    let id = ui.open(spec, Box::new(app), theme, lang, hooks).map_err(|e| e.message())?;
    win_slot.store(id.0, Ordering::Relaxed);
    host.lock().unwrap_or_else(|p| p.into_inner()).windows.push((id, hwnd_slot));
    if !smoke {
        ui.message(id, Box::new(FinderMsg::Opened));
        ui.show(id);
    }
    Ok(id)
}

fn focus_hwnd(raw: isize) {
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut _);
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn run(welcomed: Welcomed, smoke: bool) -> Result<(), String> {
    settings::init_mirror(settings::from_value(&welcomed.settings).unwrap_or_default());
    let initial = settings::get();
    let client = Arc::new(welcomed.client);
    let ui = Ui::new(Driver::Hardware).map_err(|error| error.message())?;
    ui.on_system_change(|ui| {
        let current = settings::get();
        ui.set_theme(&Theme::current(&current), Lang::of(current.general.language));
    });
    let proxy = ui.proxy();
    let icon_queue = IconQueue::start(proxy.clone());
    let (settings_tx, settings_rx) = mpsc::channel();
    let sender = client.clone();
    thread::spawn(move || send_settings(sender, settings_rx));

    let host = Arc::new(Mutex::new(HostState {
        windows: Vec::new(),
        last_settings: initial,
        smoke,
    }));

    // Wait briefly for the first IPC Open command so the window starts at the requested path.
    let (open_tx, open_rx) = mpsc::channel::<Option<String>>();
    let follow_proxy = proxy;
    let follow_host = host.clone();
    let follow_icons = icon_queue.clone();
    let follow_stx = settings_tx.clone();
    let follow_client = client.clone();
    let first_tx = open_tx;

    let mut opened_first = false;
    let first_deadline = if smoke {
        Instant::now() + Duration::from_millis(100)
    } else {
        Instant::now() + WAIT_FOR_OPEN
    };

    thread::spawn(move || {
        for msg in welcomed.received.iter() {
            match msg {
                Received::Command(Command::Settings { settings }) => {
                    let Some(parsed) = settings::from_value(&settings) else { continue };
                    let f = parsed.finder;
                    settings::global().replace(parsed.clone());
                    let theme = Theme::current(&parsed);
                    let lang = Lang::of(parsed.general.language);
                    follow_proxy.run({
                        let host = follow_host.clone();
                        move |ui| {
                            ui.set_theme(&theme, lang);
                            let mut h = host.lock().unwrap_or_else(|p| p.into_inner());
                            h.last_settings = parsed;
                            for (wid, _) in &h.windows {
                                ui.message(*wid, Box::new(FinderMsg::SettingsChanged(f)));
                            }
                        }
                    });
                }
                Received::Command(Command::Open { window: Window::Finder { mut path } }) => {
                    if !opened_first {
                        opened_first = true;
                        match first_tx.send(path) {
                            Ok(()) => continue,
                            // too late for the first window, which is open without it: open this one as any other
                            Err(mpsc::SendError(late)) => path = late,
                        }
                    }
                    let host = follow_host.clone();
                    let icons = follow_icons.clone();
                    let stx = follow_stx.clone();
                    let cl = follow_client.clone();
                    follow_proxy.run(move |ui| {
                        if let Some(p) = path {
                            let _ = open_window(ui, &host, &icons, &stx, &cl, Some(p));
                        } else {
                            let existing = host.lock().unwrap_or_else(|p| p.into_inner()).windows.last().cloned();
                            if let Some((wid, hwnd)) = existing {
                                focus_hwnd(hwnd.load(Ordering::Relaxed));
                                ui.show(wid);
                            } else {
                                let _ = open_window(ui, &host, &icons, &stx, &cl, None);
                            }
                        }
                    });
                }
                Received::Command(Command::Quit) | Received::Closed => {
                    if !opened_first {
                        let _ = first_tx.send(None);
                    }
                    // a copy or a move under way is finished first
                    wait_for_jobs();
                    leave_soon();
                    follow_proxy.quit();
                    break;
                }
                _ => {}
            }
        }
    });

    let initial_path = open_rx.recv_timeout(first_deadline.saturating_duration_since(Instant::now())).ok().flatten();
    drop(open_rx);
    let _ = open_window(&ui, &host, &icon_queue, &settings_tx, &client, initial_path)?;

    ui.run();
    wait_for_jobs();
    client.close();
    Ok(())
}
