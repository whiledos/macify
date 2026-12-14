//! Windows message boxes, replaced by Macify's own alert. `scan` finds a classic message box of another
//! program (a `#32770` dialog with text and a few push buttons, nothing else); the compositor hides it and
//! shows an [`Alert`] with the same title, text and buttons. A press on a button is passed on to the real
//! dialog, which then closes as it would have. Dialogs that are more than a message (file pickers, wizards,
//! task dialogs) are left alone.

use macify_glass::{
    engine::{Scene, Shape},
    gfx::{Canvas, Capture, Gfx, Lens, TEXT_FONT, color, rect, live_change, sift},
    look,
};
use macify_winshell::{apps, shell::Reply};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Direct2D::{D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap1},
            DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP, VK_DOWN},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Result, w},
};
use windows_numerics::Vector2;

use crate::motion;

const WIDTH: f32 = 260.0;
const MARGIN: f32 = 28.0;
const BUTTON_H: f32 = 28.0;

#[derive(Clone)]
pub struct Button {
    pub hwnd: HWND,
    pub id: i32,
    pub label: String,
    pub default: bool,
}

#[derive(Clone)]
pub struct Found {
    pub hwnd: HWND,
    pub title: String,
    pub message: String,
    pub buttons: Vec<Button>,
    /// The program that raised it, as `macify_winshell::apps` knows programs.
    pub app: Option<String>,
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe { (*(lparam.0 as *mut Vec<HWND>)).push(hwnd) };
    BOOL(1)
}

fn class_of(hwnd: HWND) -> String {
    let mut text = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut text) };
    String::from_utf16_lossy(&text[..len.max(0) as usize])
}

/// A window's text, asked with a short time limit: another program that is busy or hung must never
/// stall Macify's own drawing.
fn text_of(hwnd: HWND) -> String {
    let mut text = [0u16; 2048];
    let mut got = 0usize;
    let answered = unsafe {
        SendMessageTimeoutW(hwnd, WM_GETTEXT, WPARAM(text.len()), LPARAM(text.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 40, Some(&mut got))
    };
    if answered.0 == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&text[..got.min(text.len() - 1)])
}

thread_local! {
    /// Dialogs looked at and found not to be message boxes: how many times, and when last. They are looked
    /// at a few times (their controls may not exist yet) and then left alone.
    static LOOKED: std::cell::RefCell<std::collections::HashMap<isize, (u8, std::time::Instant)>> = Default::default();
}

/// What a message box looks like inside, or `None` if this dialog is something else.
fn inspect(dialog: HWND) -> Option<Found> {
    unsafe {
        let mut area = RECT::default();
        GetWindowRect(dialog, &mut area).ok()?;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if !(150..=780).contains(&width) || !(80..=480).contains(&height) {
            return None;
        }
        let mut children: Vec<HWND> = Vec::new();
        let _ = EnumChildWindows(Some(dialog), Some(collect), LPARAM(&mut children as *mut Vec<HWND> as isize));
        let (mut texts, mut buttons) = (Vec::new(), Vec::new());
        for child in children {
            if !IsWindowVisible(child).as_bool() {
                continue;
            }
            let style = GetWindowLongW(child, GWL_STYLE) as u32;
            match class_of(child).to_lowercase().as_str() {
                "static" => {
                    // text only: icons and pictures are skipped
                    if matches!(style & 0x1F, 0 | 1 | 2 | 11 | 12) {
                        let text = text_of(child);
                        if !text.trim().is_empty() {
                            texts.push(text.trim().to_owned());
                        }
                    }
                }
                "button" => {
                    // push buttons only: a check box or a radio button means a form, not a message
                    if style & 0xF > 1 {
                        return None;
                    }
                    let mut at = RECT::default();
                    let _ = GetWindowRect(child, &mut at);
                    buttons.push((at.left, Button { hwnd: child, id: GetDlgCtrlID(child), label: text_of(child).replace('&', ""), default: style & 0xF == 1 }));
                }
                _ => return None,
            }
        }
        if buttons.is_empty() || buttons.len() > 4 || texts.is_empty() {
            return None;
        }
        buttons.sort_by_key(|(left, _)| *left);
        Some(Found {
            hwnd: dialog,
            title: text_of(dialog),
            message: texts.join("\n"),
            buttons: buttons.into_iter().map(|(_, button)| button).collect(),
            app: apps::app_of(dialog),
        })
    }
}

/// Message boxes of other programs that are on screen now and that `skip` does not already know.
pub fn scan(skip: impl Fn(HWND) -> bool) -> Vec<Found> {
    unsafe {
        let mut tops: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut tops as *mut Vec<HWND> as isize));
        tops.into_iter()
            .filter(|&hwnd| !skip(hwnd) && IsWindowVisible(hwnd).as_bool() && class_of(hwnd) == "#32770")
            .filter(|&hwnd| {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                !apps::is_macify_process(pid)
            })
            .filter_map(|hwnd| {
                let key = hwnd.0 as isize;
                let allowed = LOOKED.with(|looked| {
                    let mut looked = looked.borrow_mut();
                    looked.retain(|&window, _| IsWindow(Some(HWND(window as _))).as_bool());
                    looked.get(&key).is_none_or(|(tries, last)| *tries < 3 && last.elapsed().as_millis() >= 700)
                });
                if !allowed {
                    return None;
                }
                let found = inspect(hwnd);
                if found.is_none() {
                    LOOKED.with(|looked| {
                        let mut looked = looked.borrow_mut();
                        let tries = looked.get(&key).map_or(0, |(tries, _)| *tries);
                        looked.insert(key, (tries + 1, std::time::Instant::now()));
                    });
                }
                found
            })
            .collect()
    }
}

pub fn exists(hwnd: HWND) -> bool {
    unsafe { IsWindow(Some(hwnd)).as_bool() }
}

struct Slot {
    label: (IDWriteTextLayout, Vector2),
    /// Position in points inside the card.
    bounds: [f32; 4],
}

pub struct Alert {
    pub hwnd: HWND,
    pub area: RECT,
    pub source: HWND,
    found: Found,
    canvas: Canvas,
    lens: Lens,
    icon: Option<ID2D1Bitmap1>,
    title: IDWriteTextLayout,
    message: Option<IDWriteTextLayout>,
    slots: Vec<Slot>,
    dpi: f32,
    /// Card size in points and the text blocks' tops.
    card: (f32, f32),
    icon_top: f32,
    title_top: f32,
    message_top: f32,
    hot: Option<usize>,
    pressed: Option<usize>,
    focus: usize,
    tracking: bool,
    t: f32,
    leaving: Option<f32>,
    answered: bool,
    stale: bool,
    /// When this surface last drew its glass (see `live_change`).
    drawn_at: std::time::Instant,
    /// While the alert is dragged by its body: where the pointer holds it (from the window's corner).
    drag: Option<(i32, i32)>,
    /// A change behind the glass that lies wholly inside the window cannot be told from our own pixels in the
    /// capture, so it is looked for on a short timer (as the Control Center does).
    probe: bool,
    probe_ready: bool,
    chosen: Option<usize>,
    /// Where the real dialog was before it was moved away.
    restore: (i32, i32),
}

const BACKDROP_TIMER: usize = 7;

/// Where a real dialog waits while ours stands in for it.
const OFF_SCREEN: i32 = -32000;

/// Move a program's dialog off screen and check that it really went (UIPI silently refuses a window of a
/// process with a higher integrity level).
fn hide_off_screen(dialog: HWND) -> bool {
    unsafe {
        let _ = SetWindowPos(dialog, None, OFF_SCREEN, OFF_SCREEN, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut at = RECT::default();
        GetWindowRect(dialog, &mut at).is_ok() && at.left <= OFF_SCREEN / 2
    }
}

/// A button that throws something away gets the alert's destructive style (red text on a red tint).
pub fn destructive(label: &str) -> bool {
    let label = label.trim().to_lowercase().replace(['\u{2019}', '\'', '&'], "");
    const WORDS: [&str; 14] = [
        "delete", "dont save", "discard", "erase", "remove", "move to trash", "empty trash",
        "удалить", "не сохранять", "стереть", "очистить корзину",
        "видалити", "не зберігати", "стерти",
    ];
    WORDS.iter().any(|word| label == *word || label.starts_with(&format!("{word} ")))
}

/// A text wrapped to `width` pixels, as tall as it needs up to `max_height` pixels; a longer one ends with "…"
/// on the last line that fits instead of running out of the alert. Long words (paths, links) break too.
fn wrapped(gfx: &Gfx, text: &str, weight: i32, size: f32, width: f32, max_height: f32) -> Result<(IDWriteTextLayout, f32)> {
    use windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_EMERGENCY_BREAK;
    let (layout, _) = gfx.layout(text, TEXT_FONT, weight, size)?;
    unsafe {
        layout.SetMaxWidth(width)?;
        layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        let lines = metrics.lineCount.max(1);
        let line = metrics.height / lines as f32;
        let fit = shown_lines(lines, line, max_height);
        let height = line * fit as f32;
        layout.SetMaxHeight(height + 0.5)?;
        if fit < lines {
            gfx.ellipsis(&layout)?;
        }
        Ok((layout, height))
    }
}

/// How many of `lines` lines `line` pixels tall fit in `max_height` (at least one).
fn shown_lines(lines: u32, line: f32, max_height: f32) -> u32 {
    if line <= 0.0 {
        return lines.max(1);
    }
    lines.min(((max_height + 0.5) / line).floor().max(1.0) as u32).max(1)
}

/// The alert's width in points: the kit's 260 for a short text, wider (up to 520, and the screen) for a long one
/// that would otherwise make a tall narrow column. `natural` is the text's width on one line, in points.
fn alert_width(natural: f32, screen: f32) -> f32 {
    const TEXT: f32 = WIDTH - 44.0;
    const LINES: f32 = 6.0;
    if natural <= TEXT * LINES {
        return WIDTH;
    }
    (natural / LINES + 44.0).clamp(WIDTH, 520.0).min((screen - 80.0).max(WIDTH))
}

impl Alert {
    pub fn new(gfx: &Gfx, found: Found) -> Result<Self> {
        unsafe {
            // The real dialog is moved far off screen while ours stands in for it. (Hiding it is not enough:
            // a hidden dialog may ignore the click that answers it.) If it cannot be moved - a program running
            // as administrator does not take orders from Macify (UIPI), and would not take our answer either -
            // ours is not shown at all: two dialogs, one of them deaf, was the worst of both.
            let mut at = RECT::default();
            let monitor = macify_glass::monitors::for_window(found.hwnd).unwrap_or_else(macify_glass::monitors::cursor);
            if !found.hwnd.is_invalid() { GetWindowRect(found.hwnd, &mut at)?; }
            let restore = (at.left, at.top);
            let dpi = monitor.scale();
            // The kit's alert: 260 wide, 20 above and 16 below, 16 at the sides, 14 between the parts;
            // a bold 13 pt title, an 11 pt text, 28 pt pill buttons 6 apart.
            let (title_text, message_text) = if found.title.trim().is_empty() {
                (found.message.clone(), String::new())
            } else {
                (found.title.clone(), found.message.clone())
            };
            let (screen_w, screen_h) = (monitor.width(), monitor.height());
            // a long text widens the alert, and it grows in height up to most of the screen
            let natural = |text: &str, size: f32, weight: i32| -> Result<f32> {
                Ok(if text.is_empty() { 0.0 } else { gfx.layout(text, TEXT_FONT, weight, size * dpi)?.1.X / dpi })
            };
            let width = alert_width(natural(&message_text, 11.0, 400)?.max(natural(&title_text, 13.0, 700)? * 0.85), screen_w as f32 / dpi);
            let inner = width - 32.0;
            let text_w = inner - 12.0;
            let icon = found.app.as_deref().and_then(apps::icon).and_then(|pixels| gfx.bitmap(pixels.width, pixels.height, &pixels.data).ok());
            let buttons_h = if found.buttons.len() <= 2 { BUTTON_H } else { found.buttons.len() as f32 * BUTTON_H + (found.buttons.len() as f32 - 1.0) * 6.0 };
            let room = screen_h as f32 / dpi * 0.85 - 2.0 * MARGIN - (20.0 + if icon.is_some() { 78.0 } else { 0.0 } + 10.0 + 16.0 + buttons_h + 16.0);
            let (title, title_h) = wrapped(gfx, &title_text, 700, 13.0 * dpi, text_w * dpi, (room * 0.3).max(40.0) * dpi)?;
            let title_h = title_h / dpi;
            let (message, message_h) = if message_text.is_empty() {
                (None, 0.0)
            } else {
                let (layout, height) = wrapped(gfx, &message_text, 400, 11.0 * dpi, text_w * dpi, (room - title_h).max(40.0) * dpi)?;
                (Some(layout), height / dpi)
            };

            let mut y = 20.0;
            let icon_top = y;
            if icon.is_some() {
                y += 64.0 + 14.0;
            }
            let title_top = y;
            y += title_h;
            let message_top = y + 10.0;
            if message.is_some() {
                y += 10.0 + message_h;
            }
            y += 2.0 + 14.0;

            // two buttons stand side by side, more are stacked with the default one on top
            let side = found.buttons.len() <= 2;
            let mut order: Vec<usize> = (0..found.buttons.len()).collect();
            if !side {
                order.sort_by_key(|&i| !found.buttons[i].default);
            }
            let mut slots = Vec::new();
            for (n, &index) in order.iter().enumerate() {
                let label = gfx.layout(&found.buttons[index].label, TEXT_FONT, 500, 13.0 * dpi)?;
                let bounds = if side {
                    let each = (inner - 6.0 * (found.buttons.len() as f32 - 1.0)) / found.buttons.len() as f32;
                    [16.0 + n as f32 * (each + 6.0), y, 16.0 + n as f32 * (each + 6.0) + each, y + BUTTON_H]
                } else {
                    [16.0, y + n as f32 * (BUTTON_H + 6.0), 16.0 + inner, y + n as f32 * (BUTTON_H + 6.0) + BUTTON_H]
                };
                slots.push((index, Slot { label, bounds }));
            }
            y += if side { BUTTON_H } else { found.buttons.len() as f32 * BUTTON_H + (found.buttons.len() as f32 - 1.0) * 6.0 };
            let card = (width, y + 16.0);
            // `slots` is indexed like the dialog's buttons from here on
            slots.sort_by_key(|(index, _)| *index);
            let slots: Vec<Slot> = slots.into_iter().map(|(_, slot)| slot).collect();

            let margin = MARGIN * dpi;
            let win_w = ((card.0 * dpi) + 2.0 * margin).ceil() as i32;
            let win_h = ((card.1 * dpi) + 2.0 * margin).ceil() as i32;
            let x = monitor.rect.left + (screen_w - win_w) / 2;
            // a tall alert moves up rather than past the bottom edge
            let top = monitor.rect.top + (((screen_h as f32 * 0.4) - win_h as f32 / 2.0).max(40.0) as i32).min(screen_h - win_h).max(0);
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                macify_winshell::msg::CLASS,
                w!("Tahoe Alert"),
                WS_POPUP,
                x,
                top,
                win_w,
                win_h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Alert);
            let canvas = gfx.canvas(hwnd, win_w as u32, win_h as u32)?;
            let lens = Lens::new(gfx, &canvas)?;
            // our own pixels stay out of the capture the glass is made from
            canvas.set_presentation(gfx, 0.94, Vector2::new(0.0, 0.0), Vector2::new(win_w as f32 / 2.0, win_h as f32 / 2.0), 0.0)?;
            // Only park the original after every fallible drawing operation has succeeded.
            if !found.hwnd.is_invalid() && !hide_off_screen(found.hwnd) {
                let _ = SetWindowPos(found.hwnd, None, restore.0, restore.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                let _ = DestroyWindow(hwnd);
                return Err(windows::core::Error::new(windows::Win32::Foundation::E_ACCESSDENIED, "the dialog cannot be moved (another integrity level?); left as it is"));
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            crate::sound::play(crate::sound::Sound::Pop);
            let focus = found.buttons.iter().position(|button| button.default).unwrap_or(0);
            Ok(Self {
                hwnd,
                area: RECT { left: x, top, right: x + win_w, bottom: top + win_h },
                source: found.hwnd,
                found,
                canvas,
                lens,
                icon,
                title,
                message,
                slots,
                dpi,
                card,
                icon_top,
                title_top,
                message_top,
                hot: None,
                pressed: None,
                focus,
                tracking: false,
                t: 0.0,
                leaving: None,
                answered: false,
                stale: true,
                drawn_at: std::time::Instant::now(),
                drag: None,
                probe: false,
                probe_ready: false,
                chosen: None,
                restore,
            })
        }
    }

    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    pub fn frame(&mut self, dirty: &[RECT], own: &[RECT]) {
        let (foreign, echo) = sift(dirty, own, self.area);
        self.stale |= live_change(foreign, echo, self.drawn_at);
        if echo && !self.probe && self.leaving.is_none() {
            self.probe = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None) } != 0;
        }
    }

    pub fn finished(&self) -> bool {
        self.leaving.is_some_and(|t| t >= 0.16)
    }

    pub fn is_leaving(&self) -> bool {
        self.leaving.is_some()
    }

    /// The real dialog went away on its own (the program closed it): close this one too.
    pub fn source_gone(&mut self) {
        self.answered = true;
        self.leave();
    }

    fn leave(&mut self) {
        if self.leaving.is_none() {
            self.leaving = Some(0.0);
            unsafe {
                if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    /// Press button `index`: the real dialog gets the click and closes as usual.
    fn press(&mut self, index: usize) {
        if let Some(button) = self.found.buttons.get(index)
            && !button.hwnd.is_invalid() {
                unsafe {
                    // What a press of that button sends its dialog: WM_COMMAND with the button's id and
                    // BN_CLICKED. (BM_CLICK, used before, is ignored by a dialog that is not the active window -
                    // and the real one, parked off screen, never is: the program got no answer at all.)
                    let command = WPARAM(((BN_CLICKED as usize) << 16) | (button.id as u16 as usize));
                    let sent = PostMessageW(Some(self.found.hwnd), WM_COMMAND, command, LPARAM(button.hwnd.0 as isize));
                    if sent.is_err() {
                        // the program does not take it: give its own dialog back, where the user can answer it
                        let _ = SetWindowPos(self.source, None, self.restore.0, self.restore.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        let _ = SetForegroundWindow(self.source);
                    }
                }
            }
        self.chosen = Some(index);
        self.answered = true;
        self.leave();
    }

    /// An alert Macify raises itself (a question of its own, not a stand-in for a program's dialog).
    pub fn is_custom(&self) -> bool {
        self.found.hwnd.is_invalid()
    }

    /// Which button was pressed, once (for alerts Macify raised itself).
    pub fn take_choice(&mut self) -> Option<usize> {
        self.chosen.take()
    }

    /// Escape: the dialog's Cancel (or No) button, else the last one.
    fn cancel(&mut self) {
        let index = [2, 7, 3].iter().find_map(|id| self.found.buttons.iter().position(|b| b.id == *id)).unwrap_or(self.found.buttons.len() - 1);
        self.press(index);
    }

    pub fn tick(&mut self, gfx: &Gfx, capture: &Capture, dt: f32) -> Result<bool> {
        // Some programs put their dialog back in the middle (or re-show it): a second, real dialog then stood next
        // to ours. Keep it off screen for as long as ours is up.
        if !self.answered && self.leaving.is_none() && !self.source.is_invalid() {
            let mut at = RECT::default();
            if unsafe { GetWindowRect(self.source, &mut at) }.is_ok() && at.left > OFF_SCREEN / 2 && !hide_off_screen(self.source) {
                // it will not go: let the user answer the real one and drop ours
                self.answered = true;
                self.leave();
            }
        }
        if self.probe_ready && self.leaving.is_none() {
            self.probe_ready = false;
            let margin = (MARGIN * self.dpi) as i32;
            let focus = RECT { left: margin, top: margin, right: margin + (self.card.0 * self.dpi) as i32, bottom: margin + (self.card.1 * self.dpi) as i32 };
            match self.lens.changed(gfx, capture, self.area, focus)? {
                Some(changed) => {
                    self.probe = false;
                    self.stale |= changed;
                }
                None => self.probe = unsafe { SetTimer(Some(self.hwnd), BACKDROP_TIMER, 16, None) } != 0,
            }
        }
        let dt = dt.clamp(0.0, 0.1);
        let (scale, opacity) = match &mut self.leaving {
            Some(t) => {
                *t += dt;
                let k = (*t / 0.16).clamp(0.0, 1.0);
                (1.0 - 0.04 * k, 1.0 - k)
            }
            None => {
                self.t += dt;
                let k = (self.t / 0.30).clamp(0.0, 1.0);
                (0.94 + 0.06 * motion::out_back(k), (self.t / 0.14).clamp(0.0, 1.0))
            }
        };
        let centre = Vector2::new((self.area.right - self.area.left) as f32 / 2.0, (self.area.bottom - self.area.top) as f32 / 2.0);
        self.canvas.set_presentation(gfx, scale, Vector2::new(0.0, 0.0), centre, opacity)?;
        if self.stale && !self.finished() {
            self.stale = false;
            self.draw(gfx, capture)?;
        }
        Ok(self.leaving.is_some() || self.t < 0.32)
    }

    fn draw(&mut self, gfx: &Gfx, capture: &Capture) -> Result<()> {
        let look = look::current();
        let (dpi, margin) = (self.dpi, MARGIN * self.dpi);
        let size = [self.canvas.width as f32, self.canvas.height as f32];
        let (card_w, card_h) = (self.card.0 * dpi, self.card.1 * dpi);
        let scene = Scene::new(size, dpi, look).with(
            Shape::rounded([size[0] / 2.0, size[1] / 2.0], [card_w / 2.0, card_h / 2.0], 34.0 * dpi).frost(0.8).adapt(0.0),
        );
        self.lens.draw(gfx, capture, &self.canvas, self.area, &scene)?;
        self.drawn_at = std::time::Instant::now();
        let tone = if look.dark { 1.0 } else { 0.0 };
        // the design files: #0091FF / #FF4747 dark, #0088FF / #FF383C light
        let accent = if look.dark { color(0.0, 0.569, 1.0, 1.0) } else { color(0.0, 0.533, 1.0, 1.0) };
        let red = if look.dark { color(1.0, 0.278, 0.278, 1.0) } else { color(1.0, 0.22, 0.235, 1.0) };
        self.canvas.paint(gfx, |dc| unsafe {
            let at = |x: f32, y: f32| Vector2::new(margin + x * dpi, margin + y * dpi);
            let shape = |b: [f32; 4], r: f32| D2D1_ROUNDED_RECT {
                rect: rect(margin + b[0] * dpi, margin + b[1] * dpi, margin + b[2] * dpi, margin + b[3] * dpi),
                radiusX: r * dpi,
                radiusY: r * dpi,
            };
            // The design files' alert body: #1A1A1A (luminosity 70 % + 90 %, then lighten) dark, white at 70 %
            // (lighten) with #BFBFBF at 10 % (darken) light; it keeps the text readable on any backdrop.
            let tint = if look.dark { color(0.102, 0.102, 0.102, 0.72) } else { color(1.0, 1.0, 1.0, 0.7) };
            dc.FillRoundedRectangle(&shape([0.5, 0.5, self.card.0 - 0.5, self.card.1 - 0.5], 33.5), gfx.ink(tint));
            if let Some(icon) = &self.icon {
                let top_left = at(16.0 + 6.0, self.icon_top);
                dc.DrawBitmap(icon, Some(&rect(top_left.X, top_left.Y, top_left.X + 64.0 * dpi, top_left.Y + 64.0 * dpi)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            // title and text: white / black at 85 %
            dc.DrawTextLayout(at(22.0, self.title_top), &self.title, gfx.ink(color(tone, tone, tone, 0.85)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            if let Some(message) = &self.message {
                dc.DrawTextLayout(at(22.0, self.message_top), message, gfx.ink(color(tone, tone, tone, 0.85)), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            for (index, slot) in self.slots.iter().enumerate() {
                let default = self.found.buttons[index].default;
                let danger = !default && destructive(&self.found.buttons[index].label);
                let state = if self.pressed == Some(index) && self.hot == Some(index) { 2 } else if self.hot == Some(index) { 1 } else { 0 };
                let body = shape(slot.bounds, 14.0);
                if default {
                    let shade = [1.0, 1.08, 0.88][state];
                    dc.FillRoundedRectangle(&body, gfx.ink(color(accent.r * shade, accent.g * shade, accent.b * shade, 1.0)));
                } else if danger {
                    // red at 23 % behind red text
                    dc.FillRoundedRectangle(&body, gfx.ink(color(red.r, red.g, red.b, [0.23, 0.30, 0.38][state])));
                } else {
                    // #141414 plus-lighter (white 8 %) dark, #E6E6E6 (black 10 %) light
                    let base = if look.dark { 0.08 } else { 0.10 };
                    dc.FillRoundedRectangle(&body, gfx.ink(color(tone, tone, tone, base + [0.0, 0.05, 0.12][state])));
                }
                if self.focus == index && self.hot.is_none() && self.pressed.is_none() && !default {
                    dc.DrawRoundedRectangle(&body, gfx.ink(color(accent.r, accent.g, accent.b, 0.7)), 1.5 * dpi, None);
                }
                let ink = if default { color(1.0, 1.0, 1.0, 1.0) } else if danger { red } else { color(tone, tone, tone, 0.85) };
                let (layout, extent) = &slot.label;
                let middle = at((slot.bounds[0] + slot.bounds[2]) / 2.0, (slot.bounds[1] + slot.bounds[3]) / 2.0);
                dc.DrawTextLayout(Vector2::new(middle.X - extent.X / 2.0, middle.Y - extent.Y / 2.0), layout, gfx.ink(ink), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            Ok(())
        })?;
        self.canvas.present(0)
    }

    fn button_at(&self, lparam: LPARAM) -> Option<usize> {
        let x = ((lparam.0 & 0xFFFF) as i16 as f32) / self.dpi - MARGIN;
        let y = ((lparam.0 >> 16 & 0xFFFF) as i16 as f32) / self.dpi - MARGIN;
        self.slots.iter().position(|slot| x >= slot.bounds[0] && x < slot.bounds[2] && y >= slot.bounds[1] && y < slot.bounds[3])
    }

    /// Mouse and keys: the buttons light up under the pointer, Enter presses the default one, Escape cancels.
    pub fn message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Reply {
        if self.leaving.is_some() {
            return match msg {
                WM_NCHITTEST => Reply::Done(HTTRANSPARENT as isize),
                _ => Reply::Pass,
            };
        }
        match msg {
            WM_NCHITTEST => {
                let x = (lparam.0 & 0xFFFF) as i16 as i32 - self.area.left;
                let y = (lparam.0 >> 16 & 0xFFFF) as i16 as i32 - self.area.top;
                let (m, w, h) = ((MARGIN * self.dpi) as i32, (self.card.0 * self.dpi) as i32, (self.card.1 * self.dpi) as i32);
                Reply::Done(if x >= m && x < m + w && y >= m && y < m + h { HTCLIENT as isize } else { HTTRANSPARENT as isize })
            }
            WM_TIMER if wparam.0 == BACKDROP_TIMER => {
                let _ = unsafe { KillTimer(Some(self.hwnd), BACKDROP_TIMER) };
                self.probe_ready = true;
                Reply::Done(0)
            }
            WM_MOUSEMOVE if self.drag.is_some() => {
                // the alert follows the pointer; the glass is redrawn over what is under it now
                if let Some((dx, dy)) = self.drag {
                    let mut at = POINT::default();
                    if unsafe { GetCursorPos(&mut at) }.is_ok() {
                        let (x, y) = (at.x - dx, at.y - dy);
                        let (w, h) = (self.area.right - self.area.left, self.area.bottom - self.area.top);
                        unsafe {
                            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                        self.area = RECT { left: x, top: y, right: x + w, bottom: y + h };
                        self.stale = true;
                    }
                }
                Reply::Done(0)
            }
            WM_MOUSEMOVE => {
                if !self.tracking {
                    self.tracking = true;
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                let hot = self.button_at(lparam);
                self.stale |= hot != self.hot;
                self.hot = hot;
                Reply::Done(0)
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.stale |= self.hot.is_some();
                self.hot = None;
                Reply::Done(0)
            }
            WM_LBUTTONDOWN => {
                self.pressed = self.button_at(lparam);
                self.stale = true;
                if self.pressed.is_none() {
                    // anywhere else on the card: take hold of it and move it
                    let mut at = POINT::default();
                    if unsafe { GetCursorPos(&mut at) }.is_ok() {
                        self.drag = Some((at.x - self.area.left, at.y - self.area.top));
                    }
                }
                unsafe { SetCapture(self.hwnd) };
                Reply::Done(0)
            }
            WM_LBUTTONUP if self.drag.is_some() => {
                self.drag = None;
                unsafe {
                    if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                let pressed = self.pressed.take();
                self.stale = true;
                unsafe {
                    if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == self.hwnd {
                        let _ = ReleaseCapture();
                    }
                }
                if let Some(index) = pressed.filter(|&index| self.button_at(lparam) == Some(index)) {
                    self.press(index);
                }
                Reply::Done(0)
            }
            WM_KEYDOWN => {
                let count = self.found.buttons.len();
                match windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(wparam.0 as u16) {
                    VK_RETURN => self.press(self.focus.min(count - 1)),
                    VK_ESCAPE => self.cancel(),
                    VK_TAB | VK_RIGHT | VK_DOWN => {
                        let back = matches!(windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(wparam.0 as u16), VK_TAB) && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                        self.focus = if back { (self.focus + count - 1) % count } else { (self.focus + 1) % count };
                        self.hot = None;
                        self.stale = true;
                    }
                    VK_LEFT | VK_UP => {
                        self.focus = (self.focus + count - 1) % count;
                        self.hot = None;
                        self.stale = true;
                    }
                    _ => {}
                }
                Reply::Done(0)
            }
            WM_CLOSE => {
                self.cancel();
                Reply::Done(0)
            }
            _ => Reply::Pass,
        }
    }
}

impl Drop for Alert {
    fn drop(&mut self) {
        unsafe {
            // never leave a program's dialog hidden for good
            if !self.answered && IsWindow(Some(self.source)).as_bool() {
                let _ = SetWindowPos(self.source, None, self.restore.0, self.restore.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WIDTH, alert_width, destructive, shown_lines};

    #[test]
    fn a_long_text_widens_the_alert_within_the_screen() {
        assert_eq!(alert_width(150.0, 1920.0), WIDTH, "a short text: the kit's width");
        assert_eq!(alert_width(216.0 * 6.0, 1920.0), WIDTH, "six lines still fit the kit's width");
        let wide = alert_width(3000.0, 1920.0);
        assert!(wide > WIDTH && wide <= 520.0, "{wide}");
        assert_eq!(alert_width(100_000.0, 1920.0), 520.0, "never wider than 520 pt");
        assert_eq!(alert_width(100_000.0, 400.0), 320.0, "kept 40 pt from the sides of a small screen");
        assert_eq!(alert_width(100_000.0, 300.0), WIDTH, "a tiny screen keeps the kit's width");
    }

    #[test]
    fn a_text_taller_than_the_room_shows_the_lines_that_fit() {
        assert_eq!(shown_lines(3, 14.0, 500.0), 3, "all of a short text");
        assert_eq!(shown_lines(80, 14.0, 140.0), 10, "a long one is cut to the room");
        assert_eq!(shown_lines(5, 14.0, 3.0), 1, "at least one line");
        assert_eq!(shown_lines(4, 0.0, 100.0), 4);
    }

    #[test]
    fn buttons_that_throw_work_away_are_destructive() {
        for label in ["Delete", "Don't Save", "Don\u{2019}t Save", "&Delete", "Move to Trash", "Удалить", "Не сохранять", "Видалити"] {
            assert!(destructive(label), "{label}");
        }
        for label in ["Save", "Cancel", "OK", "Deleted items", "Retry", "Сохранить"] {
            assert!(!destructive(label), "{label}");
        }
    }
}

#[cfg(test)]
mod answer_tests {
    use super::{OFF_SCREEN, hide_off_screen};
    use windows::{
        Win32::{Foundation::{HWND, LPARAM, WPARAM}, UI::WindowsAndMessaging::*},
        core::w,
    };

    /// Opens a real message box (it flashes for a moment), parks it off screen like the alert does and answers it
    /// with the WM_COMMAND the alert sends. `cargo test -p macify-notify -- --ignored answer`
    #[test]
    #[ignore = "opens a real message box on the desktop"]
    fn a_parked_message_box_takes_the_answer() {
        let shown = std::thread::spawn(|| unsafe { MessageBoxW(None, w!("Macify test: this closes by itself."), w!("Macify answer test"), MB_YESNOCANCEL) });
        let dialog = (0..100)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                unsafe { FindWindowW(w!("#32770"), w!("Macify answer test")) }.ok().filter(|hwnd| !hwnd.is_invalid())
            })
            .expect("the message box opened");
        assert!(hide_off_screen(dialog), "parked off screen");
        let mut at = windows::Win32::Foundation::RECT::default();
        unsafe { GetWindowRect(dialog, &mut at).unwrap() };
        assert!(at.left <= OFF_SCREEN / 2);
        let no = unsafe { GetDlgItem(Some(dialog), IDNO.0) }.unwrap_or(HWND::default());
        let command = WPARAM(((BN_CLICKED as usize) << 16) | (IDNO.0 as u16 as usize));
        unsafe { PostMessageW(Some(dialog), WM_COMMAND, command, LPARAM(no.0 as isize)).unwrap() };
        assert_eq!(shown.join().unwrap(), IDNO, "the program got the button that was pressed");
    }
}