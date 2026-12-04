//! The desktop as the glass sees it in Recording Mode, put together from one capture per window.
//!
//! A capture of the monitor leaves Macify out only while Macify's windows are excluded from *every* capture, so a
//! recorder did not see them either. Here nothing is excluded: each other window is captured by itself and drawn in
//! Windows' order into a picture of the monitor, and Macify's own windows are simply not part of it.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::{
            Direct2D::{
                Common::{D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT},
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
                D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                ID2D1Bitmap1, ID2D1DeviceContext,
            },
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, ID3D11Texture2D,
            },
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice1, IDXGISurface,
            },
        },
        System::{
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
            },
        },
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, Interface, Result, factory, w},
};

use crate::gfx::Gfx;

/// How often the order and places of the windows are looked at (a moved window sends no frame).
const LOOK: Duration = Duration::from_millis(16);
/// More windows than this in sight at once are left out, the lowest first.
const MOST: usize = 24;

/// A window to draw: its handle and where its picture lies on the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Placed {
    hwnd: isize,
    area: [i32; 4],
}

struct Source {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    frame: Option<(Direct3D11CaptureFrame, ID2D1Bitmap1)>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.frame = None;
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub(crate) struct Composer {
    winrt: IDirect3DDevice,
    dc: ID2D1DeviceContext,
    texture: ID3D11Texture2D,
    target: ID2D1Bitmap1,
    monitor: RECT,
    /// `None`: Windows refused to capture this window; not asked again while it is there.
    sources: RefCell<HashMap<isize, Option<Source>>>,
    layout: RefCell<Vec<Placed>>,
    stamp: Cell<Option<i64>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    stop: Arc<AtomicBool>,
}

fn intersects(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn contains(outer: [i32; 4], inner: [i32; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

/// From windows listed top to bottom (`true`: hides what is under it), those that can be seen, bottom to top.
fn in_sight(top_down: impl IntoIterator<Item = (Placed, bool)>) -> Vec<Placed> {
    let mut covers: Vec<[i32; 4]> = Vec::new();
    let mut seen = Vec::new();
    for (window, opaque) in top_down {
        if seen.len() == MOST {
            break;
        }
        if covers.iter().any(|&cover| contains(cover, window.area)) {
            continue;
        }
        if opaque {
            covers.push(window.area);
        }
        seen.push(window);
    }
    seen.reverse();
    seen
}

/// Macify's own surfaces (never its document windows, like Finder and Settings).
fn macify(hwnd: HWND) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    let marked = |name| !unsafe { GetPropW(hwnd, name) }.is_invalid();
    marked(w!("MacifyLayer"))
        || marked(w!("MacifyUnder"))
        || macify_winshell::apps::is_macify_process(process) && !marked(w!("Macify.Window"))
}

/// What to draw of one window, if anything: where it is, and whether it hides what is under it.
fn placed(hwnd: HWND, monitor: [i32; 4]) -> Option<(Placed, bool)> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || macify(hwnd) {
            return None;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        // click-through overlays: mostly transparent, and often as large as the screen
        if style.contains(WS_EX_LAYERED) && style.contains(WS_EX_TRANSPARENT) {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        let mut affinity = 0u32;
        // a window that keeps itself out of captures keeps out of the glass too
        if cloaked != 0 || GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != WDA_NONE.0 {
            return None;
        }
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut frame).cast(), size_of::<RECT>() as u32).is_err() {
            GetWindowRect(hwnd, &mut frame).ok()?;
        }
        let area = [frame.left, frame.top, frame.right, frame.bottom];
        if area[2] <= area[0] || area[3] <= area[1] || !intersects(area, monitor) {
            return None;
        }
        let layered = style.contains(WS_EX_LAYERED);
        // A layered window as large as the monitor and above the others is an overlay (NVIDIA's, Steam's, a game
        // bar): see-through on the screen, but its own capture is a solid sheet that hid the whole desktop from the
        // glass. And one faded out altogether shows nothing.
        let wide = (area[2] - area[0]) * 20 >= (monitor[2] - monitor[0]) * 19 && (area[3] - area[1]) * 20 >= (monitor[3] - monitor[1]) * 19;
        if layered && wide && (style.contains(WS_EX_TOPMOST) || style.contains(WS_EX_TOOLWINDOW) || style.contains(WS_EX_NOACTIVATE)) {
            return None;
        }
        if layered {
            let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok() && flags.contains(LWA_ALPHA) && alpha == 0 {
                return None;
            }
        }
        let opaque = !layered && !style.contains(WS_EX_TRANSPARENT);
        Some((Placed { hwnd: hwnd.0 as isize, area }, opaque))
    }
}

fn layout(monitor: [i32; 4]) -> Vec<Placed> {
    struct Walk {
        monitor: [i32; 4],
        found: Vec<(Placed, bool)>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> BOOL {
        let walk = unsafe { &mut *(out.0 as *mut Walk) };
        walk.found.extend(placed(hwnd, walk.monitor));
        true.into()
    }
    let mut walk = Walk { monitor, found: Vec::new() };
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut walk as isize)) };
    in_sight(walk.found)
}

/// Now, in the 100 ns units of a capture frame's `SystemRelativeTime`.
fn now() -> i64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (count as i128 * 10_000_000 / frequency.max(1) as i128) as i64
}

impl Composer {
    /// `wake` is called (from any thread) whenever there may be something new to `poll`.
    pub(crate) fn new(gfx: &Gfx, monitor: RECT, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        unsafe {
            let winrt: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&gfx.device.cast::<IDXGIDevice1>()?)?.cast()?;
            let dc = gfx.dc.GetDevice()?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let mut texture = None;
            gfx.device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: (monitor.right - monitor.left).max(1) as u32,
                    Height: (monitor.bottom - monitor.top).max(1) as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = texture.unwrap();
            let target = dc.CreateBitmapFromDxgiSurface(
                &texture.cast::<IDXGISurface>()?,
                Some(&properties(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)),
            )?;
            let stop = Arc::new(AtomicBool::new(false));
            let (stopped, notify) = (stop.clone(), wake.clone());
            let area = [monitor.left, monitor.top, monitor.right, monitor.bottom];
            std::thread::Builder::new().name("macify-glass-windows".into()).spawn(move || {
                let mut last = Vec::new();
                while !stopped.load(Ordering::Relaxed) {
                    let seen = layout(area);
                    if seen != last {
                        last = seen;
                        notify();
                    }
                    std::thread::sleep(LOOK);
                }
            })?;
            wake();
            Ok(Self {
                winrt,
                dc,
                texture,
                target,
                monitor,
                sources: RefCell::default(),
                layout: RefCell::default(),
                stamp: Cell::new(None),
                wake,
                stop,
            })
        }
    }

    fn open(&self, hwnd: isize) -> Result<Source> {
        unsafe {
            let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                .CreateForWindow(HWND(hwnd as _))?;
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &self.winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )?;
            let wake = self.wake.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                wake();
                Ok(())
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.SetIsBorderRequired(false)?;
            session.StartCapture()?;
            Ok(Source { pool, session, size, frame: None })
        }
    }

    /// Take the new frames of one window. Whether there were any.
    fn take(&self, source: &mut Source) -> Result<bool> {
        let mut latest = None;
        while let Ok(frame) = source.pool.TryGetNextFrame() {
            if let Some(previous) = latest.replace(frame) {
                let _: Result<()> = Direct3D11CaptureFrame::Close(&previous);
            }
        }
        let Some(frame) = latest else { return Ok(false) };
        let size = frame.ContentSize()?;
        if size != source.size && size.Width > 0 && size.Height > 0 {
            source.size = size;
            source.pool.Recreate(&self.winrt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        }
        let surface: IDXGISurface = unsafe {
            frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface::<ID3D11Texture2D>()?.cast()?
        };
        let bitmap = unsafe {
            self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&properties(D2D1_BITMAP_OPTIONS_NONE)))?
        };
        if let Some((previous, _)) = source.frame.replace((frame, bitmap)) {
            let _ = previous.Close();
        }
        Ok(true)
    }

    /// Redraw the picture if a window changed, moved, appeared or left; the changed areas in picture coordinates.
    pub(crate) fn poll(&self) -> Result<Option<Vec<RECT>>> {
        let monitor = [self.monitor.left, self.monitor.top, self.monitor.right, self.monitor.bottom];
        let seen = layout(monitor);
        let local = |area: [i32; 4]| RECT {
            left: area[0] - self.monitor.left,
            top: area[1] - self.monitor.top,
            right: area[2] - self.monitor.left,
            bottom: area[3] - self.monitor.top,
        };
        let mut dirty = Vec::new();
        let mut sources = self.sources.borrow_mut();
        {
            let before = self.layout.borrow();
            if *before != seen {
                // every window that is not where (and under what) it was: its old and new place
                for (index, window) in before.iter().enumerate() {
                    if seen.get(index) != Some(window) {
                        dirty.push(local(window.area));
                    }
                }
                for (index, window) in seen.iter().enumerate() {
                    if before.get(index) != Some(window) {
                        dirty.push(local(window.area));
                    }
                }
            }
        }
        sources.retain(|hwnd, _| seen.iter().any(|window| window.hwnd == *hwnd));
        for window in &seen {
            let source = sources.entry(window.hwnd).or_insert_with(|| self.open(window.hwnd).ok());
            if let Some(source) = source
                && self.take(source).unwrap_or(false)
            {
                dirty.push(local(window.area));
            }
        }
        self.layout.replace(seen);
        if dirty.is_empty() && self.stamp.get().is_some() {
            return Ok(None);
        }
        // nothing to show until a first window has sent its picture
        if sources.values().all(|source| source.as_ref().is_none_or(|source| source.frame.is_none())) && !sources.is_empty() {
            return Ok(None);
        }
        self.draw(&sources)?;
        if self.stamp.get().is_none() {
            dirty = vec![RECT { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX }];
        }
        self.stamp.set(Some(now().max(self.stamp.get().unwrap_or(0) + 1)));
        Ok(Some(dirty))
    }

    fn draw(&self, sources: &HashMap<isize, Option<Source>>) -> Result<()> {
        unsafe {
            self.dc.SetTarget(&self.target);
            self.dc.BeginDraw();
            self.dc.Clear(Some(&D2D1_COLOR_F { r: 0.11, g: 0.12, b: 0.14, a: 1.0 }));
            for window in self.layout.borrow().iter() {
                let Some(Some(Source { frame: Some((_, bitmap)), size, .. })) = sources.get(&window.hwnd) else { continue };
                // the frame's own size: the window may have been resized since this picture of it
                let pixels = bitmap.GetPixelSize();
                let width = (size.Width.max(0) as u32).min(pixels.width) as f32;
                let height = (size.Height.max(0) as u32).min(pixels.height) as f32;
                let left = (window.area[0] - self.monitor.left) as f32;
                let top = (window.area[1] - self.monitor.top) as f32;
                self.dc.DrawBitmap(
                    bitmap,
                    Some(&D2D_RECT_F { left, top, right: left + width, bottom: top + height }),
                    1.0,
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    Some(&D2D_RECT_F { left: 0.0, top: 0.0, right: width, bottom: height }),
                    None,
                );
            }
            let drawn = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            drawn
        }
    }

    /// The picture and its time, once there is one.
    pub(crate) fn frame(&self) -> Option<(ID3D11Texture2D, i64)> {
        self.stamp.get().map(|stamp| (self.texture.clone(), stamp))
    }
}

fn properties(options: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::{Placed, in_sight};

    fn at(hwnd: isize, area: [i32; 4]) -> Placed {
        Placed { hwnd, area }
    }

    #[test]
    fn what_is_wholly_covered_is_left_out_and_the_rest_is_bottom_up() {
        let top = [
            (at(1, [0, 0, 800, 600]), true),
            (at(2, [10, 10, 100, 100]), true),
            (at(3, [700, 0, 900, 600]), true),
            (at(4, [0, 0, 1920, 1080]), true),
        ];
        assert_eq!(in_sight(top).iter().map(|w| w.hwnd).collect::<Vec<_>>(), [4, 3, 1]);
    }

    /// Needs a real desktop session: captures a window this test makes, and the desktop behind everything (only
    /// whether it works is looked at). `cargo test -p macify-glass -- --ignored composes`
    #[test]
    #[ignore]
    fn composes_a_captured_window() {
        use windows::{
            Win32::{
                Foundation::HWND,
                Graphics::Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING},
                UI::WindowsAndMessaging::*,
            },
            core::w,
        };
        let gfx = crate::gfx::Gfx::new().unwrap();
        let screen = windows::Win32::Foundation::RECT { left: 0, top: 0, right: 800, bottom: 600 };
        let composer = super::Composer::new(&gfx, screen, std::sync::Arc::new(|| {})).unwrap();
        unsafe {
            // below every other window, so nothing of the desktop is disturbed
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("macify capture test"),
                WS_POPUP | WINDOW_STYLE(4), // SS_BLACKRECT
                10,
                10,
                200,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(window, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let mut source = composer.open(window.0 as isize).expect("a window can be captured");
            let desktop = FindWindowW(w!("Progman"), None).unwrap();
            assert!(composer.open(desktop.0 as isize).is_ok(), "the desktop (wallpaper) can be captured");
            let started = std::time::Instant::now();
            let mut message = MSG::default();
            let mut got = false;
            // a second of its messages, so that it has painted
            while !got || started.elapsed().as_millis() < 1000 {
                assert!(started.elapsed().as_secs() < 5, "no frame of the window");
                got |= composer.take(&mut source).unwrap();
                let _ = windows::Win32::Graphics::Gdi::UpdateWindow(window);
                while PeekMessageW(&mut message, Some(HWND::default()), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let mut sources = std::collections::HashMap::new();
            sources.insert(window.0 as isize, Some(source));
            composer.layout.replace(vec![Placed { hwnd: window.0 as isize, area: [10, 10, 210, 110] }]);
            composer.draw(&sources).unwrap();
            composer.stamp.set(Some(1));
            let (texture, _) = composer.frame().unwrap();
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            gfx.device.CreateTexture2D(&desc, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            gfx.context.CopyResource(&copy, &texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gfx.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let pixel = |x: usize, y: usize| *(mapped.pData as *const u8).add(y * mapped.RowPitch as usize + x * 4).cast::<[u8; 4]>();
            let (inside, outside) = (pixel(100, 60), pixel(500, 400));
            gfx.context.Unmap(&copy, 0);
            let _ = DestroyWindow(window);
            // SS_BLACKRECT paints with the window frame colour, a dim gray
            assert_eq!(inside, [105, 105, 105, 255], "the window's picture is where the window is");
            assert_ne!(outside, inside, "and the backdrop colour elsewhere");
        }
    }

    /// Needs a real desktop: the whole monitor put together by `poll`, and only whether the backdrop colour shows
    /// through anywhere is looked at. `cargo test -p macify-glass -- --ignored the_desktop_fills`
    #[test]
    #[ignore]
    fn the_desktop_fills_the_picture() {
        use windows::Win32::{
            Foundation::{HWND, POINT},
            Graphics::{
                Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING},
                Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
            },
            UI::WindowsAndMessaging::*,
        };
        let gfx = crate::gfx::Gfx::new().unwrap();
        let primary = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let info = crate::monitors::list().into_iter().find(|m| m.handle == primary).unwrap();
        let composer = super::Composer::new(&gfx, info.rect, std::sync::Arc::new(|| {})).unwrap();
        let started = std::time::Instant::now();
        let mut message = MSG::default();
        let mut polls = 0;
        while started.elapsed().as_millis() < 2000 {
            if composer.poll().unwrap().is_some() {
                polls += 1;
            }
            unsafe {
                while PeekMessageW(&mut message, Some(HWND::default()), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        println!("pictures: {polls}, windows: {}", composer.layout.borrow().len());
        let (texture, _) = composer.frame().expect("a picture");
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            gfx.device.CreateTexture2D(&desc, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            gfx.context.CopyResource(&copy, &texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gfx.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let (mut empty, mut n) = (0, 0);
            let mut rows = Vec::new();
            for y in (0..desc.Height as usize).step_by(40) {
                let mut row_empty = 0;
                for x in (0..desc.Width as usize).step_by(40) {
                    let p = *(mapped.pData as *const u8).add(y * mapped.RowPitch as usize + x * 4).cast::<[u8; 4]>();
                    n += 1;
                    if p == [0x24, 0x1f, 0x1c, 0xff] {
                        empty += 1;
                        row_empty += 1;
                    }
                }
                rows.push(row_empty);
            }
            gfx.context.Unmap(&copy, 0);
            println!("backdrop colour in {empty} of {n} samples; per row: {rows:?}");
            assert_eq!(empty, 0);
        }
    }

    #[test]
    fn a_see_through_window_hides_nothing() {
        let top = [(at(1, [0, 0, 800, 600]), false), (at(2, [10, 10, 100, 100]), true)];
        assert_eq!(in_sight(top).len(), 2);
    }
}
