//! The shell's panels (Spotlight and the Apps view, Sound, the Notification Center and the Glass Lab) on a thread of
//! their own. Their windows are panels of the UI engine and the compositor draws their glass; anything slow (searching,
//! icons, the sound system, history) runs on worker threads that post answers back. Spotlight's window is made at start,
//! so it opens at once.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use macify_core::{
    log, paths,
    settings::{self, AppearanceMode, Settings},
    zorder,
};
use macify_files::icons;
use macify_ipc::{SpotlightMode, Window};
use macify_panels::{center, lab, sound, spotlight};
use macify_spotlight::{
    apps::{self, App},
    clipboard,
    search::{self, Action, Hit, Scope, Sources},
};
use macify_ui::{Hooks, Lang, Pixels, Proxy, Size, Spec, Theme, Ui, WindowId, render::Driver};
use macify_winshell::apps::ImageKind;
use windows::{
    Win32::{
        Foundation::{FILETIME, HWND, POINT, RECT, SYSTEMTIME},
        Globalization::{GetDateFormatEx, GetLocaleInfoEx},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow},
        System::{
            SystemInformation::GetLocalTime,
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::WindowsAndMessaging::GetCursorPos,
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::{HSTRING, PCWSTR},
};

use crate::children::Children;

/// A click that asks for a panel within this long of it being dismissed was the click that dismissed it.
const REOPEN: Duration = Duration::from_millis(250);
/// Copied texts a search shows.
const CLIPS: usize = 20;
/// The list of installed apps is read again after this long.
const APPS_AGE: Duration = Duration::from_secs(300);
/// The quick note is written after this long without typing.
const NOTE_PAUSE: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Panel {
    Spotlight,
    Sound,
    Center,
    Lab,
}

impl Panel {
    fn of(window: &Window) -> Option<Panel> {
        Some(match window {
            Window::Spotlight { .. } => Panel::Spotlight,
            Window::Sound { .. } => Panel::Sound,
            Window::NotificationCenter => Panel::Center,
            Window::GlassLab => Panel::Lab,
            Window::Finder { .. } | Window::Settings { .. } => return None,
        })
    }
}

// ---- where panels go -------------------------------------------------------------------------------------------

/// A screen: its whole area and work area in physical pixels, and pixels per DIP.
#[derive(Clone, Copy, Debug)]
struct Screen {
    whole: RECT,
    work: RECT,
    scale: f32,
}

/// The screen at a point; (0, 0) is on the primary one.
fn screen_at(x: i32, y: i32) -> Screen {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi_x, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        Screen { whole: info.rcMonitor, work: info.rcWork, scale: dpi_x.max(96) as f32 / 96.0 }
    }
}

/// Centred between the menu bar and the Dock, smaller on a screen too small for it.
fn centred(size: Size, screen: Screen) -> (i32, i32, Size) {
    const MARGIN: f32 = 12.0;
    let width = (screen.work.right - screen.work.left) as f32 / screen.scale;
    let height = (screen.work.bottom - screen.work.top) as f32 / screen.scale;
    let size = Size::new(size.w.min(width - 2.0 * MARGIN).max(1.0), size.h.min(height - 2.0 * MARGIN).max(1.0));
    let x = screen.work.left + ((width - size.w) / 2.0 * screen.scale).round() as i32;
    let y = screen.work.top + ((height - size.h) / 2.0 * screen.scale).round() as i32;
    (x, y, size)
}

/// Spotlight's bar sits in the upper fifth of the screen; the Apps view in the middle.
fn spotlight_place(mode: spotlight::Mode, screen: Screen) -> (i32, i32, Size) {
    let size = mode.size();
    if mode == spotlight::Mode::Apps {
        return centred(size, screen);
    }
    let (x, _, size) = centred(size, screen);
    let y = screen.whole.top + ((screen.whole.bottom - screen.whole.top) as f32 * 0.16).round() as i32;
    let limit = screen.work.bottom - (size.h * screen.scale).round() as i32;
    (x, y.clamp(screen.work.top, limit.max(screen.work.top)), size)
}

/// Under the Volume icon: its right edge at `x`, its top at `y`, kept on the screen.
fn sound_place(x: i32, y: i32, height: f32, screen: Screen) -> (i32, i32, Size) {
    let wide = (sound::WIDTH * screen.scale).round() as i32;
    let left = (x - wide).clamp(screen.whole.left + 4, (screen.whole.right - wide - 4).max(screen.whole.left + 4));
    (left, y, Size::new(sound::WIDTH, height))
}

/// At the right edge, below the 37 pt menu bar with a 6 pt gap, above the Dock.
fn center_place(screen: Screen) -> (i32, i32, Size) {
    let y = (screen.whole.top + (43.0 * screen.scale).round() as i32).max(screen.work.top);
    let x = screen.work.right - ((center::WIDTH + 10.0) * screen.scale).round() as i32;
    let height = ((screen.work.bottom - y) as f32 / screen.scale - 20.0).max(1.0);
    (x.max(screen.work.left), y, Size::new(center::WIDTH, height))
}

// ---- the time and its names --------------------------------------------------------------------------------------

fn now() -> center::Now {
    let local = unsafe { GetLocalTime() };
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    center::Now { year: i32::from(local.wYear), month: u32::from(local.wMonth), day: u32::from(local.wDay), hour: u32::from(local.wHour), minute: u32::from(local.wMinute), second: u32::from(local.wSecond), unix }
}

fn locale(lang: Lang) -> HSTRING {
    HSTRING::from(match lang {
        Lang::English => "en-US",
        Lang::Russian => "ru-RU",
        Lang::Ukrainian => "uk-UA",
    })
}

fn locale_text(locale: &HSTRING, what: u32) -> String {
    let mut text = [0u16; 64];
    let len = unsafe { GetLocaleInfoEx(PCWSTR(locale.as_ptr()), what, Some(&mut text)) };
    let text = String::from_utf16_lossy(&text[..(len.max(1) - 1) as usize]);
    // names start a line in the widgets
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

fn names(lang: Lang) -> center::Names {
    // LOCALE_SMONTHNAME1, LOCALE_SDAYNAME1 and LOCALE_SSHORTESTDAYNAME1 (Monday); each family is consecutive
    const MONTH: u32 = 0x38;
    const DAY: u32 = 0x2A;
    const SHORTEST_DAY: u32 = 0x60;
    let locale = locale(lang);
    center::Names {
        months: std::array::from_fn(|i| locale_text(&locale, MONTH + i as u32)),
        weekdays: std::array::from_fn(|i| locale_text(&locale, DAY + i as u32)),
        weekdays_short: std::array::from_fn(|i| locale_text(&locale, SHORTEST_DAY + i as u32)),
    }
}

/// The local date of a moment, short: "Nov 29", "29 нояб.".
fn short_date(unix: u64, lang: Lang) -> String {
    // 100 ns units since 1601
    let ticks = (unix + 11_644_473_600) * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let pattern = HSTRING::from(if lang == Lang::English { "MMM d" } else { "d MMM" });
    let locale = locale(lang);
    let mut text = [0u16; 64];
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return String::new();
        }
        let len = GetDateFormatEx(PCWSTR(locale.as_ptr()), Default::default(), Some(&local), PCWSTR(pattern.as_ptr()), Some(&mut text), PCWSTR::null());
        String::from_utf16_lossy(&text[..(len.max(1) - 1) as usize])
    }
}

// ---- workers -------------------------------------------------------------------------------------------------

/// The window a worker answers, known once it is made.
type Target = Arc<OnceLock<WindowId>>;

fn post(proxy: &Proxy, window: &Target, message: impl std::any::Any + Send) {
    if let Some(&id) = window.get() {
        proxy.message(id, message);
    }
}

type IconJob = (String, u32, Box<dyn FnOnce(Pixels) + Send>);

/// Reads icons and thumbnails one at a time (the shell's image code needs its own COM thread).
fn icon_worker() -> Sender<IconJob> {
    let (jobs, queue) = mpsc::channel::<IconJob>();
    let started = thread::Builder::new().name("macify-icons".into()).spawn(move || {
        for (path, size, answer) in queue {
            let target = std::path::Path::new(&path);
            let kind = if path.starts_with("shell:") { ImageKind::Icon } else { ImageKind::Any };
            if let Some(found) = icons::pixels_of(target, size, kind).or_else(|| icons::pixels_of(target, size, ImageKind::Icon)) {
                answer(Pixels { width: found.width, height: found.height, bgra: found.data });
            }
        }
    });
    if let Err(error) = started {
        log::error(format!("could not start reading icons: {error}"));
    }
    jobs
}

enum SearchJob {
    Search { token: u64, query: String, scope: Scope, cancel: Arc<AtomicBool> },
    Apps,
}

fn search_worker(queue: Receiver<SearchJob>, proxy: Proxy, window: Target) {
    macify_files::ensure_com();
    let mut cache: Option<(Instant, Vec<App>)> = None;
    while let Ok(first) = queue.recv() {
        let jobs: Vec<SearchJob> = std::iter::once(first).chain(queue.try_iter()).collect();
        // only the newest search matters
        let newest = jobs.iter().rposition(|job| matches!(job, SearchJob::Search { .. }));
        for (index, job) in jobs.into_iter().enumerate() {
            if cache.as_ref().is_none_or(|(read, _)| read.elapsed() > APPS_AGE) {
                cache = Some((Instant::now(), apps::installed()));
            }
            let list = cache.as_ref().map_or(&[][..], |(_, list)| list.as_slice());
            match job {
                SearchJob::Apps => post(&proxy, &window, spotlight::Message::Apps(list.to_vec())),
                SearchJob::Search { token, query, scope, cancel } if Some(index) == newest => {
                    let current = settings::get().spotlight;
                    let clips = if scope == Scope::Clipboard { clipboard::recent(query.trim()).into_iter().take(CLIPS).collect() } else { Vec::new() };
                    let sources = Sources { apps: list, clips, search_files: current.search_files };
                    let hits = search::search(&query, scope, &sources, &cancel);
                    if !cancel.load(Ordering::Relaxed) {
                        post(&proxy, &window, spotlight::Message::Found { token, hits });
                    }
                }
                SearchJob::Search { .. } => {}
            }
        }
    }
}

/// Lock, sleep, restart or shut down.
fn power(action: Action) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    match action {
        Action::Lock => unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|error| error.to_string()),
        Action::Sleep => {
            unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) };
            Ok(())
        }
        Action::Restart | Action::ShutDown => {
            let flag = if action == Action::Restart { "/r" } else { "/s" };
            // CREATE_NO_WINDOW
            std::process::Command::new("shutdown").args([flag, "/t", "0"]).creation_flags(0x0800_0000).spawn().map(|_| ()).map_err(|error| error.to_string())
        }
        _ => Err("not a power action".into()),
    }
}

/// Do what a Spotlight result says (on a thread of its own: files and programs take a moment to open).
fn run_hit(children: &Children, hit: Hit) {
    let result = match hit {
        Hit::App { target, .. } => {
            macify_winshell::apps::open(&target);
            Ok(())
        }
        Hit::File { path, folder: true, .. } => {
            children.open(Window::Finder { path: Some(path) });
            Ok(())
        }
        Hit::File { path, .. } => {
            macify_files::ensure_com();
            macify_files::ops::open(std::path::Path::new(&path));
            Ok(())
        }
        Hit::Action(Action::Settings) => {
            children.open(Window::Settings { panel: None });
            Ok(())
        }
        Hit::Action(Action::Finder) => {
            children.open(Window::Finder { path: None });
            Ok(())
        }
        Hit::Action(Action::Appearance) => {
            let dark = settings::get().appearance.mode == AppearanceMode::Dark;
            settings::global().set_path("appearance.mode", if dark { "light" } else { "dark" }.into()).map(|_| ())
        }
        Hit::Action(action) => power(action),
        Hit::Clip(text) | Hit::Calc { value: text, .. } => clipboard::set_text(&text),
    };
    if let Err(error) = result {
        log::warn(format!("Spotlight: {error}"));
    }
}

struct SpotlightHost {
    searches: Sender<SearchJob>,
    /// Stops the search still running when a new one is asked.
    running: Arc<AtomicBool>,
    icons: Sender<IconJob>,
    proxy: Proxy,
    window: Target,
    children: Children,
}

impl spotlight::Backend for SpotlightHost {
    fn search(&mut self, token: u64, query: &str, scope: Scope) {
        self.running.store(true, Ordering::Relaxed);
        self.running = Arc::new(AtomicBool::new(false));
        let _ = self.searches.send(SearchJob::Search { token, query: query.to_owned(), scope, cancel: self.running.clone() });
    }

    fn apps(&mut self) {
        let _ = self.searches.send(SearchJob::Apps);
    }

    fn icon(&mut self, key: &str) {
        let Some((size, path)) = key.split_once(':') else { return };
        let Ok(size) = size.parse::<u32>() else { return };
        let (proxy, window, key) = (self.proxy.clone(), self.window.clone(), key.to_owned());
        let answer = Box::new(move |pixels| post(&proxy, &window, spotlight::Message::Icon { key, pixels }));
        let _ = self.icons.send((path.to_owned(), size * 2, answer));
    }

    fn run(&mut self, hit: Hit) {
        let children = self.children.clone();
        let started = thread::Builder::new().name("macify-run".into()).spawn(move || run_hit(&children, hit));
        if let Err(error) = started {
            log::error(format!("could not run what was chosen: {error}"));
        }
    }
}

/// Applies sound changes one after another; of many levels for one thing only the newest is set.
fn sound_worker(queue: Receiver<sound::Command>) {
    use sound::Command;
    while let Ok(first) = queue.recv() {
        let mut commands: Vec<Command> = Vec::new();
        for command in std::iter::once(first).chain(queue.try_iter()) {
            let same = |other: &Command| match (other, &command) {
                (Command::Volume { input: a, .. }, Command::Volume { input: b, .. }) => a == b,
                (Command::AppVolume { key: a, .. }, Command::AppVolume { key: b, .. }) => a == b,
                _ => false,
            };
            if commands.last().is_some_and(same) {
                commands.pop();
            }
            commands.push(command);
        }
        for command in commands {
            match command {
                Command::Default(id) => {
                    if let Err(error) = macify_audio::set_default(&id) {
                        log::warn(format!("could not change the sound device: {error}"));
                    }
                }
                Command::Volume { level, input } => macify_audio::set_volume(level, input),
                Command::Mute { muted, input } => macify_audio::set_mute(muted, input),
                Command::AppVolume { key, level } => macify_audio::set_app_volume(&key, level),
                Command::AppMute { key, muted } => macify_audio::set_app_mute(&key, muted),
            }
        }
    }
}

/// Run `look` every `every` while the counter stays what it was at the start.
fn watch(generation: &Arc<AtomicU64>, watching: bool, every: Duration, mut look: impl FnMut() + Send + 'static) {
    let mine = generation.fetch_add(1, Ordering::AcqRel) + 1;
    if !watching {
        return;
    }
    let generation = generation.clone();
    let started = thread::Builder::new().name("macify-watch".into()).spawn(move || {
        while generation.load(Ordering::Acquire) == mine {
            look();
            thread::sleep(every);
        }
    });
    if let Err(error) = started {
        log::error(format!("could not watch for changes: {error}"));
    }
}

struct SoundHost {
    commands: Sender<sound::Command>,
    generation: Arc<AtomicU64>,
    icons: Sender<IconJob>,
    proxy: Proxy,
    window: Target,
}

impl sound::Backend for SoundHost {
    fn watch(&mut self, watching: bool) {
        let (proxy, window) = (self.proxy.clone(), self.window.clone());
        watch(&self.generation, watching, Duration::from_millis(500), move || post(&proxy, &window, sound::Message::State(macify_audio::state())));
    }

    fn command(&mut self, command: sound::Command) {
        let _ = self.commands.send(command);
    }

    fn icon(&mut self, path: &str) {
        let (proxy, window, key) = (self.proxy.clone(), self.window.clone(), path.to_owned());
        let answer = Box::new(move |pixels| post(&proxy, &window, sound::Message::Icon { path: key, pixels }));
        let _ = self.icons.send((path.to_owned(), 44, answer));
    }

    fn settings(&mut self) {
        macify_winshell::apps::open("ms-settings:sound");
    }
}

/// Writes the quick note once typing pauses, and what is left when the shell leaves.
struct Notes {
    texts: Option<Sender<Option<String>>>,
    writer: Option<JoinHandle<()>>,
}

fn notes_file() -> std::path::PathBuf {
    paths::state_dir().join("notes.txt")
}

fn write_notes(file: &std::path::Path, text: &str) {
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Err(error) = std::fs::write(file, text) {
        log::warn(format!("could not save the note: {error}"));
    }
}

impl Notes {
    fn start(file: std::path::PathBuf) -> Self {
        // `None` asks for the waiting text to be written now
        let (texts, queue) = mpsc::channel::<Option<String>>();
        let writer = thread::Builder::new().name("macify-notes".into()).spawn(move || {
            let mut waiting: Option<String> = None;
            loop {
                let next = match &waiting {
                    Some(_) => queue.recv_timeout(NOTE_PAUSE),
                    None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match next {
                    Ok(Some(text)) => waiting = Some(text),
                    Ok(None) | Err(RecvTimeoutError::Timeout) => {
                        if let Some(text) = waiting.take() {
                            write_notes(&file, &text);
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            if let Some(text) = waiting {
                write_notes(&file, &text);
            }
        });
        Self { texts: Some(texts), writer: writer.ok() }
    }

    fn send(&self, text: Option<String>) {
        if let Some(texts) = &self.texts {
            let _ = texts.send(text);
        }
    }
}

impl Drop for Notes {
    fn drop(&mut self) {
        self.texts = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

fn history(lang: Lang) -> Vec<center::Entry> {
    static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
    let mut known = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_with(HashMap::new);
    macify_notify::history()
        .into_iter()
        .map(|entry| {
            let app_name = if entry.app.is_empty() { "Macify".to_owned() } else { known.entry(entry.app.clone()).or_insert_with(|| macify_winshell::apps::name(&entry.app)).clone() };
            center::Entry { date: short_date(entry.time, lang), time: entry.time, app: entry.app, app_name, title: entry.title, body: entry.body }
        })
        .collect()
}

struct CenterHost {
    notes: Arc<Notes>,
    generation: Arc<AtomicU64>,
    icons: Sender<IconJob>,
    proxy: Proxy,
    window: Target,
}

impl center::Backend for CenterHost {
    fn watch(&mut self, watching: bool) {
        if !watching {
            self.notes.send(None);
        }
        let (proxy, window) = (self.proxy.clone(), self.window.clone());
        let mut last = None;
        watch(&self.generation, watching, Duration::from_secs(1), move || {
            post(&proxy, &window, center::Message::Tick(now()));
            let list = history(Lang::of(settings::get().general.language));
            if last.as_ref() != Some(&list) {
                post(&proxy, &window, center::Message::History(list.clone()));
                last = Some(list);
            }
        });
    }

    fn clear(&mut self) {
        macify_notify::clear_history();
    }

    fn save_note(&mut self, text: &str) {
        self.notes.send(Some(text.to_owned()));
    }

    fn icon(&mut self, app: &str) {
        let (proxy, window, key) = (self.proxy.clone(), self.window.clone(), app.to_owned());
        let answer = Box::new(move |pixels| post(&proxy, &window, center::Message::Icon { app: key, pixels }));
        let _ = self.icons.send((app.to_owned(), 76, answer));
    }
}

struct LabHost;

impl lab::Backend for LabHost {
    fn set(&mut self, path: &str, value: serde_json::Value) {
        if let Err(error) = settings::global().set_path(path, value) {
            log::warn(format!("Glass Lab: {error}"));
        }
    }
}

// ---- the panels' thread ----------------------------------------------------------------------------------------

struct Host {
    children: Children,
    windows: HashMap<Panel, WindowId>,
    icons: Sender<IconJob>,
    sound_commands: Sender<sound::Command>,
    notes: Arc<Notes>,
}

thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });

fn with_host<R>(work: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOST.with(|host| host.try_borrow_mut().ok()?.as_mut().map(work))
}

fn theme_and_lang(current: &Settings) -> (Theme, Lang) {
    (Theme::current(current), Lang::of(current.general.language))
}

fn retheme(ui: &Ui, current: &Settings) {
    let (theme, lang) = theme_and_lang(current);
    ui.set_theme(&theme, lang);
    let windows = with_host(|host| host.windows.clone()).unwrap_or_default();
    for (panel, id) in windows {
        match panel {
            Panel::Spotlight => ui.message(id, Box::new(spotlight::Message::Settings(Box::new(current.clone())))),
            Panel::Lab => ui.message(id, Box::new(lab::Message::Settings(Box::new(current.clone())))),
            Panel::Sound | Panel::Center => {}
        }
    }
}

/// The panel's window, made hidden if there is none yet.
fn ensure(ui: &Ui, panel: Panel) -> Option<WindowId> {
    if let Some(id) = with_host(|host| host.windows.get(&panel).copied())? {
        return Some(id);
    }
    let current = settings::get();
    let (theme, lang) = theme_and_lang(&current);
    let proxy = ui.proxy();
    let target: Target = Arc::default();
    let (spec, app): (Spec, Box<dyn macify_ui::App>) = with_host(|host| match panel {
        Panel::Spotlight => {
            let (searches, queue) = mpsc::channel();
            let (worker_proxy, worker_target) = (proxy.clone(), target.clone());
            if let Err(error) = thread::Builder::new().name("macify-search".into()).spawn(move || search_worker(queue, worker_proxy, worker_target)) {
                log::error(format!("could not start Spotlight's search: {error}"));
            }
            let backend = SpotlightHost { searches, running: Arc::default(), icons: host.icons.clone(), proxy: proxy.clone(), window: target.clone(), children: host.children.clone() };
            let app: Box<dyn macify_ui::App> = Box::new(spotlight::Spotlight::new(&current, Box::new(backend)));
            let mut spec = Spec::panel("Spotlight", spotlight::SEARCH_SIZE);
            spec.layer = zorder::Layer::Spotlight;
            (spec, app)
        }
        Panel::Sound => {
            let backend = SoundHost { commands: host.sound_commands.clone(), generation: Arc::default(), icons: host.icons.clone(), proxy: proxy.clone(), window: target.clone() };
            let app: Box<dyn macify_ui::App> = Box::new(sound::Sound::new(Box::new(backend)));
            (Spec::panel(lang.text("Sound"), Size::new(sound::WIDTH, 420.0)), app)
        }
        Panel::Center => {
            let backend = CenterHost { notes: host.notes.clone(), generation: Arc::default(), icons: host.icons.clone(), proxy: proxy.clone(), window: target.clone() };
            let app: Box<dyn macify_ui::App> = Box::new(center::Center::new(Box::new(backend)));
            (Spec::panel(lang.text("Notifications"), Size::new(center::WIDTH, 700.0)), app)
        }
        Panel::Lab => {
            let app: Box<dyn macify_ui::App> = Box::new(lab::Lab::new(&current, Box::new(LabHost)));
            // a test bench: it stays above the windows it is held over, and does not leave when they come forward
            let mut spec = Spec::panel("Macify Glass Lab", lab::SIZE);
            spec.dismiss = false;
            spec.movable = true;
            (spec, app)
        }
    })?;
    let hooks = Hooks { glass: Some(Box::new(macify_compositor::set_glass_regions)), ..Hooks::default() };
    match ui.open(spec, app, theme, lang, hooks) {
        Ok(id) => {
            let _ = target.set(id);
            with_host(|host| host.windows.insert(panel, id));
            Some(id)
        }
        Err(error) => {
            log::error(format!("could not make the {panel:?} window: {error}"));
            None
        }
    }
}

/// Show a panel, or hide it if it is on screen already.
fn toggle(ui: &Ui, window: Window, requested: POINT) {
    let Some(panel) = Panel::of(&window) else { return };
    let Some(id) = ensure(ui, panel) else { return };
    let same_display = ui.hwnd(id).is_some_and(|handle| unsafe {
        MonitorFromWindow(HWND(handle as _), MONITOR_DEFAULTTONEAREST) == MonitorFromPoint(requested, MONITOR_DEFAULTTONEAREST)
    });
    if same_display && ui.visible(id) {
        ui.ask_close(id);
        return;
    }
    if same_display && matches!(panel, Panel::Sound | Panel::Center) && ui.hidden_for(id).is_some_and(|gone| gone < REOPEN) {
        return;
    }
    let (x, y, size) = match window {
        Window::Spotlight { mode } => {
            let mode = match mode {
                SpotlightMode::Apps => spotlight::Mode::Apps,
                SpotlightMode::Search => spotlight::Mode::Search,
            };
            ui.message(id, Box::new(spotlight::Message::Open(mode)));
            spotlight_place(mode, screen_at(requested.x, requested.y))
        }
        Window::Sound { x, y } => {
            ui.message(id, Box::new(sound::Message::Open));
            // a first look before it shows, so it opens at its full size
            ui.message(id, Box::new(sound::Message::State(macify_audio::state())));
            ui.render(id);
            let height = ui.size(id).map_or(420.0, |size| size.h);
            sound_place(x, y, height, screen_at(x, y))
        }
        Window::NotificationCenter => {
            let lang = Lang::of(settings::get().general.language);
            let note = std::fs::read_to_string(notes_file()).unwrap_or_default();
            ui.message(id, Box::new(center::Message::Open { now: now(), names: Box::new(names(lang)), note }));
            ui.message(id, Box::new(center::Message::History(history(lang))));
            center_place(screen_at(requested.x, requested.y))
        }
        _ => centred(lab::SIZE, screen_at(requested.x, requested.y)),
    };
    ui.place(id, x, y, size);
    ui.show(id);
}

fn run(children: Children, ready: Sender<Result<Proxy, String>>) {
    unsafe {
        // the shell's file dialogs and icons
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let ui = match Ui::new(Driver::Hardware) {
        Ok(ui) => ui,
        Err(error) => {
            let _ = ready.send(Err(error.message()));
            return;
        }
    };
    let (sound_commands, queue) = mpsc::channel();
    if let Err(error) = thread::Builder::new().name("macify-sound".into()).spawn(move || sound_worker(queue)) {
        log::error(format!("could not start the sound changes: {error}"));
    }
    HOST.set(Some(Host { children, windows: HashMap::new(), icons: icon_worker(), sound_commands, notes: Arc::new(Notes::start(notes_file())) }));
    ui.on_system_change(|ui| retheme(ui, &settings::get()));
    let _ = ready.send(Ok(ui.proxy()));
    // Spotlight is ready before it is asked for: its window, its fonts and the list of apps
    if let Some(id) = ensure(&ui, Panel::Spotlight) {
        ui.render(id);
        ui.message(id, Box::new(spotlight::Message::Open(spotlight::Mode::Search)));
    }
    ui.run();
    drop(ui);
    HOST.set(None);
}

/// The panels' thread, as the rest of the shell sees it.
#[derive(Clone)]
pub struct Panels {
    proxy: Proxy,
    thread: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl Panels {
    pub fn start(children: Children) -> Result<Panels, String> {
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new().name("macify-panels".into()).spawn(move || run(children, ready)).map_err(|error| error.to_string())?;
        let proxy = started.recv_timeout(Duration::from_secs(20)).map_err(|_| "the panels did not start".to_owned())??;
        let panels = Panels { proxy, thread: Arc::new(Mutex::new(Some(thread))) };
        let follow = panels.proxy.clone();
        settings::global().subscribe(move |now| {
            let now = now.clone();
            follow.run(move |ui| retheme(ui, &now));
        });
        Ok(panels)
    }

    /// Whether this is a window the panels make.
    pub fn makes(window: &Window) -> bool {
        Panel::of(window).is_some()
    }

    /// Show a panel, or hide it again.
    pub fn open(&self, window: Window) {
        // Resolve the display when the user invokes the panel, before the UI thread
        // queues work or the pointer has time to cross the boundary.
        let mut requested = POINT::default();
        if let Window::Sound { x, y } = &window {
            requested = POINT { x: *x, y: *y };
        } else {
            let _ = unsafe { GetCursorPos(&mut requested) };
        }
        self.proxy.run(move |ui| toggle(ui, window, requested));
    }

    /// Save what waits to be saved and end the thread.
    pub fn quit(&self) {
        self.proxy.quit();
        if let Some(thread) = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: i32, height: i32, scale: f32) -> Screen {
        let whole = RECT { left: 0, top: 0, right: width, bottom: height };
        Screen { whole, work: RECT { top: (37.0 * scale) as i32, bottom: height - (98.0 * scale) as i32, ..whole }, scale }
    }

    #[test]
    fn spotlight_sits_high_and_the_apps_view_in_the_middle() {
        let (x, y, size) = spotlight_place(spotlight::Mode::Search, screen(1920, 1080, 1.0));
        assert_eq!((x, y, size), (600, 173, spotlight::SEARCH_SIZE));
        let (x, y, size) = spotlight_place(spotlight::Mode::Apps, screen(1920, 1080, 1.0));
        assert_eq!((x, size), (490, spotlight::APPS_SIZE));
        assert!(y > 37 && y + 660 < 1080 - 98);
        // a small screen: the Apps view shrinks into the work area
        let (x, y, size) = spotlight_place(spotlight::Mode::Apps, screen(1024, 768, 1.0));
        assert_eq!((x, size.w, size.h), (42, 940.0, 609.0));
        assert!(y >= 37 && y as f32 + size.h <= 768.0 - 98.0);
    }

    #[test]
    fn the_sound_panel_stays_under_its_icon_and_on_screen() {
        assert_eq!(sound_place(1800, 40, 300.0, screen(1920, 1080, 1.0)).0, 1460);
        assert_eq!(sound_place(1919, 60, 300.0, screen(1920, 1080, 1.5)).0, 1920 - 510 - 4);
        assert_eq!(sound_place(100, 40, 300.0, screen(1920, 1080, 1.0)).0, 4);
    }

    #[test]
    fn the_notification_center_is_at_the_right_edge_between_bar_and_dock() {
        let monitor = screen(2560, 1440, 1.25);
        let (x, y, size) = center_place(monitor);
        assert_eq!((x, y), (2560 - 503, 54));
        assert_eq!(y + (size.h * monitor.scale).round() as i32, monitor.work.bottom - 25);
    }

    #[test]
    fn panels_use_the_secondary_work_area_even_above_the_origin() {
        let whole = RECT { left: -1280, top: -850, right: 0, bottom: 50 };
        let screen = Screen { whole, work: RECT { top: -795, ..whole }, scale: 1.5 };
        for (x, y, size) in [
            spotlight_place(spotlight::Mode::Search, screen),
            spotlight_place(spotlight::Mode::Apps, screen),
            center_place(screen),
            sound_place(-10, -780, 300.0, screen),
        ] {
            assert!(x >= whole.left && x + (size.w * screen.scale).round() as i32 <= whole.right);
            assert!(y >= screen.work.top && y + (size.h * screen.scale).round() as i32 <= screen.work.bottom);
        }
        let (_, y, size) = center_place(screen);
        assert_eq!(y + (size.h * screen.scale).round() as i32, whole.bottom - 30);
    }

    #[test]
    fn windows_names_months_and_days_in_each_language() {
        let english = names(Lang::English);
        assert_eq!((english.months[0].as_str(), english.weekdays[0].as_str()), ("January", "Monday"));
        let russian = names(Lang::Russian);
        assert_eq!(russian.months[11], "Декабрь");
        assert!(russian.weekdays_short.iter().all(|name| !name.is_empty()));
        // 1 December 2026, noon UTC
        assert_eq!(short_date(1_796_126_400, Lang::English), "Dec 1");
    }

    #[test]
    fn the_note_is_written_after_typing_pauses_and_when_leaving() {
        let file = std::env::temp_dir().join(format!("macify-note-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let notes = Notes::start(file.clone());
        notes.send(Some("one".into()));
        notes.send(Some("two".into()));
        std::thread::sleep(NOTE_PAUSE * 3);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        notes.send(Some("three".into()));
        drop(notes);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "three");
        std::fs::remove_file(file).unwrap();
    }

    /// Every panel's window is made, drawn and given what it shows, without ever appearing on the screen.
    #[test]
    fn every_panel_is_made_and_drawn_while_hidden() {
        settings::init_mirror(Settings::default());
        let children = Children::start(Box::new(|child| panic!("no child is asked for: {child:?}"))).unwrap();
        let ui = Ui::new(Driver::Warp).unwrap();
        let (sound_commands, _queue) = mpsc::channel();
        let notes = std::env::temp_dir().join(format!("macify-panel-note-{}.txt", std::process::id()));
        HOST.set(Some(Host { children, windows: HashMap::new(), icons: icon_worker(), sound_commands, notes: Arc::new(Notes::start(notes)) }));
        let spotlight = ensure(&ui, Panel::Spotlight).unwrap();
        assert_eq!(ensure(&ui, Panel::Spotlight), Some(spotlight), "made once");
        ui.message(spotlight, Box::new(spotlight::Message::Open(spotlight::Mode::Apps)));
        let sound = ensure(&ui, Panel::Sound).unwrap();
        ui.message(sound, Box::new(sound::Message::State(macify_audio::state())));
        let center = ensure(&ui, Panel::Center).unwrap();
        ui.message(center, Box::new(center::Message::Open { now: now(), names: Box::new(names(Lang::English)), note: String::new() }));
        let lab = ensure(&ui, Panel::Lab).unwrap();
        // the apps list and some icons arrive from the workers
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            ui.pump();
            ui.render(spotlight);
            thread::sleep(Duration::from_millis(50));
        }
        for id in [spotlight, sound, center, lab] {
            assert!(ui.render(id), "drawn");
            assert!(!ui.visible(id), "never shown");
        }
        let height = ui.size(sound).unwrap().h;
        assert!(height > 100.0 && height < 900.0 && (height - 420.0).abs() > 0.5, "the Sound panel took the height it needs: {height}");
        // hide the watchers before the thread ends
        for id in ui.windows() {
            ui.ask_close(id);
        }
        drop(ui);
        HOST.set(None);
    }

    #[test]
    fn only_panels_are_made_here() {
        assert!(Panels::makes(&Window::NotificationCenter) && Panels::makes(&Window::GlassLab));
        assert!(!Panels::makes(&Window::Finder { path: None }) && !Panels::makes(&Window::Settings { panel: None }));
    }
}
