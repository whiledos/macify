//! The compositor thread (PLAN.md 2.2): every native surface — dock, menu bar, popup menus,
//! Control Center, Genie overlay — lives on this one thread, with the frame loop that used to
//! be `main()` in vexar's Tahoe Dock. State stays in a `thread_local`, exactly as before.
//!
//! The Tauri side talks to it through [`spawn`] / [`Compositor::quit`] and the settings store
//! (a change is posted to this thread as a thread message).

mod displays;

use displays::{Display, DockEdge};
use std::{
    cell::RefCell,
    os::windows::process::CommandExt,
    panic::AssertUnwindSafe,
    process::Command,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Dwm::DwmFlush,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
            Power::SetSuspendState,
            Shutdown::LockWorkStation,
            Threading::{CREATE_NO_WINDOW, GetCurrentThreadId},
        },
        UI::{
            Shell::{ABN_FULLSCREENAPP, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHEmptyRecycleBinW, SHQueryUserNotificationState},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, Result, w},
};

use macify_core::{log, settings};
use macify_dock::{
    dock::{self, Dock},
    genie::{self, Genie},
    tile,
};
use macify_glass::{
    backing::{Following, GlassBacking},
    capture_mode,
    gfx::{self, Capture, Gfx},
    look, monitors::{self, Monitor},
};
use macify_switcher::{
    hook::{self, Hook, WM_SWITCHER},
    hud::{Hud, HudEntry},
    keys::Signal,
    model::{Effect, Entry, Mru, Switcher, cycle_index},
    picker::{PICKER_TIMER, Picker},
};
use macify_core::settings::{CornerAction, ModifierKey};
use macify_spaces::{
    corners::{Corner, HotCorners},
    geometry::{self as geo, Rect as SRect},
    mission::{Mission, MissionWindow, Outcome},
    preview::Preview,
    watch::{self, WM_MOVESIZE},
};
pub use macify_glass::{backing::Region, engine::Variant};
use macify_menubar::{bar::Bar, control::ControlCenter, popup::Popup};
use macify_winshell::{
    apps::{self, Win},
    msg::{CLASS, WM_APPBAR, WM_FRAME, WM_STATUS, WM_TRAY},
    shell::{self, Action, Menu, Reply, Taskbar},
    tray,
};

const WM_REBUILD: u32 = WM_APP + 4;
/// Posted to this thread by the settings store after every change.
const WM_SETTINGS_CHANGED: u32 = WM_APP + 20;
/// Posted when `set_glass_regions` has queued an update.
const WM_GLASS_REGIONS: u32 = WM_APP + 31;
/// Posted when a banner has been queued with `macify_notify::push`.
const WM_NOTE: u32 = WM_APP + 50;

/// Show a notification banner (from any thread). `app` is what the icon is taken from (a path or
/// `shell:AppsFolder\...`); empty means Macify itself.
pub fn notify(app: &str, title: &str, body: &str) {
    let (app, title, body) = (app.to_owned(), macify_notify::tidy(title, 80), macify_notify::tidy(body, 160));
    // the icon is found off the compositor thread (the shell can take a while), then the banner is queued
    let queue = move || {
        let icon = if app.is_empty() {
            std::env::current_exe().ok().and_then(|exe| apps::icon(&exe.to_string_lossy()))
        } else {
            apps::icon(&app)
        };
        macify_notify::push(macify_notify::Note { app, title, body, icon });
        let thread = COMPOSITOR_THREAD.load(Ordering::Acquire);
        if thread != 0 {
            let _ = unsafe { PostThreadMessageW(thread, WM_NOTE, WPARAM(0), LPARAM(0)) };
        }
    };
    if let Err(error) = thread::Builder::new().name("macify-note".into()).spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        queue();
    }) {
        log::error(format!("could not queue a notification: {error}"));
    }
}

/// Posted when `ask` has queued a question.
const WM_ASK: u32 = WM_APP + 51;

/// A question of Macify's own, shown as an alert: what to do with the button pressed (its index in `buttons`).
struct Question {
    title: String,
    message: String,
    /// (label, default) in the order shown; the last one is what Escape picks.
    buttons: Vec<(String, bool)>,
    answer: Answer,
}

/// What to do with the index of the button pressed in a question's alert.
type Answer = Box<dyn FnOnce(usize) + Send>;

static QUESTIONS: Mutex<Vec<Question>> = Mutex::new(Vec::new());

/// Ask the user something in a Macify alert (from any thread). `answer` runs on the compositor thread with the
/// index of the button pressed; keep it short (start a thread for slow work).
pub fn ask(title: &str, message: &str, buttons: &[(&str, bool)], answer: impl FnOnce(usize) + Send + 'static) {
    QUESTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(Question {
        title: title.to_owned(),
        message: message.to_owned(),
        buttons: buttons.iter().map(|(label, default)| ((*label).to_owned(), *default)).collect(),
        answer: Box::new(answer),
    });
    let thread = COMPOSITOR_THREAD.load(Ordering::Acquire);
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_ASK, WPARAM(0), LPARAM(0)) };
    }
}

struct RegionUpdate {
    target: isize,
    scale: f32,
    regions: Vec<Region>,
}

static REGION_UPDATES: Mutex<Vec<RegionUpdate>> = Mutex::new(Vec::new());

thread_local! {
    /// The keyboard hook, installed only while the switcher is switched on.
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

fn sync_hook(enabled: bool, backtick: bool) {
    HOOK.with_borrow_mut(|slot| {
        if enabled && slot.is_none() {
            match hook::install(unsafe { GetCurrentThreadId() }) {
                Ok(installed) => *slot = Some(installed),
                Err(error) => log::error(format!("could not install the keyboard hook: {error}")),
            }
        } else if !enabled && slot.is_some() {
            *slot = None; // dropping it removes the hook
        }
        hook::configure(enabled && slot.is_some(), backtick);
    });
}

static SETTINGS_OPENER: std::sync::OnceLock<Box<dyn Fn(&str) + Send + Sync>> = std::sync::OnceLock::new();

/// Register what "Dock Settings..." (and any other menu item that opens Settings) does; the app
/// opens its Settings window at the given panel. Called once at startup.
pub fn set_settings_opener(open: impl Fn(&str) + Send + Sync + 'static) {
    let _ = SETTINGS_OPENER.set(Box::new(open));
}
/// What Spotlight and the Apps view do: the app shows its Spotlight window in the given mode
/// (`search` or `apps`).
static SPOTLIGHT_OPENER: std::sync::OnceLock<Box<dyn Fn(&str) + Send + Sync>> = std::sync::OnceLock::new();

pub fn set_spotlight_opener(open: impl Fn(&str) + Send + Sync + 'static) {
    let _ = SPOTLIGHT_OPENER.set(Box::new(open));
}

/// What the clock does: the app shows (or hides) its Notification Center window.
static CENTER_OPENER: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

pub fn set_center_opener(open: impl Fn() + Send + Sync + 'static) {
    let _ = CENTER_OPENER.set(Box::new(open));
}

/// What the Volume icon does: the app shows (or hides) its Sound panel, with its top right corner at the point.
static SOUND_OPENER: std::sync::OnceLock<Box<dyn Fn(i32, i32) + Send + Sync>> = std::sync::OnceLock::new();

pub fn set_sound_opener(open: impl Fn(i32, i32) + Send + Sync + 'static) {
    let _ = SOUND_OPENER.set(Box::new(open));
}

static FINDER_OPENER: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Register what the dock's Finder icon does: the app opens (or raises) its Finder window.
pub fn set_finder_opener(open: impl Fn() + Send + Sync + 'static) {
    let _ = FINDER_OPENER.set(Box::new(open));
}

static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static FULLSCREEN_LISTENER: std::sync::OnceLock<Box<dyn Fn(bool) + Send + Sync>> = std::sync::OnceLock::new();

/// Whether a fullscreen program (a game, a video, a presentation) is in front: the dock and the menu bar are
/// away then, and global shortcuts should leave the keys to that program.
pub fn fullscreen_in_front() -> bool {
    FULLSCREEN.load(Ordering::Relaxed)
}

/// Be told when a fullscreen program comes to the front or goes (Spotlight lets go of its shortcut then).
pub fn on_fullscreen(listener: impl Fn(bool) + Send + Sync + 'static) {
    let _ = FULLSCREEN_LISTENER.set(Box::new(listener));
}

fn announce_fullscreen(fullscreen: bool) {
    if FULLSCREEN.swap(fullscreen, Ordering::Relaxed) != fullscreen
        && let Some(listener) = FULLSCREEN_LISTENER.get()
    {
        listener(fullscreen);
    }
}

/// The compositor thread, for messages from other threads. 0 while it is not running.
static COMPOSITOR_THREAD: AtomicU32 = AtomicU32::new(0);

/// Glass Regions: draw native glass under the see-through window `target` (a raw `HWND`) in the given
/// shapes. An empty list takes the glass away. Callable from any thread; the work happens on the
/// compositor thread, which keeps the glass glued to the window.
pub fn set_glass_regions(target: isize, scale: f32, regions: Vec<Region>) {
    REGION_UPDATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(RegionUpdate { target, scale, regions });
    let thread = COMPOSITOR_THREAD.load(Ordering::Acquire);
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_GLASS_REGIONS, WPARAM(0), LPARAM(0)) };
    }
}
const HSHELL_FLASH: u32 = HSHELL_REDRAW | HSHELL_HIGHBIT;
struct App {
    popup: Option<Popup>,
    control: Option<ControlCenter>,
    capture: Option<Capture>,
    genie: Genie,
    dock: Dock,
    displays: Vec<Display>,
    menu_display: usize,
    dock_edge: DockEdge,
    rebuild_at: Option<Instant>,
    /// Glass under other windows (declared before `gfx`: they are dropped first).
    backings: Vec<GlassBacking>,
    backing_timer: usize,
    /// App Switcher: its logic, the recency order, the HUD while it is up, and the Alt+` cycle.
    switcher: Switcher,
    mru: Mru,
    hud: Option<Hud>,
    /// The Dock's window picker over an icon, and since when the pointer has been away from it and the icon.
    picker: Option<Picker>,
    picker_away: Option<Instant>,
    /// Notification banners, newest last.
    banners: Vec<macify_notify::banner::Banner>,
    /// The volume overlay and the last volume seen (to tell a real change from other status news).
    volume_hud: Option<macify_notify::volume::VolumeHud>,
    /// Windows message boxes replaced by Macify's alerts, the ones already handled, and when we last looked.
    dialogs: Vec<macify_notify::dialog::Alert>,
    dialog_seen: Vec<isize>,
    dialog_scan: Instant,
    /// Alerts of Macify's own that wait for an answer: the alert's window and the shutdown arguments.
    pending_power: Vec<(isize, Vec<String>)>,
    /// Questions asked with `ask` that wait for an answer: the alert's window and what to do with it.
    pending_questions: Vec<(isize, Answer)>,
    /// Last check of per-display fullscreen windows and work areas.
    fullscreen_check: Instant,
    /// Maximized windows fitted again because they reached under a strip: (window, what was tried last, when).
    refitted: Vec<(isize, Fix, Instant)>,
    last_volume: Option<(f32, bool)>,
    switcher_timer: usize,
    cycle: Option<(Vec<isize>, usize)>,
    clock: Instant,
    /// Mission Control while it is open; tiling while a window is being dragged; hot corners.
    missions: Vec<Mission>,
    tile_window: Option<HWND>,
    tile_zone: Option<SRect>,
    tile_preview: Option<Preview>,
    tile_timer: usize,
    corners: HotCorners,
    corner_timer: usize,
    gfx: Gfx,
    wins: Vec<Win>,
    shellhook: u32,
    restarted: u32,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

impl Drop for App {
    fn drop(&mut self) {
        for timer in [&mut self.corner_timer, &mut self.backing_timer, &mut self.switcher_timer, &mut self.tile_timer] {
            Self::sync_timer(true, timer);
        }
        for display in &mut self.displays {
            let screen = display.monitor.rect;
            if display.covered {
                shell::pause_keeping_on(screen, false);
            }
            let area = display.monitor.work;
            let bottom = if self.dock.screen() == screen { self.dock.reserved() } else { 0 };
            let freed = RECT {
                top: (area.top - shell::taken_top_on(screen)).max(screen.top),
                bottom: (area.bottom + bottom).min(screen.bottom),
                ..area
            };
            if area != freed && shell::work_area_on(screen).is_some() { Self::fit(&self.wins, area, freed); }
        }
    }
}

impl App {
    fn new(previous_dock: Option<Monitor>) -> Result<Self> {
        let monitors = monitors::list();
        let Some(&primary) = monitors.first().filter(|m| m.primary) else {
            return Err(Error::new(windows::Win32::Foundation::E_FAIL, "No display available"));
        };
        let gfx = Gfx::new()?;
        let home = previous_dock.and_then(|old| monitors.iter().find(|m| m.handle == old.handle)
            .or_else(|| monitors.iter().find(|m| m.rect == old.rect))).copied().unwrap_or(primary);
        let dock = Dock::on_monitor(&gfx, home)?;
        let displays = monitors.iter().map(|&monitor| {
            let bar = Bar::on_monitor(&gfx, monitor)?;
            Ok(Display { monitor, bar, covered: false, placed: false })
        }).collect::<Result<Vec<_>>>()?;
        let mut app = Self {
            popup: None,
            control: None,
            capture: None,
            genie: Genie::new(&gfx)?,
            dock,
            displays,
            menu_display: 0,
            dock_edge: DockEdge::default(),
            rebuild_at: None,
            backings: Vec::new(),
            backing_timer: 0,
            switcher: Switcher::new(settings::get().switcher.hud_delay_ms as u64),
            mru: Mru::default(),
            hud: None,
            picker: None,
            picker_away: None,
            banners: Vec::new(),
            volume_hud: None,
            dialogs: Vec::new(),
            dialog_seen: Vec::new(),
            dialog_scan: Instant::now(),
            pending_power: Vec::new(),
            pending_questions: Vec::new(),
            fullscreen_check: Instant::now(),
            refitted: Vec::new(),
            last_volume: None,
            switcher_timer: 0,
            cycle: None,
            clock: Instant::now(),
            missions: Vec::new(),
            tile_window: None,
            tile_zone: None,
            tile_preview: None,
            tile_timer: 0,
            corners: HotCorners::new(6, 200),
            corner_timer: 0,
            gfx,
            wins: Vec::new(),
            shellhook: unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) },
            restarted: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        app.sync_corner_timer();
        app.refresh()?;
        if app.displays[0].bar.target_window().is_invalid() {
            app.refresh_bars()?;
        }
        app.update_screens(true)?;
        Ok(app)
    }

    fn refresh(&mut self) -> Result<()> {
        self.wins = apps::windows();
        self.dock.sync(&self.wins)?;
        let front = unsafe { GetForegroundWindow() };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(front, Some(&mut owner)) };
        if (!apps::is_macify_process(owner) || self.wins.iter().any(|win| win.hwnd == front))
            && let Some(app) = apps::app_of(front)
        {
            let name = self.dock.name(&app).map_or_else(|| apps::name(&app), String::from);
            self.mru.touch_app(&apps::key(&app));
            self.mru.touch_window(front.0 as isize);
            let active = monitors::for_window(front);
            for display in &mut self.displays {
                if self.popup.is_none() && self.control.is_none() && let Some(active) = active {
                    display.bar.set_active(&self.gfx, active.handle == display.monitor.handle)?;
                }
                display.bar.focus(&self.gfx, front, app.clone(), name.clone())?;
            }
            if !apps::is_macify_process(owner) && self.wins.iter().any(|win| win.hwnd == front) {
                keep_below_bar(front);
            }
        }
        for win in &self.wins {
            self.genie.note(win.hwnd);
        }
        self.refit();
        Ok(())
    }

    fn refit(&mut self) {
        for display in &mut self.displays {
            let m = &mut display.monitor;
            if !display.covered && let Some(area) = shell::work_area_on(m.rect) && area != m.work {
                Self::fit(&self.wins, m.work, area);
                m.work = area;
            }
        }
    }

    fn fit(wins: &[Win], previous: RECT, area: RECT) {
        for win in wins {
            unsafe {
                let mut frame = RECT::default();
                let style = WINDOW_STYLE(GetWindowLongW(win.hwnd, GWL_STYLE) as u32);
                if GetWindowRect(win.hwnd, &mut frame).is_ok()
                    && frame == previous
                    && !IsZoomed(win.hwnd).as_bool()
                    && style.contains(WS_SYSMENU)
                    && shell::class(win.hwnd).starts_with("Qt")
                {
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                    let _ = SetWindowPos(win.hwnd, None, area.left, area.top, area.right - area.left, area.bottom - area.top, flags);
                }
            }
        }
    }

    fn open(&mut self, menu: Menu, target: Option<HWND>) -> Result<()> {
        let replaced = self.popup.take();
        let replaced_control = self.control.take();
        let front = target.filter(|hwnd| !hwnd.is_invalid()).unwrap_or_else(|| {
            replaced.as_ref().filter(|popup| !popup.is_closing())
                .map(|popup| popup.front)
                .or_else(|| replaced_control.as_ref().map(|control| control.front))
                .unwrap_or_else(|| unsafe { GetForegroundWindow() })
        });
        let mut popup = Popup::new(&self.gfx, menu, front)?;
        popup.set_reduced_motion(settings::dock().reduced_motion);
        self.popup = Some(popup);
        Ok(())
    }

    fn toggle_control(&mut self, sound: bool) -> Result<()> {
        // the Volume icon (and Control Center's output button) open the app's Sound panel: devices and app levels
        if sound && let Some(open) = SOUND_OPENER.get() {
            let at = self.displays[self.menu_display].bar.anchor(true);
            self.close(false)?;
            open(at.x, at.y);
            return Ok(());
        }
        if self.control.as_ref().is_some_and(|control| !control.is_closing() && control.sound == sound) {
            return self.close(true);
        }
        let bar = &mut self.displays[self.menu_display].bar;
        let front = bar.target_window();
        self.popup.take();
        self.control.take();
        let mut control = ControlCenter::new(&self.gfx, bar.anchor(sound), front, bar.volume_endpoint(), sound)?;
        control.set_reduced_motion(settings::dock().reduced_motion);
        self.control = Some(control);
        bar.opened(&self.gfx, sound)
    }

    fn close(&mut self, restore: bool) -> Result<()> {
        if let Some(popup) = self.popup.as_mut()
            && !popup.is_closing() {
                if restore {
                    let _ = unsafe { SetForegroundWindow(popup.front) };
                }
                popup.dismiss(settings::dock().reduced_motion);
            }
        if let Some(control) = self.control.as_mut()
            && !control.is_closing() {
                if restore {
                    let _ = unsafe { SetForegroundWindow(control.front) };
                }
                control.dismiss(settings::dock().reduced_motion);
            }
        self.displays[self.menu_display].bar.closed(&self.gfx)
    }

    fn refresh_bars(&mut self) -> Result<()> {
        for display in &mut self.displays {
            display.bar.refresh(&self.gfx)?;
        }
        Ok(())
    }

    /// Redraw every glass surface (the look changed: appearance, slider, accessibility).
    fn restyle(&mut self) {
        self.dock.invalidate();
        if let Some(popup) = &mut self.popup {
            popup.invalidate();
        }
        if let Some(control) = &mut self.control {
            control.invalidate();
        }
        for backing in &mut self.backings {
            backing.invalidate();
        }
        if let Some(hud) = &mut self.hud {
            hud.invalidate();
        }
        if let Some(picker) = &mut self.picker {
            picker.invalidate();
        }
        for banner in &mut self.banners {
            banner.invalidate();
        }
        if let Some(volume) = &mut self.volume_hud {
            volume.invalidate();
        }
        for alert in &mut self.dialogs {
            alert.invalidate();
        }
        if let Some(preview) = &mut self.tile_preview {
            preview.invalidate();
        }
    }

    /// Take the queued `set_glass_regions` updates.
    fn apply_regions(&mut self) {
        let updates = std::mem::take(&mut *REGION_UPDATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        for update in updates {
            let target = HWND(update.target as _);
            if !unsafe { IsWindow(Some(target)) }.as_bool() { continue; }
            let existing = self.backings.iter().position(|backing| backing.target() == target);
            if update.regions.is_empty() {
                if let Some(index) = existing {
                    self.backings.remove(index);
                }
                continue;
            }
            let index = match existing {
                Some(index) => index,
                None => match GlassBacking::new(&self.gfx, target) {
                    Ok(backing) => {
                        self.backings.push(backing);
                        self.backings.len() - 1
                    }
                    Err(error) => {
                        log::error(format!("could not put glass under window {:#x}: {error}", update.target));
                        continue;
                    }
                },
            };
            self.backings[index].set_regions(update.regions, update.scale);
        }
        self.sync_backing_timer();
    }

    /// Backings and banners follow their windows and animate on a timer that exists only while there are any.
    fn sync_backing_timer(&mut self) {
        Self::sync_timer(self.backings.is_empty() && self.banners.is_empty() && self.volume_hud.is_none() && self.dialogs.is_empty(), &mut self.backing_timer);
    }

    /// The volume changed somewhere (keys, another app): show the overlay, unless the control panel is
    /// open (its own slider shows it) or the Dynamic Island is on (it shows the volume itself; both at once
    /// were two indicators, one under the other).
    fn volume_changed(&mut self) {
        if settings::island().enabled || fullscreen_in_front() {
            self.volume_hud = None;
            return;
        }
        let Some(endpoint) = self.displays[0].bar.volume_endpoint() else { return };
        let read = unsafe { endpoint.GetMasterVolumeLevelScalar().and_then(|level| endpoint.GetMute().map(|muted| (level, muted.as_bool()))) };
        let Ok((level, muted)) = read else { return };
        let before = self.last_volume.replace((level, muted));
        if before.is_none_or(|(old, was)| (old - level).abs() < 0.001 && was == muted) || self.control.is_some() {
            return;
        }
        match &mut self.volume_hud {
            Some(hud) => hud.update(level, muted),
            None => match macify_notify::volume::VolumeHud::new(&self.gfx, before.map_or(level, |(old, _)| old), muted) {
                Ok(mut hud) => {
                    hud.update(level, muted);
                    self.volume_hud = Some(hud);
                }
                Err(error) => log::error(format!("could not show the volume overlay: {error}")),
            },
        }
        self.sync_backing_timer();
    }

    /// Show what `notify` queued: new banners stack under the menu bar, at most four at a time.
    fn take_notes(&mut self) {
        use macify_notify::banner::Banner;
        let active = monitors::active();
        let screen = self.displays.iter().find(|d| !d.covered && d.monitor.handle == active.handle)
            .or_else(|| self.displays.iter().find(|d| !d.covered)).map(|d| d.monitor);
        let Some(m) = screen else {
            // a fullscreen program covers every display: ring now, show the banner once it is gone
            if macify_notify::hold() {
                macify_notify::sound::play(macify_notify::sound::Sound::Ding);
            }
            return;
        };
        let held = macify_notify::take_held().into_iter().map(|note| (note, false));
        for (note, ring) in held.chain(macify_notify::drain().into_iter().map(|note| (note, true))) {
            let visible = |b: &&Banner| b.screen == m.rect && !b.leaving();
            if self.banners.iter().filter(visible).count() >= 4
                && let Some(oldest) = self.banners.iter_mut().find(|b| b.screen == m.rect && !b.leaving())
            {
                oldest.dismiss();
            }
            let top = m.rect.top as f32 + 44.0 * m.scale() + self.banners.iter().filter(visible).map(Banner::slot).sum::<f32>();
            match Banner::new(&self.gfx, &note, note.icon.as_ref(), top, m) {
                Ok(banner) => {
                    if ring {
                        macify_notify::sound::play(macify_notify::sound::Sound::Ding);
                    }
                    self.banners.push(banner)
                }
                Err(error) => log::error(format!("could not show a notification: {error}")),
            }
        }
        self.sync_backing_timer();
    }

    /// Show what `ask` queued, each as an alert of Macify's own.
    fn take_questions(&mut self) {
        use macify_notify::dialog::{Alert, Button, Found};
        let questions = std::mem::take(&mut *QUESTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        for question in questions {
            // the first button that is not the default one is what Escape picks (it gets Cancel's id)
            let cancel = question.buttons.iter().position(|(_, default)| !default);
            let found = Found {
                hwnd: HWND::default(),
                title: question.title,
                message: question.message,
                buttons: question
                    .buttons
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, default))| Button { hwnd: HWND::default(), id: if Some(index) == cancel { 2 } else { 100 + index as i32 }, label, default })
                    .collect(),
                app: std::env::current_exe().ok().map(|exe| exe.to_string_lossy().into_owned()),
            };
            match Alert::new(&self.gfx, found) {
                Ok(alert) => {
                    self.pending_questions.push((alert.hwnd.0 as isize, question.answer));
                    self.dialogs.push(alert);
                }
                Err(error) => log::error(format!("could not show a question: {error}")),
            }
        }
        self.sync_backing_timer();
    }

    /// (A function of the two fields, so it can run while `self.capture` is borrowed.)
    fn sync_timer(no_backings: bool, timer: &mut usize) {
        Self::sync_timer_ms(no_backings, timer, 16);
    }

    fn sync_timer_ms(none: bool, timer: &mut usize, ms: u32) {
        if none && *timer != 0 {
            let _ = unsafe { KillTimer(None, *timer) };
            *timer = 0;
        } else if !none && *timer == 0 {
            *timer = unsafe { SetTimer(None, 0, ms, None) };
        }
    }

    /// The pointer is polled for hot corners only while one is set.
    fn sync_corner_timer(&mut self) {
        Self::sync_timer_ms(self.displays.len() == 1 && !settings::get().hot_corners.any(), &mut self.corner_timer, 60);
    }

    fn apply_settings(&mut self) -> Result<()> {
        self.restyle();
        let preferences = settings::dock();
        self.dock.apply_settings(preferences)?;
        self.genie.sync_system_animation();
        // the Finder icon may now gather File Explorer's windows (or give them back)
        self.dock.sync(&self.wins)?;
        self.dock.ensure_recents(&self.gfx)?;
        self.refresh_bars()?; // the clock format may have changed
        self.sync_corner_timer();
        let switcher = settings::get().switcher;
        self.switcher.set_delay(switcher.hud_delay_ms as u64);
        sync_hook(switcher.enabled, switcher.alt_backtick);
        if let Some(popup) = self.popup.as_mut() {
            popup.set_reduced_motion(preferences.reduced_motion);
        }
        if let Some(control) = self.control.as_mut() {
            control.set_reduced_motion(preferences.reduced_motion);
        }
        Ok(())
    }

    // ---- Mission Control, Hot Corners, tiling ---------------------------------------------------

    /// Open Mission Control (every window), or App Exposé (one app); the same call closes it.
    fn open_mission(&mut self, app: Option<&str>) {
        if !self.missions.is_empty() {
            self.missions.clear();
            return;
        }
        let ids: Vec<isize> = self
            .wins
            .iter()
            .filter(|win| app.is_none_or(|id| apps::key(&win.app) == id))
            .filter(|win| !unsafe { IsIconic(win.hwnd) }.as_bool())
            .map(|win| win.hwnd.0 as isize)
            .collect();
        let mut groups: Vec<Vec<MissionWindow>> = self.displays.iter().map(|_| Vec::new()).collect();
        for window in self.mru.order_windows(&ids) {
            let hwnd = HWND(window as _);
            if let Some(m) = monitors::for_window(hwnd)
                && let Some(index) = self.displays.iter().position(|d| d.monitor.handle == m.handle && !d.covered)
            {
                groups[index].push(MissionWindow { window, title: apps::title(hwnd) });
            }
        }
        for (display, windows) in self.displays.iter().zip(groups) {
            if windows.is_empty() { continue; }
            match Mission::on_monitor(windows, display.monitor) {
                Ok(mission) => self.missions.push(mission),
                Err(error) => log::error(format!("could not open Mission Control: {error}")),
            }
        }
    }

    fn modifier_held(modifier: ModifierKey) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT};
        let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
        match modifier {
            ModifierKey::None => true,
            ModifierKey::Alt => down(VK_MENU),
            ModifierKey::Ctrl => down(VK_CONTROL),
            ModifierKey::Shift => down(VK_SHIFT),
            ModifierKey::Win => down(VK_LWIN),
        }
    }

    fn corners_tick(&mut self, at: POINT, monitor: Monitor) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_D, VK_LWIN, VK_N};
        let prefs = settings::get().hot_corners;
        if !prefs.any() {
            return;
        }
        self.corners.dwell_ms = prefs.dwell_ms as u64;
        let r = monitor.rect;
        let screen = SRect::new(r.left, r.top, r.right, r.bottom);
        let now = self.clock.elapsed().as_millis() as u64;
        let Some(corner) = self.corners.update((at.x, at.y), screen, now, Self::modifier_held(prefs.modifier)) else { return };
        let action = match corner {
            Corner::TopLeft => prefs.top_left,
            Corner::TopRight => prefs.top_right,
            Corner::BottomLeft => prefs.bottom_left,
            Corner::BottomRight => prefs.bottom_right,
        };
        match action {
            CornerAction::None => {}
            CornerAction::MissionControl => self.open_mission(None),
            CornerAction::ShowDesktop => shell::press(&[VK_LWIN, VK_D]),
            CornerAction::NotificationCenter => match CENTER_OPENER.get() {
                Some(open) => open(),
                None => shell::press(&[VK_LWIN, VK_N]),
            },
            CornerAction::StartMenu => shell::press(&[VK_LWIN]),
        }
    }

    fn tileable(window: HWND) -> bool {
        unsafe {
            if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
                return false;
            }
            let mut owner = 0;
            GetWindowThreadProcessId(window, Some(&mut owner));
            if apps::is_macify_process(owner) {
                return false;
            }
            let style = WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32);
            let extended = WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32);
            style.contains(WS_THICKFRAME) && !extended.contains(WS_EX_TOOLWINDOW)
        }
    }

    /// A window drag started or ended (the WinEvent hook).
    fn tile_event(&mut self, start: bool, window: HWND) {
        if start {
            if settings::get().tiling.enabled && Self::tileable(window) {
                self.tile_window = Some(window);
                self.tile_zone = None;
                Self::sync_timer(false, &mut self.tile_timer);
            }
        } else if self.tile_window == Some(window) {
            self.tile_tick();
            if let Some(target) = self.tile_zone {
                self.apply_tile(window, target);
            }
            self.tile_window = None;
            self.tile_zone = None;
            self.tile_preview = None;
            Self::sync_timer(true, &mut self.tile_timer);
        }
    }

    /// While a window is dragged: which zone the pointer selects, and the glass preview of it.
    fn tile_tick(&mut self) {
        let prefs = settings::get().tiling;
        let mut at = windows::Win32::Foundation::POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_err() {
            return;
        }
        let monitor = monitors::at(at);
        let rect = |r: RECT| SRect::new(r.left, r.top, r.right, r.bottom);
        let dpi = monitor.scale();
        let allowed = !prefs.require_alt || Self::modifier_held(ModifierKey::Alt);
        let zone = if allowed { geo::zone_at((at.x, at.y), rect(monitor.rect), 6, (100.0 * dpi) as i32) } else { None };
        let target = zone.map(|z| geo::zone_rect(z, rect(monitor.work), prefs.padding as i32));
        if target != self.tile_zone {
            self.tile_zone = target;
            self.tile_preview = target.and_then(|rect| {
                Preview::new(&self.gfx, rect, dpi).map_err(|error| log::error(format!("tile preview: {error}"))).ok()
            });
        }
    }

    fn apply_tile(&mut self, window: HWND, target: SRect) {
        use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
        unsafe {
            if IsZoomed(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let (mut outer, mut visible) = (RECT::default(), RECT::default());
            let _ = GetWindowRect(window, &mut outer);
            let seen = DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut visible as *mut _ as _, size_of::<RECT>() as u32).is_ok();
            let rect = |r: RECT| SRect::new(r.left, r.top, r.right, r.bottom);
            let fitted = if seen { geo::compensate_frame(target, rect(outer), rect(visible)) } else { target };
            let _ = SetWindowPos(window, None, fitted.left, fitted.top, fitted.width(), fitted.height(), SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    // ---- App Switcher --------------------------------------------------------------------------

    fn windows_of(&self, id: &str) -> Vec<HWND> {
        let all: Vec<isize> = self.wins.iter().filter(|win| apps::key(&win.app) == id).map(|win| win.hwnd.0 as isize).collect();
        self.mru.order_windows(&all).into_iter().map(|window| HWND(window as _)).collect()
    }

    /// The apps with windows, most recently used first.
    fn switcher_entries(&mut self) -> Vec<Entry> {
        // The app in front is the most recent even if its shell event has not arrived yet.
        let front = unsafe { GetForegroundWindow() };
        if let Some(app) = apps::app_of(front) {
            self.mru.touch_app(&apps::key(&app));
            self.mru.touch_window(front.0 as isize);
        }
        let mut list: Vec<Entry> = Vec::new();
        for win in &self.wins {
            let id = apps::key(&win.app);
            match list.iter_mut().find(|entry| entry.id == id) {
                Some(entry) => entry.windows.push(win.hwnd.0 as isize),
                None => list.push(Entry {
                    name: self.dock.name(&win.app).map_or_else(|| apps::name(&win.app), String::from),
                    id,
                    windows: vec![win.hwnd.0 as isize],
                }),
            }
        }
        self.mru.sort(&mut list);
        list
    }

    fn switcher_signal(&mut self, signal: Signal) -> Result<()> {
        let now = self.clock.elapsed().as_millis() as u64;
        let effects = match signal {
            Signal::Start { backwards } => {
                self.cycle = None;
                let list = self.switcher_entries();
                self.switcher.start(list, backwards, now)
            }
            Signal::Step(delta) => self.switcher.step(delta),
            Signal::Quit => self.switcher.quit_selected(),
            Signal::Hide => self.switcher.hide_selected(),
            Signal::Cancel => self.switcher.cancel(),
            Signal::Window(delta) if settings::get().switcher.show_windows => self.switcher.step_window(delta),
            Signal::Window(_) => Vec::new(),
            Signal::Release => {
                self.cycle = None;
                self.switcher.release()
            }
            Signal::Backtick { backwards } => {
                self.cycle_windows(backwards)?;
                Vec::new()
            }
        };
        self.switcher_effects(effects)
    }

    fn switcher_effects(&mut self, effects: Vec<Effect>) -> Result<()> {
        for effect in effects {
            match effect {
                Effect::Show => self.show_hud(),
                Effect::Redraw => self.update_hud(),
                Effect::Hide => self.hud = None,
                Effect::Activate(id) => self.activate_app(&id)?,
                Effect::ActivateWindow(window) => self.run(Action::Activate(HWND(window as _)))?,
                Effect::Quit(id) => {
                    let windows = self.windows_of(&id);
                    self.run(Action::Close(windows))?;
                }
                Effect::HideApp(id) => {
                    let windows = self.windows_of(&id);
                    self.run(Action::Minimize(windows))?;
                }
            }
        }
        Self::sync_timer(!self.switcher.needs_timer(), &mut self.switcher_timer);
        Ok(())
    }

    fn hud_entries(&self) -> Vec<HudEntry> {
        self.switcher
            .list()
            .iter()
            .map(|entry| HudEntry { icon: self.dock.icon(&entry.id), name: entry.name.clone(), windows: entry.windows.clone() })
            .collect()
    }

    fn show_hud(&mut self) {
        let preferences = settings::get();
        match Hud::new(
            &self.gfx,
            self.hud_entries(),
            self.switcher.selected(),
            preferences.switcher.icon_size,
            tile::BLEED,
            preferences.dock.reduced_motion,
            preferences.switcher.show_windows,
            Duration::from_millis(preferences.switcher.windows_delay_ms as u64),
        ) {
            Ok(mut hud) => {
                hud.set_window(self.switcher.window());
                self.hud = Some(hud)
            }
            // The switcher still works without its HUD: a failed panel must not take the shell down.
            Err(error) => log::error(format!("could not show the App Switcher: {error}")),
        }
    }

    fn update_hud(&mut self) {
        match &mut self.hud {
            Some(hud) if hud.count() == self.switcher.list().len() => {
                hud.set_selected(self.switcher.selected());
                hud.set_window(self.switcher.window());
            }
            Some(_) => self.show_hud(), // an app left the list: a new panel size
            None => {}
        }
    }

    fn activate_app(&mut self, id: &str) -> Result<()> {
        let windows = self.windows_of(id);
        let Some(&first) = windows.first() else { return Ok(()) };
        if settings::get().switcher.all_windows_forward {
            // Back to front, so the order the app had is kept; the last used window then takes focus.
            for window in windows[1..].iter().rev() {
                unsafe {
                    if !IsIconic(*window).as_bool() {
                        let _ = SetWindowPos(*window, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
            }
        }
        self.run(Action::Activate(first))
    }

    /// Alt+`: the next window of the app in front. The list is fixed for one Alt hold, so
    /// repeated presses go round all of them instead of toggling between two.
    fn cycle_windows(&mut self, backwards: bool) -> Result<()> {
        if self.cycle.is_none() {
            let front = unsafe { GetForegroundWindow() };
            let Some(app) = apps::app_of(front) else { return Ok(()) };
            let mut windows: Vec<isize> = self.windows_of(&apps::key(&app)).iter().map(|window| window.0 as isize).collect();
            if let Some(at) = windows.iter().position(|window| *window == front.0 as isize) {
                windows.rotate_left(at); // start from the window in front
            }
            if windows.len() < 2 {
                return Ok(());
            }
            self.cycle = Some((windows, 0));
        }
        let Some((list, index)) = self.cycle.as_mut() else { return Ok(()) };
        *index = cycle_index(list.len(), *index, backwards);
        let window = HWND(list[*index] as _);
        self.run(Action::Activate(window))
    }

    // ---- Dock window picker ----------------------------------------------------------------------

    /// Show the windows of the icon the pointer rests on, in a frame over it (the last used window first).
    fn open_picker(&mut self, peek: dock::Peek) {
        if self.picker.as_ref().is_some_and(|picker| !picker.is_closing() && picker.app == peek.id) {
            return;
        }
        self.picker = None;
        let windows = self.mru.order_windows(&peek.windows);
        match Picker::new(&self.gfx, peek.id, &windows, peek.anchor, peek.icon, tile::BLEED, settings::dock().reduced_motion) {
            Ok(picker) => {
                self.picker = Some(picker);
                self.picker_away = None;
                self.dock.hold(true);
            }
            Err(error) => {
                self.dock.hold(false);
                log::error(format!("could not show the window picker: {error}"));
            }
        }
    }

    fn close_picker(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.dismiss();
        }
        self.picker_away = None;
        self.dock.hold(false);
    }

    /// The picker's timer: it stays while the pointer is on it or on its icon, moves at once to another icon with
    /// several windows, and closes a moment after the pointer went anywhere else.
    fn picker_poll(&mut self) {
        let Some(picker) = &self.picker else { return };
        if picker.is_closing() {
            return;
        }
        let mut at = windows::Win32::Foundation::POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_err() {
            return;
        }
        let app = picker.app.clone();
        if picker.contains(at) || self.dock.hovered() == Some(app.as_str()) {
            self.picker_away = None;
            return;
        }
        if let Some(peek) = self.dock.peek_target() {
            self.open_picker(peek);
            return;
        }
        let since = *self.picker_away.get_or_insert_with(Instant::now);
        if since.elapsed() >= Duration::from_millis(300) {
            self.close_picker();
        }
    }

    /// Keep other programs' windows clear of the bar and the dock once the work area has both strips:
    /// at start every window whose title bar is under the bar comes down once, and every maximized window that
    /// reaches under a strip (it was maximized while the strips were missing, e.g. before Macify started) is
    /// fitted to the work area again — not only the one in front.
    fn keep_windows_clear(&mut self) {
        // Skip displays where Explorer is still changing the work area.
        let ready: Vec<_> = self.displays.iter_mut()
            .filter(|d| !d.covered && shell::strips_settled_on(d.monitor.rect))
            .map(|d| (d.monitor.rect, std::mem::replace(&mut d.placed, true)))
            .collect();
        if ready.is_empty() { return; }
        let mut seen = Vec::new();
        for win in &self.wins {
            let Some(m) = monitors::for_window(win.hwnd) else { continue };
            let Some(&(_, placed)) = ready.iter().find(|(r, _)| *r == m.rect) else { continue };
            if !placed { keep_below_bar(win.hwnd); }
            let key = win.hwnd.0 as isize;
            let known = self.refitted.iter().position(|(window, _, _)| *window == key);
            if !reaches_under_strip(win.hwnd, m) {
                // fitted (or never needed it): the next loss of a strip starts afresh
                if let Some(index) = known {
                    self.refitted.remove(index);
                }
                continue;
            }
            seen.push(key);
            let fix = next_fix(known.map(|index| (self.refitted[index].1, self.refitted[index].2.elapsed())));
            match fix {
                Fix::Move => move_maximized(win.hwnd, m.work),
                Fix::Remaximize => remaximize(win.hwnd),
                Fix::Wait => continue,
            }
            match known {
                Some(index) => self.refitted[index] = (key, fix, Instant::now()),
                None => self.refitted.push((key, fix, Instant::now())),
            }
        }
        self.refitted.retain(|(window, _, _)| seen.contains(window));
    }

    fn tick(&mut self, dt: f32) -> Result<bool> {
        if self.rebuild_at.is_some_and(|when| Instant::now() >= when) {
            self.rebuild_at = None;
            unsafe { PostMessageW(None, WM_REBUILD, WPARAM(0), LPARAM(0))? };
            return Ok(false);
        }
        self.pointer_tick()?;
        if self.tile_window.is_some() {
            self.tile_tick();
        }
        if self.switcher.needs_timer() {
            let effects = self.switcher.poll(self.clock.elapsed().as_millis() as u64);
            if !effects.is_empty() {
                self.switcher_effects(effects)?;
            }
        }
        let resume = capture_mode::take_resume_request();
        if resume || self.fullscreen_check.elapsed().as_millis() >= 500 {
            self.fullscreen_check = Instant::now();
            self.update_screens(resume)?;
            self.refit();
            shell::check_work_area();
            self.keep_windows_clear();
        }
        let dock_covered = self.dock_covered();
        let flying = self.genie.tick(&self.gfx)?;
        // a screenshot-mode hide that got no frame must not leave Macify hidden from the screenshot
        capture_mode::settle_clean();
        // the capture's health in the log, at most every 10 s, only when the glass is starved: frames arrive but
        // none is taken (a stuck screenshot mode once did that), or glass was drawn without any frame
        thread_local! { static REPORTED: std::cell::Cell<(Option<Instant>, (u64, u64, u64))> = const { std::cell::Cell::new((None, (0, 0, 0))) }; }
        REPORTED.with(|cell| {
            let (when, last) = cell.get();
            if when.is_none_or(|when| when.elapsed() > Duration::from_secs(10)) {
                let now = gfx::capture_stats();
                let starved = (now.0 > last.0 && now.1 == last.1) || now.2 > last.2;
                if starved && self.capture.is_some() {
                    log::info(format!(
                        "capture: {} frames arrived, {} taken, {} glass draws without a frame (capture {})",
                        now.0 - last.0, now.1 - last.1, now.2 - last.2,
                        if self.capture.is_some() { "running" } else { "stopped" },
                    ));
                }
                cell.set((Some(Instant::now()), now));
            }
        });
        let Some(capture) = &self.capture else { return Ok(flying) };
        if gfx::frame_ready()
            && let Some(dirty) = capture.poll()?
        {
            let mut own = vec![self.dock.rect()];
            own.extend(self.popup.as_ref().map(|popup| popup.area));
            own.extend(self.control.as_ref().map(|control| control.area));
            own.extend(self.backings.iter().map(|backing| backing.area));
            own.extend(self.hud.as_ref().map(|hud| hud.area));
            own.extend(self.picker.as_ref().map(|picker| picker.area));
            own.extend(self.banners.iter().map(|banner| banner.area));
            own.extend(self.volume_hud.as_ref().map(|volume| volume.area));
            own.extend(self.dialogs.iter().map(|alert| alert.area));
            own.extend(self.tile_preview.as_ref().map(|preview| preview.area));
            for backing in &mut self.backings {
                backing.frame(&dirty, &own);
            }
            if let Some(hud) = &mut self.hud {
                hud.frame(&dirty, &own);
            }
            if let Some(picker) = &mut self.picker {
                picker.frame(&dirty, &own);
            }
            for banner in &mut self.banners {
                banner.frame(&dirty, &own);
            }
            if let Some(volume) = &mut self.volume_hud {
                volume.frame(&dirty, &own);
            }
            for alert in &mut self.dialogs {
                alert.frame(&dirty, &own);
            }
            if let Some(preview) = &mut self.tile_preview {
                preview.frame(&dirty, &own);
            }
            if !dock_covered { self.dock.frame(&self.gfx, capture, &dirty, &own)?; }
            if let Some(popup) = &mut self.popup {
                popup.frame(&dirty, &own);
            }
            if let Some(control) = &mut self.control {
                control.frame(&dirty, &own);
            }
            self.genie.frame(&self.gfx, capture)?;
        }
        let gfx = &self.gfx;
        let before = self.backings.len();
        self.backings.retain_mut(|backing| match backing.follow(gfx) {
            Ok(Following::Gone) => false,
            Ok(_) => true,
            Err(error) => {
                log::warn(format!("glass backing could not follow its window: {error}"));
                true
            }
        });
        if self.backings.len() != before {
            Self::sync_timer(self.backings.is_empty() && self.banners.is_empty() && self.volume_hud.is_none() && self.dialogs.is_empty(), &mut self.backing_timer);
        }
        let mut backing_drew = false;
        for backing in &mut self.backings {
            backing_drew |= backing.tick(gfx, capture)?;
        }
        if let Some(hud) = &mut self.hud {
            backing_drew |= hud.tick(gfx, capture, dt)?;
        }
        if let Some(picker) = &mut self.picker {
            backing_drew |= picker.tick(gfx, capture, dt)?;
        }
        if self.picker.as_ref().is_some_and(Picker::finished) {
            self.picker = None;
        }
        if self.last_volume.is_none()
            && let Some(endpoint) = self.displays[0].bar.volume_endpoint()
        {
            // remember the volume the session starts with
            self.last_volume = unsafe { endpoint.GetMasterVolumeLevelScalar().and_then(|level| endpoint.GetMute().map(|muted| (level, muted.as_bool()))).ok() };
        }
        // Message boxes of other programs: look for new ones a few times a second, show ours instead,
        // and close ours when the program closes its own.
        if self.dialog_scan.elapsed().as_millis() >= 300 && !fullscreen_in_front() {
            self.dialog_scan = Instant::now();
            self.dialog_seen.retain(|&hwnd| macify_notify::dialog::exists(HWND(hwnd as _)));
            let seen = &self.dialog_seen;
            let found = if settings::get().general.replace_message_boxes {
                macify_notify::dialog::scan(|hwnd| seen.contains(&(hwnd.0 as isize)))
            } else {
                Vec::new()
            };
            for message_box in found {
                self.dialog_seen.push(message_box.hwnd.0 as isize);
                match macify_notify::dialog::Alert::new(gfx, message_box) {
                    Ok(alert) => self.dialogs.push(alert),
                    Err(error) => log::error(format!("could not show an alert: {error}")),
                }
            }
            for alert in &mut self.dialogs {
                if !alert.is_custom() && !alert.is_leaving() && !macify_notify::dialog::exists(alert.source) {
                    alert.source_gone();
                }
            }
        }
        if !self.dialogs.is_empty() {
            let mut answers = Vec::new();
            for alert in &mut self.dialogs {
                backing_drew |= alert.tick(gfx, capture, dt)?;
                let Some(choice) = alert.take_choice() else { continue };
                let window = alert.hwnd.0 as isize;
                if let Some(at) = self.pending_power.iter().position(|(pending, _)| *pending == window) {
                    let (_, args) = self.pending_power.remove(at);
                    // button 1 is the action ("Shut Down", "Restart", "Log Out"), button 0 is Cancel
                    if choice == 1 {
                        let _ = Command::new("shutdown").args(args).creation_flags(CREATE_NO_WINDOW.0).spawn();
                    }
                } else if let Some(at) = self.pending_questions.iter().position(|(pending, _)| *pending == window) {
                    let (_, answer) = self.pending_questions.remove(at);
                    answers.push((answer, choice));
                }
            }
            for (answer, choice) in answers {
                answer(choice);
            }
            self.dialogs.retain(|alert| !alert.finished());
        }
        if let Some(volume) = &mut self.volume_hud {
            backing_drew |= volume.tick(gfx, capture, dt)?;
            if volume.finished() {
                self.volume_hud = None;
                Self::sync_timer(self.backings.is_empty() && self.banners.is_empty() && self.volume_hud.is_none() && self.dialogs.is_empty(), &mut self.backing_timer);
            }
        }
        if !self.banners.is_empty() {
            for display in &self.displays {
                let m = display.monitor;
                let mut top = m.rect.top as f32 + 44.0 * m.scale();
                for banner in self.banners.iter_mut().filter(|b| b.screen == m.rect) {
                    backing_drew |= banner.tick(gfx, capture, dt, top)?;
                    if !banner.leaving() { top += banner.slot(); }
                }
            }
            let before = self.banners.len();
            self.banners.retain(|banner| !banner.finished());
            if self.banners.len() != before {
                Self::sync_timer(self.backings.is_empty() && self.banners.is_empty() && self.volume_hud.is_none() && self.dialogs.is_empty(), &mut self.backing_timer);
            }
        }
        if let Some(preview) = &mut self.tile_preview {
            backing_drew |= preview.tick(gfx, capture, dt)?;
        }
        let mut popup_moving = false;
        if let Some(popup) = &mut self.popup {
            popup_moving = popup.tick(&self.gfx, capture, dt)?;
        }
        if self.popup.as_ref().is_some_and(Popup::finished) {
            self.popup.take();
        }
        let mut control_moving = false;
        if let Some(control) = &mut self.control {
            control_moving = control.tick(&self.gfx, capture, dt)?;
        }
        if self.control.as_ref().is_some_and(ControlCenter::finished) {
            self.control.take();
        }
        let dock_moving = (!dock_covered && self.dock.tick(&self.gfx, capture, dt)?) || flying;
        let moving = popup_moving || control_moving || dock_moving || backing_drew;
        if gfx::presented() {
            if unsafe { DwmFlush() }.is_err() {
                std::thread::sleep(Duration::from_millis(8));
            }
        } else if moving {
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(moving)
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<Reply> {
        let bar_index = self.displays.iter().position(|d| d.bar.hwnd == hwnd);
        let menu = self.popup.as_ref().map(|popup| popup.hwnd);
        let panel = self.control.as_ref().map(|control| control.hwnd);
        let menu_open = self.popup.as_ref().is_some_and(|popup| !popup.is_closing())
            || self.control.as_ref().is_some_and(|control| !control.is_closing());
        // Windows changed the theme, transparency effects or high contrast: re-read them first.
        // (The bar still receives the message below.)
        if matches!(msg, WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED)
            && bar_index == Some(0)
            && !(msg == WM_SETTINGCHANGE && wparam.0 as u32 == SPI_SETWORKAREA.0)
        {
            look::refresh_system();
            self.restyle();
        }
        let reply = match msg {
            _ if msg == self.shellhook => {
                match wparam.0 as u32 {
                    HSHELL_GETMINRECT => {}
                    HSHELL_FLASH => self.dock.attention(HWND(lparam.0 as _)),
                    HSHELL_REDRAW if self.wins.iter().any(|win| win.hwnd.0 as isize == lparam.0) => {}
                    HSHELL_LANGUAGE => self.refresh_bars()?,
                    _ => self.refresh()?,
                }
                Reply::Done(0)
            }
            _ if msg == self.restarted && tray::announcing() => Reply::Done(0),
            _ if msg == self.restarted || msg == WM_DISPLAYCHANGE || msg == WM_DPICHANGED => {
                if msg == self.restarted {
                    shell::show_taskbar(false);
                }
                if bar_index == Some(0) || (msg == WM_DPICHANGED && bar_index.is_some()) {
                    // One hot-plug can send several size/DPI messages. Wait out the burst.
                    self.rebuild_at = Some(Instant::now() + Duration::from_millis(160));
                }
                Reply::Done(0)
            }
            WM_APPBAR if wparam.0 as u32 == ABN_FULLSCREENAPP => {
                // Explorer broadcasts the same notification to every appbar.
                self.fullscreen_check = Instant::now() - Duration::from_secs(1);
                Reply::Done(0)
            }
            WM_FRAME => Reply::Done(0),
            genie::WM_FLIGHT if hwnd == self.genie.hwnd => {
                self.genie.event(&self.gfx, self.capture.as_ref(), &self.dock, HWND(wparam.0 as _), lparam.0 as u32)?;
                Reply::Done(0)
            }
            WM_SETTINGCHANGE if bar_index == Some(0) && wparam.0 as u32 == SPI_SETWORKAREA.0 => {
                self.refit();
                shell::check_work_area();
                self.keep_windows_clear();
                Reply::Done(0)
            }
            WM_TIMER if hwnd == self.dock.hwnd && wparam.0 == dock::AUTOHIDE_TIMER => {
                self.dock.poll_autohide();
                Reply::Done(0)
            }
            WM_TIMER if hwnd == self.dock.hwnd && wparam.0 == dock::RECYCLE_TIMER => {
                self.dock.refresh_recycle_bin(&self.gfx)?;
                Reply::Done(0)
            }
            WM_TIMER if hwnd == self.dock.hwnd && wparam.0 == dock::PEEK_TIMER => {
                self.dock.peek_fired();
                if !menu_open && !self.dock_covered() && self.hud.is_none() && self.missions.is_empty()
                    && let Some(peek) = self.dock.peek_target()
                {
                    self.open_picker(peek);
                }
                Reply::Done(0)
            }
            _ if self.picker.as_ref().is_some_and(|picker| picker.hwnd == hwnd) => {
                if msg == WM_TIMER && wparam.0 == PICKER_TIMER {
                    self.picker_poll();
                    Reply::Done(0)
                } else {
                    let reply = self.picker.as_mut().map_or(Reply::Pass, |picker| picker.message(msg, lparam));
                    if let Some(window) = self.picker.as_mut().and_then(Picker::take_pick) {
                        self.close_picker();
                        self.run(Action::Activate(HWND(window as _)))?;
                    }
                    reply
                }
            }
            WM_TIMER if hwnd == self.dock.hwnd && wparam.0 == dock::SETTLE => {
                if let Some(capture) = &self.capture {
                    self.dock.recheck(&self.gfx, capture)?;
                }
                Reply::Done(0)
            }
            _ if menu == Some(hwnd) => match self.popup.as_mut().map(|popup| popup.message(msg, wparam, lparam)) {
                Some(reply) => reply?,
                None => Reply::Pass,
            },
            _ if self.missions.iter().any(|mission| mission.hwnd == hwnd) => {
                let mission = self.missions.iter_mut().find(|mission| mission.hwnd == hwnd).unwrap();
                let reply = mission.message(msg, wparam, lparam);
                if let Some(outcome) = mission.take_outcome() {
                    self.missions.clear();
                    if let Outcome::Pick(window) = outcome {
                        self.run(Action::Activate(HWND(window as _)))?;
                    }
                }
                reply
            }
            _ if self.dialogs.iter().any(|alert| alert.hwnd == hwnd) => {
                self.dialogs.iter_mut().find(|alert| alert.hwnd == hwnd).map_or(Reply::Pass, |alert| alert.message(msg, wparam, lparam))
            }
            _ if self.volume_hud.as_ref().is_some_and(|volume| volume.hwnd == hwnd) => {
                self.volume_hud.as_mut().map_or(Reply::Pass, |volume| volume.message(msg, lparam))
            }
            _ if self.banners.iter().any(|banner| banner.hwnd == hwnd) => {
                self.banners.iter_mut().find(|banner| banner.hwnd == hwnd).map_or(Reply::Pass, |banner| banner.message(msg, lparam))
            }
            _ if self.hud.as_ref().is_some_and(|hud| hud.hwnd == hwnd) => {
                let reply = self.hud.as_mut().map_or(Reply::Pass, |hud| hud.message(msg, lparam));
                let (hover, pick) = self.hud.as_mut().map_or((None, None), |hud| (hud.take_hover(), hud.take_pick()));
                let (hover_window, pick_window) = self.hud.as_mut().map_or((None, None), |hud| (hud.take_window_hover(), hud.take_window_pick()));
                let mut effects = Vec::new();
                if let Some(index) = hover {
                    effects.extend(self.switcher.select(index));
                }
                if let Some(index) = hover_window {
                    effects.extend(self.switcher.select_window(index));
                }
                if let Some(index) = pick {
                    effects.extend(self.switcher.select(index));
                    effects.extend(self.switcher.release());
                } else if let Some(index) = pick_window {
                    effects.extend(self.switcher.select_window(index));
                    effects.extend(self.switcher.release());
                }
                self.switcher_effects(effects)?;
                reply
            }
            _ if panel == Some(hwnd) => match self.control.as_mut().map(|control| control.message(msg, wparam, lparam)) {
                Some(reply) => reply?,
                None => Reply::Pass,
            },
            WM_CLOSE => {
                unsafe { PostQuitMessage(0) };
                Reply::Done(0)
            }
            // Keep bar clicks/hover available while a menu is open, so adjacent
            // menus switch and clicking the active menu toggles it closed.
            _ if bar_index.is_some() => {
                let index = bar_index.unwrap();
                if index == 0 && matches!(msg, WM_STATUS | WM_POWERBROADCAST) {
                    self.volume_changed();
                    if let Some(control) = &mut self.control {
                        control.status_changed();
                    }
                }
                if index == 0 && matches!(msg, WM_STATUS | WM_TRAY) {
                    for other in &mut self.displays[1..] {
                        other.bar.refresh(&self.gfx)?;
                    }
                }
                if index != self.menu_display && matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
                    self.close(false)?;
                    self.popup.take();
                    self.control.take();
                    self.menu_display = index;
                }
                self.displays[index].bar.message(&self.gfx, &self.wins, msg, wparam, lparam)?
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if menu_open => {
                self.close(true)?;
                if hwnd == self.dock.hwnd {
                    self.dock.message(&self.gfx, msg, lparam)?
                } else {
                    Reply::Pass
                }
            }
            _ if hwnd == self.dock.hwnd => {
                // a click on the Dock answers the picker over it
                if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) && self.picker.as_ref().is_some_and(|picker| !picker.is_closing()) {
                    self.close_picker();
                }
                self.dock.message(&self.gfx, msg, lparam)?
            }
            _ => Reply::Pass,
        };
        match reply {
            Reply::Act(Action::ControlCenter) => self.toggle_control(false)?,
            Reply::Act(Action::Sound) => self.toggle_control(true)?,
            Reply::Act(action) => {
                if menu_open {
                    self.close(true)?;
                }
                self.run(action)?;
            }
            Reply::Menu(menu) => {
                if hwnd == self.dock.hwnd && let Some(index) = self.displays.iter().position(|d| d.monitor.rect == self.dock.screen()) {
                    self.menu_display = index;
                }
                let target = bar_index.map(|index| self.displays[index].bar.target_window());
                self.open(menu, target)?;
            }
            Reply::Dismiss(restore) => self.close(restore)?,
            reply => return Ok(reply),
        }
        Ok(Reply::Done(0))
    }

    fn run(&mut self, action: Action) -> Result<()> {
        unsafe {
            match action {
                Action::Activate(hwnd) => {
                    if !IsIconic(hwnd).as_bool() || self.dock_covered() || !self.genie.open(&self.dock, hwnd) {
                        apps::activate(hwnd);
                    }
                }
                Action::Launch(app) if app == apps::SETTINGS_APP => self.run(Action::Settings("general"))?,
                Action::Launch(app) if app == apps::FINDER_APP => self.run(Action::Finder)?,
                Action::Launch(app) => {
                    apps::open(&app);
                    self.dock.bounce(&app);
                }
                Action::Keep(app, keep) => self.dock.keep(&app, keep)?,
                Action::Size(size) => self.dock.resize(size)?,
                Action::Close(wins) => {
                    for hwnd in wins {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                Action::EndTask(wins) => apps::end_task(&wins),
                Action::Minimize(wins) => {
                    for hwnd in wins {
                        if self.capture.is_none() || self.dock_covered() || !self.genie.minimize(&self.gfx, &self.dock, hwnd)? {
                            apps::minimize(hwnd);
                        }
                    }
                }
                Action::Zoom(hwnd) => {
                    let _ = ShowWindowAsync(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                }
                Action::Keys(keys) => shell::press(keys),
                Action::MissionControl => self.open_mission(None),
                Action::MenuCommand(window, id) => {
                    // Another app's own menu command: the same message its menu bar would send.
                    let _ = PostMessageW(Some(window), WM_COMMAND, WPARAM(id as usize), LPARAM(0));
                }
                Action::Open(target) => apps::open(target),
                Action::EmptyTrash => {
                    let _ = SHEmptyRecycleBinW(Some(self.dock.hwnd), None, 0);
                    macify_notify::sound::play(macify_notify::sound::Sound::Trash);
                    self.dock.refresh_recycle_bin(&self.gfx)?;
                }
                Action::Power(prompt, args) => {
                    // Macify's own alert, not a system message box: it does not block, and the answer comes
                    // back through `take_choice` in `tick`.
                    use macify_notify::dialog::{Alert, Button, Found};
                    let verb = if args.contains(&"/s") { "Shut Down" } else if args.contains(&"/r") { "Restart" } else { "Log Out" };
                    let found = Found {
                        hwnd: HWND::default(),
                        title: prompt.to_owned(),
                        message: String::new(),
                        buttons: vec![
                            Button { hwnd: HWND::default(), id: 2, label: "Cancel".into(), default: false },
                            Button { hwnd: HWND::default(), id: 1, label: verb.into(), default: true },
                        ],
                        app: std::env::current_exe().ok().map(|exe| exe.to_string_lossy().into_owned()),
                    };
                    match Alert::new(&self.gfx, found) {
                        Ok(alert) => {
                            self.pending_power.push((alert.hwnd.0 as isize, args.iter().map(|arg| (*arg).to_owned()).collect()));
                            self.dialogs.push(alert);
                            self.sync_backing_timer();
                        }
                        Err(error) => log::error(format!("could not show the power alert: {error}")),
                    }
                }
                Action::Sleep => {
                    SetSuspendState(false, false, false);
                }
                Action::Lock => LockWorkStation()?,
                Action::Settings(panel) => {
                    if let Some(open) = SETTINGS_OPENER.get() {
                        open(panel);
                    }
                }
                Action::NotificationCenter => match CENTER_OPENER.get() {
                    Some(open) => open(),
                    None => shell::press(&[windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN, windows::Win32::UI::Input::KeyboardAndMouse::VK_N]),
                },
                Action::Spotlight => match SPOTLIGHT_OPENER.get() {
                    Some(open) if settings::get().spotlight.enabled => open("search"),
                    _ => shell::press(&[windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN, windows::Win32::UI::Input::KeyboardAndMouse::VK_S]),
                },
                Action::Apps => {
                    let prefs = settings::get().spotlight;
                    match SPOTLIGHT_OPENER.get() {
                        Some(open) if prefs.enabled && prefs.apps_view => open("apps"),
                        _ => shell::press(&[windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN]),
                    }
                }
                Action::Finder => {
                    if let Some(open) = FINDER_OPENER.get() {
                        open();
                    }
                }
                Action::FinderUsesExplorer(explorer) => {
                    // saved like any setting: the Settings window follows, and `apply_settings` regroups the Dock
                    settings::update(|all| {
                        all.dock.finder_app = if explorer { settings::FinderApp::Explorer } else { settings::FinderApp::Macify };
                    });
                }
                Action::ControlCenter => self.toggle_control(false)?,
                Action::Sound => self.toggle_control(true)?,
                Action::ScreenshotMode => {
                    macify_notify::sound::play(macify_notify::sound::Sound::Shutter);
                    if capture_mode::toggle_recording() {
                        notify("", "Recording Mode on", "Screen recorders and shared screens see Macify.");
                    } else {
                        notify("", "Recording Mode off", "Macify is left out of recordings. PrtSc and Win+Shift+S still capture it.");
                    }
                    self.refresh_bars()?;
                }
                Action::Volume(level) => self.displays[0].bar.set_volume(level)?,
                Action::Mute => self.displays[0].bar.toggle_mute()?,
                Action::Quit => PostQuitMessage(0),
            }
        }
        Ok(())
    }
}

/// What was done about a maximized window that reached under a strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fix {
    /// Moved and sized onto the work area, still maximized: nothing on screen blinks.
    Move,
    /// Restored and maximized again: the window blinks once, so only when moving it did not help.
    Remaximize,
    /// Neither helped: the window is left alone for a while (it used to blink every 5 s).
    Wait,
}

/// After how long a window that still reaches under a strip may be tried again from the start.
const REFIT_PAUSE: Duration = Duration::from_secs(600);

/// The next thing to try on a maximized window that reaches under a strip, given the last try and how long ago.
fn next_fix(before: Option<(Fix, Duration)>) -> Fix {
    match before {
        None => Fix::Move,
        Some((_, ago)) if ago >= REFIT_PAUSE => Fix::Move,
        Some((Fix::Move, ago)) if ago >= Duration::from_secs(1) => Fix::Remaximize,
        Some((Fix::Move, _)) => Fix::Wait,
        Some(_) => Fix::Wait,
    }
}

/// The visible frame of a window (without the invisible resize border), if DWM knows it.
fn visible_frame(window: HWND) -> Option<RECT> {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    let mut seen = RECT::default();
    unsafe { DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut seen as *mut _ as _, size_of::<RECT>() as u32) }
        .ok()
        .map(|_| seen)
}

/// Whether a maximized window of another program on its screen reaches above or below the work area: it was
/// sized while the bar's or the dock's strip was missing (before Macify started, or while Explorer had reset the
/// work area), and Windows does not size maximized windows again when the area is put right.
fn reaches_under_strip(window: HWND, monitor: Monitor) -> bool {
    unsafe {
        if !IsZoomed(window).as_bool() || IsIconic(window).as_bool() || !IsWindowVisible(window).as_bool() {
            return false;
        }
        let mut owner = 0;
        GetWindowThreadProcessId(window, Some(&mut owner));
        if apps::is_macify_process(owner) {
            return false;
        }
        let Some(seen) = visible_frame(window) else { return false };
        let screen = monitor.rect;
        // a borderless window over the whole screen is a game in "windowed fullscreen", even when it is behind
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        if displays::covers(seen, screen) && displays::fullscreen_style(style) {
            return false;
        }
        overlaps_strip(seen, monitor.work, screen)
    }
}

/// Whether a visible frame on its screen reaches past the top or the bottom of the work area.
fn overlaps_strip(seen: RECT, work: RECT, screen: RECT) -> bool {
    seen.left < screen.right && seen.right > screen.left && seen.top < screen.bottom && seen.bottom > screen.top
        && seen.top >= screen.top - 1 && (seen.top < work.top - 1 || seen.bottom > work.bottom + 1)
}

/// Fit a maximized window onto the work area, keeping it maximized, without waiting for it to answer.
fn move_maximized(window: HWND, work: RECT) {
    let Some(seen) = visible_frame(window) else { return };
    let rect = |r: RECT| SRect::new(r.left, r.top, r.right, r.bottom);
    unsafe {
        let mut outer = RECT::default();
        if GetWindowRect(window, &mut outer).is_err() {
            return;
        }
        let fitted = geo::compensate_frame(rect(work), rect(outer), rect(seen));
        let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = SetWindowPos(window, None, fitted.left, fitted.top, fitted.width(), fitted.height(), flags);
    }
}

/// Maximize a window anew: restore, then maximize, posted as messages so a window that does not answer cannot
/// stall the frame loop.
fn remaximize(window: HWND) {
    unsafe {
        let _ = PostMessageW(Some(window), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
        let _ = PostMessageW(Some(window), WM_SYSCOMMAND, WPARAM(SC_MAXIMIZE as usize), LPARAM(0));
    }
}

/// A window that opens, or comes to the front, with its title bar under the menu bar cannot be grabbed (apps
/// that remember a position from before). It is moved down until its top edge is at the bar's bottom edge.
/// Only ordinary framed windows that sit in the bar's strip on its screen are touched, and the move is
/// asked for without waiting: a window that does not answer must not hold up the frame loop.
fn keep_below_bar(window: HWND) {
    unsafe {
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        if style & WS_CAPTION.0 != WS_CAPTION.0 || IsZoomed(window).as_bool() || IsIconic(window).as_bool() {
            return;
        }
        let mut frame = RECT::default();
        if GetWindowRect(window, &mut frame).is_err() {
            return;
        }
        let Some(monitor) = monitors::for_window(window) else { return };
        let top = (monitor.rect.top + shell::taken_top_on(monitor.rect)).max(monitor.work.top);
        let screen = monitor.rect;
        // a borderless game may keep the title bar in its style: moved down, it would no longer cover the screen
        if displays::covers(frame, screen) && displays::fullscreen_window(window, frame) {
            return;
        }
        if under_bar(frame, top, screen) {
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
            let _ = SetWindowPos(window, None, frame.left, top, 0, 0, flags);
        }
    }
}

/// Whether a window's top edge is in the bar's strip (`top` pixels) of its screen. A window above the
/// screen (on a monitor over this one, or pushed up on purpose) is left where it is.
fn under_bar(frame: RECT, top: i32, screen: RECT) -> bool {
    frame.top >= screen.top && frame.top < top && frame.left < screen.right && frame.right > screen.left && frame.bottom <= screen.bottom
}

/// Whether the window in front is one of Macify's own (Mission Control, a menu, Spotlight...).
fn own_window_in_front() -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(front, Some(&mut pid));
        !front.0.is_null() && apps::is_macify_process(pid)
    }
}

/// Anything on the compositor thread that takes longer than a frame and a half is written to the log, so a
/// stutter can be traced to what caused it (`%LOCALAPPDATA%\Macify\macify.log`, lines "slow ...").
fn slow(what: &str, started: Instant, detail: String) {
    let took = started.elapsed();
    if took.as_millis() >= 25 {
        log::warn(format!("slow {what}: {} ms {detail}", took.as_millis()));
    }
}

fn busy() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// Something failed on the compositor thread: everything is built again. Two failures within 5 s used to end Macify
/// with an error box, which a graphics driver reset (waking from sleep, a driver update) easily caused: the first
/// rebuild could still meet the resetting GPU. Now it gives up only after many failures in a short time.
fn recover(error: Error) {
    thread_local!(static RECENT: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) });
    let failures = RECENT.with_borrow_mut(|recent| {
        recent.retain(|when| when.elapsed() < Duration::from_secs(30));
        recent.push(Instant::now());
        recent.len()
    });
    log::error(format!("compositor error ({failures} in 30 s), rebuilding: {error}"));
    if failures > 6 {
        panic!("{error}");
    }
    // give a resetting device a moment, longer each time
    if failures > 1 {
        std::thread::sleep(Duration::from_millis(250 * failures as u64));
    }
    let _ = unsafe { PostMessageW(None, WM_REBUILD, WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_ENDSESSION && wparam.0 != 0 {
        APP.with(|cell| cell.try_borrow_mut().map(|mut app| app.take())).ok();
        shell::restore_taskbar();
        return LRESULT(0);
    }
    if msg == WM_FRAME {
        gfx::frame_woke();
    }
    let reply = APP.with(|cell| match cell.try_borrow_mut().as_deref_mut() {
        Ok(Some(app)) => app.message(hwnd, msg, wparam, lparam),
        _ => Ok(Reply::Pass),
    });
    match reply {
        Ok(Reply::Done(value)) => LRESULT(value),
        Ok(_) => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        Err(error) => {
            recover(error);
            LRESULT(0)
        }
    }
}

/// The compositor thread's lifetime handle.
pub struct Compositor {
    thread: u32,
    join: JoinHandle<()>,
    /// Disconnects when the thread ends (its sender is dropped), which lets `quit` wait with a timeout.
    stopped: mpsc::Receiver<()>,
}

impl Compositor {
    /// Ask the frame loop to end and wait (at most 5 s) until the dock has put the taskbar and
    /// work area back. If it does not stop in time the guard process restores the system.
    pub fn quit(self) {
        // Fails harmlessly when the loop has already ended (the user chose Quit in a menu).
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        match self.stopped.recv_timeout(Duration::from_secs(5)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                macify_core::log::warn("the compositor did not stop within 5 s; leaving the rollback to the guard");
            }
            _ => {
                let _ = self.join.join();
            }
        }
    }
}

/// Start the compositor on its own thread and wait until the dock and bar are on screen.
///
/// `on_exit` runs on the compositor thread once it has stopped and restored the system after
/// startup succeeded: the user picked Quit, or the thread panicked. A startup failure is
/// returned instead, and `on_exit` does not run.
pub fn spawn(on_exit: impl FnOnce() + Send + 'static) -> std::result::Result<Compositor, String> {
    let (started, ready) = mpsc::channel::<std::result::Result<u32, String>>();
    let (stopped_tx, stopped) = mpsc::channel::<()>();
    let join = thread::Builder::new()
        .name("macify-compositor".into())
        .spawn(move || {
            let _stopped = stopped_tx; // dropped when the thread ends
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| run(&started)));
            let launched = match outcome {
                Ok(Ok(launched)) => launched,
                Ok(Err(error)) => {
                    let _ = started.send(Err(error.to_string()));
                    return;
                }
                Err(_) => {
                    // The panic hook has already reported it. Never leave the taskbar hidden.
                    shell::restore_taskbar();
                    let _ = started.send(Err("the compositor thread panicked".into()));
                    on_exit();
                    return;
                }
            };
            if launched {
                on_exit();
            }
        })
        .map_err(|error| error.to_string())?;
    match ready.recv() {
        Ok(Ok(thread)) => Ok(Compositor { thread, join, stopped }),
        Ok(Err(error)) => {
            let _ = join.join();
            Err(error)
        }
        Err(_) => Err("the compositor thread ended before it started".into()),
    }
}

/// The thread body. `Ok(true)` means the loop ran and ended; it reported readiness on the way.
fn run(started: &mpsc::Sender<std::result::Result<u32, String>>) -> Result<bool> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        // These guards span App reconstruction as well as normal operation.
        // Display changes and capture recovery must never reveal the taskbar.
        let _taskbar = Taskbar::hide()?;
        let _capture_mode = capture_mode::CaptureMode::install()?;
        let _tray_host = tray::TrayHost::install()?;
        look::refresh_system();
        for monitor in monitors::list() {
            log::info(format!(
                "monitor {}x{} at ({}, {}), {}% scale{}{}",
                monitor.width(),
                monitor.height(),
                monitor.rect.left,
                monitor.rect.top,
                monitor.dpi * 100 / 96,
                if monitor.primary { ", primary" } else { "" },
                if monitor.hdr { ", HDR (the glass samples the SDR desktop Windows composes)" } else { "" },
            ));
        }
        APP.set(Some(App::new(None)?));
        tray::announce();

        let this_thread = GetCurrentThreadId();
        COMPOSITOR_THREAD.store(this_thread, Ordering::Release);
        // A note queued from any thread (the watcher of Windows' notifications) wakes this loop to show it.
        macify_notify::set_waker(|| {
            let thread = COMPOSITOR_THREAD.load(Ordering::Acquire);
            if thread != 0 {
                let _ = PostThreadMessageW(thread, WM_NOTE, WPARAM(0), LPARAM(0));
            }
        });
        // Reports window drags for tiling; lives as long as the loop.
        let _watch = watch::install(this_thread);
        let subscription = settings::global().subscribe(move |_| {
            let _ = PostThreadMessageW(this_thread, WM_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
        });
        // Banners queued before the compositor was running (a hotkey that was taken, a recovery) show now.
        let _ = PostThreadMessageW(this_thread, WM_NOTE, WPARAM(0), LPARAM(0));
        // Developer aid: MACIFY_TEST_NOTIFY shows two sample banners a few seconds after start.
        if std::env::var_os("MACIFY_TEST_NOTIFY").is_some() {
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(4500));
                notify("", "Notification Title", "Notification description lorem ipsum dolor sit amet.");
                thread::sleep(Duration::from_millis(900));
                notify("", "Macify", "A second banner stacks under the first one.");
            });
        }
        {
            let switcher = settings::get().switcher;
            sync_hook(switcher.enabled, switcher.alt_backtick);
        }
        let _ = started.send(Ok(this_thread));

        let mut msg = MSG::default();
        // A thread timer that only wakes the loop, so message boxes of other programs are noticed
        // (and replaced) even when the desktop is otherwise still.
        let _ = SetTimer(None, 0, 250, None);
        let mut last = Instant::now();
        'pump: loop {
            // Render between bounded input batches, even with high-rate mouse
            // input or a desktop capture source that never becomes idle.
            for _ in 0..64 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { break; }

                match msg.message {
                    WM_QUIT => break 'pump,
                    WM_REBUILD if msg.hwnd.is_invalid() => {
                        capture_mode::cancel_for_rebuild();
                        let previous = APP.take().and_then(|app| {
                            let mut queued = REGION_UPDATES.lock().unwrap_or_else(PoisonError::into_inner);
                            // Put earlier requests before any pending moves or dismissals.
                            queued.splice(..0, app.backings.iter().map(|backing| {
                                let (scale, regions) = backing.regions();
                                RegionUpdate { target: backing.target().0 as isize, scale, regions: regions.to_vec() }
                            }));
                            app.displays.iter().find(|d| d.monitor.rect == app.dock.screen()).map(|d| d.monitor)
                        });
                        look::refresh_system();
                        shell::show_taskbar(false);
                        // A GPU or monitor can take a moment to come back after waking or unplugging.
                        let mut attempt = App::new(previous);
                        for pause in [200, 400, 800] {
                            let Err(error) = &attempt else { break };
                            log::warn(format!("display not ready, retrying in {pause} ms: {error}"));
                            thread::sleep(Duration::from_millis(pause));
                            attempt = App::new(previous);
                        }
                        let mut app = attempt?;
                        app.apply_regions();
                        APP.set(Some(app));
                    }
                    WM_SWITCHER if msg.hwnd.is_invalid() => {
                        if let Some(signal) = hook::decode(msg.wParam, msg.lParam) {
                            let result = APP.with_borrow_mut(|app| match app {
                                Some(app) => app.switcher_signal(signal),
                                None => Ok(()),
                            });
                            if let Err(error) = result {
                                recover(error);
                            }
                        }
                    }
                    WM_MOVESIZE if msg.hwnd.is_invalid() => {
                        APP.with_borrow_mut(|app| {
                            if let Some(app) = app {
                                app.tile_event(msg.wParam.0 == 1, HWND(msg.lParam.0 as _));
                            }
                        });
                    }
                    WM_GLASS_REGIONS if msg.hwnd.is_invalid() => {
                        APP.with_borrow_mut(|app| {
                            if let Some(app) = app {
                                app.apply_regions();
                            }
                        });
                    }
                    WM_NOTE if msg.hwnd.is_invalid() => {
                        APP.with_borrow_mut(|app| {
                            if let Some(app) = app {
                                app.take_notes();
                            }
                        });
                    }
                    WM_ASK if msg.hwnd.is_invalid() => {
                        APP.with_borrow_mut(|app| {
                            if let Some(app) = app {
                                app.take_questions();
                            }
                        });
                    }
                    WM_SETTINGS_CHANGED if msg.hwnd.is_invalid() => {
                        let applied = APP.with_borrow_mut(|app| match app {
                            Some(app) => app.apply_settings(),
                            None => Ok(()),
                        });
                        if let Err(error) = applied {
                            recover(error);
                        }
                    }
                    _ => {
                        let started = Instant::now();
                        DispatchMessageW(&msg);
                        slow("message", started, format!("0x{:X} for window {:?}", msg.message, msg.hwnd.0));
                    }
                }
            }
            let dt = last.elapsed().as_secs_f32().min(0.25);
            last = Instant::now();
            let started = Instant::now();
            let moving = APP.with_borrow_mut(|app| match app {
                Some(app) => app.tick(dt),
                None => Ok(false),
            });
            slow("frame", started, String::new());
            match moving {
                Ok(true) => {}
                Ok(false) => {
                    // A bounded message batch may leave already-seen input in
                    // the queue; WaitMessage would wait only for *new* input.
                    if !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() {
                        WaitMessage()?;
                        // Time spent idle is not part of a newly opened popup's
                        // first animation frame. Active stalls still count.
                        last = Instant::now();
                    }
                }
                Err(error) => recover(error),
            }
        }
        COMPOSITOR_THREAD.store(0, Ordering::Release);
        HOOK.with_borrow_mut(|slot| *slot = None);
        settings::global().unsubscribe(subscription);
        APP.take();
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn a_window_in_the_bars_strip_is_moved_and_others_are_not() {
        let screen = at(0, 0, 1920, 1080);
        assert!(under_bar(at(100, 0, 900, 600), 28, screen), "title bar under the bar");
        assert!(under_bar(at(100, 27, 900, 600), 28, screen));
        assert!(!under_bar(at(100, 28, 900, 600), 28, screen), "already below the bar");
        assert!(!under_bar(at(100, -300, 900, 100), 28, screen), "above the screen: another monitor, or on purpose");
        assert!(!under_bar(at(2000, 0, 2800, 600), 28, screen), "on the monitor to the right");
        assert!(!under_bar(at(0, 0, 1920, 1200), 28, screen), "taller than the screen: not ours to move");
    }

    #[test]
    fn a_maximized_window_reaching_under_a_strip_is_noticed() {
        let screen = at(0, 0, 1280, 1024);
        let work = at(0, 37, 1280, 926);
        assert!(overlaps_strip(at(0, 0, 1280, 1024), work, screen), "maximized before the strips were there");
        assert!(overlaps_strip(at(0, 37, 1280, 1024), work, screen), "under the dock only");
        assert!(!overlaps_strip(work, work, screen), "fitted");
        assert!(!overlaps_strip(at(0, 38, 1280, 925), work, screen), "a pixel off is no overlap");
        assert!(!overlaps_strip(at(1280, 0, 2560, 1024), work, screen), "on the monitor to the right");
        assert!(!overlaps_strip(at(0, -1024, 1280, 0), work, screen), "on the monitor above");
    }

    #[test]
    fn a_monitor_above_and_left_keeps_its_own_strips() {
        let screen = at(-1600, -400, 0, 500);
        let work = at(-1600, -350, 0, 390);
        assert!(under_bar(at(-1500, -390, -800, 100), work.top, screen));
        assert!(!under_bar(at(0, 0, 800, 200), work.top, screen));
        assert!(overlaps_strip(screen, work, screen));
        assert!(!overlaps_strip(work, work, screen));
    }

    #[test]
    fn a_stubborn_window_is_moved_then_remaximized_then_left_alone() {
        let second = Duration::from_secs(1);
        assert_eq!(next_fix(None), Fix::Move, "first a move, which does not blink");
        assert_eq!(next_fix(Some((Fix::Move, Duration::from_millis(500)))), Fix::Wait, "the move gets a moment to land");
        assert_eq!(next_fix(Some((Fix::Move, second))), Fix::Remaximize, "the move did not help");
        assert_eq!(next_fix(Some((Fix::Remaximize, second * 5))), Fix::Wait, "no blinking every few seconds");
        assert_eq!(next_fix(Some((Fix::Remaximize, REFIT_PAUSE))), Fix::Move, "tried again after a long pause");
    }
}
