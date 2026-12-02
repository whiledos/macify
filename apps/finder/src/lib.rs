//! Macify's native Finder application: state machine, event handling, navigation,
//! context menus, shortcuts, drag & drop, and offline tests.

use std::{
    any::Any,
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use macify_core::settings::{FinderSettings, FinderView};
use macify_files::{
    info::Info,
    listing::Entry,
    ops,
    places::{self, Places},
    preview::NativePreview,
    sort::{GroupBy, SortKey},
};
use macify_ui::{
    App, Breakpoint, Cx, Event, Key, Lang, MenuItem, Mods, Node, Pixels, Point, Symbol, ViewCx,
};
use serde_json::Value;

pub mod model;
mod view;

use model::{
    BatchModal, DragState, FinderBackend, GridRow, InfoState, ListRow, MillerColumn, PersistedState, QuickLookState,
    RenameState, SavedPin, SmartModal, TAG_COLORS, Tab, Toast, VIRTUAL_RECENTS, VIRTUAL_SMART_PREFIX,
    VIRTUAL_TAG_PREFIX, VIRTUAL_TRASH, auto_fit_column_width, folder_title, icon_columns, is_virtual, now_unix,
    same_path, stem_bytes,
};

const MAX_IMAGES: usize = 512;

/// The drive or network share a path is on.
fn volume(path: &Path) -> String {
    path.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Asynchronous updates sent from background workers in `app/apps/src/finder.rs`.
#[derive(Debug)]
pub enum FinderMsg {
    DirLoaded {
        token: u64,
        tab: u64,
        path: String,
        entries: Result<Vec<Entry>, String>,
        free_space: Option<u64>,
    },
    SubfolderLoaded {
        tab: u64,
        parent: String,
        entries: Vec<Entry>,
    },
    ColumnsLoaded {
        token: u64,
        tab: u64,
        columns: Vec<(String, Vec<Entry>, Option<String>)>,
    },
    SearchUpdated {
        token: u64,
        tab: u64,
        entries: Vec<Entry>,
        complete: bool,
    },
    PreviewLoaded {
        token: u64,
        path: String,
        preview: NativePreview,
    },
    InfoLoaded {
        token: u64,
        path: String,
        info: Info,
        final_update: bool,
    },
    IconLoaded {
        key: String,
        pixels: Pixels,
    },
    /// The system has no picture for this one: do not ask again.
    IconFailed {
        key: String,
    },
    /// The request was dropped from a full queue: it may be asked again.
    IconDropped {
        key: String,
    },
    /// The window and its backend are ready: read the first folder.
    Opened,
    DirChanged {
        overflow: bool,
    },
    OpDone {
        message: Option<String>,
        error: Option<String>,
        refresh: bool,
        new_folder_path: Option<String>,
        undo_label: Option<String>,
        cut_paths: Option<Vec<String>>,
    },
    TagsUpdated,
    SettingsChanged(FinderSettings),
    PlacesUpdated(Places),
    Navigate(Option<String>),
}

pub struct FinderApp {
    pub settings: FinderSettings,
    pub lang: Lang,
    pub places: Places,
    pub state: PersistedState,
    pub state_file: Option<PathBuf>,
    pub utc_offset: i64,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub next_tab_id: u64,
    pub next_token: u64,
    pub sidebar_open: bool,
    pub preview_open: bool,
    pub editing_path: bool,
    pub path_input: String,
    pub renaming: Option<RenameState>,
    pub pending_rename: Option<String>,
    pub quicklook: Option<QuickLookState>,
    pub info: Option<InfoState>,
    pub batch: Option<BatchModal>,
    pub smart_modal: Option<SmartModal>,
    pub gallery_preview: Option<(String, NativePreview)>,
    pub inspector_summary: Option<String>,
    pub cut_paths: HashSet<String>,
    pub images: HashMap<String, Pixels>,
    pub image_order: VecDeque<String>,
    pub pending_icons: HashSet<String>,
    pub failed_icons: HashSet<String>,
    pub drag: Option<DragState>,
    /// An item of a multiple selection was pressed: it becomes the only one if the press ends without a drag.
    pub pending_single: Option<String>,
    pub column_resize: Option<(usize, f32)>,
    pub typeahead: (String, Instant),
    pub undo_label: Option<String>,
    pub toast: Option<Toast>,
    pub toast_until: Option<Instant>,
    pub last_preview_req: Option<String>,
    pub backend: Box<dyn FinderBackend>,
}

impl FinderApp {
    pub fn new(
        settings: FinderSettings,
        start_path: Option<String>,
        state_file: Option<PathBuf>,
        mut backend: Box<dyn FinderBackend>,
    ) -> Self {
        let state = state_file.as_deref().map(PersistedState::load).unwrap_or_else(PersistedState::default_with_columns);
        let places = backend.places();
        let initial = start_path
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| places::start_folder(settings.new_window).to_string_lossy().into_owned());
        let sidebar_open = state.sidebar_open.unwrap_or(true);
        let preview_open = state.preview_open.unwrap_or(false);

        let mut tab = Tab::new(1, initial, &settings);
        tab.view = state.view_of(&tab.location).unwrap_or(tab.view);
        tab.loading = true;
        let undo_label = backend.undo_label();

        let mut app = Self {
            settings,
            lang: Lang::English,
            places,
            state,
            state_file,
            utc_offset: macify_files::text::utc_offset_seconds(),
            tabs: vec![tab],
            active_tab: 0,
            next_tab_id: 2,
            next_token: 2,
            sidebar_open,
            preview_open,
            editing_path: false,
            path_input: String::new(),
            renaming: None,
            pending_rename: None,
            quicklook: None,
            info: None,
            batch: None,
            smart_modal: None,
            gallery_preview: None,
            inspector_summary: None,
            cut_paths: HashSet::new(),
            images: HashMap::new(),
            image_order: VecDeque::new(),
            pending_icons: HashSet::new(),
            failed_icons: HashSet::new(),
            drag: None,
            pending_single: None,
            column_resize: None,
            typeahead: (String::new(), Instant::now()),
            undo_label,
            toast: None,
            toast_until: None,
            last_preview_req: None,
            backend,
        };
        app.load_active_tab();
        app
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active_tab]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active_tab]
    }

    fn alloc_token(&mut self) -> u64 {
        let t = self.next_token;
        self.next_token += 1;
        t
    }

    pub fn prepare_frame(&mut self, cx: &ViewCx) {
        if let Some(until) = self.toast_until
            && Instant::now() >= until
        {
            self.toast = None;
            self.toast_until = None;
        }
        let show_sidebar = self.sidebar_open && cx.breakpoint() != Breakpoint::Narrow;
        let side_w = if !show_sidebar {
            0.0
        } else if cx.breakpoint() == Breakpoint::Compact {
            view::SIDEBAR_COMPACT
        } else {
            view::SIDEBAR_WIDE
        };
        let show_inspector = self.preview_open
            && cx.breakpoint() != Breakpoint::Narrow
            && self.tab().view != FinderView::Columns
            && self.tab().primary_selected().is_some();
        let insp_w = if show_inspector { view::INSPECTOR_W } else { 0.0 };
        let stage_w = (cx.size.w - side_w - insp_w).max(200.0);

        if self.tab().view == FinderView::Icons {
            let tile_size = (64.0 * self.settings.icon_size).clamp(42.0, 124.0);
            let tile_w = (tile_size + 36.0).clamp(88.0, 160.0);
            let cols = icon_columns(stage_w, tile_w, 12.0);
            if cols != self.tab().grid_columns {
                self.tab_mut().rebuild_grid(cols);
            }
        }

        // Request preview automatically for Inspector or Gallery
        let need_pv_for = if self.tab().view == FinderView::Gallery || show_inspector {
            self.tab().primary_selected().or_else(|| self.tab().entries.first()).map(|e| e.path.clone())
        } else {
            None
        };
        if let Some(path) = need_pv_for
            && self.last_preview_req.as_deref() != Some(path.as_str())
        {
            self.last_preview_req = Some(path.clone());
            let token = self.alloc_token();
            self.backend.preview(token, path);
        }
    }

    pub fn icon_key(&self, path: &str, size: u32, thumb: bool) -> String {
        if thumb {
            format!("t{size}:{path}")
        } else {
            format!("i{size}:{path}")
        }
    }

    pub fn ensure_icon(&mut self, key: &str, path: &str, size: u32, thumb: bool) {
        if self.images.contains_key(key) || self.pending_icons.contains(key) || self.failed_icons.contains(key) {
            return;
        }
        if self.pending_icons.len() >= 64 {
            return;
        }
        self.pending_icons.insert(key.to_owned());
        self.backend.request_icon(key.to_owned(), path.to_owned(), size, thumb);
    }

    fn cache_image(&mut self, key: String, pixels: Pixels) {
        self.pending_icons.remove(&key);
        if self.images.len() >= MAX_IMAGES
            && let Some(evicted) = self.image_order.pop_front()
        {
            self.images.remove(&evicted);
        }
        self.image_order.push_back(key.clone());
        self.images.insert(key, pixels);
    }

    fn toast(&mut self, message: impl Into<String>, error: bool) {
        self.toast = Some(Toast { message: message.into(), error });
        self.toast_until = Some(Instant::now() + Duration::from_secs(3));
    }

    /// Take in what other Finder windows have saved: they all share one file.
    fn reload_state(&mut self) {
        if let Some(file) = &self.state_file
            && file.exists()
        {
            self.state = PersistedState::load(file);
        }
    }

    /// Change what the windows share (pins, recents, smart folders, widths) without losing another window's change.
    fn change_state(&mut self, change: impl FnOnce(&mut PersistedState)) {
        self.reload_state();
        change(&mut self.state);
        self.state.sidebar_open = Some(self.sidebar_open);
        self.state.preview_open = Some(self.preview_open);
        if let Some(file) = &self.state_file {
            self.state.save(file);
        }
        self.backend.save_state(&self.state);
    }

    fn persist(&mut self) {
        self.change_state(|_| {});
    }

    fn save_column_width(&mut self, idx: usize, width: f32) {
        self.change_state(|state| {
            if state.column_widths.len() <= idx {
                state.column_widths.resize(idx + 1, 220.0);
            }
            state.column_widths[idx] = width;
        });
    }

    fn set_title(&self, cx: &mut Cx) {
        let lang = self.lang;
        cx.title(folder_title(&self.tab().location, &self.state.smart_folders, &|s| lang.text(s)));
    }

    /// A folder opens in the view it was last seen in.
    fn apply_view_of_folder(&mut self) {
        if let Some(view) = self.state.view_of(&self.tab().location) {
            self.tab_mut().view = view;
        }
    }

    /// Show the active tab's place anew: after navigating to it or switching to it.
    pub fn load_active_tab(&mut self) {
        let tab_idx = self.active_tab;
        self.tabs[tab_idx].loading = true;
        self.tabs[tab_idx].error = None;
        self.tabs[tab_idx].dirty = false;
        self.renaming = None;
        self.editing_path = false;
        self.pending_single = None;
        self.failed_icons.clear();
        self.request_listing();
    }

    /// Ask for the active tab's contents, leaving alone what the person is doing in it (a rename, the path field).
    fn request_listing(&mut self) {
        let token = self.alloc_token();
        let tab_idx = self.active_tab;
        let tab_id = self.tabs[tab_idx].id;
        let location = self.tabs[tab_idx].location.clone();
        let view = self.tabs[tab_idx].view;
        let show_hidden = self.settings.show_hidden;

        self.tabs[tab_idx].list_token = token;
        self.tabs[tab_idx].in_flight = true;
        self.last_preview_req = None;

        if location == VIRTUAL_TRASH {
            self.tabs[tab_idx].loading = false;
            self.tabs[tab_idx].raw_entries.clear();
            self.tabs[tab_idx].rebuild(&self.settings, now_unix(), self.utc_offset);
            self.backend.watch(None);
            self.backend.open_recycle_bin();
            return;
        }
        if location == VIRTUAL_RECENTS {
            self.backend.watch(None);
            self.backend.load_recents(token, tab_id, self.state.recents.clone(), show_hidden);
            return;
        }
        if let Some(tag) = location.strip_prefix(VIRTUAL_TAG_PREFIX) {
            self.backend.watch(None);
            self.backend.load_tag(token, tab_id, tag.to_owned());
            return;
        }
        if let Some(id) = location.strip_prefix(VIRTUAL_SMART_PREFIX) {
            self.backend.watch(None);
            if let Some(rule) = self.state.smart_folders.iter().find(|s| s.id == id).cloned() {
                self.backend.load_smart(token, tab_id, rule);
            } else {
                self.tabs[tab_idx].loading = false;
                self.tabs[tab_idx].raw_entries.clear();
                self.tabs[tab_idx].rebuild(&self.settings, now_unix(), self.utc_offset);
            }
            return;
        }

        if view == FinderView::Columns && !location.is_empty() {
            let crumbs = places::breadcrumbs(Path::new(&location));
            let paths: Vec<String> = crumbs.into_iter().map(|c| c.path).collect();
            self.backend.watch(Some(location.clone()));
            self.backend.load_columns(token, tab_id, paths, show_hidden);
            self.backend.list(token, tab_id, location, show_hidden);
        } else {
            self.backend.watch((!location.is_empty()).then_some(location.clone()));
            self.backend.list(token, tab_id, location, show_hidden);
            // folders opened in the list may have changed too
            let open: Vec<String> = self.tabs[tab_idx].expanded.keys().cloned().collect();
            for folder in open {
                self.backend.load_subfolder(tab_id, folder, show_hidden);
            }
        }
    }

    pub fn navigate(&mut self, path: String, cx: &mut Cx) {
        if path == VIRTUAL_TRASH {
            self.backend.open_recycle_bin();
            return;
        }
        self.tab_mut().search_query.clear();
        self.tab_mut().search_active = false;
        self.tab_mut().navigate(path);
        self.apply_view_of_folder();
        self.load_active_tab();
        let list_id = self.active_list_id();
        cx.scroll_top(list_id);
        self.set_title(cx);
    }

    fn active_list_id(&self) -> &'static str {
        match self.tab().view {
            FinderView::Icons => "finder-icons",
            FinderView::Columns if self.tab().shows_columns() => "miller-scroll",
            FinderView::Gallery => "gallery-strip",
            FinderView::List | FinderView::Columns => "finder-list",
        }
    }

    fn refresh(&mut self) {
        let tab = self.tab();
        if tab.search_active && !tab.search_query.trim().is_empty() {
            self.run_search();
        } else {
            self.request_listing();
        }
    }

    fn go_back(&mut self, cx: &mut Cx) {
        if self.tab_mut().back().is_some() {
            self.apply_view_of_folder();
            self.load_active_tab();
            self.set_title(cx);
        }
    }

    fn go_forward(&mut self, cx: &mut Cx) {
        if self.tab_mut().forward().is_some() {
            self.apply_view_of_folder();
            self.load_active_tab();
            self.set_title(cx);
        }
    }

    fn go_up(&mut self, cx: &mut Cx) {
        let loc = self.tab().location.clone();
        if is_virtual(&loc) {
            if loc.is_empty() {
                return;
            }
            self.navigate(String::new(), cx);
            return;
        }
        if let Some(parent) = places::parent(Path::new(&loc)) {
            self.navigate(parent.to_string_lossy().into_owned(), cx);
        }
    }

    fn run_search(&mut self) {
        let token = self.alloc_token();
        let tab_idx = self.active_tab;
        let query = self.tabs[tab_idx].search_query.trim().to_owned();
        if query.is_empty() {
            self.tabs[tab_idx].search_active = false;
            self.load_active_tab();
            return;
        }
        self.tabs[tab_idx].search_active = true;
        self.tabs[tab_idx].search_token = token;
        self.tabs[tab_idx].loading = true;
        self.tabs[tab_idx].search_complete = false;
        let root = if self.tabs[tab_idx].search_scope_all || is_virtual(&self.tabs[tab_idx].location) {
            places::home().to_string_lossy().into_owned()
        } else {
            self.tabs[tab_idx].location.clone()
        };
        if self.tabs[tab_idx].search_root.is_none() {
            self.tabs[tab_idx].search_root = Some(self.tabs[tab_idx].location.clone());
        }
        self.backend.search(token, self.tabs[tab_idx].id, root, query, self.settings.show_hidden);
    }

    fn open_entry(&mut self, entry: &Entry, cx: &mut Cx) {
        self.change_state(|state| state.push_recent(&entry.path));
        if entry.is_dir {
            self.navigate(entry.path.clone(), cx);
        } else {
            self.backend.open(Path::new(&entry.path));
        }
    }

    fn open_selection(&mut self, cx: &mut Cx) {
        let sel = self.tab().selected_entries();
        if sel.is_empty() {
            return;
        }
        if sel.len() == 1 {
            let item = sel.into_iter().next().unwrap();
            self.open_entry(&item, cx);
        } else {
            for item in &sel {
                self.change_state(|state| state.push_recent(&item.path));
                self.backend.open(Path::new(&item.path));
            }
        }
    }

    fn new_tab(&mut self, location: Option<String>, cx: &mut Cx) {
        let target = location.unwrap_or_else(|| self.tab().location.clone());
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let tab = Tab::new(id, target, &self.settings);
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.apply_view_of_folder();
        self.load_active_tab();
        self.set_title(cx);
    }

    fn close_tab(&mut self, tab_id: u64, cx: &mut Cx) {
        if self.tabs.len() <= 1 {
            cx.close();
            return;
        }
        if let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.tabs.remove(pos);
            if pos < self.active_tab || self.active_tab >= self.tabs.len() {
                self.active_tab -= 1;
            }
            self.load_active_tab();
            self.set_title(cx);
        }
    }

    fn switch_view(&mut self, view: FinderView, cx: &mut Cx) {
        self.tab_mut().view = view;
        self.settings.default_view = view;
        self.backend.set_setting("finder.defaultView", serde_json::to_value(view).unwrap_or(Value::Null));
        let location = self.tab().location.clone();
        self.change_state(|state| state.note_view(&location, view));
        if view == FinderView::Columns {
            self.load_active_tab();
            cx.scroll_end("miller-scroll");
        } else {
            let now = now_unix();
            let offset = self.utc_offset;
            let settings = self.settings;
            self.tab_mut().rebuild(&settings, now, offset);
        }
    }

    fn begin_rename(&mut self, cx: &mut Cx) {
        let Some(entry) = self.tab().primary_selected().cloned() else { return };
        if is_virtual(&entry.path) || places::parent(Path::new(&entry.path)).is_none_or(|p| p.as_os_str().is_empty()) {
            return;
        }
        let stem = stem_bytes(&entry.name, entry.is_dir);
        self.renaming = Some(RenameState { path: entry.path.clone(), value: entry.name.clone(), is_dir: entry.is_dir });
        cx.focus_range("inline-rename", 0, stem);
    }

    fn commit_rename(&mut self) {
        let Some(ren) = self.renaming.take() else { return };
        let trimmed = ren.value.trim();
        let old_name = Path::new(&ren.path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if trimmed.is_empty() || trimmed == old_name {
            return;
        }
        if let Err(msg) = ops::check_name(trimmed) {
            self.toast(msg, true);
            return;
        }
        self.backend.rename(PathBuf::from(&ren.path), trimmed.to_owned());
    }

    fn toggle_quicklook(&mut self, cx: &mut Cx) {
        if self.quicklook.is_some() {
            self.quicklook = None;
            return;
        }
        let Some(entry) = self.tab().primary_selected().cloned() else { return };
        let token = self.alloc_token();
        self.quicklook = Some(QuickLookState {
            path: entry.path.clone(),
            name: entry.name.clone(),
            kind: entry.kind.clone(),
            ext: entry.ext.clone(),
            preview: None,
            loading: true,
            token,
        });
        self.backend.preview(token, entry.path);
        cx.focus("modal-close");
    }

    fn move_quicklook(&mut self, delta: isize) {
        if self.quicklook.is_none() {
            return;
        }
        let entry = {
            let visible = self.tab().visible();
            let Some(last) = visible.len().checked_sub(1) else { return };
            let current = self.tab().primary_selected().and_then(|e| visible.iter().position(|x| x.path == e.path)).unwrap_or(0);
            let next = if delta > 0 { (current + 1).min(last) } else { current.saturating_sub(1) };
            if next == current {
                return;
            }
            visible[next].clone()
        };
        self.tab_mut().select_entry(&entry.path, false, false);
        let token = self.alloc_token();
        self.quicklook = Some(QuickLookState {
            path: entry.path.clone(),
            name: entry.name.clone(),
            kind: entry.kind,
            ext: entry.ext,
            preview: None,
            loading: true,
            token,
        });
        self.backend.preview(token, entry.path);
    }

    fn open_info(&mut self, cx: &mut Cx) {
        let target = self
            .tab()
            .primary_selected()
            .map(|e| e.path.clone())
            .filter(|_| !self.tab().selected.is_empty())
            .unwrap_or_else(|| self.tab().location.clone());
        if target.is_empty() || is_virtual(&target) {
            return;
        }
        let token = self.alloc_token();
        let tags = self.backend.tags_of(Path::new(&target));
        self.info = Some(InfoState { path: target.clone(), info: None, calculating: true, tags, token });
        self.backend.info(token, target.clone(), true);
        self.backend.info(token, target, false);
        cx.focus("modal-close");
    }

    fn open_sort_menu(&self, owner: &str, cx: &mut Cx) {
        let t = |s: &str| self.lang.text(s).to_owned();
        let sort_key = self.tab().sort.key;
        let asc = self.tab().sort.ascending;
        let grp = self.tab().group_by;
        let mut items = vec![
            MenuItem::header(t("Sort By")),
            MenuItem::action("sort:name", t("Name")).checked(sort_key == SortKey::Name),
            MenuItem::action("sort:kind", t("Kind")).checked(sort_key == SortKey::Kind),
            MenuItem::action("sort:modified", t("Date Modified")).checked(sort_key == SortKey::Modified),
            MenuItem::action("sort:created", t("Date Created")).checked(sort_key == SortKey::Created),
            MenuItem::action("sort:size", t("Size")).checked(sort_key == SortKey::Size),
            MenuItem::action("sort:dir", if asc { t("Ascending") } else { t("Descending") }).checked(true),
            MenuItem::separator(),
            MenuItem::header(t("Group By")),
            MenuItem::action("group:none", t("None")).checked(grp == GroupBy::None),
            MenuItem::action("group:name", t("Name")).checked(grp == GroupBy::Name),
            MenuItem::action("group:kind", t("Kind")).checked(grp == GroupBy::Kind),
            MenuItem::action("group:modified", t("Date Modified")).checked(grp == GroupBy::Modified),
            MenuItem::action("group:size", t("Size")).checked(grp == GroupBy::Size),
        ];
        if self.tab().view == FinderView::Columns {
            items.push(MenuItem::separator());
            items.push(MenuItem::action("cols:autofit-all", t("Auto-Fit All Columns")));
            items.push(MenuItem::action("cols:reset", t("Reset Column Widths")));
        }
        cx.menu_under(owner, items);
    }

    fn open_tags_menu(&self, owner: Option<&str>, at: Point, cx: &mut Cx) {
        let sel = self.tab().selected_entries();
        let mut active_tags = HashSet::new();
        for e in &sel {
            for t in &e.tags {
                active_tags.insert(t.as_str());
            }
        }
        let dots = TAG_COLORS
            .iter()
            .map(|(id, name, color)| (format!("ctx-tag:{id}"), *color, active_tags.contains(id), self.lang.text(name).to_owned()))
            .collect();
        let items = vec![MenuItem::header(self.lang.text("Tags")), MenuItem::dots(dots)];
        match owner {
            Some(o) => cx.menu_under(o, items),
            None => cx.menu(at, items),
        }
    }

    fn open_more_menu(&self, owner: &str, cx: &mut Cx) {
        let t = |s: &str| self.lang.text(s).to_owned();
        let writable = !is_virtual(&self.tab().location) && !self.tab().search_active;
        let sel_len = self.tab().selected.len();
        let has_sel = sel_len > 0;
        let undo_text = self
            .undo_label
            .as_deref()
            .map_or_else(|| t("Undo"), |lbl| format!("{} {}", t("Undo"), t(lbl)));
        let mut items = vec![
            MenuItem::action("ctx:new-window", t("New Window")).shortcut("Ctrl+N"),
            MenuItem::action("ctx:new-tab", t("New Tab")).shortcut("Ctrl+T"),
            MenuItem::separator(),
            MenuItem::action("ctx:copy", t("Copy")).shortcut("Ctrl+C").enabled(has_sel),
            MenuItem::action("ctx:cut", t("Cut")).shortcut("Ctrl+X").enabled(has_sel),
            MenuItem::action("ctx:paste", t("Paste")).shortcut("Ctrl+V").enabled(writable && self.backend.clipboard_has_files()),
            MenuItem::action("ctx:duplicate", t("Duplicate")).shortcut("Ctrl+D").enabled(has_sel && writable),
        ];
        if sel_len >= 2 {
            items.push(MenuItem::action("ctx:batch-rename", format!("{} ({sel_len})…", t("Rename Items"))));
        } else if sel_len == 1 {
            items.push(MenuItem::action("ctx:rename", t("Rename")).shortcut("Enter"));
        }
        items.extend([
            MenuItem::separator(),
            MenuItem::action("ctx:undo", undo_text).shortcut("Ctrl+Z").enabled(self.undo_label.is_some()),
            MenuItem::action("ctx:hidden", t("Show hidden files")).shortcut("Ctrl+Shift+.").checked(self.settings.show_hidden),
            MenuItem::action("ctx:extensions", t("Show all filename extensions")).checked(self.settings.show_extensions),
            MenuItem::action("ctx:pathbar", t("Show Path Bar")).checked(self.settings.show_path_bar),
            MenuItem::action("ctx:statusbar", t("Show Status Bar")).checked(self.settings.show_status_bar),
            MenuItem::separator(),
            MenuItem::action("ctx:terminal", t("Open in Terminal")).shortcut("Ctrl+Alt+T").enabled(!is_virtual(&self.tab().location)),
            MenuItem::action("ctx:explorer", t("Show in File Explorer")),
        ]);
        cx.menu_under(owner, items);
    }

    fn open_context_menu(&mut self, id: &str, row: Option<usize>, at: Point, cx: &mut Cx) {
        let lang = self.lang;
        let t = |s: &str| lang.text(s).to_owned();
        if let Some(pin_path) = id.strip_prefix("go:") {
            if let Some(smart_id) = pin_path.strip_prefix(VIRTUAL_SMART_PREFIX) {
                cx.menu(at, vec![MenuItem::action(format!("smart-del:{smart_id}"), t("Remove Smart Folder")).destructive(true)]);
                return;
            }
            if self.state.pins.iter().any(|p| same_path(&p.path, pin_path)) {
                cx.menu(at, vec![MenuItem::action(format!("unpin:{pin_path}"), t("Remove from Pins")).destructive(true)]);
                return;
            }
        }
        if let Some(col_split) = id.strip_prefix("col-split:") {
            cx.menu(
                at,
                vec![
                    MenuItem::action(format!("cols:autofit:{col_split}"), t("Auto-Fit Column")),
                    MenuItem::action("cols:autofit-all", t("Auto-Fit All Columns")),
                    MenuItem::action("cols:reset", t("Reset Column Widths")),
                ],
            );
            return;
        }
        if id.starts_with("col:") && row.is_none() {
            let idx = id.strip_prefix("col:").unwrap_or("0");
            cx.menu(
                at,
                vec![
                    MenuItem::action(format!("cols:autofit:{idx}"), t("Auto-Fit Column")),
                    MenuItem::action("cols:autofit-all", t("Auto-Fit All Columns")),
                    MenuItem::action("cols:reset", t("Reset Column Widths")),
                ],
            );
            return;
        }

        if let Some(path) = id.strip_prefix("entry:")
            && !self.tab().selected.contains(path)
        {
            self.tab_mut().select_entry(path, false, false);
        }

        let sel = self.tab().selected_entries();
        let writable = !is_virtual(&self.tab().location) && !self.tab().search_active;
        if sel.is_empty() {
            let mut items = vec![
                MenuItem::action("ctx:new-folder", t("New Folder")).symbol(Symbol::NewFolder).enabled(writable),
                MenuItem::action("ctx:paste", t("Paste")).enabled(writable && self.backend.clipboard_has_files()),
                MenuItem::separator(),
                MenuItem::header(t("Sort By")),
                MenuItem::action("sort:name", t("Name")).checked(self.tab().sort.key == SortKey::Name),
                MenuItem::action("sort:modified", t("Date Modified")).checked(self.tab().sort.key == SortKey::Modified),
                MenuItem::action("sort:size", t("Size")).checked(self.tab().sort.key == SortKey::Size),
                MenuItem::separator(),
                MenuItem::action("ctx:info", t("Get Info")).shortcut("Ctrl+I"),
                MenuItem::action("ctx:terminal", t("Open in Terminal")).enabled(!is_virtual(&self.tab().location)),
            ];
            if self.tab().view == FinderView::Columns {
                items.push(MenuItem::separator());
                items.push(MenuItem::action("cols:autofit-all", t("Auto-Fit All Columns")));
                items.push(MenuItem::action("cols:reset", t("Reset Column Widths")));
            }
            cx.menu(at, items);
            return;
        }

        let first = &sel[0];
        let mut active_tags = HashSet::new();
        for e in &sel {
            for tg in &e.tags {
                active_tags.insert(tg.as_str());
            }
        }
        let dots = TAG_COLORS
            .iter()
            .map(|(cid, name, color)| (format!("ctx-tag:{cid}"), *color, active_tags.contains(cid), t(name)))
            .collect();

        let mut items = vec![MenuItem::action("ctx:open", t("Open")).shortcut("Ctrl+O")];
        if sel.len() == 1 && first.is_dir {
            items.push(MenuItem::action("ctx:open-tab", t("Open in New Tab")));
            if !is_virtual(&first.path) {
                items.push(MenuItem::action("ctx:pin", t("Pin to Sidebar")));
            }
        }
        items.extend([
            MenuItem::separator(),
            MenuItem::action("ctx:quicklook", t("Quick Look")).shortcut("Space"),
            MenuItem::action("ctx:info", t("Get Info")).shortcut("Ctrl+I"),
        ]);
        if sel.len() >= 2 {
            items.push(MenuItem::action("ctx:batch-rename", format!("{} ({})…", t("Rename Items"), sel.len())));
        } else {
            items.push(MenuItem::action("ctx:rename", t("Rename")).shortcut("Enter"));
        }
        items.extend([
            MenuItem::action("ctx:duplicate", t("Duplicate")).shortcut("Ctrl+D").enabled(writable),
            MenuItem::action("ctx:copy", t("Copy")).shortcut("Ctrl+C"),
            MenuItem::action("ctx:cut", t("Cut")).shortcut("Ctrl+X"),
            MenuItem::action("ctx:paste", t("Paste")).shortcut("Ctrl+V").enabled(writable && self.backend.clipboard_has_files()),
            MenuItem::separator(),
            MenuItem::dots(dots),
            MenuItem::separator(),
            MenuItem::action("ctx:copy-path", t("Copy Path")).shortcut("Ctrl+Alt+C"),
            MenuItem::action("ctx:terminal", t("Open in Terminal")),
            MenuItem::action("ctx:explorer", t("Show in File Explorer")),
            MenuItem::action(format!("ctx:shell:{}:{}", at.x.round() as i32, at.y.round() as i32), t("Show more options")),
            MenuItem::separator(),
            MenuItem::action("ctx:trash", t("Move to Trash")).shortcut("Del").destructive(true),
        ]);
        cx.menu(at, items);
    }

    fn handle_menu_action(&mut self, id: &str, cx: &mut Cx) {
        if let Some(key) = id.strip_prefix("sort:") {
            let tab = self.tab_mut();
            match key {
                "dir" => tab.sort.ascending = !tab.sort.ascending,
                other => {
                    let chosen = match other {
                        "kind" => SortKey::Kind,
                        "modified" => SortKey::Modified,
                        "created" => SortKey::Created,
                        "size" => SortKey::Size,
                        _ => SortKey::Name,
                    };
                    if tab.sort.key == chosen {
                        tab.sort.ascending = !tab.sort.ascending;
                    } else {
                        tab.sort.key = chosen;
                        tab.sort.ascending = matches!(chosen, SortKey::Name | SortKey::Kind);
                    }
                }
            }
            let (now, offset, settings) = (now_unix(), self.utc_offset, self.settings);
            self.tab_mut().rebuild(&settings, now, offset);
            return;
        }
        if let Some(grp) = id.strip_prefix("group:") {
            let chosen = match grp {
                "name" => GroupBy::Name,
                "kind" => GroupBy::Kind,
                "modified" => GroupBy::Modified,
                "size" => GroupBy::Size,
                _ => GroupBy::None,
            };
            self.tab_mut().group_by = chosen;
            let (now, offset, settings) = (now_unix(), self.utc_offset, self.settings);
            self.tab_mut().rebuild(&settings, now, offset);
            return;
        }
        if let Some(tag) = id.strip_prefix("ctx-tag:") {
            let items = self.tab().selected_paths();
            if !items.is_empty() {
                self.backend.toggle_tag(items, tag.to_owned());
            }
            return;
        }
        if let Some(pin) = id.strip_prefix("unpin:") {
            self.change_state(|state| state.pins.retain(|p| !same_path(&p.path, pin)));
            return;
        }
        if let Some(sid) = id.strip_prefix("smart-del:") {
            self.change_state(|state| state.smart_folders.retain(|s| s.id != sid));
            if self.tab().location == format!("{VIRTUAL_SMART_PREFIX}{sid}") {
                self.navigate(places::start_folder(self.settings.new_window).to_string_lossy().into_owned(), cx);
            }
            return;
        }
        if let Some(idx_str) = id.strip_prefix("cols:autofit:") {
            if let Ok(idx) = idx_str.parse::<usize>() {
                self.auto_fit_column(idx);
            }
            return;
        }
        if let Some(coords) = id.strip_prefix("ctx:shell:") {
            let parts: Vec<i32> = coords.split(':').filter_map(|s| s.parse().ok()).collect();
            let (x, y) = (parts.first().copied().unwrap_or(100) as f32, parts.get(1).copied().unwrap_or(100) as f32);
            let paths = self.tab().selected_paths();
            if !paths.is_empty() {
                self.backend.shell_menu(paths, x, y, cx.mods.shift);
            }
            return;
        }
        match id {
            "cols:autofit-all" => {
                for idx in 0..self.tab().columns.len() {
                    self.auto_fit_column(idx);
                }
            }
            "cols:reset" => {
                for col in &mut self.tab_mut().columns {
                    col.width = 220.0;
                }
                self.change_state(|state| state.column_widths.clear());
            }
            "ctx:open" => self.open_selection(cx),
            "ctx:open-tab" => {
                if let Some(first) = self.tab().primary_selected().cloned()
                    && first.is_dir
                {
                    self.new_tab(Some(first.path), cx);
                }
            }
            "ctx:pin" => {
                if let Some(first) = self.tab().primary_selected().cloned()
                    && first.is_dir
                {
                    self.change_state(|state| {
                        if !state.pins.iter().any(|p| same_path(&p.path, &first.path)) {
                            state.pins.push(SavedPin { name: first.name, path: first.path });
                        }
                    });
                }
            }
            "ctx:quicklook" => self.toggle_quicklook(cx),
            "ctx:info" => self.open_info(cx),
            "ctx:rename" => self.begin_rename(cx),
            "ctx:batch-rename" => {
                let sel = self.tab().selected_entries();
                let all = self.tab().entries.clone();
                self.batch = BatchModal::open(&sel, &all);
                if self.batch.is_some() {
                    cx.focus("batch-find");
                }
            }
            "ctx:duplicate" => {
                let paths = self.tab().selected_paths();
                if !paths.is_empty() {
                    self.backend.duplicate(paths);
                }
            }
            "ctx:copy" | "ctx:cut" => {
                let cut = id == "ctx:cut";
                let paths = self.tab().selected_paths();
                if !paths.is_empty() {
                    self.cut_paths = if cut {
                        paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()
                    } else {
                        HashSet::new()
                    };
                    self.backend.clipboard_copy(paths, cut);
                }
            }
            "ctx:paste" => {
                let dir = self.tab().location.clone();
                if !is_virtual(&dir) {
                    self.backend.clipboard_paste(PathBuf::from(dir));
                }
            }
            "ctx:undo" => self.backend.undo(),
            "ctx:new-folder" => {
                let dir = self.tab().location.clone();
                if !is_virtual(&dir) && !self.tab().search_active {
                    self.backend.new_folder(PathBuf::from(dir));
                }
            }
            "ctx:new-window" => self.backend.new_window(Some(self.tab().location.clone())),
            "ctx:new-tab" => self.new_tab(None, cx),
            "ctx:copy-path" => {
                let text = self
                    .tab()
                    .primary_selected()
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| self.tab().location.clone());
                self.backend.copy_text(text);
                self.toast(self.lang.text("Path copied").to_owned(), false);
            }
            "ctx:terminal" => {
                let target = self
                    .tab()
                    .primary_selected()
                    .filter(|e| e.is_dir)
                    .map(|e| PathBuf::from(&e.path))
                    .unwrap_or_else(|| PathBuf::from(&self.tab().location));
                if !is_virtual(&target.to_string_lossy()) {
                    self.backend.open_terminal(&target);
                }
            }
            "ctx:explorer" => {
                let target = self
                    .tab()
                    .primary_selected()
                    .map(|e| PathBuf::from(&e.path))
                    .unwrap_or_else(|| PathBuf::from(&self.tab().location));
                self.backend.reveal(&target);
            }
            "ctx:trash" => {
                let paths = self.tab().selected_paths();
                if !paths.is_empty() {
                    self.backend.trash(paths);
                }
            }
            "ctx:hidden" => self.toggle_setting("finder.showHidden", !self.settings.show_hidden),
            "ctx:extensions" => self.toggle_setting("finder.showExtensions", !self.settings.show_extensions),
            "ctx:pathbar" => self.toggle_setting("finder.showPathBar", !self.settings.show_path_bar),
            "ctx:statusbar" => self.toggle_setting("finder.showStatusBar", !self.settings.show_status_bar),
            _ => {}
        }
    }

    fn toggle_setting(&mut self, path: &str, value: bool) {
        match path {
            "finder.showHidden" => {
                self.settings.show_hidden = value;
                self.refresh();
            }
            "finder.showExtensions" => self.settings.show_extensions = value,
            "finder.showPathBar" => self.settings.show_path_bar = value,
            "finder.showStatusBar" => self.settings.show_status_bar = value,
            _ => {}
        }
        self.backend.set_setting(path, Value::Bool(value));
    }

    fn auto_fit_column(&mut self, idx: usize) {
        let mut measure = macify_ui::text::Fixed;
        let show_ext = self.settings.show_extensions;
        if let Some(col) = self.tab().columns.get(idx) {
            let w = auto_fit_column_width(&col.entries, show_ext, &mut measure);
            self.tab_mut().columns[idx].width = w;
            self.save_column_width(idx, w);
        }
    }

    fn handle_click(&mut self, id: &str, cx: &mut Cx) {
        if let Some(section) = id.strip_prefix("sec:") {
            self.change_state(|state| state.toggle_collapsed(section));
            return;
        }
        if let Some(path) = id.strip_prefix("go:") {
            self.navigate(path.to_owned(), cx);
            return;
        }
        if let Some(tab_id) = id.strip_prefix("tab:").and_then(|s| s.parse::<u64>().ok()) {
            if let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) {
                self.active_tab = pos;
                self.load_active_tab();
                self.set_title(cx);
            }
            return;
        }
        if let Some(tab_id) = id.strip_prefix("tab-close:").and_then(|s| s.parse::<u64>().ok()) {
            self.close_tab(tab_id, cx);
            return;
        }
        if let Some(parent) = id.strip_prefix("expand:") {
            let tab = self.tab_mut();
            if tab.expanded.remove(parent).is_some() {
                let (now, offset, settings) = (now_unix(), self.utc_offset, self.settings);
                self.tab_mut().rebuild(&settings, now, offset);
            } else {
                self.backend.load_subfolder(self.tab().id, parent.to_owned(), self.settings.show_hidden);
            }
            return;
        }
        if let Some(path) = id.strip_prefix("gallery:") {
            self.tab_mut().select_entry(path, cx.mods.ctrl, cx.mods.shift);
            self.last_preview_req = None;
            return;
        }
        if let Some(key) = id.strip_prefix("col-sort:") {
            self.handle_menu_action(&format!("sort:{key}"), cx);
            return;
        }
        if let Some(tag) = id.strip_prefix("itag:") {
            let items = self.tab().selected_paths();
            if !items.is_empty() {
                self.backend.toggle_tag(items, tag.to_owned());
            }
            return;
        }
        if let Some(tag) = id.strip_prefix("info-tag:") {
            if let Some(info) = &mut self.info {
                if let Some(pos) = info.tags.iter().position(|t| t == tag) {
                    info.tags.remove(pos);
                } else {
                    info.tags.push(tag.to_owned());
                }
                self.backend.toggle_tag(vec![PathBuf::from(&info.path)], tag.to_owned());
            }
            return;
        }

        match id {
            "back" => self.go_back(cx),
            "forward" => self.go_forward(cx),
            "toggle-sidebar" => {
                self.sidebar_open = !self.sidebar_open;
                self.persist();
            }
            "toggle-preview" => {
                self.preview_open = !self.preview_open;
                self.persist();
            }
            "start-path" => {
                self.editing_path = true;
                self.path_input = self.tab().location.clone();
                let len = self.path_input.len();
                cx.focus_range("path-field", 0, len);
            }
            "view:icons" => self.switch_view(FinderView::Icons, cx),
            "view:list" => self.switch_view(FinderView::List, cx),
            "view:columns" => self.switch_view(FinderView::Columns, cx),
            "view:gallery" => self.switch_view(FinderView::Gallery, cx),
            "menu:sort" => self.open_sort_menu("menu:sort", cx),
            "menu:tags" => self.open_tags_menu(Some("menu:tags"), Point::default(), cx),
            "menu:more" => self.open_more_menu("menu:more", cx),
            "action:new-folder" => self.handle_menu_action("ctx:new-folder", cx),
            "action:trash" => self.handle_menu_action("ctx:trash", cx),
            "action:info" => self.open_info(cx),
            "action:open" | "ql-open" => {
                self.quicklook = None;
                self.open_selection(cx);
            }
            "tab-new" => self.new_tab(None, cx),
            "scope:here" => {
                self.tab_mut().search_scope_all = false;
                self.run_search();
            }
            "scope:all" => {
                self.tab_mut().search_scope_all = true;
                self.run_search();
            }
            "smart:new" => {
                let scope = if is_virtual(&self.tab().location) {
                    places::home().to_string_lossy().into_owned()
                } else {
                    self.tab().location.clone()
                };
                self.smart_modal = Some(SmartModal::new(scope));
                cx.focus("smart-name");
            }
            "modal-close" | "scrim" => {
                self.quicklook = None;
                self.info = None;
                self.batch = None;
                self.smart_modal = None;
            }
            "info-copy" => {
                if let Some(info) = &self.info {
                    self.backend.copy_text(info.path.clone());
                    self.toast(self.lang.text("Path copied").to_owned(), false);
                }
            }
            "batch-apply" => {
                if self.batch.as_ref().is_some_and(|b| !b.has_error())
                    && let Some(batch) = self.batch.take()
                {
                    let new_names: Vec<String> = batch.preview.into_iter().map(|p| p.new).collect();
                    self.backend.batch_rename(batch.paths, new_names);
                }
            }
            "smart-save" => {
                if let Some(modal) = self.smart_modal.take() {
                    let id = format!("sf-{}", self.next_token);
                    self.next_token += 1;
                    if let Some(rule) = modal.to_rule(id) {
                        let go = format!("{VIRTUAL_SMART_PREFIX}{}", rule.id);
                        self.change_state(|state| {
                            state.smart_folders.retain(|s| s.id != rule.id);
                            state.smart_folders.push(rule);
                        });
                        self.navigate(go, cx);
                    }
                }
            }
            _ => {
                if let Some(path) = id.strip_prefix("entry:") {
                    if self.renaming.is_some() {
                        self.commit_rename();
                    }
                    self.tab_mut().select_entry(path, cx.mods.ctrl, cx.mods.shift);
                }
            }
        }
    }

    fn handle_row(&mut self, list: &str, index: usize, clicks: u32, cx: &mut Cx) {
        if list == "finder-list" {
            let Some(row) = self.tab().rows.get(index).cloned() else { return };
            let entry = match row {
                ListRow::Header(_) => {
                    // When arrowing down/up onto a header row, pick next valid entry
                    let tab = self.tab();
                    (index + 1..tab.rows.len()).find_map(|i| match &tab.rows[i] {
                        ListRow::Root { index: ei } => Some(tab.entries[*ei].clone()),
                        ListRow::Nested { entry, .. } => Some(entry.clone()),
                        _ => None,
                    })
                }
                ListRow::Root { index: ei } => self.tab().entries.get(ei).cloned(),
                ListRow::Nested { entry, .. } => Some(entry),
            };
            let Some(entry) = entry else { return };
            if self.renaming.is_some() {
                self.commit_rename();
            }
            if clicks == 0 {
                self.tab_mut().select_entry(&entry.path, false, false);
            } else {
                self.press_entry(&entry, clicks, cx);
            }
            return;
        }

        if list == "finder-icons" {
            if clicks == 0 {
                self.move_in_grid(index, cx);
            } else if !cx.mods.ctrl && !cx.mods.shift {
                // a click on the bare part of a row of tiles
                self.tab_mut().selected.clear();
            }
            return;
        }

        if let Some(col_idx) = list.strip_prefix("col:").and_then(|s| s.parse::<usize>().ok()) {
            let Some(entry) = self.tab().columns.get(col_idx).and_then(|c| c.entries.get(index)).cloned() else {
                return;
            };
            if self.renaming.is_some() {
                self.commit_rename();
            }
            let enters = entry.is_dir && !is_virtual(&entry.path) && !(clicks == 2 && cx.mods.ctrl);
            let width = self.state.column_widths.get(col_idx + 1).copied().unwrap_or(220.0);
            let tab = self.tab_mut();
            let columns = std::mem::take(&mut tab.columns);
            let mut columns: Vec<MillerColumn> = columns.into_iter().take(col_idx + 1).collect();
            let Some(column) = columns.get_mut(col_idx) else { return };
            column.selected = Some(entry.path.clone());
            // The tab is "in" the clicked folder, or in the folder of the clicked file: that is where Paste and
            // New Folder go, and what Back returns from.
            let (folder, listing) = if enters { (entry.path.clone(), Vec::new()) } else { (column.path.clone(), column.entries.clone()) };
            if enters {
                columns.push(MillerColumn { path: entry.path.clone(), entries: Vec::new(), selected: None, width, loading: true });
            }
            let moved = !same_path(&tab.location, &folder);
            if moved {
                tab.navigate(folder.clone());
                tab.raw_entries = listing;
            }
            tab.columns = columns;
            tab.selected = HashSet::from([entry.path.clone()]);
            tab.anchor = Some(entry.path.clone());
            let (now, offset, settings) = (now_unix(), self.utc_offset, self.settings);
            self.tab_mut().rebuild(&settings, now, offset);
            self.last_preview_req = None;
            if enters {
                let token = self.alloc_token();
                let col_paths: Vec<String> = self.tab().columns.iter().map(|c| c.path.clone()).collect();
                let tab = self.tab_mut();
                tab.list_token = token;
                tab.in_flight = true;
                let tab_id = tab.id;
                self.backend.load_columns(token, tab_id, col_paths, self.settings.show_hidden);
                cx.scroll_end("miller-scroll");
            }
            if moved {
                self.backend.watch(Some(folder));
                self.set_title(cx);
            }
            if clicks == 2 && !entry.is_dir {
                self.open_entry(&entry, cx);
            } else if clicks == 2 && cx.mods.ctrl && entry.is_dir {
                self.new_tab(Some(entry.path), cx);
            }
        }
    }

    /// The mouse went down on an item of the list or the grid.
    fn press_entry(&mut self, entry: &Entry, clicks: u32, cx: &mut Cx) {
        let (ctrl, shift) = (cx.mods.ctrl, cx.mods.shift);
        self.pending_single = None;
        let tab = self.tab_mut();
        // pressing one of several selected items keeps them all, so that they can be dragged together
        if clicks == 1 && !ctrl && !shift && tab.selected.len() > 1 && tab.selected.contains(&entry.path) {
            tab.anchor = Some(entry.path.clone());
            self.pending_single = Some(entry.path.clone());
            return;
        }
        tab.select_entry(&entry.path, ctrl, shift);
        if clicks == 2 {
            if ctrl && entry.is_dir {
                self.new_tab(Some(entry.path.clone()), cx);
            } else {
                self.open_entry(entry, cx);
            }
        }
    }

    /// Up and Down in the icon grid: the list asks for another row of tiles.
    fn move_in_grid(&mut self, row: usize, cx: &mut Cx) {
        let tab = self.tab();
        let current = tab.primary_selected().and_then(|e| tab.entries.iter().position(|x| x.path == e.path));
        let at = current.and_then(|index| {
            tab.grid_rows.iter().enumerate().find_map(|(r, line)| match line {
                GridRow::Entries(list) => list.iter().position(|&i| i == index).map(|column| (r, column)),
                GridRow::Header(_) => None,
            })
        });
        let up = at.is_some_and(|(from, _)| row < from);
        let column = at.map_or(0, |(_, column)| column);
        let pick = |line: &GridRow| match line {
            GridRow::Entries(list) => list.get(column.min(list.len().saturating_sub(1))).copied(),
            GridRow::Header(_) => None,
        };
        // a header row is stepped over, in the direction of travel
        let found = if up {
            tab.grid_rows.iter().take(row + 1).rev().find_map(pick)
        } else {
            tab.grid_rows.iter().skip(row).find_map(pick)
        };
        if let Some(path) = found.map(|i| tab.entries[i].path.clone()) {
            self.tab_mut().select_entry(&path, false, false);
            self.reveal_entry(&path, cx);
        }
    }

    /// Right and Left in the column view: into the picked folder's column, or back to the one before.
    fn step_columns(&mut self, forward: bool, cx: &mut Cx) {
        let target = {
            let tab = self.tab();
            let at = tab.primary_selected().and_then(|sel| tab.columns.iter().position(|c| c.entries.iter().any(|e| e.path == sel.path)));
            let column = match (at, forward) {
                (None, _) => Some(0),
                (Some(at), true) => tab.primary_selected().filter(|sel| sel.is_dir).map(|_| at + 1),
                (Some(at), false) => at.checked_sub(1),
            };
            column.and_then(|index| {
                let column = tab.columns.get(index)?;
                let row = column.selected.as_ref().filter(|_| !forward).and_then(|path| column.entries.iter().position(|e| e.path == *path));
                (!column.entries.is_empty()).then_some((index, row.unwrap_or(0)))
            })
        };
        if let Some((column, row)) = target {
            let list = format!("col:{column}");
            self.handle_row(&list, row, 0, cx);
            cx.focus(list);
        }
    }

    /// Right and Left in the list: open a folder or step into it; close it or go to the folder it is in.
    fn step_tree(&mut self, forward: bool, cx: &mut Cx) {
        let Some(here) = self.tab().primary_selected().cloned() else { return };
        let open = self.tab().expanded.contains_key(&here.path);
        if here.is_dir && !is_virtual(&here.path) && forward != open {
            self.handle_click(&format!("expand:{}", here.path), cx);
            return;
        }
        let next = {
            let rows = self.tab().row_paths();
            if forward {
                rows.iter().position(|p| *p == here.path).filter(|_| open).and_then(|at| rows.get(at + 1)).map(|p| (*p).to_owned())
            } else {
                let parent = Path::new(&here.path).parent().map(|p| p.to_string_lossy().into_owned());
                parent.filter(|parent| rows.contains(&parent.as_str()))
            }
        };
        if let Some(path) = next {
            self.tab_mut().select_entry(&path, false, false);
            self.reveal_entry(&path, cx);
        }
    }

    /// Scroll the list or the grid to an item.
    fn reveal_entry(&mut self, path: &str, cx: &mut Cx) {
        let list = self.active_list_id();
        let tab = self.tab();
        let row = match list {
            "finder-icons" => tab.grid_rows.iter().position(|r| matches!(r, GridRow::Entries(l) if l.iter().any(|&i| tab.entries[i].path == path))),
            "finder-list" => tab.row_paths().iter().position(|p| *p == path).map(|nth| {
                // headers are rows too
                tab.rows.iter().enumerate().filter(|(_, r)| !matches!(r, ListRow::Header(_))).nth(nth).map_or(nth, |(i, _)| i)
            }),
            _ => None,
        };
        if let Some(row) = row {
            cx.reveal(list, row);
        }
    }

    fn handle_drag(&mut self, id: &str, dx: f32, dy: f32, cx: &mut Cx) {
        if let Some(col_idx) = id.strip_prefix("col-split:").and_then(|s| s.parse::<usize>().ok()) {
            let base = match self.column_resize {
                Some((idx, base)) if idx == col_idx => base,
                _ => {
                    let current = self.tab().columns.get(col_idx).map_or(220.0, |c| c.width);
                    self.column_resize = Some((col_idx, current));
                    current
                }
            };
            let next_w = (base + dx).clamp(150.0, 520.0);
            if let Some(col) = self.tab_mut().columns.get_mut(col_idx) {
                col.width = next_w;
            }
            return;
        }
        if let Some(path) = id.strip_prefix("entry:")
            && dx.hypot(dy) > 6.0
        {
            self.pending_single = None;
            if !self.tab().selected.contains(path) {
                self.tab_mut().select_entry(path, false, false);
            }
            let already = self.drag.as_ref().is_some_and(|d| d.started_ole);
            if !already {
                let paths = self.tab().selected_paths();
                if !paths.is_empty() {
                    self.drag = Some(DragState {
                        paths: paths.clone(),
                        start: Point::default(),
                        active: true,
                        started_ole: true,
                        hover_target: None,
                    });
                    cx.start_drag_files(paths);
                }
            }
        }
    }

    fn resolve_drop_dir(&self, target: Option<&str>) -> Option<PathBuf> {
        let Some(target) = target else {
            let cur = &self.tab().location;
            return (!is_virtual(cur)).then(|| PathBuf::from(cur));
        };
        if let Some(tab_id) = target.strip_prefix("tab:").and_then(|s| s.parse::<u64>().ok())
            && let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id)
        {
            return (!is_virtual(&tab.location)).then(|| PathBuf::from(&tab.location));
        }
        if let Some(path) = target.strip_prefix("go:") {
            return (!is_virtual(path)).then(|| PathBuf::from(path));
        }
        // the bare part of a column
        if let Some(column) = target.strip_prefix("col:").and_then(|s| s.parse::<usize>().ok())
            && let Some(column) = self.tab().columns.get(column)
        {
            return (!is_virtual(&column.path)).then(|| PathBuf::from(&column.path));
        }
        if let Some(path) = target.strip_prefix("entry:")
            && let Some(entry) = self.tab().visible().into_iter().find(|e| e.path == path)
        {
            if entry.is_dir {
                return (!is_virtual(path)).then(|| PathBuf::from(path));
            }
            // onto a file: into the folder that file is in (not from a list of results, which has no one folder)
            if !is_virtual(&self.tab().location) && !self.tab().search_active {
                return Path::new(path).parent().map(Path::to_path_buf);
            }
            return None;
        }
        let tab = self.tab();
        (!is_virtual(&tab.location) && !tab.search_active).then(|| PathBuf::from(&tab.location))
    }

    fn handle_drop(&mut self, paths: Vec<PathBuf>, target: Option<String>, copy: bool) {
        self.drag = None;
        if paths.is_empty() {
            return;
        }
        if target.as_deref() == Some(&format!("go:{VIRTUAL_TRASH}")) {
            self.backend.trash(paths);
            return;
        }
        let Some(dest) = self.resolve_drop_dir(target.as_deref()) else {
            return;
        };
        // to another drive a drag copies, as it does in Explorer
        let copy = copy || paths.iter().any(|p| volume(p) != volume(&dest));
        let same_parent = !copy && paths.iter().all(|p| p.parent().is_some_and(|par| same_path(&par.to_string_lossy(), &dest.to_string_lossy())));
        if same_parent {
            return;
        }
        if copy {
            self.backend.copy_to(paths, dest);
        } else {
            self.backend.move_to(paths, dest);
        }
    }

    fn handle_key(&mut self, key: Key, mods: Mods, cx: &mut Cx) {
        if self.quicklook.is_some() {
            match key {
                Key::Space | Key::Escape => self.quicklook = None,
                Key::Left | Key::Up => self.move_quicklook(-1),
                Key::Right | Key::Down => self.move_quicklook(1),
                _ => {}
            }
            return;
        }
        if self.info.is_some() || self.batch.is_some() || self.smart_modal.is_some() {
            if key == Key::Escape {
                self.info = None;
                self.batch = None;
                self.smart_modal = None;
            }
            return;
        }

        if mods.ctrl && !mods.alt {
            match key {
                Key::Char('W') => {
                    let id = self.tab().id;
                    self.close_tab(id, cx);
                    return;
                }
                Key::Char('T') => {
                    self.new_tab(None, cx);
                    return;
                }
                Key::Char('N') if !mods.shift => {
                    self.backend.new_window(Some(self.tab().location.clone()));
                    return;
                }
                Key::Char('N') if mods.shift => {
                    self.handle_menu_action("ctx:new-folder", cx);
                    return;
                }
                Key::Tab => {
                    let len = self.tabs.len();
                    if len > 1 {
                        self.active_tab = if mods.shift { (self.active_tab + len - 1) % len } else { (self.active_tab + 1) % len };
                        self.load_active_tab();
                        self.set_title(cx);
                    }
                    return;
                }
                Key::Char('1') => { self.switch_view(FinderView::Icons, cx); return; }
                Key::Char('2') => { self.switch_view(FinderView::List, cx); return; }
                Key::Char('3') => { self.switch_view(FinderView::Columns, cx); return; }
                Key::Char('4') => { self.switch_view(FinderView::Gallery, cx); return; }
                Key::Char('F') => {
                    cx.focus("search");
                    return;
                }
                Key::Char('L') if !mods.shift => {
                    self.handle_click("start-path", cx);
                    return;
                }
                Key::Char('G') if mods.shift => {
                    self.handle_click("start-path", cx);
                    return;
                }
                Key::Char('S') if mods.shift => {
                    self.sidebar_open = !self.sidebar_open;
                    self.persist();
                    return;
                }
                Key::Char('P') if mods.shift => {
                    self.preview_open = !self.preview_open;
                    self.persist();
                    return;
                }
                Key::Char('D') if !mods.shift => {
                    self.handle_menu_action("ctx:duplicate", cx);
                    return;
                }
                Key::Char('I') if !mods.shift => {
                    self.open_info(cx);
                    return;
                }
                Key::Char('O') if !mods.shift => {
                    self.open_selection(cx);
                    return;
                }
                Key::Char('C') => {
                    self.handle_menu_action("ctx:copy", cx);
                    return;
                }
                Key::Char('X') => {
                    self.handle_menu_action("ctx:cut", cx);
                    return;
                }
                Key::Char('V') => {
                    self.handle_menu_action("ctx:paste", cx);
                    return;
                }
                Key::Char('Z') => {
                    self.backend.undo();
                    return;
                }
                Key::Char('A') => {
                    let all: HashSet<String> = self.tab().row_paths().into_iter().map(str::to_owned).collect();
                    self.tab_mut().selected = all;
                    return;
                }
                Key::Char('.') if mods.shift => {
                    self.toggle_setting("finder.showHidden", !self.settings.show_hidden);
                    return;
                }
                Key::Up | Key::Backspace => {
                    if key == Key::Backspace {
                        self.handle_menu_action("ctx:trash", cx);
                    } else {
                        self.go_up(cx);
                    }
                    return;
                }
                Key::Down => {
                    self.open_selection(cx);
                    return;
                }
                Key::Char('D') if mods.shift => { self.navigate(places::desktop().to_string_lossy().into_owned(), cx); return; }
                Key::Char('O') if mods.shift => { self.navigate(places::documents().to_string_lossy().into_owned(), cx); return; }
                Key::Char('L') if mods.shift => { self.navigate(places::downloads().to_string_lossy().into_owned(), cx); return; }
                Key::Char('H') if mods.shift => { self.navigate(places::home().to_string_lossy().into_owned(), cx); return; }
                _ => {}
            }
        }

        if mods.ctrl && mods.alt {
            match key {
                Key::Char('C') => { self.handle_menu_action("ctx:copy-path", cx); return; }
                Key::Char('T') => { self.handle_menu_action("ctx:terminal", cx); return; }
                _ => {}
            }
        }

        if mods.alt {
            match key {
                Key::Left => { self.go_back(cx); return; }
                Key::Right => { self.go_forward(cx); return; }
                _ => {}
            }
        }

        match key {
            Key::Space => self.toggle_quicklook(cx),
            Key::Enter | Key::Function(2) => self.begin_rename(cx),
            Key::Delete => self.handle_menu_action("ctx:trash", cx),
            Key::Backspace => self.go_back(cx),
            Key::Escape => {
                if self.renaming.is_some() {
                    self.renaming = None;
                } else if self.editing_path {
                    self.editing_path = false;
                } else if self.tab().search_active {
                    self.tab_mut().search_query.clear();
                    self.tab_mut().search_active = false;
                    self.load_active_tab();
                } else {
                    self.tab_mut().selected.clear();
                }
            }
            Key::Left | Key::Right if self.tab().view == FinderView::Gallery && !self.tab().entries.is_empty() => {
                let len = self.tab().entries.len();
                let cur = self
                    .tab()
                    .primary_selected()
                    .and_then(|s| self.tab().entries.iter().position(|e| e.path == s.path))
                    .unwrap_or(0);
                let next = if key == Key::Right { (cur + 1).min(len - 1) } else { cur.saturating_sub(1) };
                let p = self.tab().entries[next].path.clone();
                self.tab_mut().select_entry(&p, false, false);
                self.last_preview_req = None;
            }
            Key::Left | Key::Right if self.tab().view == FinderView::Icons && !self.tab().entries.is_empty() => {
                let tab = self.tab();
                let at = tab.primary_selected().and_then(|s| tab.entries.iter().position(|e| e.path == s.path));
                let next = match at {
                    Some(at) if key == Key::Right => (at + 1).min(tab.entries.len() - 1),
                    Some(at) => at.saturating_sub(1),
                    None => 0,
                };
                let path = tab.entries[next].path.clone();
                self.tab_mut().select_entry(&path, false, false);
                self.reveal_entry(&path, cx);
            }
            Key::Right | Key::Left if self.tab().shows_columns() => self.step_columns(key == Key::Right, cx),
            Key::Right | Key::Left if self.tab().view == FinderView::List => self.step_tree(key == Key::Right, cx),
            Key::Char(c) if !mods.ctrl && !mods.alt && c.is_alphanumeric() => {
                let now = Instant::now();
                if now.duration_since(self.typeahead.1) > Duration::from_millis(750) {
                    self.typeahead.0.clear();
                }
                self.typeahead.0.push(c.to_ascii_lowercase());
                self.typeahead.1 = now;
                let prefix = self.typeahead.0.clone();
                if let Some(pos) = self.tab().entries.iter().position(|e| e.name.to_lowercase().starts_with(&prefix)) {
                    let path = self.tab().entries[pos].path.clone();
                    self.tab_mut().select_entry(&path, false, false);
                    self.reveal_entry(&path, cx);
                }
            }
            _ => {}
        }
    }

    fn handle_message(&mut self, msg: FinderMsg, cx: &mut Cx) {
        let now = now_unix();
        match msg {
            FinderMsg::DirLoaded { token, tab, path, entries, free_space } => {
                let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else { return };
                if t.list_token != token {
                    return;
                }
                t.loading = false;
                t.in_flight = false;
                t.free_space = free_space;
                match entries {
                    Ok(list) => {
                        t.raw_entries = list;
                        t.error = None;
                        t.rebuild(&self.settings, now, self.utc_offset);
                    }
                    Err(err) => {
                        t.raw_entries.clear();
                        t.error = Some(err);
                        t.rebuild(&self.settings, now, self.utc_offset);
                    }
                }
                let again = std::mem::take(&mut t.dirty);
                if again && tab == self.tab().id {
                    self.request_listing();
                }
                if tab == self.tab().id
                    && let Some(new_path) = self.pending_rename.take()
                {
                    self.tab_mut().select_entry(&new_path, false, false);
                    if self.tab().primary_selected().is_some_and(|e| e.path == new_path) {
                        self.begin_rename(cx);
                    }
                }
                let _ = path;
            }
            FinderMsg::SubfolderLoaded { tab, parent, entries } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                    t.expanded.insert(parent, entries);
                    t.rebuild(&self.settings, now, self.utc_offset);
                }
            }
            FinderMsg::ColumnsLoaded { token, tab, columns } => {
                let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else { return };
                if t.list_token != token {
                    return;
                }
                let before = std::mem::take(&mut t.columns);
                t.columns = columns
                    .into_iter()
                    .enumerate()
                    .map(|(i, (path, entries, selected))| {
                        let mut filtered: Vec<Entry> = entries.into_iter().filter(|e| self.settings.show_hidden || !e.hidden).collect();
                        macify_files::sort::sort(&mut filtered, &t.sort);
                        // a file picked in the last column stays marked when the folder is read again
                        let selected = selected.or_else(|| before.get(i).filter(|c| same_path(&c.path, &path)).and_then(|c| c.selected.clone()));
                        MillerColumn {
                            path,
                            entries: filtered,
                            selected,
                            width: self.state.column_widths.get(i).copied().unwrap_or(220.0),
                            loading: false,
                        }
                    })
                    .collect();
                // the last column is the folder the tab is in
                if let Some(last) = t.columns.last()
                    && same_path(&last.path, &t.location)
                {
                    t.raw_entries = last.entries.clone();
                    t.loading = false;
                    t.in_flight = false;
                    t.rebuild(&self.settings, now, self.utc_offset);
                }
                cx.scroll_end("miller-scroll");
            }
            FinderMsg::SearchUpdated { token, tab, entries, complete } => {
                let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) else { return };
                if t.search_token != token {
                    return;
                }
                t.raw_entries = entries;
                t.loading = !complete;
                t.search_complete = complete;
                t.error = None;
                t.rebuild(&self.settings, now, self.utc_offset);
            }
            FinderMsg::PreviewLoaded { token, path, preview } => {
                if let Some(pixels) = &preview.pixels {
                    let ui_pixels = Pixels { width: pixels.width, height: pixels.height, bgra: pixels.data.clone() };
                    let ql_key = format!("ql:{path}");
                    let pv_key = format!("prev:{path}");
                    if self.quicklook.as_ref().is_some_and(|q| q.path == path && q.token == token) {
                        cx.forget_image(&ql_key);
                        self.cache_image(ql_key, ui_pixels);
                    } else {
                        cx.forget_image(&pv_key);
                        self.cache_image(pv_key, ui_pixels);
                    }
                }
                if let Some(ql) = &mut self.quicklook
                    && ql.path == path
                    && ql.token == token
                {
                    ql.loading = false;
                    ql.preview = Some(preview);
                    return;
                }
                self.inspector_summary = Some(preview.summary.clone());
                self.gallery_preview = Some((path, preview));
            }
            FinderMsg::InfoLoaded { token, path, info, final_update } => {
                if let Some(state) = &mut self.info
                    && state.token == token
                    && state.path == path
                {
                    state.calculating = !final_update;
                    state.tags = info.entry.tags.clone();
                    state.info = Some(info);
                }
            }
            FinderMsg::IconLoaded { key, pixels } => {
                self.cache_image(key, pixels);
            }
            FinderMsg::IconFailed { key } => {
                self.pending_icons.remove(&key);
                self.failed_icons.insert(key);
            }
            FinderMsg::IconDropped { key } => {
                self.pending_icons.remove(&key);
            }
            FinderMsg::Opened => {
                self.load_active_tab();
                self.set_title(cx);
            }
            FinderMsg::DirChanged { .. } => {
                let tab = self.tab_mut();
                // search results are not watched; a listing on its way is let finish and then read again
                if tab.search_active {
                } else if tab.in_flight {
                    tab.dirty = true;
                } else {
                    self.request_listing();
                }
            }
            FinderMsg::OpDone { message, error, refresh, new_folder_path, undo_label, cut_paths } => {
                self.undo_label = undo_label;
                if let Some(cut) = cut_paths {
                    self.cut_paths = cut.into_iter().collect();
                }
                if let Some(err) = error {
                    self.toast(err, true);
                } else if let Some(msg) = message {
                    self.toast(msg, false);
                }
                if let Some(p) = new_folder_path {
                    self.pending_rename = Some(p);
                }
                if refresh {
                    self.refresh();
                }
            }
            FinderMsg::TagsUpdated => self.refresh(),
            FinderMsg::SettingsChanged(next) => {
                let need_reload = next.show_hidden != self.settings.show_hidden || next.folders_on_top != self.settings.folders_on_top;
                self.settings = next;
                if need_reload {
                    self.refresh();
                }
            }
            FinderMsg::PlacesUpdated(next) => self.places = next,
            FinderMsg::Navigate(Some(path)) => self.navigate(path, cx),
            FinderMsg::Navigate(None) => {}
        }
    }
}

impl App for FinderApp {
    fn handles_ctrl_w(&self) -> bool {
        true
    }

    fn row_enter_opens(&self) -> bool {
        false
    }

    fn view(&mut self, cx: &ViewCx) -> Node {
        self.lang = cx.lang;
        view::window(self, cx)
    }

    fn row(&mut self, list: &str, index: usize, cx: &ViewCx) -> Node {
        if list == "finder-list" {
            view::list_row(self, index, cx)
        } else if list == "finder-icons" {
            view::icon_row(self, index, cx)
        } else if let Some(col_idx) = list.strip_prefix("col:").and_then(|s| s.parse::<usize>().ok()) {
            view::column_row(self, col_idx, index, cx)
        } else {
            Node::stack()
        }
    }

    fn image(&mut self, key: &str) -> Option<Pixels> {
        self.images.get(key).cloned()
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match event {
            Event::Click { id } => self.handle_click(&id, cx),
            Event::MiddleClick { id, row } => {
                if let Some(path) = id.strip_prefix("go:") {
                    if !path.is_empty() && path != VIRTUAL_TRASH {
                        self.new_tab(Some(path.to_owned()), cx);
                    }
                } else if id == "finder-list" || id == "finder-icons" {
                    if let Some(r) = row
                        && let Some(ListRow::Root { index }) = self.tab().rows.get(r)
                        && let Some(entry) = self.tab().entries.get(*index)
                        && entry.is_dir
                    {
                        let p = entry.path.clone();
                        self.new_tab(Some(p), cx);
                    }
                } else if let Some(tab_id) = id.strip_prefix("tab:").and_then(|s| s.parse::<u64>().ok()) {
                    self.close_tab(tab_id, cx);
                } else if let Some(path) = id.strip_prefix("entry:")
                    && let Some(entry) = self.tab().entries.iter().find(|e| e.path == path && e.is_dir).cloned()
                {
                    self.new_tab(Some(entry.path), cx);
                }
            }
            Event::Row { list, index, clicks } => self.handle_row(&list, index, clicks, cx),
            Event::Pressed { id, clicks } => {
                if let Some(path) = id.strip_prefix("entry:")
                    && self.tab().view == FinderView::Icons
                    && let Some(entry) = self.tab().visible().into_iter().find(|e| e.path == path).cloned()
                {
                    if self.renaming.is_some() {
                        self.commit_rename();
                    }
                    self.press_entry(&entry, clicks, cx);
                }
            }
            Event::Value { id, value } if id == "zoom" => {
                let next = value.clamp(0.6, 1.8);
                self.settings.icon_size = next;
                self.backend.set_setting("finder.iconSize", Value::from(next));
                self.persist();
            }
            Event::Text { id, text } => match id.as_str() {
                "search" => {
                    let had = !self.tab().search_query.trim().is_empty();
                    self.tab_mut().search_query = text;
                    if self.tab().search_query.trim().is_empty() {
                        if had {
                            self.tab_mut().search_active = false;
                            self.tab_mut().search_root = None;
                            self.load_active_tab();
                        }
                    } else {
                        self.run_search();
                    }
                }
                "path-field" => self.path_input = text,
                "inline-rename" => {
                    if let Some(ren) = &mut self.renaming {
                        ren.value = text;
                    }
                }
                "batch-find" => {
                    if let Some(b) = &mut self.batch { b.find = text; b.recompute(); }
                }
                "batch-replace" => {
                    if let Some(b) = &mut self.batch { b.replace = text; b.recompute(); }
                }
                "batch-add" => {
                    if let Some(b) = &mut self.batch { b.add_text = text; b.recompute(); }
                }
                "batch-base" => {
                    if let Some(b) = &mut self.batch { b.base = text; b.recompute(); }
                }
                "batch-start" => {
                    if let Some(b) = &mut self.batch { b.start = text; b.recompute(); }
                }
                "smart-name" => {
                    if let Some(s) = &mut self.smart_modal { s.name = text; }
                }
                "smart-scope" => {
                    if let Some(s) = &mut self.smart_modal { s.scope = text; }
                }
                "smart-query" => {
                    if let Some(s) = &mut self.smart_modal { s.query = text; }
                }
                "smart-ext" => {
                    if let Some(s) = &mut self.smart_modal { s.extensions = text; }
                }
                "smart-days" => {
                    if let Some(s) = &mut self.smart_modal { s.recent_days = text; }
                }
                _ => {}
            },
            Event::Select { id, index } => match id.as_str() {
                "batch-mode" => {
                    if let Some(b) = &mut self.batch { b.mode = index; b.recompute(); }
                }
                "batch-pos" => {
                    if let Some(b) = &mut self.batch { b.add_at_end = index == 1; b.recompute(); }
                }
                "batch-fmt" => {
                    if let Some(b) = &mut self.batch { b.counter = index == 1; b.recompute(); }
                }
                "smart-tag" => {
                    if let Some(s) = &mut self.smart_modal { s.tag_idx = index; }
                }
                _ => {}
            },
            Event::Submit { id } => match id.as_str() {
                "path-field" => {
                    let entered = self.path_input.trim().to_owned();
                    self.editing_path = false;
                    if !entered.is_empty() {
                        self.navigate(entered, cx);
                    }
                }
                "inline-rename" => self.commit_rename(),
                "search" => self.run_search(),
                _ => {}
            },
            Event::Menu { id, row, x, y } => self.open_context_menu(&id, row, Point::new(x, y), cx),
            Event::MenuAction { id } => self.handle_menu_action(&id, cx),
            Event::Drag { id, dx, dy } => self.handle_drag(&id, dx, dy, cx),
            Event::Released { id } => {
                if id.starts_with("col-split:")
                    && let Some((col_idx, _)) = self.column_resize.take()
                    && let Some(w) = self.tab().columns.get(col_idx).map(|c| c.width)
                {
                    self.save_column_width(col_idx, w);
                }
                if let Some(path) = self.pending_single.take() {
                    self.tab_mut().select_entry(&path, false, false);
                }
                self.drag = None;
            }
            Event::ExternalDrag { over, target, .. } => {
                if over {
                    if let Some(d) = &mut self.drag {
                        d.hover_target = target;
                    } else {
                        self.drag = Some(DragState {
                            paths: Vec::new(),
                            start: Point::default(),
                            active: true,
                            started_ole: false,
                            hover_target: target,
                        });
                    }
                } else if self.drag.as_ref().is_some_and(|d| !d.started_ole) {
                    self.drag = None;
                } else if let Some(d) = &mut self.drag {
                    d.hover_target = None;
                }
            }
            Event::ExternalDrop { paths, target, copy } => self.handle_drop(paths, target, copy),
            Event::Key { key, mods } => self.handle_key(key, mods, cx),
            Event::Active(true) | Event::Shown => {
                self.places = self.backend.places();
                self.reload_state();
            }
            Event::CloseRequested => cx.close(),
            _ => {}
        }
    }

    fn message(&mut self, message: Box<dyn Any + Send>, cx: &mut Cx) {
        if let Ok(msg) = message.downcast::<FinderMsg>() {
            self.handle_message(*msg, cx);
        }
    }
}

#[cfg(test)]
mod tests;
