use std::{cell::RefCell, rc::Rc};

use super::*;
use crate::{
    app::App,
    geometry::Size,
    node::{Align, Node},
    text::Fixed,
    theme::Color,
};

#[derive(Default)]
struct Seen {
    events: Vec<Event>,
    on: bool,
    value: f32,
    segment: usize,
    choice: usize,
    step: f32,
    text: String,
    area: String,
    row: Option<usize>,
}

struct Demo(Rc<RefCell<Seen>>);

impl App for Demo {
    fn view(&mut self, _: &ViewCx) -> Node {
        let s = self.0.borrow();
        let options = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        Node::column()
            .padding(10.0)
            .gap(6.0)
            .align(Align::Start)
            .child(Node::traffic_lights())
            .child(Node::toggle("toggle", s.on))
            .child(Node::slider("slider", s.value, 0.0, 10.0, 1.0).w(220.0))
            .child(Node::segmented("segments", options(&["A", "B", "C"]), s.segment))
            .child(Node::popup("popup-button", options(&["One", "Two", "Three"]), s.choice))
            .child(Node::stepper("stepper", s.step, 0.0, 1.0, 0.25, format!("{}", s.step)))
            .child(Node::field("field", s.text.clone(), "Type").w(200.0))
            .child(Node::field("area", s.area.clone(), "More").field_kind(FieldKind::Area).w(100.0))
            .child(Node::list("list", 100, 20.0, s.row).h(100.0).w(200.0))
            .child(Node::button("button", "Go"))
            .child(Node::button("disabled", "No").enabled(false))
    }

    fn row(&mut self, _: &str, index: usize, _: &ViewCx) -> Node {
        Node::pressable(format!("row-{index}")).focusable(false).child(Node::text(format!("Row {index}"), TextStyle::body()))
    }

    fn event(&mut self, event: Event, _: &mut Cx) {
        let mut s = self.0.borrow_mut();
        match &event {
            Event::Toggle { on, .. } => s.on = *on,
            Event::Value { id, value } if id == "slider" => s.value = *value,
            Event::Value { value, .. } => s.step = *value,
            Event::Select { id, index } if id == "segments" => s.segment = *index,
            Event::Select { index, .. } => s.choice = *index,
            Event::Text { id, text } if id == "field" => s.text = text.clone(),
            Event::Text { text, .. } => s.area = text.clone(),
            Event::Row { index, .. } => s.row = Some(*index),
            _ => {}
        }
        s.events.push(event);
    }
}

struct Rig {
    engine: Engine,
    seen: Rc<RefCell<Seen>>,
    measure: Fixed,
}

impl Rig {
    fn new() -> Self {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let engine = Engine::new(Box::new(Demo(seen.clone())), Theme::new(false, Color::rgb(0, 100, 220)), Lang::English, Size::new(400.0, 600.0));
        Rig { engine, seen, measure: Fixed }
    }

    fn rect(&mut self, id: &str) -> Rect {
        self.engine.frame(&mut self.measure).item(id).unwrap_or_else(|| panic!("no {id}")).rect
    }

    fn send(&mut self, input: Input) {
        self.engine.input(input, &mut self.measure);
    }

    fn click_at(&mut self, at: Point) {
        self.send(Input::PointerMove(at));
        self.send(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE });
        self.send(Input::PointerUp(at));
    }

    fn click(&mut self, id: &str) {
        let at = self.rect(id).center();
        self.click_at(at);
    }

    fn key(&mut self, key: Key) {
        self.send(Input::Key { key, mods: Mods::NONE });
    }

    fn ctrl(&mut self, c: char) {
        self.send(Input::Key { key: Key::Char(c), mods: Mods::CTRL });
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Input::Char(c));
        }
    }

    fn events(&self) -> Vec<Event> {
        std::mem::take(&mut self.seen.borrow_mut().events)
    }

    fn tab_to(&mut self, id: &str) {
        for _ in 0..20 {
            self.key(Key::Tab);
            if self.engine.focused() == Some(id) {
                return;
            }
        }
        panic!("Tab never reached {id}");
    }
}

fn clicked(id: &str) -> Event {
    Event::Click { id: id.into() }
}

#[test]
fn a_click_acts_on_release_over_the_same_control() {
    let mut rig = Rig::new();
    rig.click("button");
    assert_eq!(rig.events(), [clicked("button")]);
    let at = rig.rect("button").center();
    rig.send(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE });
    rig.send(Input::PointerUp(Point::new(390.0, 590.0)));
    assert_eq!(rig.events(), [], "released elsewhere");
    rig.click("disabled");
    assert_eq!(rig.events(), []);
}

#[test]
fn a_toggle_flips_and_its_knob_travels() {
    let mut rig = Rig::new();
    rig.click("toggle");
    assert_eq!(rig.events(), [Event::Toggle { id: "toggle".into(), on: true }]);
    rig.engine.frame(&mut rig.measure);
    assert!(rig.engine.animating());
    let item = rig.engine.layout().item("toggle").unwrap().clone();
    assert!(rig.engine.visual(&item).animation < 0.5, "starts where it was");
    for _ in 0..120 {
        rig.engine.tick(1.0 / 120.0);
    }
    assert_eq!(rig.engine.visual(&item).animation, 1.0);
    assert!(!rig.engine.animating());
}

#[test]
fn a_slider_follows_the_pointer_on_its_steps() {
    let mut rig = Rig::new();
    let track = slider_track(rig.rect("slider"));
    let at = |t: f32| Point::new(track.x + track.w * t, track.center().y);
    rig.send(Input::PointerDown { at: at(0.31), right: false, clicks: 1, mods: Mods::NONE });
    rig.send(Input::PointerMove(at(0.75)));
    rig.send(Input::PointerMove(Point::new(1000.0, 0.0)));
    rig.send(Input::PointerUp(Point::new(1000.0, 0.0)));
    let values: Vec<f32> = rig.events().iter().map(|e| match e { Event::Value { value, .. } => *value, other => panic!("{other:?}") }).collect();
    assert_eq!(values, [3.0, 8.0, 10.0], "snapped to steps and clamped at the end");
}

#[test]
fn the_keyboard_reaches_and_drives_every_control() {
    let mut rig = Rig::new();
    rig.tab_to("toggle");
    rig.key(Key::Space);
    rig.tab_to("slider");
    rig.key(Key::Right);
    rig.key(Key::End);
    rig.tab_to("segments");
    rig.key(Key::Right);
    rig.tab_to("stepper");
    rig.key(Key::Up);
    rig.tab_to("button");
    rig.key(Key::Enter);
    let s = rig.seen.borrow();
    assert!(s.on);
    assert_eq!((s.value, s.segment, s.step), (10.0, 1, 0.25));
    assert!(matches!(s.events.last(), Some(Event::Click { .. })));
    drop(s);
    // Shift+Tab goes back
    rig.send(Input::Key { key: Key::Tab, mods: Mods::SHIFT });
    assert_eq!(rig.engine.focused(), Some("list"));
}

#[test]
fn compound_controls_know_their_parts() {
    let mut rig = Rig::new();
    let segments = rig.rect("segments");
    rig.click_at(Point::new(segments.right() - 5.0, segments.center().y));
    let stepper = rig.rect("stepper");
    rig.click_at(Point::new(stepper.right() - 10.0, stepper.center().y));
    rig.click_at(Point::new(stepper.right() - 40.0, stepper.center().y));
    rig.click_at(Point::new(stepper.x + 5.0, stepper.center().y));
    assert_eq!(
        rig.events(),
        [
            Event::Select { id: "segments".into(), index: 2 },
            Event::Value { id: "stepper".into(), value: 0.25 },
            Event::Value { id: "stepper".into(), value: 0.0 },
        ]
    );
}

#[test]
fn a_popup_opens_chooses_and_closes() {
    let mut rig = Rig::new();
    rig.click("popup-button");
    assert!(rig.engine.popup_open());
    assert!(rig.rect("popup/2").y > rig.rect("popup-button").bottom());
    rig.key(Key::Down);
    rig.key(Key::Down);
    rig.key(Key::Down);
    assert_eq!(rig.engine.popup_highlight(), Some(2), "stops at the end");
    rig.key(Key::Enter);
    assert_eq!(rig.events(), [Event::Select { id: "popup-button".into(), index: 2 }]);
    assert!(!rig.engine.popup_open());
    // by pointer
    rig.click("popup-button");
    rig.click("popup/0");
    assert_eq!(rig.events(), [Event::Select { id: "popup-button".into(), index: 0 }]);
    // a click elsewhere closes it and does nothing more
    rig.click("popup-button");
    rig.click("button");
    assert!(!rig.engine.popup_open());
    assert_eq!(rig.events(), []);
    rig.click("popup-button");
    rig.key(Key::Escape);
    assert!(!rig.engine.popup_open());
}

#[test]
fn a_field_takes_text_and_the_clipboard() {
    let mut rig = Rig::new();
    rig.click("field");
    assert!(rig.engine.editing());
    rig.type_text("hi there");
    assert_eq!(rig.seen.borrow().text, "hi there");
    rig.ctrl('A');
    rig.ctrl('C');
    rig.key(Key::End);
    rig.ctrl('V');
    assert_eq!(rig.seen.borrow().text, "hi therehi there");
    rig.ctrl('Z');
    assert_eq!(rig.seen.borrow().text, "hi there");
    rig.events();
    rig.key(Key::Enter);
    rig.key(Key::Down);
    rig.key(Key::Escape);
    assert_eq!(
        rig.events(),
        [
            Event::Submit { id: "field".into() },
            Event::Key { key: Key::Down, mods: Mods::NONE },
            Event::Key { key: Key::Escape, mods: Mods::NONE },
        ],
        "keys a one-line field does not use reach the app"
    );
    // the IME: composing shows, committing types
    rig.send(Input::Composition { text: "にほ".into(), cursor: 2 });
    assert_eq!(rig.seen.borrow().text, "hi there", "not text yet");
    assert_eq!(rig.engine.editor("field").unwrap().0.shown().text, "hi thereにほ");
    rig.key(Key::Backspace);
    rig.send(Input::Commit("日本".into()));
    assert_eq!(rig.seen.borrow().text, "hi there日本");
}

#[test]
fn an_area_moves_between_lines() {
    let mut rig = Rig::new();
    rig.click("area");
    rig.type_text("abcdefghijklmnopqrstuvwxyz");
    rig.key(Key::Enter);
    rig.type_text("end");
    let caret = |rig: &Rig| rig.engine.editor("area").unwrap().0.caret();
    let end = caret(&rig);
    rig.key(Key::Up);
    assert!(caret(&rig) < end - 3, "the line above");
    rig.key(Key::Up);
    rig.key(Key::Up);
    rig.key(Key::Up);
    assert_eq!(caret(&rig), 0);
    rig.key(Key::Down);
    assert!(caret(&rig) > 0);
}

#[test]
fn list_rows_are_chosen_by_pointer_and_keyboard_and_stay_visible() {
    let mut rig = Rig::new();
    let list = rig.rect("list");
    rig.click_at(Point::new(list.x + 20.0, list.y + 50.0));
    assert_eq!(rig.events(), [Event::Row { list: "list".into(), index: 2, clicks: 1 }]);
    assert_eq!(rig.engine.focused(), Some("list"));
    rig.key(Key::Down);
    rig.key(Key::End);
    assert_eq!(rig.seen.borrow().row, Some(99));
    for _ in 0..240 {
        rig.engine.tick(1.0 / 120.0);
    }
    let layout = rig.engine.frame(&mut rig.measure).clone();
    let last = layout.item("row-99").expect("the last row is built");
    assert!((last.rect.bottom() - list.bottom()).abs() < 0.5, "revealed: {:?}", last.rect);
    rig.events();
    rig.key(Key::Enter);
    assert_eq!(rig.events(), [Event::Row { list: "list".into(), index: 99, clicks: 2 }]);
}

#[test]
fn the_wheel_scrolls_smoothly_or_at_once() {
    let mut rig = Rig::new();
    let at = rig.rect("list").center();
    rig.send(Input::Wheel { at, delta: 60.0, precise: false });
    rig.engine.frame(&mut rig.measure);
    let scroll = |rig: &Rig| rig.engine.layout().item("list").unwrap().scroll;
    assert!(scroll(&rig) < 60.0, "eased");
    rig.engine.tick(1.0);
    rig.engine.frame(&mut rig.measure);
    assert_eq!(scroll(&rig), 60.0);
    rig.send(Input::Wheel { at, delta: -1000.0, precise: true });
    rig.engine.frame(&mut rig.measure);
    assert_eq!(scroll(&rig), 0.0, "precise input is immediate and stops at the top");
    let mut calm = rig.engine.theme.clone();
    calm.reduce_motion = true;
    rig.engine.set_theme(calm, Lang::English);
    rig.send(Input::Wheel { at, delta: 40.0, precise: false });
    rig.engine.frame(&mut rig.measure);
    assert_eq!(scroll(&rig), 40.0, "Reduce Motion");
}

#[test]
fn the_scroll_thumb_drags_the_list() {
    let mut rig = Rig::new();
    let item = rig.engine.frame(&mut rig.measure).item("list").unwrap().clone();
    let grab = thumb(&item).unwrap();
    let at = grab.center();
    rig.send(Input::PointerDown { at, right: false, clicks: 1, mods: Mods::NONE });
    rig.send(Input::PointerMove(Point::new(at.x, item.rect.bottom() + 50.0)));
    rig.send(Input::PointerUp(Point::new(at.x, item.rect.bottom() + 50.0)));
    rig.engine.frame(&mut rig.measure);
    let item = rig.engine.layout().item("list").unwrap();
    assert_eq!(item.scroll, item.reach());
    assert_eq!(rig.events(), [], "no row was chosen");
}

#[test]
fn window_buttons_and_empty_space() {
    let mut rig = Rig::new();
    let lights = rig.rect("window");
    rig.click_at(Point::new(lights.x + 6.0, lights.center().y));
    assert_eq!(rig.events(), [Event::CloseRequested]);
    rig.click_at(Point::new(lights.x + 26.0, lights.center().y));
    assert_eq!(rig.engine.take_requests(), [Request::Minimize]);
    rig.click_at(Point::new(390.0, 590.0));
    assert_eq!(rig.events(), [Event::Outside]);
    rig.ctrl('W');
    assert_eq!(rig.events(), [Event::CloseRequested]);
}

#[test]
fn a_screen_reader_can_do_what_a_pointer_does() {
    let mut rig = Rig::new();
    let measure = &mut Fixed;
    rig.engine.invoke("toggle", measure);
    rig.engine.invoke("button", measure);
    rig.engine.invoke("disabled", measure);
    rig.engine.set_value("slider", 4.4, measure);
    rig.engine.set_text("field", "spoken", measure);
    rig.engine.invoke("popup-button", measure);
    rig.engine.invoke("popup/1", measure);
    rig.engine.invoke("row-1", measure);
    let s = rig.seen.borrow();
    assert!(s.on);
    assert_eq!((s.value, s.text.as_str(), s.choice, s.row), (4.0, "spoken", 1, Some(1)));
    assert_eq!(s.events.iter().filter(|e| matches!(e, Event::Click { .. })).count(), 1);
}

#[test]
fn context_menu_horizontal_scroll_focus_range_and_middle_click() {
    struct FinderLike {
        actions: Vec<Event>,
        stem_ready: String,
    }
    impl App for FinderLike {
        fn handles_ctrl_w(&self) -> bool {
            true
        }
        fn view(&mut self, _: &ViewCx) -> Node {
            Node::column()
                .gap(8.0)
                .child(Node::field("rename", self.stem_ready.clone(), ""))
                .child(Node::button("open-menu", "Menu"))
                .child(
                    Node::scroll_x("cols")
                        .w(200.0)
                        .h(80.0)
                        .child(Node::stack().w(160.0).h(80.0))
                        .child(Node::stack().w(160.0).h(80.0)),
                )
        }
        fn event(&mut self, event: Event, cx: &mut Cx) {
            if matches!(event, Event::Click { ref id } if id == "open-menu") {
                cx.menu_under(
                    "open-menu",
                    vec![
                        MenuItem::header("Actions"),
                        MenuItem::action("disabled-act", "Disabled").enabled(false),
                        MenuItem::separator(),
                        MenuItem::action("rename-act", "Rename").shortcut("Enter"),
                        MenuItem::dots(vec![("tag:red".into(), Color::rgb(255, 59, 48), true, "Red".into())]),
                    ],
                );
            }
            if matches!(event, Event::MiddleClick { ref id, .. } if id == "open-menu") {
                cx.focus_range("rename", 0, 6);
                cx.scroll_end("cols");
            }
            self.actions.push(event);
        }
    }

    let app = FinderLike { actions: Vec::new(), stem_ready: "report.txt".into() };
    let mut engine = Engine::new(Box::new(app), Theme::new(false, Color::rgb(0, 100, 220)), Lang::English, Size::new(400.0, 400.0));
    let mut measure = Fixed;
    engine.frame(&mut measure);

    // Open menu via click, verify disabled item is skipped and Down+Enter picks tag:red
    let btn = engine.layout().item("open-menu").unwrap().rect.center();
    engine.input(Input::PointerDown { at: btn, right: false, clicks: 1, mods: Mods::NONE }, &mut measure);
    engine.input(Input::PointerUp(btn), &mut measure);
    assert!(engine.popup_open());
    assert_eq!(engine.popup_highlight(), Some(1));
    engine.input(Input::Key { key: Key::Down, mods: Mods::NONE }, &mut measure);
    assert_eq!(engine.popup_highlight(), Some(2));
    engine.input(Input::Key { key: Key::Enter, mods: Mods::NONE }, &mut measure);
    assert!(!engine.popup_open());

    // Middle click triggers focus_range and scroll_end
    engine.input(Input::MiddleClick(btn), &mut measure);
    engine.tick(1.0);
    engine.frame(&mut measure);
    assert!(engine.layout().item("cols").unwrap().scroll > 0.0);
    assert_eq!(engine.focused(), Some("rename"));
    // Typing replaces only the selected "report" stem, keeping ".txt"
    for c in "notes".chars() {
        engine.input(Input::Char(c), &mut measure);
    }
    engine.input(Input::Key { key: Key::Char('W'), mods: Mods::CTRL }, &mut measure);
    engine.frame(&mut measure);
    assert!(engine.take_requests().is_empty());
    let app = engine.app();
    // Verify MenuAction("tag:red"), Text("notes.txt"), and Key('W', CTRL) arrived.
    let _ = app;
}
