//! Finder state, persistence, tabs, selection, tree flattening, Miller columns,
//! batch rename, smart folders, and virtual locations.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use macify_core::settings::{FinderSettings, FinderView};
use macify_files::{
    batch::{self, BatchMode, BatchPreview, IndexFormat},
    info::Info,
    listing::Entry,
    places,
    preview::NativePreview,
    smart::SmartFolder,
    sort::{self, GroupBy, Sort, SortKey},
    text::{civil_from_days, format_size, month_name},
};
use macify_ui::{Color, Lang, Point, text::Measure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const VIRTUAL_RECENTS: &str = "macify://recents";
pub const VIRTUAL_TRASH: &str = "macify://trash";
pub const VIRTUAL_TAG_PREFIX: &str = "macify://tag/";
pub const VIRTUAL_SMART_PREFIX: &str = "macify://smart/";

pub const TAG_COLORS: [(&str, &str, Color); 7] = [
    ("red", "Red", Color { r: 1.0, g: 59.0 / 255.0, b: 48.0 / 255.0, a: 1.0 }),
    ("orange", "Orange", Color { r: 1.0, g: 149.0 / 255.0, b: 0.0, a: 1.0 }),
    ("yellow", "Yellow", Color { r: 1.0, g: 204.0 / 255.0, b: 0.0, a: 1.0 }),
    ("green", "Green", Color { r: 52.0 / 255.0, g: 199.0 / 255.0, b: 89.0 / 255.0, a: 1.0 }),
    ("blue", "Blue", Color { r: 0.0, g: 122.0 / 255.0, b: 1.0, a: 1.0 }),
    ("purple", "Purple", Color { r: 175.0 / 255.0, g: 82.0 / 255.0, b: 222.0 / 255.0, a: 1.0 }),
    ("gray", "Gray", Color { r: 142.0 / 255.0, g: 142.0 / 255.0, b: 147.0 / 255.0, a: 1.0 }),
];

pub fn tag_color(id: &str) -> Color {
    TAG_COLORS.iter().find(|(k, _, _)| *k == id).map_or(TAG_COLORS[6].2, |(_, _, c)| *c)
}

pub fn tag_name(id: &str) -> &'static str {
    TAG_COLORS.iter().find(|(k, _, _)| *k == id).map_or("Tag", |(_, name, _)| *name)
}

pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn is_virtual(location: &str) -> bool {
    location.is_empty()
        || location == VIRTUAL_RECENTS
        || location == VIRTUAL_TRASH
        || location.starts_with(VIRTUAL_TAG_PREFIX)
        || location.starts_with(VIRTUAL_SMART_PREFIX)
}

pub fn same_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn folder_title(location: &str, smart_folders: &[SmartFolder], t: &dyn Fn(&str) -> &str) -> String {
    if location.is_empty() {
        return t("This PC").to_owned();
    }
    if location == VIRTUAL_RECENTS {
        return t("Recents").to_owned();
    }
    if location == VIRTUAL_TRASH {
        return t("Trash").to_owned();
    }
    if let Some(tag) = location.strip_prefix(VIRTUAL_TAG_PREFIX) {
        return t(tag_name(tag)).to_owned();
    }
    if let Some(id) = location.strip_prefix(VIRTUAL_SMART_PREFIX) {
        return smart_folders.iter().find(|s| s.id == id).map_or_else(|| t("Smart Folder").to_owned(), |s| s.name.clone());
    }
    let path = Path::new(location);
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => location.to_owned(),
    }
}

pub fn display_name(entry: &Entry, show_extensions: bool) -> &str {
    if show_extensions || entry.is_dir || entry.ext.is_empty() {
        return &entry.name;
    }
    match entry.name.rfind('.') {
        Some(dot) if dot > 0 => &entry.name[..dot],
        _ => &entry.name,
    }
}

pub fn stem_bytes(name: &str, is_dir: bool) -> usize {
    if is_dir {
        return name.len();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => dot,
        _ => name.len(),
    }
}

pub fn format_date(unix: i64, utc_offset: i64, lang: Lang) -> String {
    if unix <= 0 {
        return "—".into();
    }
    let adjusted = unix + utc_offset;
    let now_days = (now_unix() + utc_offset).div_euclid(86_400);
    let days = adjusted.div_euclid(86_400);
    let secs = adjusted.rem_euclid(86_400);
    let hour = secs / 3_600;
    let minute = (secs % 3_600) / 60;
    let time = format!("{hour:02}:{minute:02}");
    if days == now_days {
        return format!("{}, {time}", lang.text("Today"));
    }
    if days + 1 == now_days {
        return format!("{}, {time}", lang.text("Yesterday"));
    }
    let (year, month, day) = civil_from_days(days);
    format!("{day} {} {year}, {time}", lang.text(month_name(month)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPin {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersistedState {
    pub pins: Vec<SavedPin>,
    pub recents: Vec<String>,
    pub smart_folders: Vec<SmartFolder>,
    pub column_widths: Vec<f32>,
    pub list_widths: [f32; 4],
    pub collapsed_sections: Vec<String>,
    pub sidebar_open: Option<bool>,
    pub preview_open: Option<bool>,
    pub view: Option<FinderView>,
    pub icon_size: Option<f32>,
    pub window_size: Option<(f32, f32)>,
    /// The view each folder was last seen in, by its path in lower case.
    pub views: BTreeMap<String, FinderView>,
}

/// The most folders whose view is remembered.
const MAX_VIEWS: usize = 400;

impl PersistedState {
    pub fn note_view(&mut self, location: &str, view: FinderView) {
        if is_virtual(location) {
            return;
        }
        self.views.insert(location.to_lowercase(), view);
        while self.views.len() > MAX_VIEWS {
            self.views.pop_first();
        }
    }

    pub fn view_of(&self, location: &str) -> Option<FinderView> {
        self.views.get(&location.to_lowercase()).copied()
    }
    pub fn default_with_columns() -> Self {
        Self {
            list_widths: [300.0, 150.0, 82.0, 128.0],
            ..Self::default()
        }
    }

    pub fn load(file: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(file) else {
            return Self::default_with_columns();
        };
        let mut parsed: Self = serde_json::from_str(&raw).unwrap_or_else(|_| Self::default_with_columns());
        if parsed.list_widths == [0.0; 4] {
            parsed.list_widths = [300.0, 150.0, 82.0, 128.0];
        }
        parsed
    }

    pub fn save(&self, file: &Path) {
        if let Some(parent) = file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else { return };
        let tmp = file.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, file);
        }
    }

    pub fn push_recent(&mut self, path: &str) {
        if path.is_empty() || is_virtual(path) {
            return;
        }
        self.recents.retain(|p| !same_path(p, path));
        self.recents.insert(0, path.to_owned());
        self.recents.truncate(40);
    }

    pub fn is_collapsed(&self, section: &str) -> bool {
        self.collapsed_sections.iter().any(|s| s == section)
    }

    pub fn toggle_collapsed(&mut self, section: &str) {
        if let Some(pos) = self.collapsed_sections.iter().position(|s| s == section) {
            self.collapsed_sections.remove(pos);
        } else {
            self.collapsed_sections.push(section.to_owned());
        }
    }
}

/// One row of the virtualized list or icon grid.
#[derive(Clone, Debug, PartialEq)]
pub enum ListRow {
    Header(String),
    Root { index: usize },
    Nested { entry: Entry, depth: usize },
}

#[derive(Clone, Debug)]
pub enum GridRow {
    Header(String),
    Entries(Vec<usize>),
}

#[derive(Clone, Debug)]
pub struct MillerColumn {
    pub path: String,
    pub entries: Vec<Entry>,
    pub selected: Option<String>,
    pub width: f32,
    pub loading: bool,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: u64,
    pub location: String,
    pub history: Vec<String>,
    pub cursor: usize,
    pub view: FinderView,
    pub sort: Sort,
    pub group_by: GroupBy,
    pub search_query: String,
    pub search_root: Option<String>,
    pub search_active: bool,
    pub search_scope_all: bool,
    pub search_complete: bool,
    pub raw_entries: Vec<Entry>,
    pub entries: Vec<Entry>,
    pub expanded: HashMap<String, Vec<Entry>>,
    pub rows: Vec<ListRow>,
    pub grid_rows: Vec<GridRow>,
    pub grid_columns: usize,
    pub selected: HashSet<String>,
    pub anchor: Option<String>,
    pub columns: Vec<MillerColumn>,
    pub free_space: Option<u64>,
    pub loading: bool,
    /// A listing was asked for and has not come yet.
    pub in_flight: bool,
    /// The folder changed while its listing was on the way: read it once more after.
    pub dirty: bool,
    pub error: Option<String>,
    pub list_token: u64,
    pub search_token: u64,
}

impl Tab {
    pub fn new(id: u64, location: String, settings: &FinderSettings) -> Self {
        Self {
            id,
            history: vec![location.clone()],
            location,
            cursor: 0,
            view: settings.default_view,
            sort: Sort { key: SortKey::Name, ascending: true, folders_first: settings.folders_on_top },
            group_by: GroupBy::None,
            search_query: String::new(),
            search_root: None,
            search_active: false,
            search_scope_all: false,
            search_complete: true,
            raw_entries: Vec::new(),
            entries: Vec::new(),
            expanded: HashMap::new(),
            rows: Vec::new(),
            grid_rows: Vec::new(),
            grid_columns: 4,
            selected: HashSet::new(),
            anchor: None,
            columns: Vec::new(),
            free_space: None,
            loading: false,
            in_flight: false,
            dirty: false,
            error: None,
            list_token: 0,
            search_token: 0,
        }
    }

    pub fn can_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_forward(&self) -> bool {
        self.cursor + 1 < self.history.len()
    }

    pub fn navigate(&mut self, location: String) {
        if self.location != location {
            self.history.truncate(self.cursor + 1);
            self.history.push(location.clone());
            self.cursor = self.history.len() - 1;
            self.location = location;
        }
        self.selected.clear();
        self.anchor = None;
        self.expanded.clear();
        self.error = None;
        self.search_root = None;
    }

    pub fn back(&mut self) -> Option<String> {
        if !self.can_back() {
            return None;
        }
        self.cursor -= 1;
        self.location = self.history[self.cursor].clone();
        self.selected.clear();
        self.anchor = None;
        self.expanded.clear();
        Some(self.location.clone())
    }

    pub fn forward(&mut self) -> Option<String> {
        if !self.can_forward() {
            return None;
        }
        self.cursor += 1;
        self.location = self.history[self.cursor].clone();
        self.selected.clear();
        self.anchor = None;
        self.expanded.clear();
        Some(self.location.clone())
    }

    pub fn rebuild(&mut self, settings: &FinderSettings, now_unix: i64, utc_offset: i64) {
        self.entries = self
            .raw_entries
            .iter()
            .filter(|e| settings.show_hidden || !e.hidden)
            .cloned()
            .collect();
        self.sort.folders_first = settings.folders_on_top;
        sort::sort(&mut self.entries, &self.sort);
        let groups = sort::group(&mut self.entries, self.group_by, now_unix, utc_offset);

        self.rows.clear();
        if groups.is_empty() {
            if self.view == FinderView::List {
                for index in 0..self.entries.len() {
                    self.rows.push(ListRow::Root { index });
                    if self.entries[index].is_dir {
                        let path = self.entries[index].path.clone();
                        self.push_expanded(&path, 1, settings);
                    }
                }
            } else {
                for index in 0..self.entries.len() {
                    self.rows.push(ListRow::Root { index });
                }
            }
        } else {
            for group in &groups {
                self.rows.push(ListRow::Header(group.title.clone()));
                for index in group.start..group.start + group.len {
                    self.rows.push(ListRow::Root { index });
                }
            }
        }

        self.prune_selection();
        self.rebuild_grid(self.grid_columns.max(1));
    }

    /// Whether the column view shows its columns: search results and the virtual places have no folders to lay
    /// side by side and are shown as a list.
    pub fn shows_columns(&self) -> bool {
        self.view == FinderView::Columns && !self.search_active && !is_virtual(&self.location)
    }

    /// Every item on screen: what a selection can hold and what an operation may act on.
    pub fn visible(&self) -> Vec<&Entry> {
        if self.shows_columns() && !self.columns.is_empty() {
            return self.columns.iter().flat_map(|column| column.entries.iter()).collect();
        }
        if self.view != FinderView::List || self.rows.is_empty() {
            return self.entries.iter().collect();
        }
        self.rows
            .iter()
            .filter_map(|row| match row {
                ListRow::Root { index } => self.entries.get(*index),
                ListRow::Nested { entry, .. } => Some(entry),
                ListRow::Header(_) => None,
            })
            .collect()
    }

    /// Forget selected items that are gone.
    pub fn prune_selection(&mut self) {
        let mut present: HashSet<&str> = self.visible().into_iter().map(|e| e.path.as_str()).collect();
        // the newly listed folder counts before its column arrives
        present.extend(self.entries.iter().map(|e| e.path.as_str()));
        let selected: HashSet<String> = self.selected.iter().filter(|p| present.contains(p.as_str())).cloned().collect();
        let anchor = self.anchor.clone().filter(|a| present.contains(a.as_str()));
        self.selected = selected;
        self.anchor = anchor;
    }

    /// Every row's path in the order shown (list and grid views).
    pub fn row_paths(&self) -> Vec<&str> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                ListRow::Root { index } => self.entries.get(*index).map(|e| e.path.as_str()),
                ListRow::Nested { entry, .. } => Some(entry.path.as_str()),
                ListRow::Header(_) => None,
            })
            .collect()
    }

    fn push_expanded(&mut self, parent: &str, depth: usize, settings: &FinderSettings) {
        let Some(children) = self.expanded.get(parent) else { return };
        let mut sorted: Vec<Entry> = children.iter().filter(|e| settings.show_hidden || !e.hidden).cloned().collect();
        sort::sort(&mut sorted, &self.sort);
        let max_depth = 6;
        for child in sorted {
            let sub = child.path.clone();
            let dir = child.is_dir;
            self.rows.push(ListRow::Nested { entry: child, depth });
            if dir && depth < max_depth {
                self.push_expanded(&sub, depth + 1, settings);
            }
        }
    }

    pub fn rebuild_grid(&mut self, cols: usize) {
        let cols = cols.max(1);
        self.grid_columns = cols;
        self.grid_rows.clear();
        let mut current: Vec<usize> = Vec::with_capacity(cols);
        for row in &self.rows {
            match row {
                ListRow::Header(title) => {
                    if !current.is_empty() {
                        self.grid_rows.push(GridRow::Entries(std::mem::take(&mut current)));
                    }
                    self.grid_rows.push(GridRow::Header(title.clone()));
                }
                ListRow::Root { index } => {
                    current.push(*index);
                    if current.len() >= cols {
                        self.grid_rows.push(GridRow::Entries(std::mem::take(&mut current)));
                    }
                }
                ListRow::Nested { .. } => {}
            }
        }
        if !current.is_empty() {
            self.grid_rows.push(GridRow::Entries(current));
        }
    }

    pub fn selected_entries(&self) -> Vec<Entry> {
        self.visible().into_iter().filter(|e| self.selected.contains(&e.path)).cloned().collect()
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.visible().into_iter().filter(|e| self.selected.contains(&e.path)).map(|e| PathBuf::from(&e.path)).collect()
    }

    pub fn primary_selected(&self) -> Option<&Entry> {
        let visible = self.visible();
        self.anchor
            .as_deref()
            .and_then(|p| visible.iter().find(|e| e.path == p && self.selected.contains(&e.path)))
            .or_else(|| visible.iter().find(|e| self.selected.contains(&e.path)))
            .copied()
    }

    pub fn select_entry(&mut self, path: &str, ctrl: bool, shift: bool) {
        if shift && let Some(anchor) = self.anchor.clone() {
            let range: Option<Vec<String>> = {
                let order = self.row_paths();
                match (order.iter().position(|p| *p == anchor), order.iter().position(|p| *p == path)) {
                    (Some(a), Some(b)) => Some(order[a.min(b)..=a.max(b)].iter().map(|p| (*p).to_owned()).collect()),
                    _ => None,
                }
            };
            if let Some(range) = range {
                if !ctrl {
                    self.selected.clear();
                }
                self.selected.extend(range);
                return;
            }
        }
        if ctrl {
            if !self.selected.remove(path) {
                self.selected.insert(path.to_owned());
                self.anchor = Some(path.to_owned());
            }
        } else {
            self.selected.clear();
            self.selected.insert(path.to_owned());
            self.anchor = Some(path.to_owned());
        }
    }
}

pub fn auto_fit_column_width(entries: &[Entry], show_extensions: bool, measure: &mut dyn Measure) -> f32 {
    let style = macify_ui::TextStyle::body();
    let mut widest = 120.0f32;
    for entry in entries.iter().take(400) {
        let name = display_name(entry, show_extensions);
        let w = measure.size(name, &style, f32::INFINITY).w + 68.0;
        if w > widest {
            widest = w;
        }
    }
    widest.clamp(170.0, 440.0)
}

#[derive(Clone, Debug)]
pub struct RenameState {
    pub path: String,
    pub value: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct BatchModal {
    pub paths: Vec<PathBuf>,
    pub names: Vec<String>,
    pub is_dirs: Vec<bool>,
    pub folder_names: Vec<String>,
    /// 0 = Replace Text, 1 = Add Text, 2 = Format
    pub mode: usize,
    pub find: String,
    pub replace: String,
    pub add_text: String,
    pub add_at_end: bool,
    pub base: String,
    pub counter: bool,
    pub start: String,
    pub format_at_end: bool,
    pub preview: Vec<BatchPreview>,
}

impl BatchModal {
    pub fn open(selected: &[Entry], all_in_folder: &[Entry]) -> Option<Self> {
        if selected.len() < 2 {
            return None;
        }
        let paths: Vec<PathBuf> = selected.iter().map(|e| PathBuf::from(&e.path)).collect();
        let names: Vec<String> = selected.iter().map(|e| e.name.clone()).collect();
        let is_dirs: Vec<bool> = selected.iter().map(|e| e.is_dir).collect();
        let folder_names: Vec<String> = all_in_folder.iter().map(|e| e.name.clone()).collect();
        let mut modal = Self {
            paths,
            names,
            is_dirs,
            folder_names,
            mode: 0,
            find: String::new(),
            replace: String::new(),
            add_text: String::new(),
            add_at_end: true,
            base: "Item".into(),
            counter: false,
            start: "1".into(),
            format_at_end: true,
            preview: Vec::new(),
        };
        modal.recompute();
        Some(modal)
    }

    pub fn recompute(&mut self) {
        let mode = match self.mode {
            0 => BatchMode::Replace { find: self.find.clone(), replace: self.replace.clone() },
            1 => BatchMode::Add { text: self.add_text.clone(), at_end: self.add_at_end },
            _ => BatchMode::Format {
                base: self.base.clone(),
                format: if self.counter { IndexFormat::Counter } else { IndexFormat::Index },
                start: self.start.trim().parse::<u32>().unwrap_or(1),
                at_end: self.format_at_end,
            },
        };
        let items: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let folder: Vec<&str> = self.folder_names.iter().map(String::as_str).collect();
        self.preview = batch::plan(&items, &self.is_dirs, &folder, &mode);
    }

    pub fn has_error(&self) -> bool {
        self.preview.iter().any(|p| p.error.is_some())
    }
}

#[derive(Clone, Debug)]
pub struct SmartModal {
    pub editing_id: Option<String>,
    pub name: String,
    pub scope: String,
    pub query: String,
    pub extensions: String,
    /// 0 = Any, 1..=7 = TAG_COLORS[i - 1]
    pub tag_idx: usize,
    pub recent_days: String,
}

impl SmartModal {
    pub fn new(scope: String) -> Self {
        Self {
            editing_id: None,
            name: "New Smart Folder".into(),
            scope,
            query: String::new(),
            extensions: String::new(),
            tag_idx: 0,
            recent_days: String::new(),
        }
    }

    pub fn to_rule(&self, next_id: String) -> Option<SmartFolder> {
        let name = self.name.trim();
        let scope = self.scope.trim();
        if name.is_empty() || scope.is_empty() {
            return None;
        }
        let extensions = self
            .extensions
            .split([',', ' ', ';'])
            .map(|s| s.trim().trim_start_matches('.').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let tag = self.tag_idx.checked_sub(1).and_then(|i| TAG_COLORS.get(i)).map(|(id, _, _)| (*id).to_owned());
        let modified_within_days = self.recent_days.trim().parse::<u32>().ok().filter(|&d| d > 0);
        Some(SmartFolder {
            id: self.editing_id.clone().unwrap_or(next_id),
            name: name.to_owned(),
            scope: PathBuf::from(scope),
            query: self.query.trim().to_owned(),
            extensions,
            tag,
            include_hidden: false,
            folders_only: None,
            modified_within_days,
        })
    }
}

#[derive(Clone, Debug)]
pub struct QuickLookState {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub ext: String,
    pub preview: Option<NativePreview>,
    pub loading: bool,
    pub token: u64,
}

#[derive(Clone, Debug)]
pub struct InfoState {
    pub path: String,
    pub info: Option<Info>,
    pub calculating: bool,
    pub tags: Vec<String>,
    pub token: u64,
}

#[derive(Clone, Debug)]
pub struct DragState {
    pub paths: Vec<PathBuf>,
    pub start: Point,
    pub active: bool,
    pub started_ole: bool,
    pub hover_target: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub error: bool,
}

pub fn icon_columns(stage_width: f32, tile_w: f32, gap: f32) -> usize {
    let usable = (stage_width - 28.0).max(tile_w);
    (((usable + gap) / (tile_w + gap)).floor() as usize).max(1)
}

pub fn status_text(
    selected_count: usize,
    total_count: usize,
    selected_bytes: u64,
    free_space: Option<u64>,
    t: &dyn Fn(&str) -> &str,
) -> String {
    let items_word = if total_count == 1 { t("item") } else { t("items") };
    let base = if selected_count > 0 {
        if selected_bytes > 0 {
            format!("{selected_count} {} {total_count} {items_word} · {}", t("of"), format_size(selected_bytes))
        } else {
            format!("{selected_count} {} {total_count} {items_word}", t("of"))
        }
    } else {
        format!("{total_count} {items_word}")
    };
    match free_space {
        Some(free) => format!("{base} · {} {}", format_size(free), t("available")),
        None => base,
    }
}

/// Backend operations implemented cleanly by `app/apps` in production and by fakes in unit tests.
pub trait FinderBackend {
    fn places(&mut self) -> places::Places;
    fn list(&mut self, token: u64, tab: u64, path: String, show_hidden: bool);
    fn load_subfolder(&mut self, tab: u64, parent: String, show_hidden: bool);
    fn load_columns(&mut self, token: u64, tab: u64, paths: Vec<String>, show_hidden: bool);
    fn watch(&mut self, path: Option<String>);
    fn search(&mut self, token: u64, tab: u64, root: String, query: String, show_hidden: bool);
    fn load_smart(&mut self, token: u64, tab: u64, rule: SmartFolder);
    fn load_tag(&mut self, token: u64, tab: u64, tag: String);
    fn load_recents(&mut self, token: u64, tab: u64, paths: Vec<String>, show_hidden: bool);
    fn preview(&mut self, token: u64, path: String);
    fn info(&mut self, token: u64, path: String, fast: bool);
    fn request_icon(&mut self, key: String, path: String, size: u32, thumb: bool);
    fn open(&mut self, path: &Path);
    fn open_recycle_bin(&mut self);
    fn open_terminal(&mut self, dir: &Path);
    fn reveal(&mut self, path: &Path);
    fn shell_menu(&mut self, paths: Vec<PathBuf>, x: f32, y: f32, extended: bool);
    fn rename(&mut self, path: PathBuf, new_name: String);
    fn batch_rename(&mut self, paths: Vec<PathBuf>, new_names: Vec<String>);
    fn new_folder(&mut self, dir: PathBuf);
    fn copy_to(&mut self, items: Vec<PathBuf>, dir: PathBuf);
    fn move_to(&mut self, items: Vec<PathBuf>, dir: PathBuf);
    fn duplicate(&mut self, items: Vec<PathBuf>);
    fn trash(&mut self, items: Vec<PathBuf>);
    fn undo(&mut self);
    fn undo_label(&self) -> Option<String>;
    fn clipboard_copy(&mut self, items: Vec<PathBuf>, cut: bool);
    fn clipboard_has_files(&self) -> bool;
    fn clipboard_paste(&mut self, dir: PathBuf);
    fn copy_text(&mut self, text: String);
    fn toggle_tag(&mut self, items: Vec<PathBuf>, tag: String);
    fn tags_of(&self, path: &Path) -> Vec<String>;
    fn set_setting(&mut self, path: &str, value: Value);
    fn new_window(&mut self, path: Option<String>);
    fn save_state(&mut self, state: &PersistedState);
}
