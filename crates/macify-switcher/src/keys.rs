//! What the keyboard hook does with each key, as a pure state machine. The hook callback must be
//! fast and must never fail, so all decisions live here, where they are tested, and the callback
//! only translates between Windows and this.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Alt,
    Shift,
    Ctrl,
    Tab,
    Backtick,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Q,
    H,
    Other,
}

impl Key {
    pub fn from_vk(vk: u32) -> Key {
        match vk {
            0x12 | 0xA4 | 0xA5 => Key::Alt,
            0x10 | 0xA0 | 0xA1 => Key::Shift,
            0x11 | 0xA2 | 0xA3 => Key::Ctrl,
            0x09 => Key::Tab,
            0xC0 => Key::Backtick,
            0x1B => Key::Esc,
            0x25 => Key::Left,
            0x27 => Key::Right,
            0x26 => Key::Up,
            0x28 => Key::Down,
            0x51 => Key::Q,
            0x48 => Key::H,
            _ => Key::Other,
        }
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// What the hook tells the switcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Start { backwards: bool },
    Step(i32),
    Quit,
    Hide,
    Cancel,
    /// ` / Shift+` / Down / Up inside the switcher: the next or previous window of the selected app.
    Window(i32),
    /// Alt was let go after the switcher (or Alt+`) was used.
    Release,
    Backtick { backwards: bool },
}

impl Signal {
    /// `(wParam, lParam)` of the thread message that carries it.
    pub fn encode(self) -> (usize, isize) {
        match self {
            Signal::Start { backwards } => (1, backwards as isize),
            Signal::Step(delta) => (2, delta as isize),
            Signal::Quit => (3, 0),
            Signal::Hide => (4, 0),
            Signal::Cancel => (5, 0),
            Signal::Window(delta) => (8, delta as isize),
            Signal::Release => (6, 0),
            Signal::Backtick { backwards } => (7, backwards as isize),
        }
    }

    pub fn decode(code: usize, extra: isize) -> Option<Signal> {
        Some(match code {
            1 => Signal::Start { backwards: extra != 0 },
            2 => Signal::Step(extra as i32),
            3 => Signal::Quit,
            4 => Signal::Hide,
            5 => Signal::Cancel,
            8 => Signal::Window(extra as i32),
            6 => Signal::Release,
            7 => Signal::Backtick { backwards: extra != 0 },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    /// Do not let Windows (or the focused app) see this key.
    pub swallow: bool,
    pub signal: Option<Signal>,
    /// Tap Ctrl before this key reaches the system: Alt let go with nothing typed in between
    /// would otherwise activate the focused window's menu bar.
    pub cancel_menu: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Features {
    pub enabled: bool,
    pub backtick: bool,
}

#[derive(Default)]
pub struct HookState {
    alt: bool,
    shift: bool,
    ctrl: bool,
    /// Alt+Tab was pressed and Alt is still down.
    session: bool,
    /// Something was swallowed during this Alt hold.
    alt_used: bool,
    swallowed: u16,
}

const PASS: Reaction = Reaction { swallow: false, signal: None, cancel_menu: false };

impl HookState {
    /// `injected` is input this program sent itself (the Ctrl tap): never touched.
    pub fn handle(&mut self, key: Key, down: bool, injected: bool, features: Features) -> Reaction {
        if injected {
            return PASS;
        }
        match key {
            Key::Alt => {
                if down {
                    self.alt = true;
                    return PASS;
                }
                self.alt = false;
                let used = std::mem::take(&mut self.alt_used);
                let session = std::mem::take(&mut self.session);
                return if used || session {
                    Reaction { swallow: false, signal: Some(Signal::Release), cancel_menu: true }
                } else {
                    PASS
                };
            }
            Key::Shift => {
                self.shift = down;
                return PASS;
            }
            Key::Ctrl => {
                self.ctrl = down;
                return PASS;
            }
            _ => {}
        }
        if !down {
            // A key we swallowed going down must not be seen coming up.
            let swallowed = self.swallowed & key.bit() != 0;
            self.swallowed &= !key.bit();
            return Reaction { swallow: swallowed, ..PASS };
        }
        if !features.enabled {
            self.session = false;
            return PASS;
        }
        // Ctrl+Alt+Tab is Windows' own "stay open" switcher; leave it alone.
        if !self.alt || self.ctrl {
            return PASS;
        }
        let backwards = self.shift;
        let signal = match key {
            Key::Tab if self.session => Signal::Step(if backwards { -1 } else { 1 }),
            Key::Tab => {
                self.session = true;
                Signal::Start { backwards }
            }
            // inside the switcher ` picks among the selected app's windows (Alt, Tab and ` are all it takes)
            Key::Backtick if self.session => Signal::Window(if backwards { -1 } else { 1 }),
            Key::Backtick if features.backtick => Signal::Backtick { backwards },
            Key::Esc if self.session => {
                self.session = false;
                Signal::Cancel
            }
            Key::Left if self.session => Signal::Step(-1),
            Key::Right if self.session => Signal::Step(1),
            Key::Up if self.session => Signal::Window(-1),
            Key::Down if self.session => Signal::Window(1),
            Key::Q if self.session => Signal::Quit,
            Key::H if self.session => Signal::Hide,
            _ => return PASS,
        };
        self.swallowed |= key.bit();
        self.alt_used = true;
        Reaction { swallow: true, signal: Some(signal), cancel_menu: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Features = Features { enabled: true, backtick: true };

    fn press(state: &mut HookState, keys: &[(Key, bool)], features: Features) -> Vec<Reaction> {
        keys.iter().map(|&(key, down)| state.handle(key, down, false, features)).collect()
    }

    #[test]
    fn alt_tab_is_swallowed_starts_the_switcher_and_alt_up_releases_and_cancels_the_menu() {
        let mut s = HookState::default();
        let r = press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false), (Key::Alt, false)], ON);
        assert_eq!(r[0], PASS);
        assert_eq!(r[1], Reaction { swallow: true, signal: Some(Signal::Start { backwards: false }), cancel_menu: false });
        assert_eq!(r[2], Reaction { swallow: true, ..PASS }, "the key-up of a swallowed Tab is swallowed too");
        assert_eq!(r[3], Reaction { swallow: false, signal: Some(Signal::Release), cancel_menu: true });
    }

    #[test]
    fn more_tabs_step_and_shift_goes_back() {
        let mut s = HookState::default();
        press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false)], ON);
        let r = press(&mut s, &[(Key::Tab, true), (Key::Tab, false), (Key::Shift, true), (Key::Tab, true)], ON);
        assert_eq!(r[0].signal, Some(Signal::Step(1)));
        assert_eq!(r[3].signal, Some(Signal::Step(-1)));
    }

    #[test]
    fn shift_held_before_tab_starts_from_the_end() {
        let mut s = HookState::default();
        let r = press(&mut s, &[(Key::Shift, true), (Key::Alt, true), (Key::Tab, true)], ON);
        assert_eq!(r[2].signal, Some(Signal::Start { backwards: true }));
    }

    #[test]
    fn ctrl_alt_tab_belongs_to_windows() {
        let mut s = HookState::default();
        let r = press(&mut s, &[(Key::Ctrl, true), (Key::Alt, true), (Key::Tab, true), (Key::Alt, false)], ON);
        assert!(r.iter().all(|r| *r == PASS), "{r:?}");
    }

    #[test]
    fn when_switched_off_nothing_is_touched() {
        let mut s = HookState::default();
        let off = Features { enabled: false, backtick: true };
        let r = press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false), (Key::Alt, false)], off);
        assert!(r.iter().all(|r| *r == PASS));
    }

    #[test]
    fn switching_off_in_the_middle_of_a_session_hands_the_keys_back() {
        let mut s = HookState::default();
        press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false)], ON);
        let off = Features { enabled: false, backtick: true };
        assert_eq!(s.handle(Key::Tab, true, false, off), PASS);
    }

    #[test]
    fn input_we_injected_ourselves_is_ignored() {
        let mut s = HookState::default();
        s.handle(Key::Alt, true, false, ON);
        assert_eq!(s.handle(Key::Tab, true, true, ON), PASS);
        assert_eq!(s.handle(Key::Alt, false, true, ON), PASS, "an injected Alt-up does not end the real hold");
    }

    #[test]
    fn session_keys_only_work_inside_a_session() {
        let mut s = HookState::default();
        // plain Alt + Esc / Q / H / arrows: not ours
        press(&mut s, &[(Key::Alt, true)], ON);
        for key in [Key::Esc, Key::Q, Key::H, Key::Left, Key::Right] {
            assert_eq!(s.handle(key, true, false, ON), PASS, "{key:?}");
        }
        press(&mut s, &[(Key::Tab, true), (Key::Tab, false)], ON);
        let expect = [(Key::Left, Signal::Step(-1)), (Key::Right, Signal::Step(1)), (Key::Q, Signal::Quit), (Key::H, Signal::Hide)];
        for (key, signal) in expect {
            let r = s.handle(key, true, false, ON);
            assert_eq!((r.swallow, r.signal), (true, Some(signal)), "{key:?}");
            s.handle(key, false, false, ON);
        }
        let r = s.handle(Key::Down, true, false, ON);
        assert_eq!((r.swallow, r.signal), (true, Some(Signal::Window(1))), "Down picks the next window");
        s.handle(Key::Down, false, false, ON);
        assert_eq!(s.handle(Key::Up, true, false, ON).signal, Some(Signal::Window(-1)));
    }

    #[test]
    fn backtick_inside_the_switcher_picks_windows_even_when_alt_backtick_is_off() {
        let off = Features { enabled: true, backtick: false };
        let mut s = HookState::default();
        press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false)], off);
        let r = s.handle(Key::Backtick, true, false, off);
        assert_eq!((r.swallow, r.signal), (true, Some(Signal::Window(1))));
        s.handle(Key::Backtick, false, false, off);
        s.handle(Key::Shift, true, false, off);
        assert_eq!(s.handle(Key::Backtick, true, false, off).signal, Some(Signal::Window(-1)), "Shift goes back");
    }

    #[test]
    fn escape_cancels_the_session_but_alt_up_still_cancels_the_menu() {
        let mut s = HookState::default();
        press(&mut s, &[(Key::Alt, true), (Key::Tab, true), (Key::Tab, false)], ON);
        assert_eq!(s.handle(Key::Esc, true, false, ON).signal, Some(Signal::Cancel));
        assert_eq!(s.handle(Key::Esc, false, false, ON), Reaction { swallow: true, ..PASS });
        assert_eq!(s.handle(Key::Alt, false, false, ON), Reaction { swallow: false, signal: Some(Signal::Release), cancel_menu: true });
        assert_eq!(s.handle(Key::Tab, true, false, ON), PASS, "no Alt, no switcher");
    }

    #[test]
    fn alt_backtick_cycles_windows_without_a_session() {
        let mut s = HookState::default();
        let r = press(&mut s, &[(Key::Alt, true), (Key::Backtick, true), (Key::Backtick, false), (Key::Backtick, true)], ON);
        assert_eq!(r[1], Reaction { swallow: true, signal: Some(Signal::Backtick { backwards: false }), cancel_menu: false });
        assert_eq!(r[3].signal, Some(Signal::Backtick { backwards: false }));
        assert_eq!(s.handle(Key::Alt, false, false, ON).signal, Some(Signal::Release));
        let off = Features { enabled: true, backtick: false };
        let mut t = HookState::default();
        t.handle(Key::Alt, true, false, off);
        assert_eq!(t.handle(Key::Backtick, true, false, off), PASS);
    }

    #[test]
    fn alt_alone_is_left_to_the_system() {
        let mut s = HookState::default();
        let r = press(&mut s, &[(Key::Alt, true), (Key::Alt, false)], ON);
        assert!(r.iter().all(|r| *r == PASS), "tapping Alt still opens the menu bar");
    }

    #[test]
    fn signals_survive_the_thread_message() {
        for signal in [Signal::Start { backwards: true }, Signal::Step(-1), Signal::Step(1), Signal::Quit, Signal::Hide, Signal::Cancel, Signal::Window(1), Signal::Window(-1), Signal::Release, Signal::Backtick { backwards: false }] {
            let (code, extra) = signal.encode();
            assert_eq!(Signal::decode(code, extra), Some(signal));
        }
        assert_eq!(Signal::decode(99, 0), None);
    }
}
