//! What the Settings window shows.

use macify_ui::{Align, ButtonKind, Color, Draw, Ink, Insets, Justify, Len, Node, Paint, Role, Symbol, TextStyle, Track, ViewCx, widgets};
use serde_json::Value;

use crate::{
    SettingsApp,
    model::{self, Control, Panel, Row},
    system,
};

const SIDEBAR: f32 = 232.0;
/// Narrower than this, the window shows the list or a panel, not both.
const NARROW: f32 = 640.0;

/// The accent colours of macOS, after Macify's own.
pub const PRESETS: [(&str, &str); 9] = [
    ("#7f9db9", "Macify"),
    ("#007aff", "Blue"),
    ("#a550a7", "Purple"),
    ("#f74f9e", "Pink"),
    ("#ff5257", "Red"),
    ("#f7821b", "Orange"),
    ("#ffc600", "Yellow"),
    ("#62ba46", "Green"),
    ("#8c8c8c", "Graphite"),
];

/// The sidebar, in System Settings' order: Windows' pages, general settings, then Macify's.
const NAV: [&[&str]; 5] = [
    &["wifi", "bluetooth", "network", "battery"],
    &["general", "accessibility", "appearance", "menubar", "dock", "displays", "spotlight", "wallpaper"],
    &["notifications", "sound"],
    &["keyboard", "mouse", "users"],
    &["island", "switcher", "missioncontrol", "windows", "finder"],
];

fn color(hex: &str) -> Color {
    Color::hex(hex).unwrap_or(Color::rgb(142, 142, 147))
}

/// The coloured symbol of a panel.
pub fn badge_of(panel: &str) -> (Symbol, Color) {
    if let Some(page) = system::find(panel) {
        return (page.symbol, page.color);
    }
    match panel {
        "general" => (Symbol::Gear, color("#8e8e93")),
        "appearance" => (Symbol::Appearance, color("#3a3a3c")),
        "notifications" => (Symbol::Bell, color("#ff3b30")),
        "accessibility" => (Symbol::Accessibility, color("#0a84ff")),
        "dock" => (Symbol::Dock, color("#2c2c2e")),
        "menubar" => (Symbol::MenuBar, color("#5ac8fa")),
        "island" => (Symbol::Island, color("#30d158")),
        "windows" => (Symbol::Windows, color("#bf5af2")),
        "missioncontrol" => (Symbol::Mission, color("#ff375f")),
        "switcher" => (Symbol::Switcher, color("#ff9f0a")),
        "finder" => (Symbol::Finder, color("#1e88ff")),
        "spotlight" => (Symbol::Search, color("#8e8e93")),
        _ => (Symbol::Info, color("#8e8e93")),
    }
}

fn title_of(panel: &str) -> &'static str {
    if let Some(page) = system::find(panel) {
        return page.title;
    }
    model::panel(panel).map_or("", |panel| panel.title.as_str())
}

/// The scrolling area of a panel (each keeps its own position).
pub fn scroll_id(panel: &str) -> String {
    format!("panel:{panel}")
}

pub fn window(app: &mut SettingsApp, cx: &ViewCx) -> Node {
    let narrow = cx.size.w < NARROW;
    let content = if !narrow {
        Node::row().align(Align::Stretch).fill_width().height(Len::Fill(1.0)).child(sidebar(app, cx, false)).child(content(app, cx, cx.size.w - SIDEBAR))
    } else if app.opened {
        content(app, cx, cx.size.w).height(Len::Fill(1.0))
    } else {
        sidebar(app, cx, true).height(Len::Fill(1.0))
    };
    match &app.confirm {
        Some((_, button, question)) => Node::stack().child(content).child(sheet(cx, button, question)),
        None => content,
    }
}

fn sidebar(app: &SettingsApp, cx: &ViewCx, whole: bool) -> Node {
    let searching = !app.query.trim().is_empty();
    let selected = |panel: &str| !searching && !whole && app.current == panel;
    let me = Node::pressable("nav:about")
        .h(54.0)
        .radius(10.0)
        .hover(Paint::Fill)
        .selected(selected("about"))
        .role(Role::TabItem)
        .name("Macify")
        .child(
            Node::row()
                .gap(10.0)
                .padding(Insets::xy(8.0, 0.0))
                .height(Len::Fill(1.0))
                .child(widgets::badge(38.0))
                .child(
                    Node::column()
                        .fill_width()
                        .gap(1.0)
                        .child(Node::text("Macify", TextStyle::new(13.0, 700)))
                        .child(Node::text(format!("{} {}", cx.t("Version"), env!("CARGO_PKG_VERSION")), TextStyle::small())),
                ),
        );
    let mut list = Node::column().gap(1.0).child(me);
    for (index, group) in NAV.iter().enumerate() {
        let shown: Vec<&str> = group.iter().copied().filter(|panel| app.exists(panel)).collect();
        if shown.is_empty() {
            continue;
        }
        list = list.child(if index == NAV.len() - 1 { widgets::sidebar_title("Macify") } else { Node::spacer().h(10.0) });
        for panel in shown {
            let (symbol, tile) = badge_of(panel);
            list = list.child(widgets::sidebar_item(format!("nav:{panel}"), symbol, tile, cx.t(title_of(panel)), selected(panel), false));
        }
    }
    let mut column = Node::column().id("sidebar").paint(Paint::Sidebar);
    column = if whole { column.fill_width() } else { column.w(SIDEBAR) };
    column
        .child(Node::row().h(widgets::TOOLBAR).padding(Insets::xy(14.0, 0.0)).drag_region().child(Node::traffic_lights()))
        .child(Node::column().padding(Insets::new(10.0, 0.0, 10.0, 8.0)).child(Node::search("search", app.query.clone(), cx.t("Search")).fill_width().name(cx.t("Search"))))
        .child(Node::scroll("nav").padding(Insets::new(8.0, 0.0, 8.0, 12.0)).child(list))
}

fn content(app: &mut SettingsApp, cx: &ViewCx, width: f32) -> Node {
    let searching = !app.query.trim().is_empty();
    let id = if searching { "search".to_owned() } else { app.current.clone() };
    let scroll = scroll_id(&id);
    let scrolled = (cx.scroll)(&scroll) > 0.5;
    let narrow = cx.size.w < NARROW;
    let body = if searching {
        results(app, cx)
    } else if app.current == "about" {
        about(app, cx)
    } else if let Some(page) = system::find(&app.current) {
        windows_page(app, cx, page)
    } else {
        panel_body(app, cx, model::panel(&app.current).unwrap_or(&model::description().panels[0]))
    };
    let side = ((width - widgets::PAGE_WIDTH) / 2.0).max(20.0);
    let title = if searching { cx.t("Search") } else { cx.t(title_of(&app.current)) };
    let title = if !searching && app.current == "about" { cx.t("About Macify") } else { title };
    let arrows = widgets::capsule([
        Node::symbol_button("back", Symbol::ChevronLeft, cx.t("Back")).enabled(!app.back.is_empty() || narrow),
        Node::symbol_button("forward", Symbol::ChevronRight, cx.t("Forward")).enabled(!app.forward.is_empty()),
    ]);
    let mut bar = Vec::new();
    if narrow {
        bar.push(Node::traffic_lights());
        bar.push(Node::space(4.0));
    }
    bar.push(arrows);
    bar.push(Node::text(title, TextStyle::title()).fill_width());
    Node::stack()
        .fill_width()
        .paint(Paint::Window)
        .child(Node::scroll(scroll).padding(Insets::new(side, widgets::TOOLBAR + 4.0, side, 28.0)).child(body))
        .child(Node::column().child(widgets::toolbar(bar, scrolled, cx.theme.window)))
}

fn hero(symbol: Symbol, tile: Color, title: &str, blurb: &str) -> Node {
    let mut hero = Node::column()
        .align(Align::Center)
        .gap(8.0)
        .padding(Insets::new(0.0, 6.0, 0.0, 4.0))
        .child(Node::tile(symbol, 58.0, tile))
        .child(Node::text(title, TextStyle::large().align(Align::Center)));
    if !blurb.is_empty() {
        hero = hero.child(Node::text(blurb, TextStyle::help().size(12.5).align(Align::Center)).max_width(460.0));
    }
    hero
}

fn panel_body(app: &SettingsApp, cx: &ViewCx, panel: &'static Panel) -> Node {
    let (symbol, tile) = badge_of(&panel.id);
    let mut column = Node::column().gap(20.0).child(hero(symbol, tile, cx.t(&panel.title), cx.t(&panel.blurb)));
    if panel.id == "appearance" {
        column = column.child(preview(app, cx, (cx.scroll)(&scroll_id("appearance"))));
    }
    for group in &panel.groups {
        let rows: Vec<Node> = group.rows.iter().filter(|row| model::shown(row, &app.settings)).map(|row| setting(app, cx, row)).collect();
        if rows.is_empty() {
            continue;
        }
        let mut section = Node::column();
        if let Some(title) = &group.title {
            section = section.child(widgets::group_title(cx.t(title)));
        }
        column = column.child(section.child(widgets::group(rows)));
    }
    column
}

/// A live example of Liquid Glass over a picture, as the slider sets it. Glass is drawn only while the whole
/// example is below the toolbar (the shader does not clip to what scrolls).
fn preview(app: &SettingsApp, cx: &ViewCx, scrolled: f32) -> Node {
    let accent = app.value("appearance.accentColor").and_then(Value::as_str).map_or(cx.theme.accent, color);
    let circle = |x: f32, y: f32, radius: f32, color: Color| Draw::Circle { center: (x, y), radius, color: Ink::Custom(color), width: None };
    let picture = Node::drawing(vec![
        circle(0.2, 0.42, 0.045, Color::rgb(240, 163, 91)),
        circle(0.66, 0.56, 0.055, Color::rgb(79, 179, 255)),
        circle(0.49, 0.3, 0.022, Color::white(0.9)),
        circle(0.86, 0.34, 0.03, accent),
        Draw::Line { from: (0.28, 0.76), to: (0.62, 0.28), width: 6.0, color: Ink::Custom(Color::white(0.55)) },
    ])
    .fill_width()
    .h(96.0);
    let mut capsule = Node::row()
        .gap(8.0)
        .h(40.0)
        .radius(20.0)
        .padding(Insets::xy(18.0, 0.0))
        .self_align(Align::Center)
        .child(Node::icon(Symbol::Sparkle, 16.0, Ink::Custom(accent)))
        .child(Node::text("Liquid Glass", TextStyle::new(13.0, 600)));
    capsule = if scrolled < 8.0 { capsule.glass(macify_ui::Glass::regular()) } else { capsule.paint(Paint::Solid(cx.theme.capsule)) };
    Node::stack()
        .radius(14.0)
        .paint(Paint::Gradient(Color::rgb(43, 74, 107), Color::rgb(192, 122, 90)))
        .align(Align::Center)
        .justify(Justify::Center)
        .h(96.0)
        .child(picture)
        .child(capsule)
}

/// One setting.
fn setting(app: &SettingsApp, cx: &ViewCx, row: &'static Row) -> Node {
    let label = cx.t(&row.label).to_owned();
    let help = row.help.as_deref().map(|help| cx.t(help).to_owned());
    if row.control == Control::Reset {
        let section = row.section.as_deref().unwrap_or_default();
        return Node::row().padding(Insets::xy(14.0, 10.0)).child(Node::button(format!("reset:{section}"), label).button_kind(ButtonKind::Destructive));
    }
    let path = row.path.as_deref().unwrap_or_default();
    let id = format!("set:{path}");
    let value = app.value(path).cloned().unwrap_or_default();
    let text = value.as_str().unwrap_or_default().to_owned();
    let number = value.as_f64().unwrap_or(f64::from(row.min)) as f32;
    let options = || row.options.iter().map(|(_, label)| cx.t(label).to_owned()).collect::<Vec<_>>();
    let selected = || row.options.iter().position(|(option, _)| *option == text).unwrap_or(0);
    match row.control {
        Control::Toggle => widgets::form_row(label, help, Node::toggle(id, value.as_bool().unwrap_or(false))),
        Control::Segmented => widgets::form_row(label, help, Node::segmented(id, options(), selected())),
        Control::Popup => widgets::form_row(label, help, Node::popup(id, options(), selected())),
        Control::Stepper => widgets::form_row(label, help, Node::stepper(id, number, row.min, row.max, row.step, row.format.text(number))),
        Control::Slider => {
            let mut slider = Node::slider(id, number, row.min, row.max, row.step).name(label.clone());
            slider = match row.track.as_deref() {
                Some("hue") => slider.track(Track::Hue),
                Some("saturation") => slider.track(Track::Saturation(tint(app, 1.0))),
                _ => slider,
            };
            let wide = (cx.size.w * 0.26).clamp(150.0, 240.0);
            let control = match &row.ends {
                Some((low, high)) => Node::column()
                    .w(wide)
                    .gap(2.0)
                    .child(slider.fill_width())
                    .child(Node::row().child(Node::text(cx.t(low), TextStyle::small()).fill_width()).child(Node::text(cx.t(high), TextStyle::small()))),
                None => Node::row()
                    .gap(10.0)
                    .child(slider.w(wide))
                    .child(Node::text(row.format.text(number), TextStyle::body().color(Ink::Dim).align(Align::End)).w(52.0)),
            };
            widgets::form_row(label, help, control)
        }
        Control::Color => colors(app, cx, path, &label, &text),
        Control::Iconstyle => icon_style(app, cx, row, &label, &text),
        Control::Reset => Node::stack(),
    }
}

fn colors(app: &SettingsApp, cx: &ViewCx, path: &str, label: &str, current: &str) -> Node {
    let swatches: Vec<Color> = PRESETS.iter().map(|(hex, _)| color(hex)).collect();
    let selected = PRESETS.iter().position(|(hex, _)| hex.eq_ignore_ascii_case(current));
    let typed = app.hex.clone().unwrap_or_else(|| current.to_owned());
    Node::column()
        .padding(Insets::xy(14.0, 12.0))
        .gap(10.0)
        .child(Node::text(label, TextStyle::label()))
        .child(Node::swatches(format!("set:{path}"), swatches, selected).name(label.to_owned()))
        .child(
            Node::row()
                .gap(10.0)
                .child(Node::text(cx.t("Custom color"), TextStyle::body().color(Ink::Dim)).fill_width())
                .child(Node::stack().w(22.0).h(22.0).radius(11.0).paint(Paint::Solid(color(current))).border())
                .child(Node::field(format!("hex:{path}"), typed, "#rrggbb").w(100.0).name(cx.t("Custom color"))),
        )
}

/// The colour of Tinted icons: the hue and saturation at full value, as the Dock bakes it.
fn tint(app: &SettingsApp, saturation: f32) -> Color {
    let hue = app.value("dock.iconTintHue").and_then(Value::as_f64).unwrap_or(210.0) as f32;
    let saturation = saturation * if saturation < 1.0 { 1.0 } else { app.value("dock.iconTintSaturation").and_then(Value::as_f64).unwrap_or(0.55) as f32 };
    let h = hue.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let rgb = [[1.0, x, 0.0], [x, 1.0, 0.0], [0.0, 1.0, x], [0.0, x, 1.0], [x, 0.0, 1.0], [1.0, 0.0, x]][(h as usize) % 6];
    let channel = |c: f32| 1.0 - saturation + saturation * c;
    Color { r: channel(rgb[0]), g: channel(rgb[1]), b: channel(rgb[2]), a: 1.0 }
}

/// A sample icon as the Dock would draw it in a tone, with Clear and Tinted as they are now.
fn sample(app: &SettingsApp, tone: &str, symbol: Symbol, base: Color) -> Node {
    let flag = |path: &str| app.value(path).and_then(Value::as_bool).unwrap_or(false);
    let (clear, tinted) = (flag("dock.iconGlass"), flag("dock.iconTinted"));
    let tint = tint(app, 1.0);
    let white = Color::white(1.0);
    let (paint, ink) = if clear {
        let veil = match tone {
            "dark" => Color::black(0.3),
            "light" => Color::white(0.4),
            _ => Color::white(0.12),
        };
        let ink = match (tinted, tone) {
            (true, "light") => tint.mix(Color::black(1.0), 0.3),
            (true, _) => tint.mix(white, 0.1),
            (false, "light") => Color::rgb(31, 31, 31),
            (false, _) => Color::white(0.96),
        };
        (Paint::Solid(veil), ink)
    } else if tinted {
        match tone {
            "light" => (Paint::Gradient(white.mix(tint, 0.08), Color::rgb(228, 228, 232).mix(tint, 0.08)), tint.mix(Color::black(1.0), 0.25)),
            _ => (Paint::Gradient(Color::rgb(25, 25, 27).mix(tint, 0.18), Color::rgb(12, 12, 13)), tint),
        }
    } else {
        match tone {
            "light" => (Paint::Gradient(white, Color::rgb(228, 228, 232)), base),
            "dark" => (Paint::Gradient(Color::rgb(52, 52, 55), Color::rgb(20, 20, 22)), base),
            _ => (Paint::Gradient(base.mix(white, 0.3), base), white),
        }
    };
    let mut tile = Node::stack()
        .w(30.0)
        .h(30.0)
        .radius(8.0)
        .paint(paint)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(Node::icon(symbol, 19.0, Ink::Custom(ink)).self_align(Align::Center));
    if clear {
        tile = tile.border();
    }
    tile
}

fn icon_style(app: &SettingsApp, cx: &ViewCx, row: &Row, label: &str, current: &str) -> Node {
    let path = row.path.as_deref().unwrap_or_default();
    let samples = [(Symbol::Message, Color::rgb(52, 199, 89)), (Symbol::Compass, Color::rgb(10, 132, 255)), (Symbol::Music, Color::rgb(255, 55, 95))];
    let mut cards = Node::row().gap(10.0);
    for (value, name) in &row.options {
        let chosen = value == current;
        let shot = Node::row()
            .h(60.0)
            .radius(11.0)
            .gap(7.0)
            .justify(Justify::Center)
            .paint(Paint::Gradient(Color::rgb(43, 74, 107), Color::rgb(150, 100, 110)))
            .children(samples.iter().map(|&(symbol, base)| sample(app, value, symbol, base)));
        // the chosen card has an accent ring
        let ring = Node::column().padding(2.5).radius(13.5).paint(if chosen { Paint::Accent } else { Paint::None }).child(shot);
        let name = cx.t(name).to_owned();
        let style = TextStyle::new(12.0, if chosen { 700 } else { 500 }).color(if chosen { Ink::Primary } else { Ink::Dim }).align(Align::Center);
        cards = cards.child(
            Node::pressable(format!("icon:{path}:{value}"))
                .fill_width()
                .radius(13.5)
                .paint(Paint::Solid(Color::default()))
                .selected(chosen)
                .role(Role::TabItem)
                .name(name.clone())
                .child(Node::column().gap(6.0).child(ring).child(Node::text(name, style))),
        );
    }
    Node::column().padding(Insets::xy(14.0, 12.0)).gap(10.0).child(Node::text(label, TextStyle::label())).child(cards)
}

fn results(app: &SettingsApp, cx: &ViewCx) -> Node {
    let found = model::search(&app.query, cx.lang);
    let words = model::words(&app.query);
    let pages: Vec<&system::Page> = system::PAGES.iter().filter(|page| app.available.contains(&page.id) && model::matches(&words, &[page.title, page.keywords], cx.lang)).collect();
    if found.is_empty() && pages.is_empty() {
        return widgets::empty_state(Symbol::Search, format!("{} “{}”", cx.t("No results for"), app.query.trim()));
    }
    let head = |panel: &str| {
        let (symbol, tile) = badge_of(panel);
        let title = cx.t(title_of(panel)).to_owned();
        Node::pressable(format!("go:{panel}"))
            .radius(8.0)
            .hover(Paint::Fill)
            .name(title.clone())
            .child(Node::row().gap(8.0).padding(Insets::xy(6.0, 4.0)).child(Node::tile(symbol, 20.0, tile)).child(Node::text(title, TextStyle::new(13.0, 700))))
    };
    let mut column = Node::column().gap(18.0).padding(Insets::new(0.0, 6.0, 0.0, 0.0));
    for (panel, rows) in found {
        let rows: Vec<Node> = rows.into_iter().filter(|row| model::shown(row, &app.settings)).map(|row| setting(app, cx, row)).collect();
        if !rows.is_empty() {
            column = column.child(Node::column().gap(6.0).child(head(&panel.id)).child(widgets::group(rows)));
        }
    }
    for page in pages {
        column = column.child(head(page.id));
    }
    column
}

/// A fact's label in the window's language; "Display 2" is "Display" with its number.
fn label_text(cx: &ViewCx, label: &str) -> String {
    match label.rsplit_once(' ') {
        Some((head, number)) if number.parse::<u32>().is_ok() => format!("{} {number}", cx.t(head)),
        _ => cx.t(label).to_owned(),
    }
}

fn windows_page(app: &SettingsApp, cx: &ViewCx, page: &'static system::Page) -> Node {
    let title = cx.t(page.title).to_owned();
    let mut column = Node::column().gap(20.0).child(hero(page.symbol, page.color, &title, cx.t("Windows keeps these settings; Macify shows them as they are now.")));
    column = match app.status.get(page.id) {
        Some(facts) => column.child(widgets::group(facts.iter().map(|(label, value)| widgets::value_row(label_text(cx, label), cx.t(value).to_owned())))),
        None => column.child(widgets::empty_state(page.symbol, cx.t("Reading…"))),
    };
    column.child(
        Node::row()
            .justify(Justify::End)
            .child(Node::button(format!("open:{}", page.target), cx.t("Open Windows Settings…")).button_kind(ButtonKind::Normal)),
    )
}

fn about(app: &mut SettingsApp, cx: &ViewCx) -> Node {
    let info = app.about.get_or_insert_with(macify_winshell::pc::system_info).clone();
    let rows: Vec<Node> = [("Device", &info.device), ("System", &info.os), ("Processor", &info.cpu), ("Graphics", &info.gpu), ("Memory", &info.memory), ("Uptime", &info.uptime)]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| widgets::value_row(cx.t(label).to_owned(), value.clone()))
        .collect();
    let credit = |text: &str| Node::text(cx.t(text), TextStyle::help().align(Align::Center));
    Node::column()
        .gap(18.0)
        .child(
            Node::column()
                .align(Align::Center)
                .gap(6.0)
                .padding(Insets::new(0.0, 10.0, 0.0, 0.0))
                .child(widgets::badge(96.0))
                .child(Node::space(6.0))
                .child(Node::text("Macify", TextStyle::new(26.0, 700).align(Align::Center)))
                .child(Node::text(format!("{} {} · macOS 27 Golden Gate", cx.t("Version"), env!("CARGO_PKG_VERSION")), TextStyle::body().color(Ink::Dim).align(Align::Center))),
        )
        .child(Node::column().child(widgets::group_title(cx.t("About This PC"))).child(widgets::group(rows)))
        .child(
            Node::column()
                .align(Align::Center)
                .gap(4.0)
                .child(credit("Built on vexar’s Tahoe Dock and Islet, since reworked completely."))
                .child(credit("Liquid Glass and the Dock’s magnification follow macOS 27.2.1. Design by Apple.")),
        )
}

/// The question before something is reset: Cancel is the safe default.
fn sheet(cx: &ViewCx, button: &str, question: &str) -> Node {
    let title = cx.t(button).trim_end_matches('…').to_owned();
    let card = Node::column()
        .w(320.0)
        .gap(8.0)
        .padding(18.0)
        .radius(18.0)
        .paint(Paint::Solid(cx.theme.menu.alpha(1.0)))
        .border()
        .shadow()
        .role(Role::Group)
        .name(title.clone())
        .self_align(Align::Center)
        .child(Node::text(title, TextStyle::new(14.0, 700).align(Align::Center).wrapping()))
        .child(Node::text(cx.t(question), TextStyle::body().color(Ink::Dim).align(Align::Center).wrapping()))
        .child(Node::space(6.0))
        .child(
            Node::row()
                .gap(10.0)
                .child(Node::button("sheet-cancel", cx.t("Cancel")).fill_width())
                .child(Node::button("sheet-ok", cx.t("Reset")).button_kind(ButtonKind::Primary).fill_width()),
        );
    Node::stack()
        .id("scrim")
        .modal()
        .drag_region()
        .paint(Paint::Solid(Color::black(0.28)))
        .align(Align::Center)
        .justify(Justify::Center)
        .fill_width()
        .fill_height()
        .child(card)
}
