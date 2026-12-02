//! Finder's declarative UI views: sidebar, tabs, toolbar, 4 file views, preview inspector,
//! path/status bars, Quick Look, Get Info, Batch Rename, Smart Folders, and toast overlay.

use std::path::Path;

use macify_core::settings::FinderView;
use macify_files::{
    listing::Entry,
    places,
    sort::{GroupBy, SortKey},
    text::format_size,
};
use macify_ui::{
    Align, Breakpoint, ButtonKind, Color, Glass, Ink, Insets, Justify, Node, Paint, Role, Symbol, TextStyle, ViewCx, widgets,
};

use crate::{
    FinderApp,
    model::{
        BatchModal, GridRow, InfoState, ListRow, QuickLookState, SmartModal, TAG_COLORS, VIRTUAL_RECENTS,
        VIRTUAL_SMART_PREFIX, VIRTUAL_TAG_PREFIX, VIRTUAL_TRASH, display_name, folder_title, format_date,
        is_virtual, same_path, status_text, tag_color,
    },
};

pub const SIDEBAR_WIDE: f32 = 216.0;
pub const SIDEBAR_COMPACT: f32 = 184.0;
pub const INSPECTOR_W: f32 = 248.0;
pub const TOOLBAR_H: f32 = 52.0;

pub fn window(app: &mut FinderApp, cx: &ViewCx) -> Node {
    let narrow = cx.breakpoint() == Breakpoint::Narrow;
    let show_sidebar = app.sidebar_open && !narrow;

    app.prepare_frame(cx);

    let main_col = Node::column()
        .fill_width()
        .fill_height()
        .paint(Paint::Window)
        .child(toolbar(app, cx, narrow, show_sidebar))
        .children(if app.tabs.len() > 1 { Some(tab_bar(app, cx)) } else { None })
        .children(search_bar(app, cx))
        .child(stage(app, cx, narrow, show_sidebar))
        .children(path_bar(app, cx))
        .children(status_bar(app, cx));

    let mut body = Node::row().align(Align::Stretch).fill_width().fill_height();
    if show_sidebar {
        let side_w = if cx.breakpoint() == Breakpoint::Compact { SIDEBAR_COMPACT } else { SIDEBAR_WIDE };
        body = body.child(sidebar(app, cx, side_w));
    }
    body = body.child(main_col);

    let mut root = Node::stack().fill_width().fill_height().child(body);
    if let Some(ql) = &app.quicklook {
        root = root.child(quicklook_modal(app, cx, ql));
    } else if let Some(info) = &app.info {
        root = root.child(info_modal(cx, info, app.utc_offset));
    } else if let Some(batch) = &app.batch {
        root = root.child(batch_modal(cx, batch));
    } else if let Some(smart) = &app.smart_modal {
        root = root.child(smart_modal(cx, smart));
    }
    if let Some(toast) = &app.toast {
        root = root.child(toast_overlay(toast.message.as_str(), toast.error));
    }
    root
}

/// Whether files being dragged are over this entry.
fn is_drop_target(app: &FinderApp, path: &str) -> bool {
    app.drag.as_ref().and_then(|d| d.hover_target.as_deref()).and_then(|t| t.strip_prefix("entry:")) == Some(path)
}

fn place_symbol(icon: &str) -> Symbol {
    match icon {
        "home" => Symbol::Home,
        "desktop" => Symbol::Desktop,
        "documents" => Symbol::Document,
        "downloads" => Symbol::Download,
        "pictures" => Symbol::Picture,
        "music" => Symbol::Music,
        "videos" => Symbol::ViewGallery,
        "removable" => Symbol::Usb,
        "network" => Symbol::Network,
        "disc" | "drive" => Symbol::Drive,
        "trash" => Symbol::Trash,
        _ => Symbol::Folder,
    }
}

fn section_header(app: &FinderApp, cx: &ViewCx, id: &str, label: &str, extra: Option<Node>) -> Node {
    let collapsed = app.state.is_collapsed(id);
    let chev = if collapsed { Symbol::ChevronRight } else { Symbol::ChevronDown };
    let title = Node::pressable(format!("sec:{id}"))
        .fill_width()
        .h(24.0)
        .radius(6.0)
        .hover(Paint::Fill)
        .name(cx.t(label).to_owned())
        .child(
            Node::row()
                .gap(4.0)
                .padding(Insets::xy(6.0, 0.0))
                .child(Node::icon(chev, 11.0, Ink::Faint))
                .child(Node::text(cx.t(label), TextStyle::new(11.0, 600).color(Ink::Dim)).fill_width()),
        );
    match extra {
        Some(btn) => Node::row().gap(2.0).child(title).child(btn),
        None => title,
    }
}

#[allow(clippy::too_many_arguments)]
fn sidebar_place_row(
    id: String,
    symbol: Symbol,
    icon_color: Color,
    label: &str,
    selected: bool,
    drop_hot: bool,
    compact: bool,
    drive: Option<(Option<u64>, Option<u64>)>,
) -> Node {
    let mut item = widgets::sidebar_item(id, symbol, icon_color, label.to_owned(), selected, compact);
    if drop_hot {
        item = item.paint(Paint::Selected).border();
    }
    if let Some((Some(free), Some(total))) = drive
        && total > 0
    {
        let used = ((total.saturating_sub(free)) as f32 / total as f32).clamp(0.0, 1.0);
        return Node::column()
            .gap(2.0)
            .child(item)
            .child(Node::row().padding(Insets::new(28.0, 0.0, 10.0, 4.0)).child(Node::progress(used).h(3.0).fill_width()));
    }
    item
}

fn sidebar(app: &FinderApp, cx: &ViewCx, width: f32) -> Node {
    let tab = app.tab();
    let compact = false;
    let accent = cx.theme.accent;
    let drop_hot = |target: &str| app.drag.as_ref().and_then(|d| d.hover_target.as_deref()).is_some_and(|t| t == target);

    let mut items = Vec::new();

    // Favorites
    items.push(section_header(app, cx, "favorites", "Favorites", None));
    if !app.state.is_collapsed("favorites") {
        let recents_active = tab.location == VIRTUAL_RECENTS;
        items.push(sidebar_place_row(
            format!("go:{VIRTUAL_RECENTS}"),
            Symbol::Clock,
            accent,
            cx.t("Recents"),
            recents_active,
            false,
            compact,
            None,
        ));
        for fav in &app.places.favorites {
            let active = same_path(&tab.location, &fav.path);
            let id = format!("go:{}", fav.path);
            items.push(sidebar_place_row(
                id.clone(),
                place_symbol(&fav.icon),
                accent,
                cx.t(&fav.name),
                active,
                drop_hot(&id),
                compact,
                None,
            ));
        }
    }

    // Pins
    if !app.state.pins.is_empty() {
        items.push(Node::space(6.0));
        items.push(section_header(app, cx, "pins", "Pins", None));
        if !app.state.is_collapsed("pins") {
            for pin in &app.state.pins {
                let active = same_path(&tab.location, &pin.path);
                let id = format!("go:{}", pin.path);
                let row = sidebar_place_row(id.clone(), Symbol::Folder, accent, &pin.name, active, drop_hot(&id), compact, None);
                items.push(row);
            }
        }
    }

    // Locations
    items.push(Node::space(6.0));
    items.push(section_header(app, cx, "locations", "Locations", None));
    if !app.state.is_collapsed("locations") {
        items.push(sidebar_place_row(
            "go:".into(),
            Symbol::Desktop,
            accent,
            cx.t("This PC"),
            tab.location.is_empty(),
            false,
            compact,
            None,
        ));
        for loc in &app.places.locations {
            if loc.icon == "trash" {
                let id = format!("go:{VIRTUAL_TRASH}");
                items.push(sidebar_place_row(
                    id.clone(),
                    Symbol::Trash,
                    Color::rgb(120, 120, 128),
                    cx.t(&loc.name),
                    tab.location == VIRTUAL_TRASH,
                    drop_hot(&id),
                    compact,
                    None,
                ));
            } else {
                let active = same_path(&tab.location, &loc.path);
                let id = format!("go:{}", loc.path);
                items.push(sidebar_place_row(
                    id.clone(),
                    place_symbol(&loc.icon),
                    Color::rgb(110, 125, 145),
                    &loc.name,
                    active,
                    drop_hot(&id),
                    compact,
                    Some((loc.free, loc.total)),
                ));
            }
        }
    }

    // Smart Folders
    items.push(Node::space(6.0));
    let add_smart = Node::symbol_button("smart:new", Symbol::Plus, cx.t("New Smart Folder")).w(22.0).h(22.0);
    items.push(section_header(app, cx, "smart", "Smart Folders", Some(add_smart)));
    if !app.state.is_collapsed("smart") {
        if app.state.smart_folders.is_empty() {
            items.push(
                Node::row()
                    .padding(Insets::xy(10.0, 2.0))
                    .child(Node::text(cx.t("No Smart Folders"), TextStyle::small()).fill_width()),
            );
        } else {
            for sf in &app.state.smart_folders {
                let target = format!("{VIRTUAL_SMART_PREFIX}{}", sf.id);
                let active = tab.location == target;
                items.push(sidebar_place_row(
                    format!("go:{target}"),
                    Symbol::Gear,
                    accent,
                    &sf.name,
                    active,
                    false,
                    compact,
                    None,
                ));
            }
        }
    }

    // Tags
    if app.settings.show_tags_in_sidebar {
        items.push(Node::space(6.0));
        items.push(section_header(app, cx, "tags", "Tags", None));
        if !app.state.is_collapsed("tags") {
            for (id, label, color) in TAG_COLORS {
                let target = format!("{VIRTUAL_TAG_PREFIX}{id}");
                let active = tab.location == target;
                items.push(
                    Node::pressable(format!("go:{target}"))
                        .fill_width()
                        .radius(8.0)
                        .h(28.0)
                        .paint(if active { Paint::Selected } else { Paint::None })
                        .hover(Paint::Fill)
                        .selected(active)
                        .role(Role::TabItem)
                        .name(cx.t(label).to_owned())
                        .child(
                            Node::row()
                                .gap(9.0)
                                .padding(Insets::xy(10.0, 0.0))
                                .child(Node::stack().w(10.0).h(10.0).radius(5.0).paint(Paint::Solid(color)))
                                .child(Node::text(cx.t(label), TextStyle::label().color(Ink::Primary)).fill_width()),
                        ),
                );
            }
        }
    }

    let list = Node::scroll("sidebar-scroll")
        .padding(Insets::new(10.0, 6.0, 10.0, 12.0))
        .gap(2.0)
        .children(items);

    Node::column()
        .id("sidebar")
        .w(width)
        .fill_height()
        .paint(Paint::Sidebar)
        .glass(Glass::regular())
        .child(
            Node::row()
                .h(TOOLBAR_H)
                .padding(Insets::xy(16.0, 0.0))
                .drag_region()
                .child(Node::traffic_lights()),
        )
        .child(list)
}

fn toolbar(app: &FinderApp, cx: &ViewCx, narrow: bool, show_sidebar: bool) -> Node {
    let tab = app.tab();
    let scroll_key = match tab.view {
        FinderView::List => "finder-list",
        FinderView::Icons => "finder-icons",
        FinderView::Columns => "miller-scroll",
        FinderView::Gallery => "gallery-strip",
    };
    let scrolled = (cx.scroll)(scroll_key) > 4.0;
    let writable = !is_virtual(&tab.location) && !tab.search_active;
    let has_selection = !tab.selected.is_empty();

    let mut bar = Vec::new();
    if !show_sidebar {
        bar.push(Node::traffic_lights());
        bar.push(Node::space(4.0));
    }
    bar.push(Node::symbol_button("toggle-sidebar", Symbol::SidebarToggle, cx.t("Toggle Sidebar")));
    bar.push(widgets::capsule([
        Node::symbol_button("back", Symbol::ChevronLeft, cx.t("Back")).enabled(tab.can_back()),
        Node::symbol_button("forward", Symbol::ChevronRight, cx.t("Forward")).enabled(tab.can_forward()),
    ]));

    if app.editing_path {
        bar.push(
            Node::field("path-field", app.path_input.clone(), cx.t("Enter path…"))
                .fill_width()
                .h(30.0)
                .name(cx.t("Path").to_owned()),
        );
    } else {
        let title = folder_title(&tab.location, &app.state.smart_folders, &|s| cx.t(s));
        let heading = Node::pressable("start-path")
            .fill_width()
            .h(30.0)
            .radius(8.0)
            .hover(Paint::Fill)
            .name(title.clone())
            .child(
                Node::row()
                    .padding(Insets::xy(8.0, 0.0))
                    .gap(6.0)
                    .child(Node::text(title, TextStyle::title()).fill_width()),
            );
        bar.push(heading);
    }

    if !narrow {
        let v_btn = |id: &str, sym: Symbol, tip: &str, active: bool| {
            Node::symbol_button(id, sym, cx.t(tip)).selected(active).paint(if active { Paint::Selected } else { Paint::None })
        };
        bar.push(widgets::capsule([
            v_btn("view:icons", Symbol::ViewIcons, "Icons", tab.view == FinderView::Icons),
            v_btn("view:list", Symbol::ViewList, "List", tab.view == FinderView::List),
            v_btn("view:columns", Symbol::ViewColumns, "Columns", tab.view == FinderView::Columns),
            v_btn("view:gallery", Symbol::ViewGallery, "Gallery", tab.view == FinderView::Gallery),
        ]));
    }

    let mut actions = vec![
        Node::symbol_button("menu:sort", Symbol::Sort, cx.t("Sort By")),
        Node::symbol_button("action:new-folder", Symbol::NewFolder, cx.t("New Folder")).enabled(writable),
    ];
    if !narrow {
        actions.push(Node::symbol_button("menu:tags", Symbol::Tag, cx.t("Tags")).enabled(has_selection));
        actions.push(Node::symbol_button("action:trash", Symbol::Trash, cx.t("Move to Trash")).enabled(has_selection));
        actions.push(
            Node::symbol_button("toggle-preview", Symbol::Inspector, cx.t("Show Preview"))
                .selected(app.preview_open)
                .paint(if app.preview_open { Paint::Selected } else { Paint::None }),
        );
    }
    actions.push(Node::symbol_button("menu:more", Symbol::More, cx.t("More")));
    bar.push(widgets::capsule(actions));

    let search_w = if narrow { 92.0 } else { 184.0 };
    bar.push(widgets::search_capsule("search", tab.search_query.clone(), cx.t("Search"), search_w));

    widgets::toolbar(bar, scrolled, cx.theme.window)
}

fn tab_bar(app: &FinderApp, cx: &ViewCx) -> Node {
    let mut strip = Vec::new();
    for (index, tab) in app.tabs.iter().enumerate() {
        let active = index == app.active_tab;
        let title = folder_title(&tab.location, &app.state.smart_folders, &|s| cx.t(s));
        let drop_hot = app.drag.as_ref().and_then(|d| d.hover_target.as_deref()).is_some_and(|t| t == format!("tab:{}", tab.id));
        let close_btn = Node::symbol_button(format!("tab-close:{}", tab.id), Symbol::Close, cx.t("Close Tab")).w(18.0).h(18.0);
        let pill = Node::pressable(format!("tab:{}", tab.id))
            .fill_width()
            .h(26.0)
            .radius(7.0)
            .paint(if drop_hot {
                Paint::Selected
            } else if active {
                Paint::Card
            } else {
                Paint::None
            })
            .hover(Paint::Fill)
            .selected(active)
            .role(Role::TabItem)
            .name(title.clone())
            .child(
                Node::row()
                    .gap(6.0)
                    .padding(Insets::new(10.0, 0.0, 4.0, 0.0))
                    .child(Node::text(title, TextStyle::label().size(12.0).color(if active { Ink::Primary } else { Ink::Dim })).fill_width())
                    .child(close_btn),
            );
        strip.push(pill);
    }
    strip.push(Node::symbol_button("tab-new", Symbol::Plus, cx.t("New Tab")).w(26.0).h(26.0));
    Node::column()
        .child(Node::row().h(30.0).gap(4.0).padding(Insets::xy(10.0, 2.0)).children(strip))
        .child(Node::divider())
}

fn search_bar(app: &FinderApp, cx: &ViewCx) -> Option<Node> {
    let tab = app.tab();
    if !tab.search_active || tab.search_query.trim().is_empty() {
        return None;
    }
    let root_label = tab.search_root.as_deref().map_or_else(|| cx.t("This PC").to_owned(), |r| {
        if r.is_empty() { cx.t("This PC").to_owned() } else { folder_title(r, &app.state.smart_folders, &|s| cx.t(s)) }
    });
    let here_btn = Node::button("scope:here", root_label)
        .button_kind(if !tab.search_scope_all { ButtonKind::Primary } else { ButtonKind::Normal })
        .h(24.0);
    let all_btn = Node::button("scope:all", cx.t("Home"))
        .button_kind(if tab.search_scope_all { ButtonKind::Primary } else { ButtonKind::Normal })
        .h(24.0);
    let count_text = if tab.loading {
        cx.t("Searching…").to_owned()
    } else if !tab.search_complete {
        format!("{} {}+", tab.entries.len(), cx.t("items"))
    } else {
        format!("{} {}", tab.entries.len(), cx.t("items"))
    };
    Some(
        Node::column()
            .child(
                Node::row()
                    .h(32.0)
                    .gap(8.0)
                    .padding(Insets::xy(14.0, 0.0))
                    .paint(Paint::Fill)
                    .child(Node::text(cx.t("Search:"), TextStyle::label().color(Ink::Dim)))
                    .child(here_btn)
                    .child(all_btn)
                    .child(Node::spacer())
                    .child(Node::text(count_text, TextStyle::small())),
            )
            .child(Node::divider()),
    )
}

fn stage(app: &mut FinderApp, cx: &ViewCx, narrow: bool, _show_sidebar: bool) -> Node {
    let tab = app.tab();
    let view = tab.view;
    // columns stay on screen when the folder furthest in is empty or cannot be read: the ones before it are not
    let columns = tab.shows_columns();
    let body = if columns {
        columns_view(app, cx, narrow)
    } else if let Some(err) = &tab.error {
        Node::column()
            .fill_width()
            .fill_height()
            .justify(Justify::Center)
            .align(Align::Center)
            .child(widgets::empty_state(Symbol::Info, err.clone()))
    } else if tab.entries.is_empty() && !tab.loading {
        let msg = if tab.search_active && !tab.search_query.trim().is_empty() {
            cx.t("No matching files")
        } else {
            cx.t("This folder is empty")
        };
        Node::column()
            .fill_width()
            .fill_height()
            .justify(Justify::Center)
            .align(Align::Center)
            .child(widgets::empty_state(Symbol::Folder, msg))
    } else {
        match view {
            // search results and virtual places in the column view are a list
            FinderView::List | FinderView::Columns => list_view(app, cx, narrow),
            FinderView::Icons => icons_view(app, cx),
            FinderView::Gallery => gallery_view(app, cx),
        }
    };

    let show_inspector = app.preview_open && !narrow && view != FinderView::Columns && app.tab().primary_selected().is_some();
    if show_inspector {
        Node::row()
            .align(Align::Stretch)
            .fill_width()
            .fill_height()
            .child(Node::column().fill_width().fill_height().child(body))
            .child(Node::divider())
            .child(inspector_pane(app, cx))
    } else {
        Node::column().fill_width().fill_height().child(body)
    }
}

fn list_view(app: &FinderApp, cx: &ViewCx, narrow: bool) -> Node {
    let tab = app.tab();
    let selected_idx = tab.primary_selected().and_then(|sel| {
        tab.rows.iter().position(|r| match r {
            ListRow::Root { index } => tab.entries[*index].path == sel.path,
            ListRow::Nested { entry, .. } => entry.path == sel.path,
            ListRow::Header(_) => false,
        })
    });
    let sort_arrow = |key: SortKey| {
        if tab.sort.key == key {
            if tab.sort.ascending { " ↑" } else { " ↓" }
        } else {
            ""
        }
    };
    let hdr_btn = |id: &str, label: &str, key: SortKey, w: Option<f32>, align: Align| {
        let text = format!("{}{}", cx.t(label), sort_arrow(key));
        let mut node = Node::pressable(id)
            .h(26.0)
            .radius(5.0)
            .hover(Paint::Fill)
            .name(text.clone())
            .child(Node::row().padding(Insets::xy(8.0, 0.0)).child(Node::text(text, TextStyle::small().align(align)).fill_width()));
        node = match w {
            Some(width) => node.w(width),
            None => node.fill_width(),
        };
        node
    };
    let widths = app.state.list_widths;
    let mut headers = vec![hdr_btn("col-sort:name", "Name", SortKey::Name, None, Align::Start)];
    if !narrow {
        headers.push(hdr_btn("col-sort:modified", "Date Modified", SortKey::Modified, Some(widths[1]), Align::Start));
        headers.push(hdr_btn("col-sort:size", "Size", SortKey::Size, Some(widths[2]), Align::End));
        headers.push(hdr_btn("col-sort:kind", "Kind", SortKey::Kind, Some(widths[3]), Align::Start));
    }

    Node::column()
        .fill_width()
        .fill_height()
        .child(Node::row().h(26.0).gap(6.0).padding(Insets::xy(14.0, 0.0)).children(headers))
        .child(Node::divider())
        .child(Node::list("finder-list", tab.rows.len(), 28.0, selected_idx).padding(Insets::xy(8.0, 4.0)))
}

pub fn list_row(app: &mut FinderApp, index: usize, cx: &ViewCx) -> Node {
    let tab = app.tab();
    let Some(item) = tab.rows.get(index).cloned() else {
        return Node::stack();
    };
    match item {
        ListRow::Header(title) => Node::row()
            .h(28.0)
            .padding(Insets::xy(10.0, 4.0))
            .child(Node::text(title, TextStyle::new(11.5, 700).color(Ink::Dim))),
        ListRow::Root { index: entry_idx } => {
            let Some(entry) = tab.entries.get(entry_idx).cloned() else {
                return Node::stack();
            };
            render_list_entry(app, &entry, 0, index, cx)
        }
        ListRow::Nested { entry, depth } => render_list_entry(app, &entry, depth, index, cx),
    }
}

fn render_list_entry(app: &mut FinderApp, entry: &Entry, depth: usize, row_idx: usize, cx: &ViewCx) -> Node {
    let (selected, expanded, tree) = {
        let tab = app.tab();
        let tree = tab.view == FinderView::List && !tab.search_active && tab.group_by == GroupBy::None;
        (tab.selected.contains(&entry.path), tab.expanded.contains_key(&entry.path), tree)
    };
    let narrow = cx.breakpoint() == Breakpoint::Narrow;
    let cut = app.cut_paths.contains(&entry.path);
    let drop_hot = entry.is_dir && is_drop_target(app, &entry.path);

    let icon_key = app.icon_key(&entry.path, 20, false);
    app.ensure_icon(&icon_key, &entry.path, 32, false);

    let indent = depth as f32 * 18.0;
    let expander = if entry.is_dir && tree && !is_virtual(&entry.path) {
        let sym = if expanded { Symbol::ChevronDown } else { Symbol::ChevronRight };
        Node::symbol_button(format!("expand:{}", entry.path), sym, cx.t("Expand")).w(18.0).h(18.0)
    } else {
        Node::space(18.0)
    };

    let mut icon_area = Node::stack().w(20.0).h(20.0).child(Node::image(icon_key, 18.0));
    if entry.is_link {
        icon_area = icon_area.child(
            Node::stack()
                .self_align(Align::End)
                .w(9.0)
                .h(9.0)
                .radius(2.0)
                .paint(Paint::Card)
                .child(Node::icon(Symbol::External, 7.0, Ink::Dim)),
        );
    }

    let name_node = if let Some(ren) = &app.renaming
        && ren.path == entry.path
    {
        Node::field("inline-rename", ren.value.clone(), "").h(22.0).fill_width()
    } else {
        let shown = display_name(entry, app.settings.show_extensions).to_owned();
        Node::text(shown, TextStyle::body().color(Ink::Primary)).fill_width()
    };

    let mut row_items = vec![Node::space(indent), expander, icon_area, name_node];
    if entry.cloud_only {
        row_items.push(Node::icon(Symbol::Cloud, 13.0, Ink::Dim));
    }
    if !entry.tags.is_empty() {
        let mut dots = Node::row().gap(3.0);
        for t in entry.tags.iter().take(3) {
            dots = dots.child(Node::stack().w(7.0).h(7.0).radius(3.5).paint(Paint::Solid(tag_color(t))));
        }
        row_items.push(dots);
    }

    if !narrow {
        let widths = app.state.list_widths;
        let date_str = format_date(entry.modified, app.utc_offset, cx.lang);
        let size_str = if entry.is_dir { "—".into() } else { format_size(entry.size) };
        row_items.push(Node::text(date_str, TextStyle::small().color(Ink::Dim)).w(widths[1]));
        row_items.push(Node::text(size_str, TextStyle::small().color(Ink::Dim).align(Align::End)).w(widths[2]));
        row_items.push(Node::text(cx.t(&entry.kind), TextStyle::small().color(Ink::Dim)).w(widths[3]));
    }

    let mut row = Node::pressable(format!("entry:{}", entry.path))
        .h(28.0)
        .radius(6.0)
        .draggable()
        .selected(selected)
        .paint(if drop_hot || selected { Paint::Selected } else if row_idx % 2 == 1 { Paint::Solid(cx.theme.fill.fade(0.35)) } else { Paint::None })
        .hover(Paint::Fill)
        .name(entry.name.clone())
        .child(Node::row().gap(6.0).padding(Insets::xy(6.0, 0.0)).children(row_items));

    if drop_hot {
        row = row.border();
    }
    if cut {
        row = row.opacity(0.45);
    }
    row
}

fn icons_view(app: &FinderApp, _cx: &ViewCx) -> Node {
    let tab = app.tab();
    let tile_size = (64.0 * app.settings.icon_size).clamp(42.0, 124.0);
    let row_h = tile_size + 52.0;
    let selected_row = tab.primary_selected().and_then(|sel| {
        tab.grid_rows.iter().position(|r| match r {
            GridRow::Entries(list) => list.iter().any(|&i| tab.entries[i].path == sel.path),
            GridRow::Header(_) => false,
        })
    });
    Node::list("finder-icons", tab.grid_rows.len(), row_h, selected_row).padding(Insets::xy(14.0, 10.0))
}

pub fn icon_row(app: &mut FinderApp, index: usize, _cx: &ViewCx) -> Node {
    let tab = app.tab();
    let Some(row) = tab.grid_rows.get(index).cloned() else {
        return Node::stack();
    };
    let tile_size = (64.0 * app.settings.icon_size).clamp(42.0, 124.0);
    let tile_w = (tile_size + 36.0).clamp(88.0, 160.0);
    let thumb_px = (tile_size * 1.5).clamp(48.0, 256.0) as u32;
    let row_h = tile_size + 52.0;

    match row {
        GridRow::Header(title) => Node::row()
            .h(row_h)
            .align(Align::End)
            .padding(Insets::xy(6.0, 8.0))
            .child(Node::text(title, TextStyle::new(13.0, 700).color(Ink::Dim))),
        GridRow::Entries(indices) => {
            let mut tiles = Vec::with_capacity(indices.len());
            for entry_idx in indices {
                let Some(entry) = app.tab().entries.get(entry_idx).cloned() else { continue };
                let selected = app.tab().selected.contains(&entry.path);
                let cut = app.cut_paths.contains(&entry.path);
                let drop_hot = entry.is_dir && is_drop_target(app, &entry.path);
                let want_thumb = !entry.is_dir && !entry.cloud_only;
                let key = app.icon_key(&entry.path, thumb_px, want_thumb);
                app.ensure_icon(&key, &entry.path, thumb_px, want_thumb);

                let box_h = tile_size + 8.0;
                let mut art = Node::stack()
                    .w(tile_size + 12.0)
                    .h(box_h)
                    .radius(10.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .paint(if selected { Paint::Selected } else { Paint::None })
                    .child(Node::image(key, tile_size));
                if drop_hot {
                    art = art.border();
                }
                if entry.cloud_only {
                    art = art.child(
                        Node::stack()
                            .self_align(Align::End)
                            .w(16.0)
                            .h(16.0)
                            .radius(8.0)
                            .paint(Paint::Card)
                            .child(Node::icon(Symbol::Cloud, 11.0, Ink::Dim)),
                    );
                }

                let label = if let Some(ren) = &app.renaming
                    && ren.path == entry.path
                {
                    Node::field("inline-rename", ren.value.clone(), "").w(tile_w - 6.0).h(22.0)
                } else {
                    let mut dots = Node::row().gap(2.0).justify(Justify::Center);
                    for t in entry.tags.iter().take(3) {
                        dots = dots.child(Node::stack().w(6.0).h(6.0).radius(3.0).paint(Paint::Solid(tag_color(t))));
                    }
                    let text = Node::text(
                        display_name(&entry, app.settings.show_extensions).to_owned(),
                        TextStyle::body().size(11.5).align(Align::Center).lines(2),
                    );
                    if entry.tags.is_empty() {
                        text
                    } else {
                        Node::column().align(Align::Center).gap(2.0).child(text).child(dots)
                    }
                };

                let mut card = Node::pressable(format!("entry:{}", entry.path))
                    .w(tile_w)
                    .h(row_h - 4.0)
                    .radius(10.0)
                    .draggable()
                    .selected(selected)
                    .hover(Paint::Fill)
                    .name(entry.name.clone())
                    .child(Node::column().align(Align::Center).padding(Insets::xy(4.0, 4.0)).gap(4.0).child(art).child(label));
                if cut {
                    card = card.opacity(0.45);
                }
                tiles.push(card);
            }
            // painted (with nothing): otherwise the list marks the whole row of the selected tile
            Node::row().h(row_h).gap(12.0).align(Align::Start).paint(Paint::Solid(Color::black(0.0))).children(tiles)
        }
    }
}

fn columns_view(app: &FinderApp, cx: &ViewCx, narrow: bool) -> Node {
    let tab = app.tab();
    if tab.columns.is_empty() {
        return widgets::empty_state(Symbol::Folder, cx.t("Loading…"));
    }
    if narrow {
        let last_idx = tab.columns.len() - 1;
        let col = &tab.columns[last_idx];
        let sel = col.selected.as_deref().and_then(|p| col.entries.iter().position(|e| e.path == p));
        return Node::column()
            .fill_width()
            .fill_height()
            .child(Node::list(format!("col:{last_idx}"), col.entries.len(), 26.0, sel).padding(Insets::xy(6.0, 4.0)));
    }

    let mut panes = Vec::new();
    for (idx, col) in tab.columns.iter().enumerate() {
        let sel = col.selected.as_deref().and_then(|p| col.entries.iter().position(|e| e.path == p));
        let pane = Node::column()
            .w(col.width)
            .fill_height()
            .child(Node::list(format!("col:{idx}"), col.entries.len(), 26.0, sel).padding(Insets::xy(6.0, 4.0)));
        panes.push(pane);
        panes.push(
            Node::pressable(format!("col-split:{idx}"))
                .w(6.0)
                .fill_height()
                .draggable()
                .hover(Paint::Fill)
                .name(cx.t("Resize Column").to_owned())
                .child(Node::row().justify(Justify::Center).fill_height().child(Node::divider().fill_height())),
        );
    }
    if let Some(sel) = tab.primary_selected()
        && !sel.is_dir
    {
        panes.push(inspector_pane(app, cx));
    }
    Node::scroll_x("miller-scroll").align(Align::Stretch).children(panes)
}

pub fn column_row(app: &mut FinderApp, col_idx: usize, row_idx: usize, _cx: &ViewCx) -> Node {
    let tab = app.tab();
    let Some(col) = tab.columns.get(col_idx) else { return Node::stack() };
    let Some(entry) = col.entries.get(row_idx).cloned() else { return Node::stack() };
    let selected = col.selected.as_deref() == Some(entry.path.as_str());
    let key = app.icon_key(&entry.path, 20, false);
    app.ensure_icon(&key, &entry.path, 24, false);

    let name = match &app.renaming {
        Some(ren) if ren.path == entry.path => Node::field("inline-rename", ren.value.clone(), "").h(22.0).fill_width(),
        _ => Node::text(display_name(&entry, app.settings.show_extensions).to_owned(), TextStyle::body()).fill_width(),
    };
    let drop_hot = entry.is_dir && is_drop_target(app, &entry.path);
    let mut row = vec![Node::image(key, 16.0), name];
    if entry.cloud_only {
        row.push(Node::icon(Symbol::Cloud, 12.0, Ink::Dim));
    }
    if entry.is_dir {
        row.push(Node::icon(Symbol::ChevronRight, 11.0, Ink::Faint));
    }
    Node::pressable(format!("entry:{}", entry.path))
        .h(26.0)
        .radius(6.0)
        .paint(if selected || drop_hot { Paint::Selected } else { Paint::None })
        .hover(Paint::Fill)
        .selected(selected)
        .draggable()
        .name(entry.name)
        .child(Node::row().gap(6.0).padding(Insets::xy(8.0, 0.0)).children(row))
}

fn gallery_view(app: &mut FinderApp, cx: &ViewCx) -> Node {
    let (selected, window_entries) = {
        let tab = app.tab();
        let selected = tab.primary_selected().or_else(|| tab.entries.first()).cloned();
        let total = tab.entries.len();
        let center = selected
            .as_ref()
            .and_then(|sel| tab.entries.iter().position(|e| e.path == sel.path))
            .unwrap_or(0);
        let start = center.saturating_sub(40);
        let end = (start + 80).min(total);
        (selected, tab.entries[start..end].to_vec())
    };
    let stage_node = if let Some(entry) = &selected {
        let key = app.icon_key(&entry.path, 512, !entry.is_dir && !entry.cloud_only);
        app.ensure_icon(&key, &entry.path, 512, !entry.is_dir && !entry.cloud_only);
        let art = if let Some(pv) = &app.gallery_preview
            && pv.0 == entry.path
        {
            if let Some(text) = &pv.1.text {
                Node::scroll("gallery-text")
                    .fill_width()
                    .fill_height()
                    .padding(14.0)
                    .paint(Paint::Card)
                    .radius(10.0)
                    .border()
                    .child(Node::text(text.clone(), TextStyle::body().size(12.0).mono().wrapping()))
            } else if app.images.contains_key(&format!("prev:{}", entry.path)) {
                Node::picture(format!("prev:{}", entry.path)).fill_width().fill_height()
            } else {
                Node::image(key, 128.0)
            }
        } else {
            Node::image(key, 128.0)
        };
        Node::column()
            .fill_width()
            .fill_height()
            .padding(Insets::xy(24.0, 14.0))
            .align(Align::Center)
            .justify(Justify::Center)
            .gap(8.0)
            .child(Node::stack().fill_width().fill_height().align(Align::Center).justify(Justify::Center).child(art))
            .child(match &app.renaming {
                Some(ren) if ren.path == entry.path => Node::field("inline-rename", ren.value.clone(), "").w(280.0).h(24.0),
                _ => Node::text(entry.name.clone(), TextStyle::title().align(Align::Center)),
            })
            .child(Node::text(
                format!(
                    "{} · {}",
                    cx.t(&entry.kind),
                    if entry.is_dir { "—".into() } else { format_size(entry.size) }
                ),
                TextStyle::small(),
            ))
    } else {
        widgets::empty_state(Symbol::ViewGallery, cx.t("No item selected"))
    };

    let mut strip = Vec::with_capacity(window_entries.len());
    for e in &window_entries {
        let active = selected.as_ref().is_some_and(|s| s.path == e.path);
        let key = app.icon_key(&e.path, 64, !e.is_dir && !e.cloud_only);
        app.ensure_icon(&key, &e.path, 64, !e.is_dir && !e.cloud_only);
        strip.push(
            Node::pressable(format!("gallery:{}", e.path))
                .w(68.0)
                .h(68.0)
                .radius(8.0)
                .paint(if active { Paint::Selected } else { Paint::Fill })
                .hover(Paint::FillStrong)
                .selected(active)
                .name(e.name.clone())
                .child(Node::stack().align(Align::Center).justify(Justify::Center).child(Node::image(key, 48.0))),
        );
    }

    Node::column()
        .fill_width()
        .fill_height()
        .child(stage_node)
        .child(Node::divider())
        .child(Node::scroll_x("gallery-strip").h(84.0).padding(Insets::xy(12.0, 8.0)).gap(8.0).children(strip))
}

fn inspector_pane(app: &FinderApp, cx: &ViewCx) -> Node {
    let Some(entry) = app.tab().primary_selected().cloned() else {
        return Node::stack().w(INSPECTOR_W);
    };
    let key = if app.images.contains_key(&format!("prev:{}", entry.path)) {
        format!("prev:{}", entry.path)
    } else {
        app.icon_key(&entry.path, 160, !entry.is_dir && !entry.cloud_only)
    };

    let art = if key.starts_with("prev:") {
        Node::picture(key).w(196.0).h(140.0)
    } else {
        Node::image(key, 96.0)
    };

    let mut tag_dots = Node::row().gap(6.0);
    for (id, label, color) in TAG_COLORS {
        let on = entry.tags.iter().any(|t| t == id);
        tag_dots = tag_dots.child(
            Node::pressable(format!("itag:{id}"))
                .w(18.0)
                .h(18.0)
                .radius(9.0)
                .paint(if on { Paint::Selected } else { Paint::None })
                .padding(3.0)
                .name(cx.t(label).to_owned())
                .selected(on)
                .child(Node::stack().w(12.0).h(12.0).radius(6.0).paint(Paint::Solid(color)).border()),
        );
    }

    let size_text = if entry.is_dir {
        app.inspector_summary.clone().unwrap_or_else(|| "—".into())
    } else {
        format_size(entry.size)
    };

    let mut rows = vec![
        widgets::value_row(cx.t("Kind").to_owned(), cx.t(&entry.kind).to_owned()),
        widgets::value_row(cx.t("Size").to_owned(), size_text),
        widgets::value_row(
            cx.t("Modified").to_owned(),
            format_date(entry.modified, app.utc_offset, cx.lang),
        ),
        widgets::value_row(
            cx.t("Created").to_owned(),
            format_date(entry.created, app.utc_offset, cx.lang),
        ),
    ];
    if entry.cloud_only {
        rows.push(widgets::value_row(cx.t("Status").to_owned(), cx.t("In Cloud").to_owned()));
    }

    Node::scroll("inspector-scroll")
        .w(INSPECTOR_W)
        .fill_height()
        .padding(14.0)
        .gap(12.0)
        .child(Node::stack().h(140.0).fill_width().align(Align::Center).justify(Justify::Center).child(art))
        .child(Node::text(entry.name.clone(), TextStyle::title().size(14.0).wrapping()))
        .child(tag_dots)
        .child(widgets::group(rows))
        .child(
            Node::row()
                .gap(8.0)
                .child(Node::button("action:info", cx.t("Get Info")).fill_width())
                .child(Node::button("action:open", cx.t("Open")).fill_width()),
        )
}

fn path_bar(app: &FinderApp, cx: &ViewCx) -> Option<Node> {
    if !app.settings.show_path_bar {
        return None;
    }
    let tab = app.tab();
    if is_virtual(&tab.location) {
        return None;
    }
    let crumbs = places::breadcrumbs(Path::new(&tab.location));
    let mut nodes = Vec::new();
    for (idx, crumb) in crumbs.iter().enumerate() {
        if idx > 0 {
            nodes.push(Node::icon(Symbol::ChevronRight, 10.0, Ink::Faint));
        }
        let label = if crumb.path.is_empty() { cx.t("This PC").to_owned() } else { crumb.name.clone() };
        let id = format!("go:{}", crumb.path);
        let hot = app.drag.as_ref().and_then(|d| d.hover_target.as_deref()).is_some_and(|t| t == id);
        nodes.push(
            Node::pressable(id)
                .h(20.0)
                .radius(5.0)
                .paint(if hot { Paint::Selected } else { Paint::None })
                .hover(Paint::Fill)
                .name(label.clone())
                .child(Node::row().padding(Insets::xy(6.0, 0.0)).child(Node::text(label, TextStyle::small().color(Ink::Dim)))),
        );
    }
    Some(
        Node::column()
            .child(Node::divider())
            .child(Node::row().h(26.0).gap(2.0).padding(Insets::xy(10.0, 0.0)).children(nodes)),
    )
}

fn status_bar(app: &FinderApp, cx: &ViewCx) -> Option<Node> {
    let tab = app.tab();
    let zoom_visible = matches!(tab.view, FinderView::Icons | FinderView::Gallery);
    if !app.settings.show_status_bar && !zoom_visible {
        return None;
    }
    let sel = tab.selected_entries();
    let sel_bytes: u64 = sel.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
    let text = if app.settings.show_status_bar {
        status_text(sel.len(), tab.entries.len(), sel_bytes, tab.free_space, &|s| cx.t(s))
    } else {
        String::new()
    };
    let mut row = Node::row()
        .h(26.0)
        .padding(Insets::xy(12.0, 0.0))
        .gap(10.0)
        .child(Node::text(text, TextStyle::small()).fill_width());
    if zoom_visible {
        row = row.child(Node::slider("zoom", app.settings.icon_size, 0.6, 1.8, 0.05).w(110.0).name(cx.t("Icon size").to_owned()));
    }
    Some(Node::column().child(Node::divider()).child(row))
}

fn modal_shell(cx: &ViewCx, title: String, width: f32, body: Node, footer: Node) -> Node {
    let card = Node::column()
        .w(width.min(cx.size.w - 32.0))
        .gap(12.0)
        .padding(18.0)
        .radius(16.0)
        .paint(Paint::Solid(cx.theme.menu.alpha(1.0)))
        .border()
        .shadow()
        .role(Role::Group)
        .name(title.clone())
        .child(Node::text(title, TextStyle::title()))
        .child(body)
        .child(footer);

    Node::stack()
        .id("scrim")
        .modal()
        .paint(Paint::Solid(Color::black(0.32)))
        .align(Align::Center)
        .justify(Justify::Center)
        .fill_width()
        .fill_height()
        .child(card)
}

fn quicklook_modal(app: &FinderApp, cx: &ViewCx, ql: &QuickLookState) -> Node {
    let body = if ql.loading {
        Node::stack().h(260.0).align(Align::Center).justify(Justify::Center).child(Node::text(cx.t("Loading…"), TextStyle::help()))
    } else if let Some(pv) = &ql.preview {
        if let Some(text) = &pv.text {
            Node::scroll("ql-text")
                .fill_width()
                .h(300.0)
                .padding(12.0)
                .paint(Paint::Card)
                .radius(10.0)
                .border()
                .child(Node::text(text.clone(), TextStyle::body().size(12.0).mono().wrapping()))
        } else if app.images.contains_key(&format!("ql:{}", ql.path)) {
            Node::stack()
                .fill_width()
                .h(300.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(Node::picture(format!("ql:{}", ql.path)).fill_width().fill_height())
        } else {
            widgets::empty_state(if pv.cloud_only { Symbol::Cloud } else { Symbol::Document }, pv.summary.clone())
        }
    } else {
        widgets::empty_state(Symbol::Document, cx.t("No preview available"))
    };
    let footer = Node::row()
        .gap(8.0)
        .child(Node::text(cx.t("← / → navigate · Space close"), TextStyle::small()).fill_width())
        .child(Node::button("ql-open", cx.t("Open")).button_kind(ButtonKind::Normal))
        .child(Node::button("modal-close", cx.t("Close")).button_kind(ButtonKind::Primary));
    modal_shell(cx, ql.name.clone(), 580.0, body, footer)
}

fn info_modal(cx: &ViewCx, info: &InfoState, utc_offset: i64) -> Node {
    let mut rows = Vec::new();
    let title = info.info.as_ref().map_or_else(|| cx.t("Get Info").to_owned(), |i| i.entry.name.clone());
    if let Some(data) = &info.info {
        rows.push(widgets::value_row(cx.t("Kind").to_owned(), cx.t(&data.entry.kind).to_owned()));
        let size = if info.calculating { format!("{}…", data.size_text) } else { data.size_text.clone() };
        rows.push(widgets::value_row(cx.t("Size").to_owned(), size));
        rows.push(widgets::value_row(cx.t("Where").to_owned(), data.location.clone()));
        rows.push(widgets::value_row(cx.t("Created").to_owned(), format_date(data.entry.created, utc_offset, cx.lang)));
        rows.push(widgets::value_row(cx.t("Modified").to_owned(), format_date(data.entry.modified, utc_offset, cx.lang)));
        if data.read_only {
            rows.push(widgets::value_row(cx.t("Permissions").to_owned(), cx.t("Read only").to_owned()));
        }
    } else {
        rows.push(widgets::value_row(cx.t("Path").to_owned(), info.path.clone()));
    }
    let mut tags = Node::row().gap(6.0);
    for (id, label, color) in TAG_COLORS {
        let on = info.tags.iter().any(|t| t == id);
        tags = tags.child(
            Node::pressable(format!("info-tag:{id}"))
                .w(20.0)
                .h(20.0)
                .radius(10.0)
                .paint(if on { Paint::Selected } else { Paint::None })
                .padding(3.0)
                .name(cx.t(label).to_owned())
                .child(Node::stack().w(14.0).h(14.0).radius(7.0).paint(Paint::Solid(color)).border()),
        );
    }
    let body = Node::column().gap(10.0).child(tags).child(widgets::group(rows));
    let footer = Node::row()
        .gap(8.0)
        .child(Node::button("info-copy", cx.t("Copy Path")).fill_width())
        .child(Node::button("modal-close", cx.t("Close")).button_kind(ButtonKind::Primary).fill_width());
    modal_shell(cx, title, 390.0, body, footer)
}

fn batch_modal(cx: &ViewCx, batch: &BatchModal) -> Node {
    let modes = vec![cx.t("Replace Text").to_owned(), cx.t("Add Text").to_owned(), cx.t("Format").to_owned()];
    let mut body = Node::column().gap(10.0).child(Node::segmented("batch-mode", modes, batch.mode));
    match batch.mode {
        0 => {
            body = body
                .child(widgets::form_row(cx.t("Find").to_owned(), None, Node::field("batch-find", batch.find.clone(), "").w(220.0)))
                .child(widgets::form_row(cx.t("Replace with").to_owned(), None, Node::field("batch-replace", batch.replace.clone(), "").w(220.0)));
        }
        1 => {
            let pos = vec![cx.t("Before name").to_owned(), cx.t("After name").to_owned()];
            body = body
                .child(widgets::form_row(cx.t("Add").to_owned(), None, Node::field("batch-add", batch.add_text.clone(), "").w(220.0)))
                .child(widgets::form_row(cx.t("Position").to_owned(), None, Node::segmented("batch-pos", pos, usize::from(batch.add_at_end))));
        }
        _ => {
            let fmt = vec![cx.t("Index").to_owned(), cx.t("Counter").to_owned()];
            body = body
                .child(widgets::form_row(cx.t("Name Format").to_owned(), None, Node::segmented("batch-fmt", fmt, usize::from(batch.counter))))
                .child(widgets::form_row(cx.t("Custom Format").to_owned(), None, Node::field("batch-base", batch.base.clone(), "").w(220.0)))
                .child(widgets::form_row(cx.t("Start numbers at").to_owned(), None, Node::field("batch-start", batch.start.clone(), "1").w(100.0)));
        }
    }
    let preview_rows: Vec<Node> = batch
        .preview
        .iter()
        .take(6)
        .map(|p| {
            let color = if p.error.is_some() { Ink::Danger } else { Ink::Dim };
            Node::row()
                .gap(8.0)
                .child(Node::text(p.old.clone(), TextStyle::small()).fill_width())
                .child(Node::text("→", TextStyle::small()))
                .child(Node::text(p.error.as_deref().unwrap_or(&p.new).to_owned(), TextStyle::small().color(color)).fill_width())
        })
        .collect();
    body = body.child(Node::column().gap(4.0).padding(10.0).paint(Paint::Card).radius(8.0).border().children(preview_rows));
    let footer = Node::row()
        .gap(8.0)
        .child(Node::button("modal-close", cx.t("Cancel")).fill_width())
        .child(Node::button("batch-apply", cx.t("Rename")).button_kind(ButtonKind::Primary).enabled(!batch.has_error()).fill_width());
    modal_shell(cx, format!("{} {}", cx.t("Rename"), batch.paths.len()), 470.0, body, footer)
}

fn smart_modal(cx: &ViewCx, smart: &SmartModal) -> Node {
    let mut tag_opts = vec![cx.t("Any").to_owned()];
    tag_opts.extend(TAG_COLORS.iter().map(|(_, label, _)| cx.t(label).to_owned()));
    let body = Node::column()
        .gap(8.0)
        .child(widgets::form_row(cx.t("Name").to_owned(), None, Node::field("smart-name", smart.name.clone(), "").w(210.0)))
        .child(widgets::form_row(cx.t("Where").to_owned(), None, Node::field("smart-scope", smart.scope.clone(), "").w(210.0)))
        .child(widgets::form_row(cx.t("Name contains").to_owned(), None, Node::field("smart-query", smart.query.clone(), "").w(210.0)))
        .child(widgets::form_row(cx.t("Extensions").to_owned(), None, Node::field("smart-ext", smart.extensions.clone(), "png, jpg").w(210.0)))
        .child(widgets::form_row(cx.t("Tag").to_owned(), None, Node::popup("smart-tag", tag_opts, smart.tag_idx)))
        .child(widgets::form_row(cx.t("Modified in days").to_owned(), None, Node::field("smart-days", smart.recent_days.clone(), "7").w(90.0)));
    let valid = !smart.name.trim().is_empty() && !smart.scope.trim().is_empty();
    let footer = Node::row()
        .gap(8.0)
        .child(Node::button("modal-close", cx.t("Cancel")).fill_width())
        .child(Node::button("smart-save", cx.t("Save")).button_kind(ButtonKind::Primary).enabled(valid).fill_width());
    modal_shell(cx, cx.t("New Smart Folder").to_owned(), 410.0, body, footer)
}

fn toast_overlay(message: &str, error: bool) -> Node {
    let paint = if error { Paint::Danger } else { Paint::Card };
    let ink = if error { Ink::OnAccent } else { Ink::Primary };
    Node::column()
        .fill_width()
        .fill_height()
        .padding(Insets::new(16.0, 0.0, 16.0, 36.0))
        .align(Align::Center)
        .justify(Justify::End)
        .passive()
        .child(
            Node::row()
                .padding(Insets::xy(14.0, 8.0))
                .radius(16.0)
                .paint(paint)
                .border()
                .shadow()
                .child(Node::text(message.to_owned(), TextStyle::label().color(ink))),
        )
}
