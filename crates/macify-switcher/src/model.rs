//! The switcher's logic, free of Windows: which apps there are, in what order, and what each key
//! does. Everything here is a plain value in, a list of effects out, so it can be tested to the
//! last corner case.

/// One app in the switcher: its windows, most recently used first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub windows: Vec<isize>,
}

/// What the host should do after an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Put the HUD on screen.
    Show,
    /// The selection or the list changed while the HUD is up.
    Redraw,
    Hide,
    /// Bring this app forward.
    Activate(String),
    Quit(String),
    HideApp(String),
    /// Show only this app's windows in Mission Control (App Exposé).
    Expose(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// Alt+Tab is held but the HUD's delay has not run out: a quick tap switches without a HUD.
    Pending,
    Showing,
}

pub struct Switcher {
    phase: Phase,
    list: Vec<Entry>,
    selected: usize,
    since_ms: u64,
    delay_ms: u64,
}

impl Switcher {
    pub fn new(hud_delay_ms: u64) -> Self {
        Self { phase: Phase::Idle, list: Vec::new(), selected: 0, since_ms: 0, delay_ms: hud_delay_ms }
    }

    pub fn set_delay(&mut self, hud_delay_ms: u64) {
        self.delay_ms = hud_delay_ms;
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn list(&self) -> &[Entry] {
        &self.list
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The HUD's delay is still running, so the host must wake up to call [`Switcher::poll`].
    pub fn needs_timer(&self) -> bool {
        self.phase == Phase::Pending
    }

    /// Alt+Tab pressed. `list` is in most-recently-used order, so index 0 is the app in front and
    /// the first Tab selects index 1: the previous app. Alt+Shift+Tab selects the last one.
    pub fn start(&mut self, list: Vec<Entry>, backwards: bool, now_ms: u64) -> Vec<Effect> {
        self.list = list;
        if self.list.len() < 2 {
            self.phase = Phase::Idle;
            return Vec::new();
        }
        self.selected = if backwards { self.list.len() - 1 } else { 1 };
        self.since_ms = now_ms;
        if self.delay_ms == 0 {
            self.phase = Phase::Showing;
            vec![Effect::Show]
        } else {
            self.phase = Phase::Pending;
            Vec::new()
        }
    }

    fn reveal(&mut self, effects: &mut Vec<Effect>) {
        if self.phase == Phase::Pending {
            self.phase = Phase::Showing;
            effects.push(Effect::Show);
        } else {
            effects.push(Effect::Redraw);
        }
    }

    /// Tab / Shift+Tab / arrow keys. Moving the selection shows the HUD at once.
    pub fn step(&mut self, delta: i32) -> Vec<Effect> {
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        self.selected = (self.selected as i32 + delta).rem_euclid(self.list.len() as i32) as usize;
        let mut effects = Vec::new();
        self.reveal(&mut effects);
        effects
    }

    /// The pointer is over tile `index`.
    pub fn select(&mut self, index: usize) -> Vec<Effect> {
        if self.phase != Phase::Showing || index >= self.list.len() || index == self.selected {
            return Vec::new();
        }
        self.selected = index;
        vec![Effect::Redraw]
    }

    /// Time passed while Alt is held.
    pub fn poll(&mut self, now_ms: u64) -> Vec<Effect> {
        if self.phase == Phase::Pending && now_ms.saturating_sub(self.since_ms) >= self.delay_ms {
            self.phase = Phase::Showing;
            return vec![Effect::Show];
        }
        Vec::new()
    }

    /// Alt let go: switch to the selection.
    pub fn release(&mut self) -> Vec<Effect> {
        let was = self.phase;
        self.phase = Phase::Idle;
        if was == Phase::Idle {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if was == Phase::Showing {
            effects.push(Effect::Hide);
        }
        effects.push(Effect::Activate(self.list[self.selected].id.clone()));
        effects
    }

    pub fn cancel(&mut self) -> Vec<Effect> {
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        self.phase = Phase::Idle;
        vec![Effect::Hide]
    }

    /// Q: quit the selected app. It leaves the list; with nothing left to switch to, the switcher closes.
    pub fn quit_selected(&mut self) -> Vec<Effect> {
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if self.phase == Phase::Pending {
            self.phase = Phase::Showing;
            effects.push(Effect::Show);
        }
        let gone = self.list.remove(self.selected);
        effects.push(Effect::Quit(gone.id));
        if self.list.len() < 2 {
            self.phase = Phase::Idle;
            effects.push(Effect::Hide);
        } else {
            self.selected = self.selected.min(self.list.len() - 1);
            effects.push(Effect::Redraw);
        }
        effects
    }

    /// Up / Down: close the switcher and show the selected app's windows.
    pub fn expose_selected(&mut self) -> Vec<Effect> {
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        let was = self.phase;
        self.phase = Phase::Idle;
        let mut effects = Vec::new();
        if was == Phase::Showing {
            effects.push(Effect::Hide);
        }
        effects.push(Effect::Expose(self.list[self.selected].id.clone()));
        effects
    }

    /// H: hide the selected app's windows. It stays in the list.
    pub fn hide_selected(&mut self) -> Vec<Effect> {
        if self.phase == Phase::Idle {
            return Vec::new();
        }
        let mut effects = Vec::new();
        if self.phase == Phase::Pending {
            self.phase = Phase::Showing;
            effects.push(Effect::Show);
        }
        effects.push(Effect::HideApp(self.list[self.selected].id.clone()));
        effects
    }
}

/// Which apps were in front, most recent first; and the same for windows.
#[derive(Default)]
pub struct Mru {
    apps: Vec<String>,
    windows: Vec<isize>,
}

impl Mru {
    const KEEP: usize = 128;

    pub fn touch_app(&mut self, id: &str) {
        self.apps.retain(|app| app != id);
        self.apps.insert(0, id.to_owned());
        self.apps.truncate(Self::KEEP);
    }

    pub fn touch_window(&mut self, window: isize) {
        self.windows.retain(|w| *w != window);
        self.windows.insert(0, window);
        self.windows.truncate(Self::KEEP);
    }

    /// Order entries by recency (stable: apps never seen keep the order they came in, last), and
    /// each app's windows by window recency.
    pub fn sort(&self, entries: &mut [Entry]) {
        for entry in entries.iter_mut() {
            entry.windows = self.order_windows(&entry.windows);
        }
        entries.sort_by_key(|entry| self.apps.iter().position(|app| *app == entry.id).unwrap_or(usize::MAX));
    }

    pub fn order_windows(&self, windows: &[isize]) -> Vec<isize> {
        let mut ordered = windows.to_vec();
        ordered.sort_by_key(|w| self.windows.iter().position(|seen| seen == w).unwrap_or(usize::MAX));
        ordered
    }
}

/// Alt+` cycling inside one Alt hold: the next index over `len` windows, wrapping.
pub fn cycle_index(len: usize, current: usize, backwards: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if backwards { (current + len - 1) % len } else { (current + 1) % len }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> Entry {
        Entry { id: id.into(), name: id.to_uppercase(), windows: vec![] }
    }

    fn apps(ids: &[&str]) -> Vec<Entry> {
        ids.iter().map(|id| entry(id)).collect()
    }

    #[test]
    fn a_quick_tap_switches_to_the_previous_app_without_a_hud() {
        let mut s = Switcher::new(200);
        assert_eq!(s.start(apps(&["a", "b", "c"]), false, 1000), vec![]);
        assert!(s.needs_timer());
        assert_eq!(s.poll(1100), vec![], "the delay has not run out");
        assert_eq!(s.release(), vec![Effect::Activate("b".into())], "no Show, no Hide: the HUD never appeared");
        assert_eq!(s.phase(), Phase::Idle);
    }

    #[test]
    fn holding_alt_shows_the_hud_after_the_delay_and_release_activates_the_selection() {
        let mut s = Switcher::new(200);
        s.start(apps(&["a", "b", "c"]), false, 0);
        assert_eq!(s.poll(250), vec![Effect::Show]);
        assert!(!s.needs_timer());
        assert_eq!(s.poll(900), vec![], "it shows once");
        assert_eq!(s.step(1), vec![Effect::Redraw]);
        assert_eq!(s.release(), vec![Effect::Hide, Effect::Activate("c".into())]);
    }

    #[test]
    fn pressing_tab_again_shows_the_hud_immediately_and_wraps() {
        let mut s = Switcher::new(500);
        s.start(apps(&["a", "b", "c"]), false, 0);
        assert_eq!(s.step(1), vec![Effect::Show], "the second Tab does not wait for the delay");
        assert_eq!(s.selected(), 2);
        s.step(1);
        assert_eq!(s.selected(), 0, "wraps around to the app in front");
        s.step(-1);
        assert_eq!(s.selected(), 2);
    }

    #[test]
    fn shift_tab_starts_from_the_last_app() {
        let mut s = Switcher::new(0);
        assert_eq!(s.start(apps(&["a", "b", "c", "d"]), true, 0), vec![Effect::Show], "a zero delay shows at once");
        assert_eq!(s.selected(), 3);
    }

    #[test]
    fn with_a_single_app_there_is_nothing_to_switch_to() {
        let mut s = Switcher::new(0);
        assert_eq!(s.start(apps(&["a"]), false, 0), vec![]);
        assert_eq!(s.phase(), Phase::Idle);
        assert_eq!(s.release(), vec![]);
        assert_eq!(s.step(1), vec![]);
    }

    #[test]
    fn escape_cancels_and_a_later_release_does_nothing() {
        let mut s = Switcher::new(0);
        s.start(apps(&["a", "b"]), false, 0);
        assert_eq!(s.cancel(), vec![Effect::Hide]);
        assert_eq!(s.release(), vec![]);
    }

    #[test]
    fn q_quits_the_selected_app_and_the_list_closes_up() {
        let mut s = Switcher::new(0);
        s.start(apps(&["a", "b", "c"]), false, 0);
        assert_eq!(s.quit_selected(), vec![Effect::Quit("b".into()), Effect::Redraw]);
        assert_eq!(s.list().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(s.selected(), 1, "the selection stays on a valid tile");
        assert_eq!(s.quit_selected(), vec![Effect::Quit("c".into()), Effect::Hide], "one app left: close");
        assert_eq!(s.phase(), Phase::Idle);
    }

    #[test]
    fn h_hides_the_selected_app_but_keeps_it_listed() {
        let mut s = Switcher::new(300);
        s.start(apps(&["a", "b"]), false, 0);
        assert_eq!(s.hide_selected(), vec![Effect::Show, Effect::HideApp("b".into())]);
        assert_eq!(s.list().len(), 2);
    }

    #[test]
    fn up_or_down_shows_the_selected_apps_windows_and_closes_the_switcher() {
        let mut s = Switcher::new(0);
        s.start(apps(&["a", "b"]), false, 0);
        assert_eq!(s.expose_selected(), vec![Effect::Hide, Effect::Expose("b".into())]);
        assert_eq!(s.phase(), Phase::Idle);
        assert_eq!(s.release(), vec![], "letting go of Alt afterwards does not switch");
        let mut pending = Switcher::new(500);
        pending.start(apps(&["a", "b"]), false, 0);
        assert_eq!(pending.expose_selected(), vec![Effect::Expose("b".into())], "no HUD was up, none to hide");
    }

    #[test]
    fn the_pointer_selects_only_while_the_hud_is_up() {
        let mut s = Switcher::new(300);
        s.start(apps(&["a", "b", "c"]), false, 0);
        assert_eq!(s.select(2), vec![], "still pending");
        s.step(0);
        assert_eq!(s.select(2), vec![Effect::Redraw]);
        assert_eq!(s.select(2), vec![], "no change, no redraw");
        assert_eq!(s.select(9), vec![]);
    }

    #[test]
    fn recency_orders_apps_and_windows_and_unknown_apps_come_last_in_given_order() {
        let mut mru = Mru::default();
        mru.touch_app("c");
        mru.touch_app("a");
        mru.touch_window(7);
        mru.touch_window(5);
        let mut list = vec![entry("x"), entry("a"), entry("y"), entry("c")];
        list[1].windows = vec![5, 6, 7];
        mru.sort(&mut list);
        assert_eq!(list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "c", "x", "y"]);
        assert_eq!(list[0].windows, vec![5, 7, 6], "recent windows first, never-seen last");
        mru.touch_app("c");
        mru.sort(&mut list);
        assert_eq!(list[0].id, "c", "touching moves an app to the front");
    }

    #[test]
    fn window_cycling_wraps_both_ways() {
        assert_eq!((cycle_index(3, 0, false), cycle_index(3, 2, false)), (1, 0));
        assert_eq!((cycle_index(3, 0, true), cycle_index(3, 1, true)), (2, 0));
        assert_eq!(cycle_index(0, 0, false), 0);
    }
}
