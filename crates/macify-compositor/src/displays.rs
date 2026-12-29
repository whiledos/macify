//! One bar per display and one Dock that can be summoned at the bottom edge.
use super::*;

pub(super) struct Display {
    pub monitor: Monitor,
    pub bar: Bar,
    pub covered: bool,
    pub placed: bool,
}

#[derive(Default)]
pub(super) struct DockEdge {
    since: Option<(RECT, u64)>,
}

impl DockEdge {
    fn update(&mut self, target: Option<RECT>, now_ms: u64) -> bool {
        let Some(target) = target else {
            self.since = None;
            return false;
        };
        if let Some((screen, since)) = self.since && screen == target {
            return now_ms.saturating_sub(since) >= 350;
        }
        self.since = Some((target, now_ms));
        false
    }
}

fn summon(screen: RECT, dock: RECT, point: POINT, covered: bool) -> bool {
    // Leave the corners to Hot Corners. Passing across a horizontal seam is
    // harmless since a move needs a continuous dwell on the same display.
    !covered && screen != dock && point.y == screen.bottom - 1
        && (screen.left + 6..screen.right - 6).contains(&point.x)
}

pub(super) fn covers(frame: RECT, screen: RECT) -> bool {
    frame.left <= screen.left && frame.top <= screen.top
        && frame.right >= screen.right && frame.bottom >= screen.bottom
}

/// Whether a window over its whole screen is a fullscreen program rather than a window: it has no title bar, and
/// it is not a maximized window that keeps its resize frame. Codex comes back from the tray as such a window,
/// reaching over the whole screen; a program going fullscreen drops the frame.
pub(super) fn fullscreen_style(style: u32) -> bool {
    style & WS_CAPTION.0 != WS_CAPTION.0 && !maximized_window(style)
}

/// The same for a live window. Minecraft's borderless mode (SDL) keeps the title bar in its style and only draws
/// over it, so a window whose content fills its whole frame counts as one without a title bar.
pub(super) fn fullscreen_window(window: HWND, frame: RECT) -> bool {
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    let mut client = RECT::default();
    fullscreen_style(style)
        || unsafe { GetClientRect(window, &mut client) }.is_ok() && frameless(style, frame, client)
}

fn frameless(style: u32, frame: RECT, client: RECT) -> bool {
    !maximized_window(style) && client.right == frame.right - frame.left && client.bottom == frame.bottom - frame.top
}

fn maximized_window(style: u32) -> bool {
    style & WS_MAXIMIZE.0 != 0 && style & WS_THICKFRAME.0 != 0
}

/// A borderless video can stay up while the user works on a different display.
/// Check the first application on this display, in front-to-back order.
fn fullscreen_on(screen: RECT, front: HWND, wins: &[Win]) -> bool {
    for window in std::iter::once(front).chain(wins.iter().map(|win| win.hwnd).filter(|&w| w != front)) {
        unsafe {
            let mut frame = RECT::default();
            if window.is_invalid() || !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool()
                || GetWindowRect(window, &mut frame).is_err()
                || frame.left >= screen.right || frame.right <= screen.left
                || frame.top >= screen.bottom || frame.bottom <= screen.top
            {
                continue;
            }
            // A maximized window's invisible resize border overlaps the next display.
            if !covers(frame, screen) && monitors::for_window(window).is_none_or(|m| m.rect != screen) {
                continue;
            }
            if matches!(shell::class(window).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
                continue;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if apps::is_macify_process(pid) && !wins.iter().any(|win| win.hwnd == window) {
                continue;
            }
            return covers(frame, screen) && fullscreen_window(window, frame);
        }
    }
    false
}

impl App {
    pub(super) fn dock_covered(&self) -> bool {
        self.displays.iter().any(|d| d.covered && d.monitor.rect == self.dock.screen())
    }

    pub(super) fn pointer_tick(&mut self) -> Result<()> {
        if self.corner_timer == 0 { return Ok(()); }
        let mut at = POINT::default();
        let display = if unsafe { GetCursorPos(&mut at) }.is_ok() {
            self.displays.iter().find(|d| d.monitor.contains(at))
        } else { None };
        let screen = display.filter(|d| !d.covered).map(|d| d.monitor);
        let target = display.filter(|d| {
            summon(d.monitor.rect, self.dock.screen(), at, d.covered)
                && !self.dock.dragging() && !self.genie.flying()
                && self.tile_window.is_none() && self.missions.is_empty()
                && self.control.is_none() && self.popup.is_none() && self.hud.is_none()
        }).map(|d| d.monitor);
        if self.dock_edge.update(target.map(|m| m.rect), self.clock.elapsed().as_millis() as u64)
            && let Some(monitor) = target
        {
            self.picker = None;
            self.dock.hold(false);
            self.dock.move_to(&self.gfx, monitor)?;
            self.dock.show(true);
            self.dock.poll_autohide();
        }
        if let Some(monitor) = screen {
            self.corners_tick(at, monitor);
        } else {
            self.corners = HotCorners::new(6, 200);
        }
        Ok(())
    }

    pub(super) fn update_screens(&mut self, reset_capture: bool) -> Result<()> {
        let front = unsafe { GetForegroundWindow() };
        let active = monitors::active();
        let single = self.displays.len() == 1;
        // the shell calls a window over the whole screen busy too, an ordinary maximized one included
        let maximized_in_front = maximized_window(unsafe { GetWindowLongW(front, GWL_STYLE) } as u32);
        let mut changed = reset_capture;
        let mut in_front = false;
        let menu_open = self.popup.is_some() || self.control.is_some();
        for (index, d) in self.displays.iter_mut().enumerate() {
            let m = d.monitor;
            let focused = if menu_open { index == self.menu_display } else { m.handle == active.handle };
            d.bar.set_active(&self.gfx, focused)?;
            // ABN_FULLSCREENAPP and the shell notification state are global. In an
            // extended desktop only the actual window bounds identify the display.
            if !capture_mode::is_active() && self.missions.is_empty() {
                let covered = fullscreen_on(m.rect, front, &self.wins)
                    || (single && !maximized_in_front && !own_window_in_front() && busy());
                if covered != d.covered {
                    changed = true;
                    d.covered = covered;
                    shell::pause_keeping_on(m.rect, covered);
                    d.bar.show(!covered);
                }
                if !covered && !unsafe { IsWindowVisible(d.bar.hwnd) }.as_bool() {
                    d.bar.show(true);
                }
            }
            in_front |= d.covered && m.handle == active.handle;
        }
        announce_fullscreen(in_front && !own_window_in_front());
        if changed {
            self.banners.retain(|b| self.displays.iter().any(|d| d.monitor.rect == b.screen && !d.covered));
            if self.volume_hud.as_ref().is_some_and(|hud| self.displays.iter().any(|d| d.covered && d.monitor.contains(POINT {
                x: (hud.area.left + hud.area.right) / 2, y: (hud.area.top + hud.area.bottom) / 2,
            }))) {
                self.volume_hud = None;
            }
            self.sync_backing_timer();
            if self.displays[self.menu_display].covered {
                self.close(false)?;
                self.popup = None;
                self.control = None;
            }
            if self.dock_covered() {
                self.dock.show(false);
                self.picker = None;
                self.dock.hold(false);
            }
            let visible: Vec<_> = self.displays.iter().filter(|d| !d.covered).map(|d| d.monitor).collect();
            if visible.is_empty() {
                self.capture = None;
                self.hud = None;
                self.tile_preview = None;
                for backing in &mut self.backings { backing.show(false); }
                return Ok(());
            }
            let notify = self.displays[0].bar.hwnd;
            if reset_capture { self.capture = None; }
            match &mut self.capture {
                Some(capture) => capture.sync(&self.gfx, &visible, notify, WM_FRAME)?,
                None => self.capture = Some(Capture::desktop(&self.gfx, &visible, notify, WM_FRAME)?),
            }
            self.restyle();
            // a display is free: show the banners that waited for a fullscreen program to go
            self.take_notes();
        }
        if !self.dock_covered() && self.dock.is_hidden() {
            self.dock.show(true);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MAIN: RECT = RECT { left: 0, top: 0, right: 3440, bottom: 1440 };
    const LEFT: RECT = RECT { left: -1920, top: -320, right: 0, bottom: 760 };

    #[test]
    fn dock_waits_at_the_other_displays_bottom_and_resets_on_exit() {
        let point = POINT { x: -950, y: 759 };
        assert!(summon(LEFT, MAIN, point, false));
        assert!(!summon(LEFT, MAIN, point, true));
        assert!(!summon(LEFT, LEFT, point, false));
        assert!(!summon(LEFT, MAIN, POINT { x: -1, ..point }, false));
        assert!(!summon(LEFT, MAIN, POINT { y: 758, ..point }, false));
        let mut edge = DockEdge::default();
        assert!(!edge.update(Some(LEFT), 0));
        assert!(!edge.update(None, 300));
        assert!(!edge.update(Some(LEFT), 380));
        assert!(!edge.update(Some(LEFT), 500));
        assert!(edge.update(Some(LEFT), 730));
        assert!(!edge.update(Some(MAIN), 900));
    }

    #[test]
    fn a_maximized_window_without_a_title_bar_is_not_fullscreen() {
        // Codex reopened from the tray, over the whole screen
        assert!(!fullscreen_style(0x1507_0000));
        // a browser or a game gone fullscreen: no title bar, no resize frame
        assert!(fullscreen_style(0x9600_0000));
        assert!(fullscreen_style(0x1500_0000));
        // borderless with a resize frame but not maximized is still taken for fullscreen
        assert!(fullscreen_style(0x1407_0000));
        // an ordinary framed window never is
        assert!(!fullscreen_style(0x15CF_0000));
    }

    #[test]
    fn a_borderless_game_that_keeps_the_title_bar_style_is_fullscreen() {
        // Minecraft 26.3, borderless: one pixel wider than the screen, the content over the whole window
        let frame = RECT { right: 3441, ..MAIN };
        assert!(!fullscreen_style(0x96CF_0000));
        assert!(frameless(0x96CF_0000, frame, frame) && covers(frame, MAIN));
        // the same window with its title bar back
        let framed = RECT { left: -8, top: 37, right: 3448, bottom: 1358 };
        assert!(!frameless(0x16CF_0000, framed, RECT { left: 0, top: 0, right: 3440, bottom: 1282 }));
        // a maximized window that draws its own title bar stays a window
        assert!(!frameless(0x17CF_0000, MAIN, MAIN));
    }

    #[test]
    fn fullscreen_is_local_unless_the_window_spans_both() {
        assert!(covers(LEFT, LEFT));
        assert!(!covers(LEFT, MAIN));
        assert!(!covers(RECT { top: -280, ..LEFT }, LEFT));
        let spanning = RECT { left: LEFT.left, top: LEFT.top, ..MAIN };
        assert!(covers(spanning, LEFT) && covers(spanning, MAIN));
    }
}
