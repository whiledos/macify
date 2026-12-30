//! The single settings file: `%APPDATA%\Macify\settings.json`.
//!
//! One typed [`Settings`] value with a section per feature, loaded once, changed through
//! [`Store::update`] / [`Store::set_path`], saved 250 ms after the last change, and announced
//! to subscribers (the compositor thread, the child processes) on every change.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{legacy, paths};

pub const SCHEMA_VERSION: u32 = 1;
/// A change is written this long after the *last* change in a burst (slider drags).
pub const SAVE_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub accessibility: AccessibilitySettings,
    pub switcher: SwitcherSettings,
    pub menu_bar: MenuBarSettings,
    pub tiling: TilingSettings,
    pub hot_corners: HotCornersSettings,
    pub finder: FinderSettings,
    pub spotlight: SpotlightSettings,
    pub dock: DockSettings,
    pub island: IslandSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            general: GeneralSettings::default(),
            appearance: AppearanceSettings::default(),
            accessibility: AccessibilitySettings::default(),
            switcher: SwitcherSettings::default(),
            menu_bar: MenuBarSettings::default(),
            tiling: TilingSettings::default(),
            hot_corners: HotCornersSettings::default(),
            finder: FinderSettings::default(),
            spotlight: SpotlightSettings::default(),
            dock: DockSettings::default(),
            island: IslandSettings::default(),
        }
    }
}

impl Settings {
    /// Clamp every value into its valid range. Applied to everything that enters the store.
    pub fn sanitized(mut self) -> Self {
        self.version = SCHEMA_VERSION;
        self.appearance = self.appearance.sanitized();
        self.switcher = self.switcher.sanitized();
        // Neither has a panel in Settings any more, so neither may stay on with no way to turn it off.
        self.tiling = TilingSettings::default();
        self.hot_corners = HotCornersSettings::default();
        self.finder = self.finder.sanitized();
        self.dock = self.dock.sanitized();
        self.island = self.island.sanitized();
        self
    }
}

/// The language of Macify's own windows. `Auto` follows Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    Auto,
    En,
    Ru,
    Uk,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralSettings {
    /// Start Macify when the user signs in (a Task Scheduler task, or `HKCU\...\Run`).
    pub open_at_login: bool,
    pub language: Language,
    /// Short sounds for the trash, a screenshot, a notification and the like.
    pub interface_sounds: bool,
    /// Show the notifications of other programs as Macify banners (and turn off Windows' own banners for them).
    pub replace_system_notifications: bool,
    /// Show the message boxes of other programs as Macify alerts.
    pub replace_message_boxes: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self { open_at_login: false, language: Language::Auto, interface_sounds: true, replace_system_notifications: true, replace_message_boxes: true }
    }
}

/// Light / Dark / Auto, as in System Settings -> Appearance. `Auto` follows the Windows theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceMode {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceSettings {
    pub mode: AppearanceMode,
    /// The Liquid Glass slider: 0 = Clear, 1 = Tinted.
    pub liquid_glass: f32,
    /// Theme color, `#rrggbb`.
    pub accent_color: String,
    /// Light and Dark also switch the Windows theme (not Auto). Off by default.
    pub sync_windows_theme: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self { mode: AppearanceMode::Auto, liquid_glass: 0.0, accent_color: "#7f9db9".into(), sync_windows_theme: false }
    }
}

fn is_hex_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

impl AppearanceSettings {
    pub fn sanitized(mut self) -> Self {
        self.liquid_glass =
            if self.liquid_glass.is_finite() { self.liquid_glass.clamp(0.0, 1.0) } else { Self::default().liquid_glass };
        self.accent_color = if is_hex_color(&self.accent_color) {
            self.accent_color.to_ascii_lowercase()
        } else {
            Self::default().accent_color
        };
        self
    }
}

/// Accessibility switches that change how glass is drawn. Each one is also forced on by the
/// matching Windows setting (transparency effects off, high contrast on).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccessibilitySettings {
    /// Glass becomes a matte, almost opaque fill.
    pub reduce_transparency: bool,
    /// Glass gets an outline and a stronger tint.
    pub increase_contrast: bool,
    /// Outline translucent surfaces and controls in Macify's windows (macOS 27 "Show Borders").
    pub show_borders: bool,
}

/// What a hot corner does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CornerAction {
    #[default]
    None,
    MissionControl,
    ShowDesktop,
    NotificationCenter,
    StartMenu,
}

/// A key that must be held for a hot corner to fire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModifierKey {
    #[default]
    None,
    Alt,
    Ctrl,
    Shift,
    Win,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HotCornersSettings {
    pub top_left: CornerAction,
    pub top_right: CornerAction,
    pub bottom_left: CornerAction,
    pub bottom_right: CornerAction,
    /// How long the pointer rests in the corner before it fires.
    pub dwell_ms: f32,
    pub modifier: ModifierKey,
}

impl Default for HotCornersSettings {
    fn default() -> Self {
        Self {
            top_left: CornerAction::None,
            top_right: CornerAction::None,
            bottom_left: CornerAction::None,
            bottom_right: CornerAction::None,
            dwell_ms: 200.0,
            modifier: ModifierKey::None,
        }
    }
}

impl HotCornersSettings {
    pub fn any(&self) -> bool {
        [self.top_left, self.top_right, self.bottom_left, self.bottom_right].iter().any(|action| *action != CornerAction::None)
    }
}

/// Tiling: drag a window to a screen edge or corner to snap it to half or quarter of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TilingSettings {
    pub enabled: bool,
    /// Margin around tiled windows and between them, in pixels.
    pub padding: f32,
    /// Only tile when Alt is held at the drop.
    pub require_alt: bool,
}

impl Default for TilingSettings {
    fn default() -> Self {
        Self { enabled: false, padding: 8.0, require_alt: false }
    }
}

/// The key that opens Spotlight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpotlightHotkey {
    #[default]
    AltSpace,
    CtrlSpace,
    CtrlAltSpace,
}

/// Spotlight: Alt+Space search over apps, files, actions, a calculator and the clipboard history.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpotlightSettings {
    pub enabled: bool,
    pub hotkey: SpotlightHotkey,
    /// Look for files in Desktop, Documents and Downloads too.
    pub search_files: bool,
    /// Remember copied text (in memory only, never written to disk).
    pub clipboard_history: bool,
    /// The dock's Apps button opens the Apps view instead of the Start menu.
    pub apps_view: bool,
}

impl Default for SpotlightSettings {
    fn default() -> Self {
        Self { enabled: true, hotkey: SpotlightHotkey::AltSpace, search_files: true, clipboard_history: false, apps_view: true }
    }
}

/// How a Finder window shows a folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FinderView {
    Icons,
    #[default]
    List,
    Columns,
    Gallery,
}

/// Which folder a new Finder window opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FinderStart {
    #[default]
    Home,
    Desktop,
    Documents,
    Downloads,
}

/// Finder Settings (General, Sidebar, Advanced of the macOS window).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FinderSettings {
    pub default_view: FinderView,
    pub new_window: FinderStart,
    pub show_hidden: bool,
    /// "Show all filename extensions"; off hides `.txt` and the like in names.
    pub show_extensions: bool,
    /// "Keep folders on top when sorting by name".
    pub folders_on_top: bool,
    pub show_path_bar: bool,
    pub show_status_bar: bool,
    pub show_tags_in_sidebar: bool,
    /// Size of the icons in the Icons and Gallery views.
    pub icon_size: f32,
}

impl Default for FinderSettings {
    fn default() -> Self {
        Self {
            default_view: FinderView::List,
            new_window: FinderStart::Home,
            show_hidden: false,
            show_extensions: true,
            folders_on_top: true,
            // macOS shows neither by default
            show_path_bar: false,
            show_status_bar: false,
            show_tags_in_sidebar: true,
            icon_size: 1.0,
        }
    }
}

impl FinderSettings {
    pub fn sanitized(mut self) -> Self {
        self.icon_size = if self.icon_size.is_finite() { self.icon_size.clamp(0.6, 1.8) } else { 1.0 };
        self
    }
}

/// The menu bar at the top of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MenuBarSettings {
    pub show_date: bool,
    pub show_seconds: bool,
    /// Always a 24-hour clock, whatever the Windows region says.
    pub clock_24h: bool,
}

impl Default for MenuBarSettings {
    fn default() -> Self {
        Self { show_date: true, show_seconds: false, clock_24h: false }
    }
}

/// The App Switcher (Alt+Tab as Cmd+Tab).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SwitcherSettings {
    /// Take over Alt+Tab. Off by default: it installs a global keyboard hook.
    pub enabled: bool,
    /// How long Alt+Tab is held before the HUD appears; a quicker tap switches without it.
    pub hud_delay_ms: f32,
    /// Icon size in the HUD, 0.75 .. 1.5.
    pub icon_size: f32,
    /// Bring every window of the chosen app forward (macOS), not only the last used one.
    pub all_windows_forward: bool,
    /// Alt+` cycles through the windows of the current app.
    pub alt_backtick: bool,
    /// Show the selected app's windows (two or more) under the row of apps; ` or Up/Down picks one.
    pub show_windows: bool,
    /// How long an app stays selected before its windows appear (a window key shows them at once).
    pub windows_delay_ms: f32,
}

impl Default for SwitcherSettings {
    fn default() -> Self {
        Self { enabled: false, hud_delay_ms: 200.0, icon_size: 1.0, all_windows_forward: true, alt_backtick: true, show_windows: true, windows_delay_ms: 500.0 }
    }
}

impl SwitcherSettings {
    pub fn sanitized(mut self) -> Self {
        let defaults = Self::default();
        let finite = |value: f32, fallback: f32, low: f32, high: f32| {
            if value.is_finite() { value.clamp(low, high) } else { fallback }
        };
        self.hud_delay_ms = finite(self.hud_delay_ms, defaults.hud_delay_ms, 0.0, 1000.0);
        self.icon_size = finite(self.icon_size, defaults.icon_size, 0.75, 1.5);
        self.windows_delay_ms = finite(self.windows_delay_ms, defaults.windows_delay_ms, 0.0, 2000.0);
        self
    }
}

/// How a window travels into the dock when it is minimized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MinimizeEffect {
    #[default]
    Genie,
    Scale,
}

/// What the Dock's Finder icon (the first one) opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FinderApp {
    /// Macify's own Finder.
    #[default]
    Macify,
    /// Windows' File Explorer; its windows then sit under the Finder icon.
    Explorer,
}

/// The tone of the Dock's icon tiles, as in iOS 18's Customize sheet. It combines with `icon_glass` (iOS 26's
/// Clear icons) and `icon_tinted` (one colour): Dark + Clear, Clear + Tinted, Light + Tinted and so on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IconStyle {
    /// The apps' own icons (with Glass: a clear tile; with Tinted: a dark one).
    #[default]
    #[serde(alias = "clear")]
    Default,
    /// Light tiles; a white symbol on a coloured plate takes the plate's colour.
    Light,
    /// Dark tiles; the artwork keeps its colours.
    #[serde(alias = "tinted")]
    Dark,
}

/// Tahoe Dock preferences (vexar). Ranges are the ones the dock was built around.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DockSettings {
    pub size: f32,
    pub magnification: f32,
    pub hover_range: f32,
    pub spacing: f32,
    pub frost: f32,
    pub labels: bool,
    pub indicators: bool,
    pub bounce: bool,
    pub reduced_motion: bool,
    pub window_effects: bool,
    pub window_effect_ms: f32,
    /// Magnification can be switched off without losing the chosen strength.
    pub magnification_enabled: bool,
    /// Slide the dock off the screen edge and bring it back when the pointer touches the edge.
    pub autohide: bool,
    /// Show recently used apps that are not pinned and not running.
    pub show_recents: bool,
    pub minimize_effect: MinimizeEffect,
    pub finder_app: FinderApp,
    pub icon_style: IconStyle,
    /// Liquid Glass tiles: every icon a lens in the Dock's glass, the plate see-through.
    pub icon_glass: bool,
    /// The symbols in one colour (`icon_tint_hue`, `icon_tint_saturation`).
    pub icon_tinted: bool,
    /// The colour of Tinted icons: hue in degrees and saturation 0..1 (iOS 18's two sliders).
    pub icon_tint_hue: f32,
    pub icon_tint_saturation: f32,
    /// Rest the pointer on an app with two or more windows to pick one of them in a frame over its icon.
    pub window_previews: bool,
    /// How long the pointer rests on the icon before the frame opens.
    pub window_preview_delay_ms: f32,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            size: 1.0,
            magnification: 1.7,
            hover_range: 170.0,
            spacing: 14.0,
            frost: 0.10,
            labels: true,
            indicators: true,
            bounce: true,
            reduced_motion: false,
            window_effects: true,
            window_effect_ms: 380.0,
            magnification_enabled: true,
            autohide: false,
            show_recents: true,
            minimize_effect: MinimizeEffect::Genie,
            finder_app: FinderApp::Macify,
            icon_style: IconStyle::Default,
            icon_glass: false,
            icon_tinted: false,
            icon_tint_hue: 210.0,
            icon_tint_saturation: 0.55,
            window_previews: true,
            window_preview_delay_ms: 1000.0,
        }
    }
}

impl DockSettings {
    pub fn sanitized(mut self) -> Self {
        let defaults = Self::default();
        fn finite(value: f32, fallback: f32, low: f32, high: f32) -> f32 {
            if value.is_finite() { value.clamp(low, high) } else { fallback }
        }
        self.size = finite(self.size, defaults.size, 0.6, 1.6);
        self.magnification = finite(self.magnification, defaults.magnification, 1.0, 2.2);
        self.hover_range = finite(self.hover_range, defaults.hover_range, 60.0, 360.0);
        self.spacing = finite(self.spacing, defaults.spacing, 4.0, 28.0);
        self.frost = finite(self.frost, defaults.frost, 0.0, 1.0);
        self.window_effect_ms = finite(self.window_effect_ms, defaults.window_effect_ms, 180.0, 800.0);
        self.icon_tint_hue = finite(self.icon_tint_hue, defaults.icon_tint_hue, 0.0, 360.0);
        self.icon_tint_saturation = finite(self.icon_tint_saturation, defaults.icon_tint_saturation, 0.0, 1.0);
        self.window_preview_delay_ms = finite(self.window_preview_delay_ms, defaults.window_preview_delay_ms, 200.0, 3000.0);
        self
    }
}

/// Islet preferences (vexar). The JSON names are the ones the island frontend reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IslandSettings {
    /// Run the island at all. Off, its process (and its web view) does not exist.
    pub enabled: bool,
    /// Hide the island completely while nothing is going on.
    pub hide_idle: bool,
    /// Suppress the native Windows volume flyout.
    pub hide_popup: bool,
    /// Show calls (Discord, Telegram, Teams, ...).
    pub show_calls: bool,
    /// Keep the island visible over fullscreen apps.
    pub show_in_fullscreen: bool,
    /// Artwork glow around the island.
    pub glow: bool,
    /// Look songs up online to show the "E" badge.
    pub explicit_badge: bool,
    /// "inline" | "stacked" | "minimal"
    pub compact_style: String,
}

pub const COMPACT_STYLES: [&str; 3] = ["inline", "stacked", "minimal"];

impl Default for IslandSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_idle: false,
            hide_popup: true,
            show_calls: true,
            show_in_fullscreen: false,
            glow: true,
            explicit_badge: true,
            compact_style: "inline".into(),
        }
    }
}

impl IslandSettings {
    pub fn sanitized(mut self) -> Self {
        if !COMPACT_STYLES.contains(&self.compact_style.as_str()) {
            self.compact_style = Self::default().compact_style;
        }
        self
    }
}

type Listener = Arc<dyn Fn(&Settings) + Send + Sync>;

struct Inner {
    settings: Settings,
    /// When the last unsaved change happened; `None` while the file is up to date.
    dirty: Option<Instant>,
    closed: bool,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
}

struct Shared {
    /// `None` for a mirror: the settings of another process, never read from or written to a file.
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
    wake: Condvar,
    /// Serialises snapshot-and-write so an older snapshot can never land after a newer one.
    write: Mutex<()>,
}

pub struct Store {
    shared: Arc<Shared>,
    saver: Option<JoinHandle<()>>,
}

impl Store {
    /// Open the store. A missing file is created from `initial` (the legacy import on the
    /// very first run); an unreadable one is kept as `settings.json.bad` and replaced by defaults.
    pub fn open(path: PathBuf, initial: impl FnOnce() -> Settings) -> Self {
        let (settings, dirty) = match fs::read(&path) {
            Ok(bytes) => match read_lenient(&decode(&bytes)) {
                Some((settings, dropped)) => {
                    if !dropped.is_empty() {
                        crate::log::warn(format!("settings sections reset to defaults because they were unreadable: {}", dropped.join(", ")));
                    }
                    // A file from another build or an editor (BOM, missing sections) is rewritten clean.
                    (settings.sanitized(), if dropped.is_empty() { None } else { Some(Instant::now()) })
                }
                None => {
                    crate::log::error(format!("{} is unreadable; trying the last good copy", path.display()));
                    let _ = fs::rename(&path, path.with_extension("json.bad"));
                    match fs::read(path.with_extension("json.bak")).ok().and_then(|bytes| read_lenient(&decode(&bytes))) {
                        Some((settings, _)) => (settings.sanitized(), Some(Instant::now())),
                        None => (Settings::default(), Some(Instant::now())),
                    }
                }
            },
            Err(_) => (initial().sanitized(), Some(Instant::now())),
        };
        let shared = Self::shared(Some(path), settings, dirty);
        let worker = shared.clone();
        let saver = thread::Builder::new().name("macify-settings".into()).spawn(move || saver(worker)).ok();
        Self { shared, saver }
    }

    fn shared(path: Option<PathBuf>, settings: Settings, dirty: Option<Instant>) -> Arc<Shared> {
        Arc::new(Shared {
            path,
            inner: Mutex::new(Inner { settings, dirty, closed: false, listeners: Vec::new(), next_listener: 1 }),
            wake: Condvar::new(),
            write: Mutex::new(()),
        })
    }

    /// A copy of the shell's settings for another Macify process. It changes only through [`Store::replace`] with
    /// what the shell sends; the shell is the one writer of the file.
    pub fn mirror(settings: Settings) -> Self {
        Self { shared: Self::shared(None, settings.sanitized(), None), saver: None }
    }

    pub fn is_mirror(&self) -> bool {
        self.shared.path.is_none()
    }

    /// Take over the shell's settings in a mirror. Does nothing in a store that owns its file.
    pub fn replace(&self, next: Settings) {
        if self.is_mirror() {
            self.apply(|settings| *settings = next);
        }
    }

    pub fn get(&self) -> Settings {
        self.shared.inner.lock().unwrap().settings.clone()
    }

    /// Change settings. The result is sanitized; a change that alters nothing is dropped. A mirror is left as it is
    /// (the change has to go through the shell).
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        if self.is_mirror() {
            crate::log::error("a settings change in a mirror was ignored: it has to go through the shell");
            return self.get();
        }
        self.apply(change)
    }

    fn apply(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let (next, listeners) = {
            let mut inner = self.shared.inner.lock().unwrap();
            let mut next = inner.settings.clone();
            change(&mut next);
            let next = next.sanitized();
            if next == inner.settings {
                return next;
            }
            inner.settings = next.clone();
            inner.dirty = self.shared.path.as_ref().map(|_| Instant::now());
            (next, inner.listeners.iter().map(|(_, listener)| listener.clone()).collect::<Vec<_>>())
        };
        self.shared.wake.notify_all();
        // Outside the lock, so a listener may read the store again.
        for listener in listeners {
            listener(&next);
        }
        next
    }

    /// Set one value by its dotted JSON path, e.g. `dock.size` or `island.compactStyle`.
    /// The path must exist and the value must have the right type.
    pub fn set_path(&self, path: &str, value: Value) -> Result<Settings, String> {
        if path.is_empty() || path == "version" {
            return Err(format!("'{path}' cannot be set"));
        }
        if self.is_mirror() {
            return Err("the settings are changed through Macify".into());
        }
        let mut json = serde_json::to_value(self.get()).map_err(|error| error.to_string())?;
        let pointer = format!("/{}", path.replace('.', "/"));
        *json.pointer_mut(&pointer).ok_or_else(|| format!("unknown setting '{path}'"))? = value;
        let next: Settings =
            serde_json::from_value(json).map_err(|error| format!("invalid value for '{path}': {error}"))?;
        Ok(self.update(|settings| *settings = next))
    }

    /// Put one section back to its defaults (`general`, `appearance`, `accessibility`, `dock`, `island`).
    pub fn reset_section(&self, section: &str) -> Result<Settings, String> {
        let defaults = Settings::default();
        let known = ["general", "appearance", "accessibility", "switcher", "menuBar", "tiling", "hotCorners", "finder", "spotlight", "dock", "island"];
        if !known.contains(&section) {
            return Err(format!("unknown section '{section}'"));
        }
        if self.is_mirror() {
            return Err("the settings are changed through Macify".into());
        }
        Ok(self.update(|s| match section {
            "general" => s.general = defaults.general,
            "appearance" => s.appearance = defaults.appearance,
            "accessibility" => s.accessibility = defaults.accessibility,
            "switcher" => s.switcher = defaults.switcher,
            "menuBar" => s.menu_bar = defaults.menu_bar,
            "tiling" => s.tiling = defaults.tiling,
            "hotCorners" => s.hot_corners = defaults.hot_corners,
            "finder" => s.finder = defaults.finder,
            "spotlight" => s.spotlight = defaults.spotlight,
            "dock" => s.dock = defaults.dock,
            _ => s.island = defaults.island,
        }))
    }

    /// Call `listener` after every change. Returns an id for [`Store::unsubscribe`].
    pub fn subscribe(&self, listener: impl Fn(&Settings) + Send + Sync + 'static) -> u64 {
        let mut inner = self.shared.inner.lock().unwrap();
        let id = inner.next_listener;
        inner.next_listener += 1;
        inner.listeners.push((id, Arc::new(listener)));
        id
    }

    pub fn unsubscribe(&self, id: u64) {
        self.shared.inner.lock().unwrap().listeners.retain(|(other, _)| *other != id);
    }

    /// Write pending changes now.
    pub fn flush(&self) -> io::Result<()> {
        persist(&self.shared)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.shared.inner.lock().unwrap().closed = true;
        self.shared.wake.notify_all();
        if let Some(saver) = self.saver.take() {
            let _ = saver.join();
        }
        let _ = persist(&self.shared);
    }
}

/// Text of a settings file: UTF-8 with or without a BOM, or UTF-16 (what some editors and old
/// PowerShell scripts write).
fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes([p[0], p[1]])).collect::<Vec<_>>()),
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|p| u16::from_be_bytes([p[0], p[1]])).collect::<Vec<_>>()),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `over` on top of `under`, object by object.
fn merge(under: Value, over: Value) -> Value {
    match (under, over) {
        (Value::Object(mut under), Value::Object(over)) => {
            for (key, value) in over {
                let base = under.remove(&key).unwrap_or(Value::Null);
                under.insert(key, if base.is_null() { value } else { merge(base, value) });
            }
            Value::Object(under)
        }
        (_, over) => over,
    }
}

/// Read what can be read: every section that parses is kept, one that does not falls back to its
/// defaults (and is listed). `None` only when the text is not a JSON object at all.
fn read_lenient(text: &str) -> Option<(Settings, Vec<String>)> {
    let Value::Object(file) = serde_json::from_str::<Value>(text).ok()? else { return None };
    let mut accepted = serde_json::to_value(Settings::default()).ok()?;
    let mut dropped = Vec::new();
    for (key, section) in file {
        let Some(base) = accepted.get(&key).cloned() else { continue }; // unknown to this build: kept by the writer
        if key == "version" {
            continue;
        }
        let mut trial = accepted.clone();
        trial[&key] = merge(base, section);
        if serde_json::from_value::<Settings>(trial.clone()).is_ok() {
            accepted = trial;
        } else {
            dropped.push(key);
        }
    }
    Some((serde_json::from_value(accepted).ok()?, dropped))
}

fn write_file(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    // Sections and fields this build does not know (written by a newer build) stay in the file,
    // so running another build never costs a setting.
    // (through text: an f32 turned into a Value directly would print as 0.4000000059604645)
    let ours: Value = serde_json::from_str(&serde_json::to_string(settings).map_err(io::Error::other)?).map_err(io::Error::other)?;
    let existing = fs::read(path).ok();
    let kept = existing.as_deref().and_then(|bytes| serde_json::from_str::<Value>(&decode(bytes)).ok()).unwrap_or(Value::Null);
    let merged = if kept.is_object() { merge(kept, ours) } else { ours };
    let text = serde_json::to_vec_pretty(&merged).map_err(io::Error::other)?;
    if existing.is_some() {
        let _ = fs::copy(path, path.with_extension("json.bak"));
    }
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

fn persist(shared: &Shared) -> io::Result<()> {
    let _write = shared.write.lock().unwrap();
    let snapshot = {
        let mut inner = shared.inner.lock().unwrap();
        if inner.dirty.take().is_none() {
            return Ok(());
        }
        inner.settings.clone()
    };
    match &shared.path {
        Some(path) => write_file(path, &snapshot),
        None => Ok(()),
    }
}

fn saver(shared: Arc<Shared>) {
    let mut inner = shared.inner.lock().unwrap();
    loop {
        match inner.dirty {
            None if inner.closed => return,
            None => inner = shared.wake.wait(inner).unwrap(),
            Some(since) => {
                let due = since + SAVE_DELAY;
                let now = Instant::now();
                if inner.closed || now >= due {
                    drop(inner);
                    if let Err(error) = persist(&shared) {
                        let path = shared.path.as_deref().unwrap_or(Path::new("the settings"));
                        crate::log::error(format!("could not save {}: {error}", path.display()));
                    }
                    inner = shared.inner.lock().unwrap();
                } else {
                    inner = shared.wake.wait_timeout(inner, due - now).unwrap().0;
                }
            }
        }
    }
}

static STORE: OnceLock<Store> = OnceLock::new();

/// Open the process-wide store at `%APPDATA%\Macify\settings.json`, importing the old
/// Tahoe Dock / Islet files on the very first run.
pub fn init() -> &'static Store {
    STORE.get_or_init(|| Store::open(paths::settings_file(), || legacy::import(&legacy::Dirs::system())))
}

/// In a process other than the shell: use the shell's settings, as given, from now on.
pub fn init_mirror(settings: Settings) -> &'static Store {
    STORE.get_or_init(|| Store::mirror(settings))
}

/// The settings the shell sent (JSON): sections this build cannot read fall back to their defaults.
pub fn from_value(value: &Value) -> Option<Settings> {
    read_lenient(&value.to_string()).map(|(settings, _)| settings.sanitized())
}

pub fn global() -> &'static Store {
    STORE.get().expect("settings::init() must be called before the settings are used")
}

pub fn get() -> Settings {
    global().get()
}

/// Like [`get`], but `None` before [`init`] (offscreen rendering and tests have no store).
pub fn try_get() -> Option<Settings> {
    STORE.get().map(Store::get)
}

pub fn dock() -> DockSettings {
    global().get().dock
}

pub fn island() -> IslandSettings {
    global().get().island
}

pub fn update(change: impl FnOnce(&mut Settings)) -> Settings {
    global().update(change)
}

pub fn flush() {
    if let Some(store) = STORE.get() {
        let _ = store.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("macify-core-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    #[test]
    fn first_run_writes_the_initial_settings() {
        let path = scratch("first-run");
        let mut wanted = Settings::default();
        wanted.dock.size = 1.25;
        let store = Store::open(path.clone(), || wanted.clone());
        store.flush().unwrap();
        let saved: Settings = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.dock.size, 1.25);
        drop(store);
        // The next run reads the file and ignores the (legacy) initial value.
        let again = Store::open(path, || unreachable!("file exists"));
        assert_eq!(again.get().dock.size, 1.25);
    }

    #[test]
    fn update_sanitizes_and_notifies_only_on_change() {
        let store = Store::open(scratch("update"), Settings::default);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        store.subscribe(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        let after = store.update(|settings| settings.dock.size = 9.0);
        assert_eq!(after.dock.size, 1.6, "clamped into range");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        store.update(|settings| settings.dock.size = 1.6);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no-op change is not announced");
    }

    #[test]
    fn set_path_validates_path_and_type() {
        let store = Store::open(scratch("set-path"), Settings::default);
        store.set_path("dock.magnification", serde_json::json!(2.0)).unwrap();
        store.set_path("island.compactStyle", serde_json::json!("minimal")).unwrap();
        store.set_path("general.openAtLogin", serde_json::json!(true)).unwrap();
        let now = store.get();
        assert_eq!(now.dock.magnification, 2.0);
        assert_eq!(now.island.compact_style, "minimal");
        assert!(now.general.open_at_login);

        assert!(store.set_path("dock.nope", serde_json::json!(1)).is_err(), "unknown key");
        assert!(store.set_path("dock.size", serde_json::json!("big")).is_err(), "wrong type");
        assert!(store.set_path("version", serde_json::json!(9)).is_err(), "version is read-only");
        assert_eq!(store.get(), now, "failed sets change nothing");

        // A value outside the enum falls back to the default instead of being stored.
        store.set_path("island.compactStyle", serde_json::json!("huge")).unwrap();
        assert_eq!(store.get().island.compact_style, "inline");
    }

    #[test]
    fn changes_are_saved_after_the_debounce_delay() {
        let path = scratch("debounce");
        let store = Store::open(path.clone(), Settings::default);
        store.flush().unwrap();
        store.update(|settings| settings.dock.spacing = 20.0);
        let saved = |path: &Path| -> f32 {
            serde_json::from_str::<Settings>(&fs::read_to_string(path).unwrap()).unwrap().dock.spacing
        };
        assert_eq!(saved(&path), 14.0, "not written yet");
        thread::sleep(SAVE_DELAY + Duration::from_millis(400));
        assert_eq!(saved(&path), 20.0, "written by the saver thread");
    }

    #[test]
    fn dropping_the_store_flushes_pending_changes() {
        let path = scratch("drop");
        {
            let store = Store::open(path.clone(), Settings::default);
            store.update(|settings| settings.dock.frost = 0.5);
        }
        let saved: Settings = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.dock.frost, 0.5);
    }

    #[test]
    fn a_corrupt_file_is_kept_aside_and_defaults_are_used() {
        let path = scratch("corrupt");
        fs::write(&path, "{ not json").unwrap();
        let store = Store::open(path.clone(), || unreachable!("file exists"));
        assert_eq!(store.get(), Settings::default());
        assert!(path.with_extension("json.bad").exists());
    }

    #[test]
    fn a_file_with_a_bom_is_read_not_thrown_away() {
        let path = scratch("bom");
        fs::write(&path, b"\xEF\xBB\xBF{ \"dock\": { \"size\": 1.4 }, \"switcher\": { \"enabled\": true } }").unwrap();
        let store = Store::open(path.clone(), || unreachable!("file exists"));
        assert_eq!(store.get().dock.size, 1.4);
        assert!(store.get().switcher.enabled);
        assert!(!path.with_extension("json.bad").exists());
    }

    #[test]
    fn a_utf16_file_is_read_too() {
        let path = scratch("utf16");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("{ \"dock\": { \"size\": 1.2 } }".encode_utf16().flat_map(|u| u.to_le_bytes()));
        fs::write(&path, bytes).unwrap();
        assert_eq!(Store::open(path, || unreachable!()).get().dock.size, 1.2);
    }

    #[test]
    fn the_finder_icon_opens_macify_finder_unless_explorer_is_chosen() {
        let path = scratch("finder-app");
        fs::write(&path, r#"{ "dock": { "size": 1.1 } }"#).unwrap();
        assert_eq!(Store::open(path.clone(), || unreachable!()).get().dock.finder_app, FinderApp::Macify);
        fs::write(&path, r#"{ "dock": { "finderApp": "explorer" } }"#).unwrap();
        assert_eq!(Store::open(path, || unreachable!()).get().dock.finder_app, FinderApp::Explorer);
    }

    #[test]
    fn one_broken_section_costs_only_that_section() {
        let path = scratch("section");
        fs::write(&path, r#"{ "dock": { "size": "huge" }, "finder": { "showHidden": true } }"#).unwrap();
        let store = Store::open(path, || unreachable!());
        assert_eq!(store.get().dock, DockSettings::default());
        assert!(store.get().finder.show_hidden);
    }

    #[test]
    fn tiling_and_hot_corners_without_a_panel_are_off() {
        let path = scratch("no-panel");
        fs::write(&path, r#"{ "tiling": { "enabled": true }, "hotCorners": { "topLeft": "missionControl" } }"#).unwrap();
        let settings = Store::open(path, || unreachable!()).get();
        assert!(!settings.tiling.enabled);
        assert!(!settings.hot_corners.any());
    }

    #[test]
    fn settings_of_a_newer_build_survive_being_saved_by_this_one() {
        let path = scratch("newer");
        fs::write(&path, r#"{ "dock": { "size": 1.3, "futureOption": 7 }, "futureSection": { "a": 1 } }"#).unwrap();
        {
            let store = Store::open(path.clone(), || unreachable!());
            store.update(|s| s.dock.frost = 0.4);
        }
        let saved: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["dock"]["futureOption"], 7);
        assert_eq!(saved["futureSection"]["a"], 1);
        assert_eq!(saved["dock"]["frost"], 0.4);
        assert_eq!(saved["dock"]["size"], 1.3);
    }

    #[test]
    fn a_totally_corrupt_file_falls_back_to_the_last_good_copy() {
        let path = scratch("backup");
        {
            let store = Store::open(path.clone(), Settings::default);
            store.update(|s| s.dock.size = 1.5);
            store.flush().unwrap();
            store.update(|s| s.dock.size = 1.6);
            store.flush().unwrap(); // the first write is now settings.json.bak
        }
        fs::write(&path, "{ broken").unwrap();
        let store = Store::open(path, || unreachable!());
        assert_eq!(store.get().dock.size, 1.5);
    }

    #[test]
    fn appearance_and_accessibility_round_trip_through_set_path() {
        let store = Store::open(scratch("appearance"), Settings::default);
        assert_eq!(store.get().appearance.mode, AppearanceMode::Auto);
        store.set_path("appearance.mode", serde_json::json!("dark")).unwrap();
        store.set_path("appearance.liquidGlass", serde_json::json!(0.8)).unwrap();
        store.set_path("accessibility.reduceTransparency", serde_json::json!(true)).unwrap();
        let now = store.get();
        assert_eq!(now.appearance.mode, AppearanceMode::Dark);
        assert_eq!(now.appearance.liquid_glass, 0.8);
        assert!(now.accessibility.reduce_transparency && !now.accessibility.increase_contrast);
        assert!(store.set_path("appearance.mode", serde_json::json!("sepia")).is_err(), "unknown mode");
        let clamped = store.set_path("appearance.liquidGlass", serde_json::json!(7.0)).unwrap();
        assert_eq!(clamped.appearance.liquid_glass, 1.0);
    }

    #[test]
    fn a_section_can_be_reset_and_a_bad_color_falls_back() {
        let store = Store::open(scratch("reset"), Settings::default);
        store.update(|s| { s.dock.size = 1.4; s.island.glow = false; });
        store.reset_section("dock").unwrap();
        assert_eq!(store.get().dock, DockSettings::default());
        assert!(!store.get().island.glow, "other sections are untouched");
        assert!(store.reset_section("nope").is_err());
        store.set_path("appearance.accentColor", serde_json::json!("not a color")).unwrap();
        assert_eq!(store.get().appearance.accent_color, "#7f9db9");
        store.set_path("appearance.accentColor", serde_json::json!("#AABBCC")).unwrap();
        assert_eq!(store.get().appearance.accent_color, "#aabbcc");
    }

    fn leaves(prefix: &str, value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => map.iter().for_each(|(k, v)| leaves(&if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") }, v, out)),
            _ => out.push(prefix.to_owned()),
        }
    }

    /// `apps/settings/src/panels.json` is the Settings window. Every row must point at a real setting and
    /// stay inside its range, and every setting must be reachable from some row.
    #[test]
    fn the_settings_window_description_matches_the_settings_schema() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/settings/src/panels.json");
        let description: Value = serde_json::from_str(&fs::read_to_string(&file).expect("panels.json")).expect("valid json");
        let store = Store::open(scratch("panels"), Settings::default);
        let mut all = Vec::new();
        leaves("", &serde_json::to_value(Settings::default()).unwrap(), &mut all);
        let mut shown = std::collections::BTreeSet::new();
        let mut resets = Vec::new();
        for panel in description["panels"].as_array().unwrap() {
            for group in panel["groups"].as_array().into_iter().flatten() {
                for row in group["rows"].as_array().unwrap() {
                    let control = row["control"].as_str().unwrap();
                    if control == "reset" {
                        resets.push(row["section"].as_str().unwrap().to_owned());
                        continue;
                    }
                    let path = row["path"].as_str().unwrap_or_else(|| panic!("row without a path: {row}"));
                    assert!(all.iter().any(|leaf| leaf == path), "the Settings window shows '{path}', which does not exist");
                    shown.insert(path.to_owned());
                    let close = |a: &Value, b: f64| (a.as_f64().unwrap() - b).abs() < 1e-4;
                    match control {
                        "slider" | "stepper" => {
                            for bound in [row["min"].as_f64().unwrap(), row["max"].as_f64().unwrap()] {
                                let now = store.set_path(path, serde_json::json!(bound)).unwrap();
                                let stored = serde_json::to_value(now).unwrap().pointer(&format!("/{}", path.replace('.', "/"))).cloned().unwrap();
                                assert!(close(&stored, bound), "{path}: {bound} is outside the allowed range (stored {stored})");
                            }
                        }
                        "toggle" => { store.set_path(path, serde_json::json!(true)).unwrap(); store.set_path(path, serde_json::json!(false)).unwrap(); }
                        "segmented" | "popup" | "iconstyle" => {
                            for option in row["options"].as_array().unwrap() {
                                let value = option[0].clone();
                                let now = store.set_path(path, value.clone()).unwrap();
                                let stored = serde_json::to_value(now).unwrap().pointer(&format!("/{}", path.replace('.', "/"))).cloned().unwrap();
                                assert_eq!(stored, value, "{path}: option {value} was not accepted");
                            }
                        }
                        "color" => { store.set_path(path, serde_json::json!("#336699")).unwrap(); }
                        other => panic!("unknown control '{other}'"),
                    }
                }
            }
        }
        for leaf in all.iter().filter(|leaf| *leaf != "version" && !leaf.starts_with("tiling.") && !leaf.starts_with("hotCorners.")) {
            assert!(shown.contains(leaf), "the setting '{leaf}' cannot be changed from the Settings window");
        }
        for section in resets {
            store.reset_section(&section).expect("reset sections exist");
        }
    }

    #[test]
    fn a_mirror_changes_only_with_what_the_shell_sends() {
        let store = Store::mirror(Settings::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        store.subscribe(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        store.update(|settings| settings.dock.size = 1.3);
        assert_eq!(store.get(), Settings::default(), "a local change is ignored");
        assert!(store.set_path("dock.size", serde_json::json!(1.3)).is_err());
        assert!(store.reset_section("dock").is_err());
        let mut sent = Settings::default();
        sent.dock.size = 1.3;
        store.replace(sent.clone());
        store.replace(sent.clone());
        assert_eq!(store.get(), sent);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        store.flush().unwrap();
    }

    #[test]
    fn settings_sent_as_json_are_read_section_by_section() {
        let settings = from_value(&serde_json::json!({ "dock": { "size": 9.0 }, "island": { "compactStyle": 4 }, "new": 1 })).unwrap();
        assert_eq!(settings.dock.size, 1.6, "clamped");
        assert_eq!(settings.island, IslandSettings::default());
        assert!(from_value(&serde_json::json!([1])).is_none());
    }

    #[test]
    fn replacing_does_nothing_to_a_store_with_a_file() {
        let store = Store::open(scratch("not-mirror"), Settings::default);
        let mut other = Settings::default();
        other.dock.size = 1.2;
        store.replace(other);
        assert_eq!(store.get(), Settings::default());
    }

    #[test]
    fn old_files_without_new_sections_still_load() {
        let path = scratch("forward");
        fs::write(&path, r#"{ "version": 1, "dock": { "size": 1.2 } }"#).unwrap();
        let store = Store::open(path, || unreachable!());
        assert_eq!(store.get().dock.size, 1.2);
        assert_eq!(store.get().island, IslandSettings::default());
    }
}
