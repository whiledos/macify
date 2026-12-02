use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use macify_core::settings::{FinderSettings, FinderView};
use macify_files::{
    listing::Entry,
    places::{Place, Places},
    preview::NativePreview,
    smart::SmartFolder,
};
use macify_ui::{
    Color, Key, Lang, Mods, Pixels, Size, Theme,
    engine::{Engine, Input},
    snapshot::{Snapshots, material},
    text::Fixed,
};
use serde_json::Value;

use super::{
    FinderApp, FinderMsg,
    model::{FinderBackend, PersistedState},
};

#[derive(Clone, Default)]
struct LogBackend(Rc<RefCell<FakeState>>);

#[derive(Default)]
struct FakeState {
    calls: Vec<String>,
    undo: Option<String>,
    clip_has: bool,
    tags: Vec<(String, String)>,
}

fn make_entry(name: &str, is_dir: bool, size: u64, modified: i64, cloud_only: bool) -> Entry {
    let ext = if is_dir { String::new() } else { name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default() };
    Entry {
        name: name.into(),
        path: format!(r"C:\Demo\{name}"),
        is_dir,
        is_link: false,
        hidden: name.starts_with('.'),
        cloud_only,
        kind: macify_files::text::kind_label(&ext, is_dir),
        ext,
        size,
        modified,
        created: modified,
        tags: vec![],
    }
}

impl FinderBackend for LogBackend {
    fn places(&mut self) -> Places {
        Places {
            favorites: vec![
                Place { id: "home".into(), name: "Home".into(), path: r"C:\Users\Demo".into(), icon: "home".into(), free: None, total: None },
                Place { id: "desktop".into(), name: "Desktop".into(), path: r"C:\Users\Demo\Desktop".into(), icon: "desktop".into(), free: None, total: None },
                Place { id: "downloads".into(), name: "Downloads".into(), path: r"C:\Users\Demo\Downloads".into(), icon: "downloads".into(), free: None, total: None },
            ],
            locations: vec![
                Place { id: "drive:C".into(), name: "Windows (C:)".into(), path: r"C:\".into(), icon: "drive".into(), free: Some(120_000_000_000), total: Some(500_000_000_000) },
                Place { id: "trash".into(), name: "Trash".into(), path: "macify://trash".into(), icon: "trash".into(), free: None, total: None },
            ],
        }
    }
    fn list(&mut self, _token: u64, _tab: u64, path: String, _show_hidden: bool) {
        self.0.borrow_mut().calls.push(format!("list {path}"));
    }
    fn load_subfolder(&mut self, _tab: u64, parent: String, _show_hidden: bool) {
        self.0.borrow_mut().calls.push(format!("sub {parent}"));
    }
    fn load_columns(&mut self, _token: u64, _tab: u64, paths: Vec<String>, _show_hidden: bool) {
        self.0.borrow_mut().calls.push(format!("cols {}", paths.join("|")));
    }
    fn watch(&mut self, path: Option<String>) {
        self.0.borrow_mut().calls.push(format!("watch {}", path.unwrap_or_default()));
    }
    fn search(&mut self, _token: u64, _tab: u64, root: String, query: String, _show_hidden: bool) {
        self.0.borrow_mut().calls.push(format!("search {root} {query}"));
    }
    fn load_smart(&mut self, _token: u64, _tab: u64, rule: SmartFolder) {
        self.0.borrow_mut().calls.push(format!("smart {}", rule.name));
    }
    fn load_tag(&mut self, _token: u64, _tab: u64, tag: String) {
        self.0.borrow_mut().calls.push(format!("tag {tag}"));
    }
    fn load_recents(&mut self, _token: u64, _tab: u64, paths: Vec<String>, _show_hidden: bool) {
        self.0.borrow_mut().calls.push(format!("recents {}", paths.len()));
    }
    fn preview(&mut self, _token: u64, path: String) {
        self.0.borrow_mut().calls.push(format!("preview {path}"));
    }
    fn info(&mut self, _token: u64, path: String, fast: bool) {
        self.0.borrow_mut().calls.push(format!("info {path} {fast}"));
    }
    fn request_icon(&mut self, _key: String, _path: String, _size: u32, _thumb: bool) {}
    fn open(&mut self, path: &Path) {
        self.0.borrow_mut().calls.push(format!("open {}", path.display()));
    }
    fn open_recycle_bin(&mut self) {
        self.0.borrow_mut().calls.push("trashbin".into());
    }
    fn open_terminal(&mut self, dir: &Path) {
        self.0.borrow_mut().calls.push(format!("term {}", dir.display()));
    }
    fn reveal(&mut self, path: &Path) {
        self.0.borrow_mut().calls.push(format!("reveal {}", path.display()));
    }
    fn shell_menu(&mut self, paths: Vec<PathBuf>, _x: f32, _y: f32, _extended: bool) {
        self.0.borrow_mut().calls.push(format!("shell {}", paths.len()));
    }
    fn rename(&mut self, path: PathBuf, new_name: String) {
        self.0.borrow_mut().calls.push(format!("rename {} -> {new_name}", path.display()));
    }
    fn batch_rename(&mut self, paths: Vec<PathBuf>, new_names: Vec<String>) {
        self.0.borrow_mut().calls.push(format!("batch {} {}", paths.len(), new_names.join(",")));
    }
    fn new_folder(&mut self, dir: PathBuf) {
        self.0.borrow_mut().calls.push(format!("mkdir {}", dir.display()));
    }
    fn copy_to(&mut self, items: Vec<PathBuf>, dir: PathBuf) {
        self.0.borrow_mut().calls.push(format!("copy {} -> {}", items.len(), dir.display()));
    }
    fn move_to(&mut self, items: Vec<PathBuf>, dir: PathBuf) {
        self.0.borrow_mut().calls.push(format!("move {} -> {}", items.len(), dir.display()));
    }
    fn duplicate(&mut self, items: Vec<PathBuf>) {
        self.0.borrow_mut().calls.push(format!("dup {}", items.len()));
    }
    fn trash(&mut self, items: Vec<PathBuf>) {
        self.0.borrow_mut().calls.push(format!("trash {}", items.len()));
    }
    fn undo(&mut self) {
        self.0.borrow_mut().calls.push("undo".into());
    }
    fn undo_label(&self) -> Option<String> {
        self.0.borrow().undo.clone()
    }
    fn clipboard_copy(&mut self, items: Vec<PathBuf>, cut: bool) {
        self.0.borrow_mut().calls.push(format!("clip {} cut={cut}", items.len()));
        self.0.borrow_mut().clip_has = true;
    }
    fn clipboard_has_files(&self) -> bool {
        self.0.borrow().clip_has
    }
    fn clipboard_paste(&mut self, dir: PathBuf) {
        self.0.borrow_mut().calls.push(format!("paste {}", dir.display()));
    }
    fn copy_text(&mut self, text: String) {
        self.0.borrow_mut().calls.push(format!("copy_text {text}"));
    }
    fn toggle_tag(&mut self, items: Vec<PathBuf>, tag: String) {
        self.0.borrow_mut().tags.push((items[0].to_string_lossy().into_owned(), tag));
    }
    fn tags_of(&self, _path: &Path) -> Vec<String> {
        vec!["red".into()]
    }
    fn set_setting(&mut self, path: &str, value: Value) {
        self.0.borrow_mut().calls.push(format!("setting {path}={value}"));
    }
    fn new_window(&mut self, path: Option<String>) {
        self.0.borrow_mut().calls.push(format!("newwin {}", path.unwrap_or_default()));
    }
    fn save_state(&mut self, _state: &PersistedState) {}
}

fn harness(view: FinderView, size: Size) -> (Engine, LogBackend) {
    let backend = LogBackend::default();
    let settings = FinderSettings {
        default_view: view,
        show_path_bar: true,
        show_status_bar: true,
        ..FinderSettings::default()
    };
    let mut app = FinderApp::new(settings, Some(r"C:\Demo".into()), None, Box::new(backend.clone()));
    let entries = vec![
        make_entry("Projects", true, 0, 1_750_000_000, false),
        make_entry("Photos", true, 0, 1_749_990_000, false),
        make_entry("Notes.txt", false, 4096, 1_750_001_000, false),
        make_entry("CloudDeck.pptx", false, 2_500_000, 1_749_000_000, true),
        make_entry("Budget.xlsx", false, 18_400, 1_748_000_000, false),
        make_entry(".hidden_env", false, 64, 1_747_000_000, false),
    ];
    let token = app.tab().list_token;
    let tab_id = app.tab().id;
    let mut dummy_cx = macify_ui::Cx::default();
    app.handle_message(
        FinderMsg::DirLoaded { token, tab: tab_id, path: r"C:\Demo".into(), entries: Ok(entries.clone()), free_space: Some(120_000_000_000) },
        &mut dummy_cx,
    );
    app.handle_message(
        FinderMsg::ColumnsLoaded {
            token,
            tab: tab_id,
            columns: vec![
                (r"C:\".into(), vec![Entry { path: r"C:\Demo".into(), ..make_entry("Demo", true, 0, 0, false) }], Some(r"C:\Demo".into())),
                (r"C:\Demo".into(), entries, Some(r"C:\Demo\Notes.txt".into())),
            ],
        },
        &mut dummy_cx,
    );
    backend.0.borrow_mut().calls.clear();
    let engine = Engine::new(Box::new(app), Theme::new(false, Color::rgb(0, 122, 255)), Lang::English, size);
    (engine, backend)
}

fn click(engine: &mut Engine, id: &str) {
    engine.frame(&mut Fixed);
    let at = engine.layout().item(id).unwrap_or_else(|| panic!("missing node {id}")).rect.center();
    engine.input(Input::PointerMove(at), &mut Fixed);
    engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerUp(at), &mut Fixed);
}

#[test]
fn tabs_history_and_views_work_and_ctrl_w_closes_tab_only() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    engine.frame(&mut Fixed);
    // Ctrl+T opens second tab, Ctrl+W closes it without closing window
    engine.input(Input::Key { key: Key::Char('T'), mods: Mods::CTRL }, &mut Fixed);
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("tab-new").is_some());
    engine.input(Input::Key { key: Key::Char('W'), mods: Mods::CTRL }, &mut Fixed);
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("tab-new").is_none(), "single tab hides tab strip");
    assert!(!engine.take_requests().contains(&macify_ui::Request::Close), "window stays open");

    // View switching
    click(&mut engine, "view:icons");
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("finder-icons").is_some());
    click(&mut engine, "view:columns");
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("miller-scroll").is_some());
    click(&mut engine, "view:gallery");
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("gallery-strip").is_some());

    // Hidden files toggle via Ctrl+Shift+.
    engine.input(Input::Key { key: Key::Char('.'), mods: Mods { ctrl: true, shift: true, alt: false } }, &mut Fixed);
    assert!(backend.0.borrow().calls.iter().any(|c| c == "setting finder.showHidden=true"));
}

#[test]
fn enter_renames_stem_only_and_preserves_extension() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    engine.input(Input::Key { key: Key::Enter, mods: Mods::NONE }, &mut Fixed);
    engine.frame(&mut Fixed);
    assert_eq!(engine.focused(), Some("inline-rename"));
    for c in "Summary".chars() {
        engine.input(Input::Char(c), &mut Fixed);
    }
    engine.input(Input::Key { key: Key::Enter, mods: Mods::NONE }, &mut Fixed);
    assert!(backend.0.borrow().calls.iter().any(|c| c == r"rename C:\Demo\Notes.txt -> Summary.txt"));
}

#[test]
fn context_menu_quick_look_and_external_drop_behave_correctly() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    engine.frame(&mut Fixed);
    let item_pt = engine.layout().item(r"entry:C:\Demo\Notes.txt").unwrap().rect.center();
    engine.input(Input::PointerDown { at: item_pt, right: true, clicks: 1, mods: Mods::NONE }, &mut Fixed);
    assert!(engine.popup_open());
    engine.input(Input::Key { key: Key::Escape, mods: Mods::NONE }, &mut Fixed);
    assert!(!engine.popup_open());

    // Quick Look via Space
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    engine.input(Input::Key { key: Key::Space, mods: Mods::NONE }, &mut Fixed);
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("ql-open").is_some());
    assert!(backend.0.borrow().calls.iter().any(|c| c == r"preview C:\Demo\Notes.txt"));
    engine.input(Input::Key { key: Key::Space, mods: Mods::NONE }, &mut Fixed);
    engine.frame(&mut Fixed);
    assert!(engine.layout().item("ql-open").is_none());

    // External drop from Explorer onto subfolder row moves or copies
    let sub_pt = engine.layout().item(r"entry:C:\Demo\Projects").unwrap().rect.center();
    engine.input(
        Input::ExternalDrop { paths: vec![PathBuf::from(r"C:\Temp\Dropped.pdf")], at: sub_pt, copy: true },
        &mut Fixed,
    );
    assert!(backend.0.borrow().calls.iter().any(|c| c == r"copy 1 -> C:\Demo\Projects"));
}

fn calls(backend: &LogBackend) -> Vec<String> {
    backend.0.borrow().calls.clone()
}

fn double_click(engine: &mut Engine, id: &str) {
    click(engine, id);
    engine.frame(&mut Fixed);
    let at = engine.layout().item(id).unwrap_or_else(|| panic!("missing node {id}")).rect.center();
    engine.input(Input::PointerDown { at, right: false, clicks: 2, mods: Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerUp(at), &mut Fixed);
}

fn ctrl_click(engine: &mut Engine, id: &str) {
    engine.frame(&mut Fixed);
    let at = engine.layout().item(id).unwrap_or_else(|| panic!("missing node {id}")).rect.center();
    engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::CTRL }, &mut Fixed);
    engine.input(Input::PointerUp(at), &mut Fixed);
}

fn press(engine: &mut Engine, key: Key) {
    engine.input(Input::Key { key, mods: Mods::NONE }, &mut Fixed);
}

#[test]
fn an_icon_tile_is_selected_by_a_click_and_opened_by_a_double_click() {
    let (mut engine, backend) = harness(FinderView::Icons, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    press(&mut engine, Key::Delete);
    assert_eq!(calls(&backend).iter().filter(|c| c.starts_with("trash")).count(), 1, "the clicked tile is the selection");

    double_click(&mut engine, r"entry:C:\Demo\Budget.xlsx");
    assert!(calls(&backend).iter().any(|c| c == r"open C:\Demo\Budget.xlsx"), "{:?}", calls(&backend));
}

#[test]
fn pressing_one_of_several_selected_items_keeps_them_all_for_a_drag() {
    let (mut engine, _) = harness(FinderView::List, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    ctrl_click(&mut engine, r"entry:C:\Demo\Budget.xlsx");
    engine.take_requests();

    engine.frame(&mut Fixed);
    let at = engine.layout().item(r"entry:C:\Demo\Notes.txt").unwrap().rect.center();
    engine.input(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE }, &mut Fixed);
    engine.input(Input::PointerMove(macify_ui::Point::new(at.x + 20.0, at.y + 20.0)), &mut Fixed);
    let dragged = engine.take_requests().into_iter().find_map(|r| match r {
        macify_ui::Request::StartDragFiles(paths) => Some(paths.len()),
        _ => None,
    });
    assert_eq!(dragged, Some(2));
}

#[test]
fn nested_items_of_an_opened_folder_can_be_acted_on() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    click(&mut engine, r"expand:C:\Demo\Projects");
    let mut inside = make_entry("Plan.txt", false, 10, 1_750_000_000, false);
    inside.path = r"C:\Demo\Projects\Plan.txt".into();
    engine.message(Box::new(FinderMsg::SubfolderLoaded { tab: 1, parent: r"C:\Demo\Projects".into(), entries: vec![inside] }), &mut Fixed);

    click(&mut engine, r"entry:C:\Demo\Projects\Plan.txt");
    press(&mut engine, Key::Delete);
    assert!(calls(&backend).iter().any(|c| c == "trash 1"), "{:?}", calls(&backend));
    press(&mut engine, Key::Enter);
    engine.frame(&mut Fixed);
    assert_eq!(engine.focused(), Some("inline-rename"));
}

#[test]
fn an_item_picked_in_an_earlier_column_is_the_one_acted_on_and_its_folder_takes_new_items() {
    let (mut engine, backend) = harness(FinderView::Columns, Size::new(1060.0, 680.0));
    // the first column is C:\, holding the folder "Demo"; the second holds the demo files
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    press(&mut engine, Key::Delete);
    assert!(calls(&backend).iter().any(|c| c == "trash 1"));

    press(&mut engine, Key::Enter);
    engine.frame(&mut Fixed);
    assert_eq!(engine.focused(), Some("inline-rename"), "a column row can be renamed in place");
    press(&mut engine, Key::Escape);

    engine.input(Input::Key { key: Key::Char('N'), mods: Mods { ctrl: true, shift: true, alt: false } }, &mut Fixed);
    assert!(calls(&backend).iter().any(|c| c == r"mkdir C:\Demo"), "{:?}", calls(&backend));
}

#[test]
fn a_change_in_the_folder_does_not_end_a_rename() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    press(&mut engine, Key::Enter);
    engine.message(Box::new(FinderMsg::DirChanged { overflow: false }), &mut Fixed);
    engine.message(Box::new(FinderMsg::DirChanged { overflow: false }), &mut Fixed);
    engine.frame(&mut Fixed);
    assert_eq!(engine.focused(), Some("inline-rename"));
    assert!(engine.layout().item("inline-rename").is_some());
    assert_eq!(calls(&backend).iter().filter(|c| c.starts_with("list ")).count(), 1, "one listing at a time");
}

#[test]
fn a_drag_to_another_drive_copies_and_a_drop_on_a_file_goes_to_its_folder() {
    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    engine.frame(&mut Fixed);
    let folder = engine.layout().item(r"entry:C:\Demo\Projects").unwrap().rect.center();
    let file = engine.layout().item(r"entry:C:\Demo\Notes.txt").unwrap().rect.center();
    let drop = |engine: &mut Engine, path: &str, at| {
        engine.input(Input::ExternalDrop { paths: vec![PathBuf::from(path)], at, copy: false }, &mut Fixed);
    };
    drop(&mut engine, r"D:\Temp\a.pdf", folder);
    drop(&mut engine, r"C:\Temp\b.pdf", folder);
    drop(&mut engine, r"C:\Temp\c.pdf", file);
    let done: Vec<String> = calls(&backend).into_iter().filter(|c| c.starts_with("copy ") || c.starts_with("move ")).collect();
    assert_eq!(done, [r"copy 1 -> C:\Demo\Projects", r"move 1 -> C:\Demo\Projects", r"move 1 -> C:\Demo"]);
}

#[test]
fn windows_sharing_the_state_file_keep_each_others_pins() {
    let file = std::env::temp_dir().join(format!("macify-finder-state-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let open = || FinderApp::new(FinderSettings::default(), Some(r"C:\Demo".into()), Some(file.clone()), Box::new(LogBackend::default()));
    let (mut one, mut two) = (open(), open());
    one.change_state(|state| state.pins.push(super::model::SavedPin { name: "A".into(), path: r"C:\A".into() }));
    two.change_state(|state| state.push_recent(r"C:\Demo\Notes.txt"));
    let saved = PersistedState::load(&file);
    let _ = std::fs::remove_file(&file);
    assert_eq!((saved.pins.len(), saved.recents.len()), (1, 1));
}

#[test]
fn a_picture_the_system_does_not_have_is_not_waited_for() {
    let mut app = FinderApp::new(FinderSettings::default(), Some(r"C:\Demo".into()), None, Box::new(LogBackend::default()));
    let mut cx = macify_ui::Cx::default();
    app.ensure_icon("a", r"C:\Demo\a", 32, false);
    app.ensure_icon("b", r"C:\Demo\b", 32, false);
    app.handle_message(FinderMsg::IconFailed { key: "a".into() }, &mut cx);
    app.handle_message(FinderMsg::IconDropped { key: "b".into() }, &mut cx);
    assert!(app.pending_icons.is_empty());
    app.ensure_icon("a", r"C:\Demo\a", 32, false);
    app.ensure_icon("b", r"C:\Demo\b", 32, false);
    assert_eq!(app.pending_icons.iter().collect::<Vec<_>>(), ["b"]);
}

#[test]
fn arrows_walk_the_columns_and_the_opened_folders_of_the_list() {
    let (mut engine, backend) = harness(FinderView::Columns, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Notes.txt");
    press(&mut engine, Key::Left);
    engine.frame(&mut Fixed);
    assert_eq!(engine.focused(), Some("col:0"), "back to the column of the folder");
    assert!(calls(&backend).iter().any(|c| c == r"cols C:\|C:\Demo"), "{:?}", calls(&backend));

    let (mut engine, backend) = harness(FinderView::List, Size::new(1060.0, 680.0));
    click(&mut engine, r"entry:C:\Demo\Projects");
    press(&mut engine, Key::Right);
    assert!(calls(&backend).iter().any(|c| c == r"sub C:\Demo\Projects"));
    let mut inside = make_entry("Plan.txt", false, 10, 1_750_000_000, false);
    inside.path = r"C:\Demo\Projects\Plan.txt".into();
    engine.message(Box::new(FinderMsg::SubfolderLoaded { tab: 1, parent: r"C:\Demo\Projects".into(), entries: vec![inside] }), &mut Fixed);
    press(&mut engine, Key::Right);
    press(&mut engine, Key::Left);
    press(&mut engine, Key::Delete);
    press(&mut engine, Key::Space);
    assert!(calls(&backend).iter().any(|c| c == r"preview C:\Demo\Projects"), "Left from a nested file is its folder: {:?}", calls(&backend));
}

#[test]
fn a_folder_opens_in_the_view_it_was_last_seen_in() {
    let mut state = PersistedState::default();
    state.note_view(r"C:\Pictures", FinderView::Gallery);
    state.note_view("macify://recents", FinderView::Icons);
    assert_eq!(state.view_of(r"c:\pictures"), Some(FinderView::Gallery));
    assert_eq!(state.views.len(), 1, "virtual places have no view of their own");

    let mut app = FinderApp::new(FinderSettings::default(), Some(r"C:\Demo".into()), None, Box::new(LogBackend::default()));
    app.state = state;
    let mut cx = macify_ui::Cx::default();
    app.navigate(r"C:\Pictures".into(), &mut cx);
    assert_eq!(app.tab().view, FinderView::Gallery);
}

#[test]
fn hundred_thousand_entries_stay_fast_in_list_and_icons() {
    let backend = LogBackend::default();
    let settings = FinderSettings { default_view: FinderView::List, ..FinderSettings::default() };
    let mut app = FinderApp::new(settings, Some(r"C:\Huge".into()), None, Box::new(backend));
    let mut big = Vec::with_capacity(100_000);
    for i in 0..100_000usize {
        big.push(make_entry(&format!("file-{i:06}.txt"), false, i as u64 * 10, 1_750_000_000, false));
    }
    let token = app.tab().list_token;
    let tab_id = app.tab().id;
    let mut cx = macify_ui::Cx::default();
    app.handle_message(FinderMsg::DirLoaded { token, tab: tab_id, path: r"C:\Huge".into(), entries: Ok(big), free_space: None }, &mut cx);
    let mut engine = Engine::new(Box::new(app), Theme::new(false, Color::rgb(0, 122, 255)), Lang::English, Size::new(1060.0, 680.0));
    let t0 = std::time::Instant::now();
    engine.frame(&mut Fixed);
    click(&mut engine, "view:icons");
    engine.frame(&mut Fixed);
    assert!(t0.elapsed().as_millis() < 2_000, "100k items layout took {:?}", t0.elapsed());
    assert!(engine.layout().items.len() < 400, "only visible rows + overscan should exist, got {}", engine.layout().items.len());
}

#[test]
fn every_finder_label_has_russian_and_ukrainian_translations() {
    let keys = [
        "Favorites", "Pins", "Locations", "Smart Folders", "Tags", "This PC", "Recents", "Trash",
        "Name", "Date Modified", "Size", "Kind", "Sort By", "Group By", "New Folder", "Get Info",
        "Quick Look", "Rename", "Rename Items", "Duplicate", "Copy", "Cut", "Paste", "Undo",
        "Copy Path", "Open in Terminal", "Show in File Explorer", "Show more options", "Move to Trash",
        "Auto-Fit Column", "Auto-Fit All Columns", "Reset Column Widths", "Path copied", "In Cloud",
    ];
    for key in keys {
        assert_ne!(Lang::Russian.text(key), key, "missing RU translation for {key}");
        assert_ne!(Lang::Ukrainian.text(key), key, "missing UK translation for {key}");
    }
}

/// Offline Direct2D visual snapshots of native Finder across views, themes, languages and widths.
#[test]
fn finder_snapshots_draw_cleanly_in_every_view_and_theme() {
    let mut snapshots = Snapshots::new().unwrap();
    let folder = std::env::var_os("MACIFY_UI_SNAPSHOTS").map(PathBuf::from);
    let configs = [
        ("finder-list-light", FinderView::List, false, Lang::English, Size::new(1060.0, 680.0), false, 0u8),
        ("finder-icons-dark", FinderView::Icons, true, Lang::Russian, Size::new(1060.0, 680.0), true, 0),
        ("finder-columns", FinderView::Columns, false, Lang::Ukrainian, Size::new(1060.0, 680.0), false, 0),
        ("finder-gallery-dark", FinderView::Gallery, true, Lang::Russian, Size::new(1060.0, 680.0), false, 0),
        ("finder-narrow", FinderView::Columns, true, Lang::Russian, Size::new(500.0, 640.0), false, 0),
        ("finder-menu", FinderView::List, false, Lang::English, Size::new(960.0, 640.0), false, 1),
        ("finder-batch-modal", FinderView::List, false, Lang::English, Size::new(960.0, 640.0), false, 2),
    ];

    for (name, view, dark, lang, size, open_preview, extra) in configs {
        let (mut engine, _) = harness(view, size);
        engine.theme = Theme::new(dark, Color::rgb(0, 122, 255));
        engine.lang = lang;
        if open_preview {
            click(&mut engine, "toggle-preview");
            click(&mut engine, r"entry:C:\Demo\Notes.txt");
        }
        if extra > 0 {
            let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 140, 255, 255]));
            let mut bgra = Vec::with_capacity(64 * 64 * 4);
            for p in img.pixels() {
                bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
            engine.message(
                Box::new(FinderMsg::IconLoaded {
                    key: r"i32:C:\Demo\Notes.txt".into(),
                    pixels: Pixels { width: 64, height: 64, bgra },
                }),
                &mut Fixed,
            );
            engine.input(Input::Key { key: Key::Char('A'), mods: Mods::CTRL }, &mut Fixed);
            click(&mut engine, "menu:more");
            engine.frame(&mut Fixed);
            if extra == 2 {
                // Click "Rename Items (5)..." in More menu ("popup/6")
                click(&mut engine, "popup/6");
            }
        } else {
            let id = if view == FinderView::Gallery { r"gallery:C:\Demo\Notes.txt" } else { r"entry:C:\Demo\Notes.txt" };
            click(&mut engine, id);
            if view == FinderView::Gallery {
                engine.message(
                    Box::new(FinderMsg::PreviewLoaded {
                        token: 0,
                        path: r"C:\Demo\Notes.txt".into(),
                        preview: NativePreview {
                            kind: "text",
                            pixels: None,
                            text: Some("# Release Notes\n\nMacify 2.0 native Finder.".into()),
                            truncated: false,
                            summary: "4.1 KB".into(),
                            size: 4096,
                            modified: 1_750_001_000,
                            created: 1_750_000_000,
                            cloud_only: false,
                        },
                    }),
                    &mut Fixed,
                );
            }
        }
        let backdrop = macify_ui::paint::Backdrop::Solid(material(&engine.theme));
        let picture = snapshots.engine(&mut engine, 1.0, backdrop).unwrap();
        assert!(picture.varied() > 2000, "{name} is blank");
        if let Some(dir) = &folder {
            std::fs::create_dir_all(dir).unwrap();
            image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba)
                .unwrap()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        }
    }
}
