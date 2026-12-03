//! Windows that are never shown: made, drawn and sent messages like Windows would, without appearing on anyone's
//! screen or touching the clipboard.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    app::{Cx, ViewCx},
    node::{Glass, Node},
    theme::Color,
};

#[derive(Default)]
struct Seen {
    events: Vec<Event>,
    messages: Vec<String>,
}

impl Seen {
    fn text(&self) -> Option<&str> {
        self.events.iter().rev().find_map(|event| match event {
            Event::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }
}

struct Probe {
    seen: Rc<RefCell<Seen>>,
    text: String,
}

impl App for Probe {
    fn view(&mut self, _: &ViewCx) -> Node {
        Node::column()
            .child(Node::row().h(52.0).padding(12.0).gap(12.0).drag_region().child(Node::traffic_lights()))
            .child(Node::column().padding(20.0).gap(10.0).align(crate::node::Align::Start).child(Node::button("go", "Go")).child(Node::field("name", self.text.clone(), "Name").w(240.0)))
    }

    fn event(&mut self, event: Event, cx: &mut Cx) {
        match &event {
            Event::Text { text, .. } => self.text = text.clone(),
            Event::CloseRequested => cx.close(),
            _ => {}
        }
        self.seen.borrow_mut().events.push(event);
    }

    fn message(&mut self, message: Box<dyn Any + Send>, _: &mut Cx) {
        if let Ok(text) = message.downcast::<String>() {
            self.seen.borrow_mut().messages.push(*text);
        }
    }
}

fn theme() -> Theme {
    Theme::new(true, Color::rgb(127, 157, 185))
}

fn open(ui: &Ui) -> (WindowId, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let app = Probe { seen: seen.clone(), text: String::new() };
    let id = ui.open(Spec::window("Macify test", Size::new(600.0, 400.0)), Box::new(app), theme(), Lang::English, Hooks::default()).unwrap();
    assert!(ui.render(id), "a hidden window draws");
    (id, seen)
}

fn handle(ui: &Ui, id: WindowId) -> HWND {
    HWND(ui.hwnd(id).unwrap() as *mut _)
}

fn send(ui: &Ui, id: WindowId, message: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { SendMessageW(handle(ui, id), message, Some(WPARAM(wparam)), Some(LPARAM(lparam))).0 }
}

fn packed(x: i32, y: i32) -> isize {
    ((y as u32 as usize) << 16 | (x as u32 & 0xFFFF) as usize) as isize
}

/// A point of a node (`dx` from its left, half its height), client pixels.
fn point(ui: &Ui, id: WindowId, node: &str, dx: Option<f32>) -> (i32, i32) {
    let window = ui.window(id).unwrap();
    let state = window.state.borrow();
    let rect = state.engine.layout().item(node).unwrap().rect;
    let x = rect.x + dx.unwrap_or(rect.w / 2.0);
    ((x * state.scale).round() as i32, (rect.center().y * state.scale).round() as i32)
}

fn click(ui: &Ui, id: WindowId, node: &str) {
    let (x, y) = point(ui, id, node, None);
    send(ui, id, WM_LBUTTONDOWN, 1, packed(x, y));
    send(ui, id, WM_LBUTTONUP, 0, packed(x, y));
}

#[test]
fn clicks_and_typing_reach_the_app() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let (id, seen) = open(&ui);
    assert!(!ui.visible(id));
    {
        let window = ui.window(id).unwrap();
        let state = window.state.borrow();
        let size = state.engine.size();
        assert!((size.w - 600.0).abs() <= 1.0 && (size.h - 400.0).abs() <= 1.0, "content has the size asked for: {size:?}");
        assert!(!state.ime, "no field has the keyboard yet");
    }
    click(&ui, id, "go");
    assert!(seen.borrow().events.contains(&Event::Click { id: "go".into() }));
    click(&ui, id, "name");
    assert!(ui.window(id).unwrap().state.borrow().ime, "the IME is on in a field");
    // a surrogate pair arrives as two messages
    for unit in [u16::from(b'a'), 0x0431, 0xD83D, 0xDE00] {
        send(&ui, id, WM_CHAR, usize::from(unit), 0);
    }
    assert_eq!(seen.borrow().text(), Some("aб😀"));
    send(&ui, id, WM_KEYDOWN, 0x08, 0);
    send(&ui, id, WM_CHAR, 0x08, 0);
    assert_eq!(seen.borrow().text(), Some("aб"));
    // a click on the empty part of the window gives the keyboard back
    let below = packed(5, 380);
    send(&ui, id, WM_LBUTTONDOWN, 1, below);
    send(&ui, id, WM_LBUTTONUP, 0, below);
    assert!(!ui.window(id).unwrap().state.borrow().ime);
    assert!(ui.render(id));
}

#[test]
fn the_toolbar_is_the_title_bar() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let (id, _) = open(&ui);
    let hwnd = handle(&ui, id);
    let (mut outer, mut origin) = (RECT::default(), POINT::default());
    unsafe {
        GetWindowRect(hwnd, &mut outer).unwrap();
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    assert_eq!(origin.y, outer.top, "no caption above the content");
    assert!(origin.x > outer.left, "Windows keeps its side borders");
    let hit = |x: i32, y: i32| send(&ui, id, WM_NCHITTEST, 0, packed(origin.x + x, origin.y + y)) as u32;
    let (green_x, light_y) = point(&ui, id, "window", Some(46.0));
    assert_eq!(hit(green_x, light_y), HTMAXBUTTON);
    let (close_x, _) = point(&ui, id, "window", Some(6.0));
    assert_eq!(hit(close_x, light_y), HTCLIENT);
    assert_eq!(hit(300, light_y), HTCAPTION, "the toolbar moves the window");
    assert_eq!(hit(300, 1), HTTOP);
    let (x, y) = point(&ui, id, "go", None);
    assert_eq!(hit(x, y), HTCLIENT);
}

#[test]
fn other_threads_reach_the_window_and_closing_it_tells_the_program() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let (id, seen) = open(&ui);
    let (told, closed) = mpsc::channel();
    ui.window(id).unwrap().closed.borrow_mut().replace(Box::new(move |_: &Ui| told.send(()).unwrap()));
    let proxy = ui.proxy();
    std::thread::spawn(move || proxy.message(id, String::from("hello"))).join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while seen.borrow().messages.is_empty() && Instant::now() < deadline {
        assert!(ui.pump());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen.borrow().messages, ["hello"]);
    send(&ui, id, WM_CLOSE, 0, 0);
    assert!(seen.borrow().events.contains(&Event::CloseRequested));
    closed.try_recv().expect("the program hears that the window is gone");
    assert!(ui.windows().is_empty());
}

#[test]
fn a_lost_graphics_device_is_made_again() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let (id, seen) = open(&ui);
    click(&ui, id, "name");
    send(&ui, id, WM_CHAR, usize::from(u16::from(b'a')), 0);
    // a driver update or a reset: everything on the device goes
    ui.lost_device();
    assert!(ui.window(id).unwrap().state.borrow().swap.is_none());
    assert!(ui.render(id), "made again and drawn");
    // the window keeps what it had
    send(&ui, id, WM_CHAR, usize::from(u16::from(b'b')), 0);
    assert_eq!(seen.borrow().text(), Some("ab"));
}

struct Panel;

impl App for Panel {
    fn view(&mut self, _: &ViewCx) -> Node {
        Node::column().padding(10.0).child(Node::column().id("card").h(60.0).radius(20.0).glass(Glass::regular()))
    }
}

#[test]
fn a_panel_asks_for_glass_under_it_and_gives_it_up_when_hidden() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let reports: Rc<RefCell<Vec<Vec<Region>>>> = Rc::default();
    let seen = reports.clone();
    let hooks = Hooks { glass: Some(Box::new(move |_, _, regions| seen.borrow_mut().push(regions))), ..Hooks::default() };
    let id = ui.open(Spec::panel("Macify panel", Size::new(300.0, 200.0)), Box::new(Panel), theme(), Lang::English, hooks).unwrap();
    assert!(ui.render(id));
    assert!(reports.borrow().is_empty(), "drawn ahead of time, a panel asks for no glass");
    // as while it is shown (without putting it on the screen)
    ui.window(id).unwrap().state.borrow_mut().showing = true;
    assert!(ui.render(id));
    let scale = ui.window(id).unwrap().state.borrow().scale;
    {
        let reports = reports.borrow();
        let region = &reports.last().unwrap()[0];
        assert_eq!(region.rect, [10.0 * scale, 10.0 * scale, 280.0 * scale, 60.0 * scale].map(|v| v.round()));
        assert_eq!(region.radius, 20.0 * scale);
    }
    ui.render(id);
    assert_eq!(reports.borrow().len(), 1, "unchanged glass is not reported again");
    ui.hide(id);
    assert_eq!(reports.borrow().last().unwrap().len(), 0);
    ui.close(id);
    assert!(ui.windows().is_empty());
}

#[test]
fn a_leaving_panel_fades_and_comes_back_when_asked() {
    let mut engine = Engine::new(Box::new(Panel), theme(), Lang::English, Size::new(300.0, 200.0));
    assert!(engine.disappear());
    assert!(engine.animating());
    for _ in 0..120 {
        engine.tick(1.0 / 60.0);
    }
    assert!(!engine.animating(), "at rest, and still out of sight");
    engine.appear();
    assert!(engine.animating());
    for _ in 0..120 {
        engine.tick(1.0 / 60.0);
    }
    assert!(!engine.animating());
    let mut still = theme();
    still.reduce_motion = true;
    let mut engine = Engine::new(Box::new(Panel), still, Lang::English, Size::new(300.0, 200.0));
    assert!(!engine.disappear(), "with Reduce Motion it goes at once");
}
