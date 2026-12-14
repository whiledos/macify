//! Mission Control: every window of the screen (or of one app: App Exposé) as a live thumbnail in
//! a grid. A plain full-screen window painted with GDI, with one DWM thumbnail per window - DWM
//! draws the live pictures itself, so there is no capture and no copy. Click a thumbnail to bring
//! that window forward; Esc, a right click or a click on the background closes it.

use macify_winshell::shell::Reply;
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY,
                DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
                DwmUpdateThumbnailProperties,
            },
            Gdi::{
                BeginPaint, CreateFontW, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DeleteObject,
                DrawTextW, EndPaint, FillRect, FrameRect, HGDIOBJ, InvalidateRect, PAINTSTRUCT, SelectObject, SetBkMode,
                SetTextColor, TRANSPARENT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, Result, w},
};

use crate::{geometry::Rect, layout};

pub struct MissionWindow {
    pub window: isize,
    pub title: String,
}

struct Tile {
    window: isize,
    title: String,
    thumbnail: isize,
    rect: Rect,
}

/// What the user did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Bring this window forward.
    Pick(isize),
    Close,
}

pub struct Mission {
    pub hwnd: HWND,
    tiles: Vec<Tile>,
    hover: Option<usize>,
    outcome: Option<Outcome>,
    dpi: f32,
    size: (i32, i32),
}

impl Mission {
    pub fn on_monitor(windows: Vec<MissionWindow>, monitor: macify_glass::monitors::Monitor) -> Result<Self> {
        unsafe {
            let dpi = monitor.scale();
            let (width, height) = (monitor.width(), monitor.height());
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                macify_winshell::msg::CLASS,
                w!("Tahoe Mission Control"),
                WS_POPUP,
                monitor.rect.left,
                monitor.rect.top,
                width,
                height,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            macify_core::zorder::set_layer(hwnd, macify_core::zorder::Layer::Switcher);
            let mut tiles = Vec::new();
            let mut sizes = Vec::new();
            for window in windows {
                let Ok(thumbnail) = DwmRegisterThumbnail(hwnd, HWND(window.window as _)) else { continue };
                match DwmQueryThumbnailSourceSize(thumbnail) {
                    Ok(size) if size.cx > 0 && size.cy > 0 => {
                        sizes.push((size.cx, size.cy));
                        tiles.push(Tile { window: window.window, title: window.title, thumbnail, rect: Rect::new(0, 0, 0, 0) });
                    }
                    _ => {
                        let _ = DwmUnregisterThumbnail(thumbnail);
                    }
                }
            }
            // Room for the bar above, the dock below and a label under every thumbnail.
            let area = Rect::new((40.0 * dpi) as i32, (56.0 * dpi) as i32, width - (40.0 * dpi) as i32, height - (130.0 * dpi) as i32);
            for (tile, rect) in tiles.iter_mut().zip(layout::grid(&sizes, area, (34.0 * dpi) as i32)) {
                tile.rect = rect;
                DwmUpdateThumbnailProperties(
                    tile.thumbnail,
                    &DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination: RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom },
                        opacity: 255,
                        fVisible: true.into(),
                        fSourceClientAreaOnly: true.into(),
                        ..Default::default()
                    },
                )?;
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
            // Esc needs the keyboard; if Windows refuses the focus, the mouse still closes it.
            let _ = SetForegroundWindow(hwnd);
            Ok(Self { hwnd, tiles, hover: None, outcome: None, dpi, size: (width, height) })
        }
    }

    pub fn count(&self) -> usize {
        self.tiles.len()
    }

    pub fn take_outcome(&mut self) -> Option<Outcome> {
        self.outcome.take()
    }

    fn tile_at(&self, x: i32, y: i32) -> Option<usize> {
        let pad = (6.0 * self.dpi) as i32;
        self.tiles.iter().position(|tile| tile.rect.inset(-pad).contains(x, y))
    }

    fn paint(&self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let background = CreateSolidBrush(COLORREF(0x0018_1614));
            let full = RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 };
            FillRect(hdc, &full, background);
            let accent = CreateSolidBrush(COLORREF(0x00B9_9D7F));
            let font = CreateFontW(
                -((14.0 * self.dpi) as i32), 0, 0, 0, 500, 0, 0, 0, Default::default(), Default::default(), Default::default(),
                Default::default(), Default::default(), &HSTRING::from("Segoe UI Variable Text"),
            );
            let previous = SelectObject(hdc, HGDIOBJ(font.0));
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00F0_F0F0));
            for (index, tile) in self.tiles.iter().enumerate() {
                if self.hover == Some(index) {
                    for grow in [3, 4, 5] {
                        let g = (grow as f32 * self.dpi) as i32;
                        FrameRect(hdc, &RECT { left: tile.rect.left - g, top: tile.rect.top - g, right: tile.rect.right + g, bottom: tile.rect.bottom + g }, accent);
                    }
                }
                let mut text: Vec<u16> = tile.title.encode_utf16().collect();
                let mut at = RECT {
                    left: tile.rect.left,
                    top: tile.rect.bottom + (10.0 * self.dpi) as i32,
                    right: tile.rect.right,
                    bottom: tile.rect.bottom + (34.0 * self.dpi) as i32,
                };
                DrawTextW(hdc, &mut text, &mut at, DT_CENTER | DT_END_ELLIPSIS | DT_SINGLELINE | DT_NOPREFIX);
            }
            SelectObject(hdc, previous);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteObject(HGDIOBJ(background.0));
            let _ = DeleteObject(HGDIOBJ(accent.0));
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    pub fn message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Reply {
        let (x, y) = ((lparam.0 & 0xFFFF) as i16 as i32, (lparam.0 >> 16 & 0xFFFF) as i16 as i32);
        match msg {
            WM_PAINT => {
                self.paint();
                Reply::Done(0)
            }
            WM_ERASEBKGND => Reply::Done(1),
            WM_MOUSEMOVE => {
                let over = self.tile_at(x, y);
                if over != self.hover {
                    self.hover = over;
                    unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); }
                }
                Reply::Done(0)
            }
            WM_LBUTTONUP => {
                self.outcome = Some(match self.tile_at(x, y) {
                    Some(index) => Outcome::Pick(self.tiles[index].window),
                    None => Outcome::Close,
                });
                Reply::Done(0)
            }
            WM_RBUTTONUP => {
                self.outcome = Some(Outcome::Close);
                Reply::Done(0)
            }
            WM_KEYDOWN if wparam.0 == 0x1B => {
                self.outcome = Some(Outcome::Close);
                Reply::Done(0)
            }
            WM_MOUSEACTIVATE => Reply::Done(MA_ACTIVATE as isize),
            _ => Reply::Pass,
        }
    }
}

impl Drop for Mission {
    fn drop(&mut self) {
        unsafe {
            for tile in &self.tiles {
                let _ = DwmUnregisterThumbnail(tile.thumbnail);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
