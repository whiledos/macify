//! A screen reader's view of a hidden window: another thread asks UI Automation, as Narrator would, and works the
//! controls.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            Variant::VARIANT,
        },
        UI::Accessibility::*,
    },
    core::{BSTR, Result},
};

use crate::{
    app::{App, Cx, Event, ViewCx},
    geometry::Size,
    i18n::Lang,
    node::Node,
    render::Driver,
    theme::{Color, Theme},
    window::{Hooks, Spec, Ui},
};

#[derive(Default)]
struct State {
    on: bool,
    level: f32,
    segment: usize,
    text: String,
    pressed: u32,
    row: Option<usize>,
}

struct Controls(Rc<RefCell<State>>);

impl App for Controls {
    fn view(&mut self, _: &ViewCx) -> Node {
        let state = self.0.borrow();
        Node::column()
            .padding(10.0)
            .gap(8.0)
            .align(crate::node::Align::Start)
            .child(Node::traffic_lights())
            .child(Node::button("go", "Press me"))
            .child(Node::toggle("switch", state.on).name("Open at login"))
            .child(Node::slider("level", state.level, 0.0, 1.0, 0.05).w(200.0).name("Size"))
            .child(Node::segmented("view", vec!["List".into(), "Grid".into()], state.segment).name("View"))
            .child(Node::field("name", state.text.clone(), "Name").w(200.0))
            .child(Node::list("files", 1000, 24.0, state.row).h(100.0).w(200.0).name("Files"))
    }

    fn row(&mut self, _: &str, index: usize, _: &ViewCx) -> Node {
        Node::pressable(format!("file-{index}")).child(Node::text(format!("File {index}"), crate::node::TextStyle::body()))
    }

    fn event(&mut self, event: Event, _: &mut Cx) {
        let mut state = self.0.borrow_mut();
        match event {
            Event::Click { .. } => state.pressed += 1,
            Event::Toggle { on, .. } => state.on = on,
            Event::Value { value, .. } => state.level = value,
            Event::Select { index, .. } => state.segment = index,
            Event::Text { text, .. } => state.text = text,
            Event::Row { index, .. } => state.row = Some(index),
            _ => {}
        }
    }
}

struct Report {
    elements: Vec<(String, UIA_CONTROLTYPE_ID)>,
    toggled: ToggleState,
    value: String,
    selected: bool,
}

fn reader(window: isize) -> Result<Report> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        // while other tests make and destroy windows, UI Automation now and then fails to reach one at first; a
        // screen reader asks again too
        let mut root = automation.ElementFromHandle(HWND(window as *mut _));
        for _ in 0..20 {
            if root.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            root = automation.ElementFromHandle(HWND(window as *mut _));
        }
        let root = root?;
        let find = |id: &str| -> Result<IUIAutomationElement> {
            let condition = automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(BSTR::from(id)))?;
            root.FindFirst(TreeScope_Descendants, &condition)
        };
        let all = root.FindAll(TreeScope_Descendants, &automation.CreateTrueCondition()?)?;
        let mut elements = Vec::new();
        for index in 0..all.Length()? {
            let element = all.GetElement(index)?;
            elements.push((element.CurrentName()?.to_string(), element.CurrentControlType()?));
        }
        find("go")?.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?.Invoke()?;
        let toggle = find("switch")?.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)?;
        toggle.Toggle()?;
        let toggled = toggle.CurrentToggleState()?;
        find("level")?.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)?.SetValue(0.75)?;
        find("view/1")?.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?.Select()?;
        let field = find("name")?.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
        field.SetValue(&BSTR::from("Привіт"))?;
        let value = field.CurrentValue()?.to_string();
        let row = find("file-2")?.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)?;
        row.Select()?;
        let selected = row.CurrentIsSelected()?.as_bool();
        let name = find("name")?;
        name.SetFocus()?;
        Ok(Report { elements, toggled, value, selected })
    }
}

#[test]
fn a_screen_reader_finds_and_works_the_controls() {
    let ui = Ui::new(Driver::Warp).unwrap();
    let state: Rc<RefCell<State>> = Rc::default();
    let theme = Theme::new(false, Color::rgb(10, 132, 255));
    let id = ui.open(Spec::window("Macify accessibility test", Size::new(500.0, 420.0)), Box::new(Controls(state.clone())), theme, Lang::English, Hooks::default()).unwrap();
    assert!(ui.render(id));
    let window = ui.hwnd(id).unwrap();
    // UI Automation can hand this hidden window the keyboard: a Space or an arrow typed meanwhile by whoever is at
    // the machine would press the controls under test
    ui.deafen(id);
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || done.send(reader(window)));
    let deadline = Instant::now() + Duration::from_secs(60);
    let report = loop {
        assert!(ui.pump());
        match finished.recv_timeout(Duration::from_millis(2)) {
            Ok(report) => break report,
            Err(mpsc::RecvTimeoutError::Timeout) => assert!(Instant::now() < deadline, "the reader got no answer"),
            Err(error) => panic!("{error}"),
        }
    };
    let report = report.unwrap();
    // what Invoke asked for is done after its answer
    assert!(ui.pump());
    for (name, kind) in [
        ("Press me", UIA_ButtonControlTypeId),
        ("Close", UIA_ButtonControlTypeId),
        ("Open at login", UIA_CheckBoxControlTypeId),
        ("Size", UIA_SliderControlTypeId),
        ("Grid", UIA_TabItemControlTypeId),
        ("Name", UIA_EditControlTypeId),
        ("Files", UIA_ListControlTypeId),
        ("File 0", UIA_ListItemControlTypeId),
    ] {
        assert!(report.elements.contains(&(name.to_owned(), kind)), "{name} is missing from {:?}", report.elements);
    }
    assert_eq!(report.toggled, ToggleState_On);
    assert_eq!(report.value, "Привіт");
    assert!(report.selected);
    let state = state.borrow();
    assert_eq!((state.pressed, state.on, state.level, state.segment, state.text.as_str(), state.row), (1, true, 0.75, 1, "Привіт", Some(2)));
}
