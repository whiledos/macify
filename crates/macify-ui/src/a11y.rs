//! What screen readers see (UI Automation): the placed view as a tree of controls with names, states and the actions
//! a click would do. Windows calls on the UI thread (the providers ask for COM threading).

// the Windows constants matched here are named as Windows names them
#![allow(non_upper_case_globals)]

use std::{collections::HashMap, hash::Hash, hash::Hasher, rc::Weak};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{ClientToScreen, ScreenToClient},
        System::{
            Com::SAFEARRAY,
            Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::*,
    },
    core::{BOOL, BSTR, Error, IUnknown, IUnknownImpl, Interface, PCWSTR, Result, implement},
};

use super::{Ui, Window};
use crate::{
    app::Event,
    engine::Engine,
    geometry::{Point, Rect},
    layout::{Item, Layout},
    node::{Kind, Role},
};

/// One element of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The node's id.
    pub id: String,
    /// A segment, swatch or traffic light inside the node.
    pub part: Option<usize>,
    pub parent: Option<usize>,
    pub name: String,
    pub role: Role,
    /// DIP, as far as it shows.
    pub rect: Rect,
}

fn control(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Button { .. }
            | Kind::Pressable
            | Kind::Toggle { .. }
            | Kind::Slider { .. }
            | Kind::Segmented { .. }
            | Kind::Popup { .. }
            | Kind::Stepper { .. }
            | Kind::Swatches { .. }
            | Kind::Field { .. }
            | Kind::List { .. }
            | Kind::TrafficLights
            | Kind::Progress { .. }
    )
}

/// The texts inside a node, for a control that has no name of its own.
fn spoken(layout: &Layout, index: usize) -> String {
    let mut words = Vec::new();
    for item in &layout.items[index + 1..] {
        let inside = std::iter::successors(item.parent, |&parent| layout.items[parent].parent).any(|parent| parent == index);
        if !inside {
            break;
        }
        if let Kind::Text { text, .. } = &item.node.kind
            && !text.is_empty()
        {
            words.push(text.as_str());
        }
    }
    words.join(", ")
}

/// The elements of a view, parents before their children.
pub fn tree(engine: &Engine) -> Vec<Entry> {
    let layout = engine.layout();
    let mut entries: Vec<Entry> = Vec::new();
    // the nearest element at or above each item
    let mut nearest: Vec<Option<usize>> = vec![None; layout.items.len()];
    for (index, item) in layout.items.iter().enumerate() {
        let parent = item.parent.and_then(|parent| nearest[parent]);
        nearest[index] = parent;
        let node = &item.node;
        if layout.chain(index).any(|item| item.node.passive) {
            continue;
        }
        // a button or a row says what is written in it
        let absorbed = matches!(node.kind, Kind::Text { .. } | Kind::Icon { .. } | Kind::Image { .. })
            && layout.chain(index).skip(1).any(|item| matches!(item.node.kind, Kind::Pressable | Kind::Button { .. }));
        let text = matches!(&node.kind, Kind::Text { text, .. } if !text.is_empty());
        let named = node.name.is_some() && matches!(node.kind, Kind::Image { .. } | Kind::Icon { .. });
        if absorbed || !(control(&node.kind) || text || named || node.role.is_some()) {
            continue;
        }
        let role = node.role.unwrap_or(match &node.kind {
            Kind::Pressable if engine.is_row(item) => Role::ListItem,
            Kind::Button { .. } | Kind::Pressable => Role::Button,
            Kind::Toggle { .. } => Role::CheckBox,
            Kind::Slider { .. } => Role::Slider,
            Kind::Popup { .. } => Role::ComboBox,
            Kind::Stepper { .. } => Role::Spinner,
            Kind::Field { .. } => Role::Edit,
            Kind::List { .. } => Role::List,
            Kind::Progress { .. } => Role::ProgressBar,
            Kind::Text { .. } => Role::Text,
            Kind::Image { .. } | Kind::Icon { .. } => Role::Image,
            _ => Role::Group,
        });
        let name = node.name.clone().unwrap_or_else(|| match &node.kind {
            Kind::Button { label, .. } => label.clone(),
            Kind::Text { text, .. } => text.clone(),
            Kind::Field { placeholder, .. } => placeholder.clone(),
            Kind::Pressable => spoken(layout, index),
            _ => String::new(),
        });
        let rect = item.rect.intersect(item.clip);
        let own = entries.len();
        entries.push(Entry { id: item.id.clone(), part: None, parent, name, role, rect });
        nearest[index] = Some(own);
        let parts: Vec<(String, Role, Rect)> = match &node.kind {
            Kind::Segmented { options, .. } => {
                let each = (item.rect.w - 4.0) / options.len().max(1) as f32;
                options.iter().enumerate().map(|(i, option)| (option.clone(), Role::TabItem, Rect::new(item.rect.x + 2.0 + i as f32 * each, item.rect.y, each, item.rect.h))).collect()
            }
            Kind::Swatches { colors, .. } => colors
                .iter()
                .enumerate()
                .map(|(i, color)| {
                    let byte = |v: f32| (v * 255.0).round() as u8;
                    let name = format!("#{:02x}{:02x}{:02x}", byte(color.r), byte(color.g), byte(color.b));
                    (name, Role::TabItem, Rect::new(item.rect.x + i as f32 * 28.0 - 2.0, item.rect.center().y - 12.0, 24.0, 24.0))
                })
                .collect(),
            Kind::TrafficLights => ["Close", "Minimize", "Zoom"]
                .iter()
                .enumerate()
                .map(|(i, name)| (engine.lang.text(name).to_owned(), Role::Button, Rect::new(item.rect.x + i as f32 * 20.0 - 2.0, item.rect.center().y - 8.0, 16.0, 16.0)))
                .collect(),
            _ => Vec::new(),
        };
        for (part, (name, role, rect)) in parts.into_iter().enumerate() {
            entries.push(Entry { id: item.id.clone(), part: Some(part), parent: Some(own), name, role, rect: rect.intersect(item.clip) });
        }
    }
    entries
}

fn control_type(role: Role) -> UIA_CONTROLTYPE_ID {
    match role {
        Role::Group => UIA_GroupControlTypeId,
        Role::Button => UIA_ButtonControlTypeId,
        Role::CheckBox => UIA_CheckBoxControlTypeId,
        Role::Slider => UIA_SliderControlTypeId,
        Role::TabItem => UIA_TabItemControlTypeId,
        Role::ComboBox => UIA_ComboBoxControlTypeId,
        Role::Edit => UIA_EditControlTypeId,
        Role::List => UIA_ListControlTypeId,
        Role::ListItem => UIA_ListItemControlTypeId,
        Role::Text => UIA_TextControlTypeId,
        Role::Image => UIA_ImageControlTypeId,
        Role::MenuItem => UIA_MenuItemControlTypeId,
        Role::Menu => UIA_MenuControlTypeId,
        Role::Spinner => UIA_SpinnerControlTypeId,
        Role::ProgressBar => UIA_ProgressBarControlTypeId,
    }
}

/// An element is gone (the view changed under the reader).
fn gone() -> Error {
    Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

/// "Nothing there": success with no object.
fn nothing() -> Error {
    Error::empty()
}

fn root_of(window: &Weak<Window>) -> IRawElementProviderFragmentRoot {
    Root { window: window.clone() }.into()
}

fn element(window: &Weak<Window>, entry: &Entry) -> IRawElementProviderFragment {
    Element { window: window.clone(), id: entry.id.clone(), part: entry.part }.into()
}

/// The elements right now, with the window's place on screen.
fn look<R>(window: &Weak<Window>, read: impl FnOnce(&Engine, &[Entry]) -> R) -> Result<R> {
    let window = window.upgrade().ok_or_else(gone)?;
    window
        .with(|state, renderer| {
            state.engine.frame(&mut renderer.text);
            let entries = tree(&state.engine);
            read(&state.engine, &entries)
        })
        .ok_or_else(gone)
}

/// Do something later on the UI thread, once the reader has its answer.
fn later(window: &Weak<Window>, work: impl FnOnce(&Window) + Send + 'static) -> Result<()> {
    let window = window.upgrade().ok_or_else(gone)?;
    let ui = Ui(window.ui.upgrade().ok_or_else(gone)?);
    let id = window.id;
    ui.proxy().run(move |ui| {
        if let Some(window) = ui.window(id) {
            work(&window);
        }
    });
    Ok(())
}

/// Do something to the engine for the reader. What the app asks of the window in return (and what the reader is told
/// about it) follows after the answer: a call out of this process must not start inside the reader's call.
fn act(window: &Weak<Window>, work: impl FnOnce(&mut Engine, &mut dyn crate::text::Measure)) -> Result<()> {
    let target = window.upgrade().ok_or_else(gone)?;
    target.with(|state, renderer| work(&mut state.engine, &mut renderer.text)).ok_or_else(gone)?;
    target.invalidate();
    later(window, Window::after)
}

/// A rectangle of the client area as screen coordinates.
fn on_screen(window: &Weak<Window>, rect: Rect) -> Result<UiaRect> {
    let window = window.upgrade().ok_or_else(gone)?;
    let scale = window.state.try_borrow().map_err(|_| gone())?.scale;
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(window.handle(), &mut origin);
    }
    Ok(UiaRect {
        left: f64::from(origin.x) + f64::from(rect.x * scale),
        top: f64::from(origin.y) + f64::from(rect.y * scale),
        width: f64::from(rect.w * scale),
        height: f64::from(rect.h * scale),
    })
}

fn runtime_id(id: &str, part: Option<usize>) -> Result<*mut SAFEARRAY> {
    let mut hasher = std::hash::DefaultHasher::new();
    id.hash(&mut hasher);
    part.hash(&mut hasher);
    let values = [UiaAppendRuntimeId as i32, hasher.finish() as i32];
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, values.len() as u32);
        if array.is_null() {
            return Err(Error::from_hresult(windows::Win32::Foundation::E_OUTOFMEMORY));
        }
        for (index, value) in values.iter().enumerate() {
            let at = index as i32;
            if let Err(error) = SafeArrayPutElement(array, &at, (value as *const i32).cast()) {
                let _ = SafeArrayDestroy(array);
                return Err(error);
            }
        }
        Ok(array)
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Root {
    window: Weak<Window>,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(nothing())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        if property == UIA_ProviderDescriptionPropertyId {
            return Ok(VARIANT::from(BSTR::from("Macify UI")));
        }
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        let window = self.window.upgrade().ok_or_else(gone)?;
        unsafe { UiaHostProviderFromHwnd(window.handle()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let first = direction == NavigateDirection_FirstChild;
        if !first && direction != NavigateDirection_LastChild {
            return Err(nothing());
        }
        let found = look(&self.window, |_, entries| {
            let mut top = entries.iter().filter(|entry| entry.parent.is_none());
            if first { top.next().cloned() } else { top.next_back().cloned() }
        })?;
        found.map(|entry| element(&self.window, &entry)).ok_or_else(nothing)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // the window's own id comes from its handle
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        // the host provider knows the window's rectangle
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let window = self.window.upgrade().ok_or_else(gone)?;
        let mut point = POINT { x: x as i32, y: y as i32 };
        unsafe {
            let _ = ScreenToClient(window.handle(), &mut point);
        }
        let at: Point = window.dip(point.x, point.y);
        let found = look(&self.window, |_, entries| entries.iter().rev().find(|entry| entry.rect.contains(at)).cloned())?;
        found.map(|entry| element(&self.window, &entry)).ok_or_else(nothing)
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let found = look(&self.window, |engine, entries| {
            let focus = engine.focused()?;
            entries.iter().find(|entry| entry.id == focus && entry.part.is_none()).cloned()
        })?;
        found.map(|entry| element(&self.window, &entry)).ok_or_else(nothing)
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider, IRangeValueProvider, IValueProvider, ISelectionItemProvider)]
struct Element {
    window: Weak<Window>,
    id: String,
    part: Option<usize>,
}

/// What the patterns need to know about an element.
struct Facts {
    entry: Entry,
    item: Item,
    focused: bool,
    row: Option<(String, usize)>,
    selected: bool,
    value: Option<String>,
}

impl Element {
    fn facts(&self) -> Result<Facts> {
        look(&self.window, |engine, entries| {
            let entry = entries.iter().find(|entry| entry.id == self.id && entry.part == self.part)?.clone();
            let item = engine.layout().item(&self.id)?.clone();
            let row = item.row.clone().filter(|_| engine.is_row(&item));
            let selected = match (&item.node.kind, self.part, &row) {
                (Kind::Segmented { selected, .. }, Some(part), _) => *selected == part,
                (Kind::Swatches { selected, .. }, Some(part), _) => *selected == Some(part),
                (_, _, Some((list, row))) => engine.layout().item(list).is_some_and(|list| matches!(list.node.kind, Kind::List { selected: Some(at), .. } if at == *row)),
                _ => item.node.selected,
            };
            let value = match &item.node.kind {
                Kind::Field { value, .. } => Some(engine.editor(&self.id).map_or_else(|| value.clone(), |(editor, _)| editor.text().to_owned())),
                Kind::Popup { options, selected } => options.get(*selected).cloned(),
                Kind::Stepper { text, .. } => Some(text.clone()),
                _ => None,
            };
            Some(Facts { focused: engine.focused() == Some(self.id.as_str()) && self.part.is_none(), entry, item, row, selected, value })
        })?
        .ok_or_else(gone)
    }
}

/// Which patterns an element offers.
fn patterns(facts: &Facts) -> Vec<UIA_PATTERN_ID> {
    let part = facts.entry.part.is_some();
    let mut offered = Vec::new();
    match &facts.item.node.kind {
        Kind::Segmented { .. } | Kind::Swatches { .. } if part => offered.push(UIA_SelectionItemPatternId),
        Kind::TrafficLights if part => offered.push(UIA_InvokePatternId),
        Kind::Button { .. } => offered.push(UIA_InvokePatternId),
        Kind::Pressable => {
            offered.push(UIA_InvokePatternId);
            if facts.row.is_some() || facts.entry.role == Role::TabItem || facts.entry.role == Role::MenuItem {
                offered.push(UIA_SelectionItemPatternId);
            }
        }
        Kind::Toggle { .. } => offered.push(UIA_TogglePatternId),
        Kind::Slider { .. } => offered.push(UIA_RangeValuePatternId),
        Kind::Stepper { .. } => offered.extend([UIA_RangeValuePatternId, UIA_ValuePatternId]),
        Kind::Progress { .. } => offered.push(UIA_RangeValuePatternId),
        Kind::Field { .. } => offered.push(UIA_ValuePatternId),
        Kind::Popup { .. } => offered.extend([UIA_InvokePatternId, UIA_ValuePatternId]),
        _ => {}
    }
    offered
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        if patterns(&self.facts()?).contains(&pattern) { Ok(self.to_interface()) } else { Err(nothing()) }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let facts = self.facts()?;
        let node = &facts.item.node;
        let focusable = node.takes_focus() && facts.entry.part.is_none();
        Ok(match property {
            UIA_NamePropertyId => VARIANT::from(BSTR::from(facts.entry.name.as_str())),
            UIA_ControlTypePropertyId => VARIANT::from(control_type(facts.entry.role).0),
            UIA_AutomationIdPropertyId => VARIANT::from(BSTR::from(match facts.entry.part {
                Some(part) => format!("{}/{part}", self.id),
                None => self.id.clone(),
            })),
            UIA_IsEnabledPropertyId => VARIANT::from(node.enabled),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(focusable),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(facts.focused),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsOffscreenPropertyId => VARIANT::from(facts.entry.rect.is_empty()),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(nothing())
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        enum Found {
            Root,
            Element(Entry),
            Nothing,
        }
        let found = look(&self.window, |_, entries| {
            let Some(index) = entries.iter().position(|entry| entry.id == self.id && entry.part == self.part) else { return Found::Nothing };
            let parent = entries[index].parent;
            let siblings = |index: &usize| entries[*index].parent == parent;
            let next = match direction {
                NavigateDirection_Parent => return parent.map_or(Found::Root, |parent| Found::Element(entries[parent].clone())),
                NavigateDirection_NextSibling => (index + 1..entries.len()).find(siblings),
                NavigateDirection_PreviousSibling => (0..index).rev().find(siblings),
                NavigateDirection_FirstChild => (0..entries.len()).find(|&i| entries[i].parent == Some(index)),
                NavigateDirection_LastChild => (0..entries.len()).rev().find(|&i| entries[i].parent == Some(index)),
                _ => None,
            };
            next.map_or(Found::Nothing, |next| Found::Element(entries[next].clone()))
        })?;
        match found {
            Found::Root => root_of(&self.window).cast(),
            Found::Element(entry) => Ok(element(&self.window, &entry)),
            Found::Nothing => Err(nothing()),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        runtime_id(&self.id, self.part)
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let facts = self.facts()?;
        on_screen(&self.window, facts.entry.rect)
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        let id = self.id.clone();
        act(&self.window, |engine, _| engine.focus_on(&id))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(root_of(&self.window))
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    /// Pressing may open a dialog or take long, so the reader is answered first (as UI Automation asks of Invoke).
    fn Invoke(&self) -> Result<()> {
        let (id, part) = (self.id.clone(), self.part);
        // an element that is gone is told so now
        self.facts()?;
        later(&self.window, move |window| {
            window.with(|state, renderer| match part {
                Some(part) => state.engine.invoke_part(&id, part, &mut renderer.text),
                None => state.engine.invoke(&id, &mut renderer.text),
            });
            window.after();
            window.invalidate();
        })
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        let id = self.id.clone();
        act(&self.window, |engine, measure| engine.invoke(&id, measure))
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(match self.facts()?.item.node.kind {
            Kind::Toggle { on: true } => ToggleState_On,
            _ => ToggleState_Off,
        })
    }
}

impl Element {
    /// Value, minimum, maximum and step of a slider, stepper or progress bar.
    fn range(&self) -> Result<(f32, f32, f32, f32)> {
        match self.facts()?.item.node.kind {
            Kind::Slider { value, min, max, step, .. } | Kind::Stepper { value, min, max, step, .. } => Ok((value, min, max, step)),
            Kind::Progress { fraction } => Ok((fraction, 0.0, 1.0, 0.0)),
            _ => Err(gone()),
        }
    }
}

impl IRangeValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        let id = self.id.clone();
        act(&self.window, |engine, measure| engine.set_value(&id, value as f32, measure))
    }

    fn Value(&self) -> Result<f64> {
        Ok(f64::from(self.range()?.0))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let facts = self.facts()?;
        Ok(BOOL::from(!facts.item.node.enabled || matches!(facts.item.node.kind, Kind::Progress { .. })))
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(f64::from(self.range()?.2))
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(f64::from(self.range()?.1))
    }

    fn LargeChange(&self) -> Result<f64> {
        let (_, min, max, step) = self.range()?;
        Ok(f64::from(((max - min) / 10.0).max(step)))
    }

    fn SmallChange(&self) -> Result<f64> {
        let (_, min, max, step) = self.range()?;
        Ok(f64::from(if step > 0.0 { step } else { (max - min) / 100.0 }))
    }
}

impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        let text = unsafe { value.to_string() }.map_err(|_| Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG))?;
        let id = self.id.clone();
        match self.facts()?.item.node.kind {
            Kind::Popup { options, .. } => {
                let index = options.iter().position(|option| *option == text).ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG))?;
                act(&self.window, |engine, measure| engine.select(&id, index, measure))
            }
            Kind::Field { .. } => act(&self.window, |engine, measure| engine.set_text(&id, &text, measure)),
            _ => Err(gone()),
        }
    }

    fn Value(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.facts()?.value.unwrap_or_default().as_str()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let facts = self.facts()?;
        Ok(BOOL::from(!facts.item.node.enabled || !matches!(facts.item.node.kind, Kind::Field { .. } | Kind::Popup { .. })))
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        let facts = self.facts()?;
        let (id, part) = (self.id.clone(), self.part);
        act(&self.window, |engine, measure| match (part, facts.row) {
            (Some(part), _) => engine.select(&id, part, measure),
            (None, Some((list, row))) => engine.notify(Event::Row { list, index: row, clicks: 0 }, measure),
            (None, None) => engine.invoke(&id, measure),
        })
    }

    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(BOOL::from(self.facts()?.selected))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Err(nothing())
    }
}

/// Answer `WM_GETOBJECT` for the window's tree.
pub(super) fn get_object(window: Weak<Window>, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let root: IRawElementProviderSimple = Root { window }.into();
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
}

/// The window is going away: UI Automation lets go of it.
pub(super) fn released(hwnd: HWND) {
    unsafe {
        let _ = UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
    }
}

/// What the reader was last told about the keyboard's place.
#[derive(Default)]
pub(super) struct Told {
    focus: Option<String>,
    states: HashMap<String, String>,
}

/// Tell a listening screen reader that the keyboard moved, or that the focused control's value changed.
pub(super) fn announce(window: Weak<Window>, engine: &Engine, told: &mut Told) -> Vec<Box<dyn FnOnce()>> {
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return Vec::new();
    }
    let Some(focus) = engine.focused().map(str::to_owned) else {
        told.focus = None;
        return Vec::new();
    };
    let Some(item) = engine.layout().item(&focus) else { return Vec::new() };
    let state = match &item.node.kind {
        Kind::Toggle { on } => on.to_string(),
        Kind::Slider { value, .. } | Kind::Stepper { value, .. } => value.to_string(),
        Kind::Segmented { selected, .. } | Kind::Popup { selected, .. } => selected.to_string(),
        Kind::List { selected, .. } => format!("{selected:?}"),
        _ => String::new(),
    };
    let moved = told.focus.as_deref() != Some(focus.as_str());
    let changed = told.states.get(&focus).is_some_and(|before| *before != state);
    told.focus = Some(focus.clone());
    told.states.clear();
    told.states.insert(focus.clone(), state);
    if !moved && !changed {
        return Vec::new();
    }
    // a list's keyboard is on its selected row
    let target = match item.node.kind {
        Kind::List { selected: Some(row), .. } => engine.layout().items.iter().find(|i| engine.is_row(i) && i.row.as_ref().is_some_and(|(list, at)| *list == focus && *at == row)).map_or(focus, |row| row.id.clone()),
        _ => focus,
    };
    // raised after the engine is let go: the reader asks about the element at once
    vec![Box::new(move || {
        let provider: IRawElementProviderSimple = Element { window, id: target, part: None }.into();
        unsafe {
            let _ = UiaRaiseAutomationEvent(&provider, UIA_AutomationFocusChangedEventId);
        }
    })]
}

#[cfg(test)]
#[path = "a11y_tests.rs"]
mod tests;
