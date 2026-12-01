//! Which child processes should run, and what to do when one connects, leaves or dies (PLAN.md section 3). This is
//! plain state: it returns [`Action`]s for `children.rs` to carry out, and is told the time, so every rule is tested.

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use macify_ipc::{AppId, Command, Role};

/// A child that has not connected this long after it was started is ended.
pub const START_LIMIT: Duration = Duration::from_secs(20);
/// A child asked to quit, or one that dropped its connection, is ended after this long.
pub const QUIT_LIMIT: Duration = Duration::from_secs(5);
/// The web window host with no window on screen is closed after this long (its memory is freed).
pub const IDLE_LIMIT: Duration = Duration::from_secs(120);
/// The exit code of a child that cannot do what it was started for in this build.
pub const EXIT_UNAVAILABLE: i32 = 2;

/// How long to wait before starting a child again after its 1st, 2nd... failure.
const DELAYS: [u64; 4] = [1, 3, 10, 30];
/// Failures older than this no longer count.
const FORGOTTEN: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Child {
    Island,
    /// The host of the windows that are still web pages.
    Web,
    App(AppId),
}

impl Child {
    pub fn exe(self) -> &'static str {
        match self {
            Child::Island => "macify-island.exe",
            Child::Web => "macify-web.exe",
            Child::App(_) => "macify-apps.exe",
        }
    }

    pub fn args(self) -> Vec<&'static str> {
        match self {
            Child::App(app) => vec!["--app", app.id()],
            _ => Vec::new(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Child::Island => "The Dynamic Island",
            Child::Web => "The Macify windows",
            Child::App(app) => app.name(),
        }
    }

    /// The child a hello message describes.
    pub fn of(role: Role, app: Option<AppId>) -> Option<Child> {
        match (role, app) {
            (Role::Island, None) => Some(Child::Island),
            (Role::Web, None) => Some(Child::Web),
            (Role::App, Some(app)) => Some(Child::App(app)),
            _ => None,
        }
    }

    /// Whether its windows are Macify surfaces rather than windows of an app.
    pub fn shows_surfaces(self) -> bool {
        !matches!(self, Child::App(_))
    }
}

#[derive(Debug, PartialEq)]
pub enum Action {
    /// Start the child's program, then tell [`Supervisor::launched`] or [`Supervisor::launch_failed`].
    Launch(Child),
    Send(Child, Command),
    /// Let the child bring its window to the front: the shell holds that right after a click or a key press.
    AllowForeground(Child),
    /// End the process now.
    Kill(Child),
    /// Call [`Supervisor::retry`] after this long.
    Later(Child, Duration),
    /// The processes of [`Supervisor::surface_processes`] changed.
    Surfaces,
    /// Tell the user.
    Notify(String),
}

/// Recent failures of one child.
#[derive(Default)]
struct Failures(VecDeque<Instant>);

impl Failures {
    /// A child failed now: how long to wait before it is started again, or `None` to give up.
    fn add(&mut self, now: Instant) -> Option<Duration> {
        while self.0.front().is_some_and(|&then| now.duration_since(then) >= FORGOTTEN) {
            self.0.pop_front();
        }
        self.0.push_back(now);
        DELAYS.get(self.0.len() - 1).map(|&seconds| Duration::from_secs(seconds))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Off,
    /// Started (`pid` once the program runs), not connected yet.
    Starting { pid: Option<u32>, since: Instant },
    Running { pid: u32 },
    /// Asked to leave: only its end is expected.
    Quitting { pid: Option<u32>, since: Instant },
    /// Its connection dropped without anyone asking; it is ended soon, and counts as failed.
    Lost { pid: u32, since: Instant },
    /// Failed; started again after a delay.
    Waiting,
}

struct Slot {
    phase: Phase,
    /// What is sent once it has connected.
    queue: Vec<Command>,
    failures: Failures,
    /// Since when it has had nothing on screen.
    idle: Option<Instant>,
}

impl Default for Slot {
    fn default() -> Self {
        Self { phase: Phase::Off, queue: Vec::new(), failures: Failures::default(), idle: None }
    }
}

/// Most commands waiting for a child to connect.
const QUEUE: usize = 8;

#[derive(Default)]
pub struct Supervisor {
    slots: HashMap<Child, Slot>,
    island_wanted: bool,
    leaving: bool,
}

impl Supervisor {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&mut self, child: Child) -> &mut Slot {
        self.slots.entry(child).or_default()
    }

    fn launch(&mut self, child: Child, now: Instant) -> Action {
        let slot = self.slot(child);
        slot.phase = Phase::Starting { pid: None, since: now };
        slot.idle = None;
        Action::Launch(child)
    }

    /// Whether a child that is not running should be started.
    fn wanted(&self, child: Child) -> bool {
        !self.leaving
            && (self.slots.get(&child).is_some_and(|slot| !slot.queue.is_empty()) || child == Child::Island && self.island_wanted)
    }

    /// The island setting. Only a change of it does anything.
    pub fn want_island(&mut self, wanted: bool, now: Instant) -> Vec<Action> {
        if wanted == self.island_wanted || self.leaving {
            return Vec::new();
        }
        self.island_wanted = wanted;
        let slot = self.slot(Child::Island);
        if wanted {
            // switched on by the user: earlier failures are forgiven
            slot.failures = Failures::default();
            return match slot.phase {
                Phase::Off | Phase::Waiting => vec![self.launch(Child::Island, now)],
                _ => Vec::new(),
            };
        }
        slot.queue.clear();
        match slot.phase {
            Phase::Running { pid } => {
                slot.phase = Phase::Quitting { pid: Some(pid), since: now };
                vec![Action::Send(Child::Island, Command::Quit)]
            }
            Phase::Starting { pid, .. } => {
                // nothing to save yet
                slot.phase = Phase::Quitting { pid, since: now };
                vec![Action::Kill(Child::Island)]
            }
            Phase::Lost { pid, .. } => {
                slot.phase = Phase::Quitting { pid: Some(pid), since: now };
                vec![Action::Kill(Child::Island)]
            }
            Phase::Waiting => {
                slot.phase = Phase::Off;
                Vec::new()
            }
            Phase::Off | Phase::Quitting { .. } => Vec::new(),
        }
    }

    /// The user asked for something this child does: send it, starting the child first if needed.
    pub fn ask(&mut self, child: Child, command: Command, now: Instant) -> Vec<Action> {
        if self.leaving || child == Child::Island && !self.island_wanted {
            return Vec::new();
        }
        let slot = self.slot(child);
        if let Phase::Running { .. } = slot.phase {
            slot.idle = None;
            return vec![Action::AllowForeground(child), Action::Send(child, command)];
        }
        // asked twice while it starts: once is enough
        slot.queue.retain(|waiting| *waiting != command);
        slot.queue.push(command);
        if slot.queue.len() > QUEUE {
            slot.queue.remove(0);
        }
        match slot.phase {
            Phase::Off | Phase::Waiting => {
                // the user is waiting: try now, with a fresh count
                slot.failures = Failures::default();
                vec![self.launch(child, now), Action::AllowForeground(child)]
            }
            _ => Vec::new(),
        }
    }

    /// The program of a [`Action::Launch`] runs as `pid`.
    pub fn launched(&mut self, child: Child, pid: u32) -> Vec<Action> {
        let slot = self.slot(child);
        match slot.phase {
            Phase::Starting { pid: None, since } => slot.phase = Phase::Starting { pid: Some(pid), since },
            // switched off while it was being started
            Phase::Quitting { pid: None, since } => {
                slot.phase = Phase::Quitting { pid: Some(pid), since };
                return vec![Action::Kill(child), Action::Surfaces];
            }
            _ => return vec![Action::Kill(child)],
        }
        vec![Action::Surfaces]
    }

    pub fn launch_failed(&mut self, child: Child, now: Instant) -> Vec<Action> {
        match self.slot(child).phase {
            Phase::Starting { .. } => self.failed(child, false, now),
            _ => {
                self.slot(child).phase = Phase::Off;
                Vec::new()
            }
        }
    }

    /// Whether a connecting process is the child that was started.
    pub fn expects(&self, child: Child, pid: u32) -> bool {
        matches!(self.slots.get(&child).map(|slot| slot.phase), Some(Phase::Starting { pid: Some(own), .. }) if own == pid)
    }

    /// The child connected. `settings` brings it up to date before anything else.
    pub fn connected(&mut self, child: Child, pid: u32, settings: Command) -> Vec<Action> {
        if !self.expects(child, pid) {
            return Vec::new();
        }
        let slot = self.slot(child);
        slot.phase = Phase::Running { pid };
        let mut actions = vec![Action::Send(child, settings)];
        for command in slot.queue.drain(..) {
            if matches!(command, Command::Open { .. }) {
                actions.push(Action::AllowForeground(child));
            }
            actions.push(Action::Send(child, command));
        }
        actions
    }

    /// The connection ended; the process should end too.
    pub fn disconnected(&mut self, child: Child, now: Instant) {
        let slot = self.slot(child);
        if let Phase::Running { pid } = slot.phase {
            slot.phase = Phase::Lost { pid, since: now };
        }
    }

    /// The process `pid` ended with `code`.
    pub fn exited(&mut self, child: Child, pid: u32, code: Option<i32>, now: Instant) -> Vec<Action> {
        let slot = self.slot(child);
        let mut actions = vec![Action::Surfaces];
        match slot.phase {
            Phase::Quitting { pid: Some(own), .. } if own == pid => {
                slot.phase = Phase::Off;
                if self.wanted(child) {
                    actions.push(self.launch(child, now));
                }
            }
            Phase::Starting { pid: Some(own), .. } | Phase::Running { pid: own } | Phase::Lost { pid: own, .. } if own == pid => {
                if code == Some(EXIT_UNAVAILABLE) {
                    slot.phase = Phase::Off;
                    slot.queue.clear();
                    actions.push(Action::Notify(format!("{} is not available in this version of Macify.", child.name())));
                } else if code == Some(0) && matches!(child, Child::App(_)) && !matches!(slot.phase, Phase::Starting { .. }) {
                    // its window was closed; asked for again while it left, it starts anew
                    slot.phase = Phase::Off;
                    if self.wanted(child) {
                        actions.push(self.launch(child, now));
                    }
                } else {
                    // an app that was open is brought back
                    let reopen = matches!((child, slot.phase), (Child::App(_), Phase::Running { .. } | Phase::Lost { .. }));
                    macify_core::log::warn(format!("{} stopped unexpectedly (exit code {code:?})", child.exe()));
                    actions.extend(self.failed(child, reopen, now));
                }
            }
            // an old process of this child: nothing changes
            _ => return Vec::new(),
        }
        actions
    }

    /// A child failed: start it again after a delay if it is still wanted (`reopen`: it had windows), or give up.
    fn failed(&mut self, child: Child, reopen: bool, now: Instant) -> Vec<Action> {
        if self.leaving {
            self.slot(child).phase = Phase::Off;
            return Vec::new();
        }
        let wanted = reopen || self.wanted(child);
        let slot = self.slot(child);
        match slot.failures.add(now) {
            Some(delay) if wanted => {
                slot.phase = Phase::Waiting;
                vec![Action::Later(child, delay)]
            }
            Some(_) => {
                slot.phase = Phase::Off;
                Vec::new()
            }
            None => {
                slot.phase = Phase::Off;
                slot.queue.clear();
                vec![Action::Notify(format!("{} keeps stopping and was not started again.", child.name()))]
            }
        }
    }

    /// The delay of a [`Action::Later`] has passed.
    pub fn retry(&mut self, child: Child, now: Instant) -> Vec<Action> {
        if self.slot(child).phase != Phase::Waiting {
            return Vec::new();
        }
        if self.leaving || child == Child::Island && !self.island_wanted {
            self.slot(child).phase = Phase::Off;
            return Vec::new();
        }
        vec![self.launch(child, now)]
    }

    /// The web window host reports how many windows it has on screen.
    pub fn open_windows(&mut self, child: Child, open: u32, now: Instant) {
        let slot = self.slot(child);
        slot.idle = if open == 0 { slot.idle.or(Some(now)) } else { None };
    }

    fn deadline(child: Child, slot: &Slot) -> Option<Instant> {
        match slot.phase {
            Phase::Starting { since, .. } => Some(since + START_LIMIT),
            Phase::Quitting { since, .. } | Phase::Lost { since, .. } => Some(since + QUIT_LIMIT),
            Phase::Running { .. } if child == Child::Web => slot.idle.map(|since| since + IDLE_LIMIT),
            _ => None,
        }
    }

    /// When [`Supervisor::tick`] has something to do next; `None` while nothing waits (no timer runs then).
    pub fn next_deadline(&self) -> Option<Instant> {
        self.slots.iter().filter_map(|(&child, slot)| Self::deadline(child, slot)).min()
    }

    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        for (&child, slot) in &mut self.slots {
            if Self::deadline(child, slot).is_none_or(|deadline| now < deadline) {
                continue;
            }
            match slot.phase {
                Phase::Starting { pid, .. } => {
                    actions.push(Action::Kill(child));
                    slot.phase = Phase::Starting { pid, since: now };
                }
                Phase::Quitting { pid, .. } => {
                    actions.push(Action::Kill(child));
                    slot.phase = Phase::Quitting { pid, since: now };
                }
                Phase::Lost { pid, .. } => {
                    actions.push(Action::Kill(child));
                    slot.phase = Phase::Lost { pid, since: now };
                }
                Phase::Running { pid } => {
                    slot.phase = Phase::Quitting { pid: Some(pid), since: now };
                    slot.idle = None;
                    actions.push(Action::Send(child, Command::Quit));
                }
                Phase::Off | Phase::Waiting => {}
            }
        }
        actions
    }

    /// Macify is leaving: every child saves and quits; nothing is started again.
    pub fn quit_all(&mut self, now: Instant) -> Vec<Action> {
        self.leaving = true;
        let mut actions = Vec::new();
        for (&child, slot) in &mut self.slots {
            slot.queue.clear();
            match slot.phase {
                Phase::Running { pid } => {
                    slot.phase = Phase::Quitting { pid: Some(pid), since: now };
                    actions.push(Action::Send(child, Command::Quit));
                }
                Phase::Starting { pid, .. } => {
                    slot.phase = Phase::Quitting { pid, since: now };
                    actions.push(Action::Kill(child));
                }
                Phase::Lost { pid, .. } => {
                    slot.phase = Phase::Quitting { pid: Some(pid), since: now };
                    actions.push(Action::Kill(child));
                }
                Phase::Waiting => slot.phase = Phase::Off,
                Phase::Off | Phase::Quitting { .. } => {}
            }
        }
        actions
    }

    fn pid(slot: &Slot) -> Option<u32> {
        match slot.phase {
            Phase::Starting { pid, .. } | Phase::Quitting { pid, .. } => pid,
            Phase::Running { pid } | Phase::Lost { pid, .. } => Some(pid),
            Phase::Off | Phase::Waiting => None,
        }
    }

    /// The running child with the process id `pid`.
    pub fn child_of(&self, pid: u32) -> Option<Child> {
        self.slots.iter().find(|(_, slot)| Self::pid(slot) == Some(pid)).map(|(&child, _)| child)
    }

    /// The processes whose windows are Macify's surfaces.
    pub fn surface_processes(&self) -> Vec<u32> {
        let mut pids: Vec<u32> = self
            .slots
            .iter()
            .filter(|(child, _)| child.shows_surfaces())
            .filter_map(|(_, slot)| Self::pid(slot))
            .collect();
        pids.sort_unstable();
        pids
    }

    /// The children connected right now.
    #[cfg(test)]
    pub fn running(&self) -> Vec<Child> {
        self.slots.iter().filter(|(_, slot)| matches!(slot.phase, Phase::Running { .. })).map(|(&child, _)| child).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use macify_ipc::Window;

    fn open(window: Window) -> Command {
        Command::Open { window }
    }

    fn settings() -> Command {
        Command::Settings { settings: serde_json::json!({}) }
    }

    const FINDER: Window = Window::Finder { path: None };

    /// Start the child and connect it as process `pid`.
    fn running(supervisor: &mut Supervisor, child: Child, pid: u32, now: Instant) {
        if child == Child::Island {
            assert_eq!(supervisor.want_island(true, now), [Action::Launch(child)]);
        } else {
            supervisor.ask(child, open(FINDER), now);
        }
        assert_eq!(supervisor.launched(child, pid), [Action::Surfaces]);
        assert!(supervisor.expects(child, pid) && !supervisor.expects(child, pid + 1));
        assert!(!supervisor.connected(child, pid, settings()).is_empty());
    }

    #[test]
    fn the_island_runs_only_while_it_is_switched_on() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        assert!(s.want_island(false, now).is_empty(), "off from the start: no process at all");
        running(&mut s, Child::Island, 10, now);
        assert!(s.want_island(true, now).is_empty(), "other settings changes do nothing");
        assert_eq!(s.want_island(false, now), [Action::Send(Child::Island, Command::Quit)]);
        assert_eq!(s.exited(Child::Island, 10, Some(0), now), [Action::Surfaces]);
        assert!(s.surface_processes().is_empty());
    }

    #[test]
    fn switched_back_on_while_it_quits_it_starts_again_afterwards() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 10, now);
        s.want_island(false, now);
        assert!(s.want_island(true, now).is_empty(), "the old one is still leaving");
        assert_eq!(s.exited(Child::Island, 10, Some(0), now), [Action::Surfaces, Action::Launch(Child::Island)]);
    }

    #[test]
    fn switched_off_while_it_is_being_started_it_is_ended() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        s.want_island(true, now);
        assert_eq!(s.want_island(false, now), [Action::Kill(Child::Island)]);
        assert_eq!(s.launched(Child::Island, 4), [Action::Kill(Child::Island), Action::Surfaces]);
        assert_eq!(s.exited(Child::Island, 4, Some(1), now), [Action::Surfaces]);
    }

    #[test]
    fn a_window_is_opened_once_the_host_has_connected() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        assert_eq!(s.ask(Child::Web, open(FINDER), now), [Action::Launch(Child::Web), Action::AllowForeground(Child::Web)]);
        assert!(s.ask(Child::Web, open(FINDER), now).is_empty(), "already starting");
        let center = open(Window::NotificationCenter);
        assert!(s.ask(Child::Web, center.clone(), now).is_empty());
        s.launched(Child::Web, 7);
        assert_eq!(
            s.connected(Child::Web, 7, settings()),
            [
                Action::Send(Child::Web, settings()),
                Action::AllowForeground(Child::Web),
                Action::Send(Child::Web, open(FINDER)),
                Action::AllowForeground(Child::Web),
                Action::Send(Child::Web, center.clone()),
            ],
            "the asked windows once each, after the settings"
        );
        assert_eq!(s.ask(Child::Web, center.clone(), now), [Action::AllowForeground(Child::Web), Action::Send(Child::Web, center)]);
    }

    #[test]
    fn a_dead_island_is_started_again_later_and_later_and_then_left() {
        let (mut s, mut now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 1, now);
        let mut pid = 1;
        for delay in [1, 3, 10, 30] {
            assert_eq!(s.exited(Child::Island, pid, Some(1), now), [Action::Surfaces, Action::Later(Child::Island, Duration::from_secs(delay))]);
            now += Duration::from_secs(delay);
            assert_eq!(s.retry(Child::Island, now), [Action::Launch(Child::Island)]);
            pid += 1;
            s.launched(Child::Island, pid);
            s.connected(Child::Island, pid, settings());
        }
        let last = s.exited(Child::Island, pid, None, now);
        assert!(matches!(&last[..], [Action::Surfaces, Action::Notify(text)] if text.contains("Dynamic Island")), "{last:?}");
        assert!(s.retry(Child::Island, now).is_empty() && s.next_deadline().is_none());
        // switching it off and on again gives it another chance
        s.want_island(false, now);
        assert_eq!(s.want_island(true, now), [Action::Launch(Child::Island)]);
    }

    #[test]
    fn old_failures_are_forgotten() {
        let (mut s, mut now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 1, now);
        for pid in 2..12 {
            let actions = s.exited(Child::Island, pid - 1, Some(1), now);
            assert_eq!(actions, [Action::Surfaces, Action::Later(Child::Island, Duration::from_secs(1))]);
            now += FORGOTTEN;
            s.retry(Child::Island, now);
            s.launched(Child::Island, pid);
            s.connected(Child::Island, pid, settings());
        }
    }

    #[test]
    fn a_dead_window_host_is_not_started_for_nothing() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Web, 3, now);
        assert_eq!(s.exited(Child::Web, 3, Some(-1), now), [Action::Surfaces]);
        // the next click starts it at once
        assert_eq!(s.ask(Child::Web, open(FINDER), now), [Action::Launch(Child::Web), Action::AllowForeground(Child::Web)]);
    }

    #[test]
    fn a_host_that_dies_while_starting_is_tried_again_for_the_waiting_window() {
        let (mut s, mut now) = (Supervisor::new(), Instant::now());
        s.ask(Child::Web, open(FINDER), now);
        s.launched(Child::Web, 3);
        assert_eq!(s.exited(Child::Web, 3, Some(1), now), [Action::Surfaces, Action::Later(Child::Web, Duration::from_secs(1))]);
        // a click while waiting does not wait
        assert_eq!(s.ask(Child::Web, open(FINDER), now), [Action::Launch(Child::Web), Action::AllowForeground(Child::Web)]);
        now += Duration::from_secs(1);
        assert!(s.retry(Child::Web, now).is_empty(), "the old delay is void");
        s.launched(Child::Web, 4);
        assert_eq!(s.connected(Child::Web, 4, settings()).len(), 3);
    }

    #[test]
    fn a_program_that_cannot_start_counts_as_a_failure() {
        let (mut s, mut now) = (Supervisor::new(), Instant::now());
        s.want_island(true, now);
        for delay in [1, 3, 10, 30] {
            assert_eq!(s.launch_failed(Child::Island, now), [Action::Later(Child::Island, Duration::from_secs(delay))]);
            now += Duration::from_secs(delay);
            s.retry(Child::Island, now);
        }
        assert!(matches!(&s.launch_failed(Child::Island, now)[..], [Action::Notify(_)]));
    }

    #[test]
    fn a_child_that_does_not_connect_or_leave_is_ended() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        s.ask(Child::Web, open(FINDER), now);
        s.launched(Child::Web, 5);
        assert_eq!(s.next_deadline(), Some(now + START_LIMIT));
        assert!(s.tick(now + START_LIMIT - Duration::from_millis(1)).is_empty());
        assert_eq!(s.tick(now + START_LIMIT), [Action::Kill(Child::Web)]);
        s.exited(Child::Web, 5, Some(1), now + START_LIMIT);
        running(&mut s, Child::Island, 6, now);
        s.want_island(false, now);
        assert_eq!(s.tick(now + QUIT_LIMIT), [Action::Kill(Child::Island)]);
    }

    #[test]
    fn a_dropped_connection_ends_the_process_soon() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 8, now);
        s.disconnected(Child::Island, now);
        assert_eq!(s.next_deadline(), Some(now + QUIT_LIMIT));
        assert_eq!(s.tick(now + QUIT_LIMIT), [Action::Kill(Child::Island)]);
        assert_eq!(s.exited(Child::Island, 8, Some(1), now)[1], Action::Later(Child::Island, Duration::from_secs(1)));
    }

    #[test]
    fn the_window_host_is_closed_after_two_idle_minutes_only() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Web, 9, now);
        assert_eq!(s.next_deadline(), None, "no timer while a window is open");
        s.open_windows(Child::Web, 0, now);
        s.open_windows(Child::Web, 0, now + Duration::from_secs(60));
        assert_eq!(s.next_deadline(), Some(now + IDLE_LIMIT), "counted from the first report");
        s.open_windows(Child::Web, 1, now + Duration::from_secs(90));
        assert!(s.tick(now + IDLE_LIMIT).is_empty());
        s.open_windows(Child::Web, 0, now);
        // asked for again just before the limit: it stays
        s.ask(Child::Web, open(FINDER), now);
        assert_eq!(s.next_deadline(), None);
        s.open_windows(Child::Web, 0, now);
        assert_eq!(s.tick(now + IDLE_LIMIT), [Action::Send(Child::Web, Command::Quit)]);
        // asked while it leaves: a new one is started when it is gone
        assert!(s.ask(Child::Web, open(FINDER), now + IDLE_LIMIT).is_empty());
        assert_eq!(s.exited(Child::Web, 9, Some(0), now + IDLE_LIMIT), [Action::Surfaces, Action::Launch(Child::Web)]);
    }

    #[test]
    fn an_app_that_is_not_in_this_build_is_reported_once() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        let app = Child::App(AppId::Notes);
        s.ask(app, open(FINDER), now);
        s.launched(app, 2);
        let actions = s.exited(app, 2, Some(EXIT_UNAVAILABLE), now);
        assert!(matches!(&actions[..], [Action::Surfaces, Action::Notify(text)] if text.contains("Notes")), "{actions:?}");
        assert!(s.next_deadline().is_none());
    }

    #[test]
    fn a_crashed_app_that_was_open_comes_back() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        let app = Child::App(AppId::Clock);
        running(&mut s, app, 2, now);
        assert_eq!(s.exited(app, 2, Some(1), now), [Action::Surfaces, Action::Later(app, Duration::from_secs(1))]);
        assert_eq!(s.retry(app, now), [Action::Launch(app)]);
        s.launched(app, 3);
        assert_eq!(s.connected(app, 3, settings()), [Action::Send(app, settings())]);
    }

    #[test]
    fn a_closed_app_is_gone_and_one_asked_for_while_it_left_starts_anew() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        let app = Child::App(AppId::Settings);
        running(&mut s, app, 2, now);
        s.disconnected(app, now);
        assert_eq!(s.exited(app, 2, Some(0), now), [Action::Surfaces], "no restart, no failure");
        assert!(s.next_deadline().is_none());
        running(&mut s, app, 3, now);
        s.disconnected(app, now);
        assert!(s.ask(app, open(FINDER), now).is_empty(), "the old one is still leaving");
        assert_eq!(s.exited(app, 3, Some(0), now), [Action::Surfaces, Action::Launch(app)]);
        // ending cleanly before it ever connected is still a failure
        s.launched(app, 4);
        assert_eq!(s.exited(app, 4, Some(0), now), [Action::Surfaces, Action::Later(app, Duration::from_secs(1))]);
    }

    #[test]
    fn windows_of_apps_are_not_macify_surfaces() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Web, 30, now);
        running(&mut s, Child::Island, 20, now);
        running(&mut s, Child::App(AppId::Notes), 40, now);
        assert_eq!(s.surface_processes(), [20, 30]);
        assert_eq!(s.child_of(40), Some(Child::App(AppId::Notes)));
        assert_eq!(s.child_of(41), None);
        let mut running = s.running();
        running.sort_by_key(|child| child.exe());
        assert_eq!(running.len(), 3);
    }

    #[test]
    fn quitting_asks_everyone_and_starts_nobody() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 20, now);
        s.ask(Child::Web, open(FINDER), now);
        s.launched(Child::Web, 30);
        let actions = s.quit_all(now);
        assert!(actions.contains(&Action::Send(Child::Island, Command::Quit)) && actions.contains(&Action::Kill(Child::Web)));
        assert_eq!(s.exited(Child::Island, 20, Some(0), now), [Action::Surfaces]);
        assert_eq!(s.exited(Child::Web, 30, Some(1), now), [Action::Surfaces]);
        assert!(s.ask(Child::Web, open(FINDER), now).is_empty() && s.want_island(false, now).is_empty());
        assert!(s.next_deadline().is_none());
    }

    #[test]
    fn an_end_of_an_older_process_changes_nothing() {
        let (mut s, now) = (Supervisor::new(), Instant::now());
        running(&mut s, Child::Island, 50, now);
        assert!(s.exited(Child::Island, 49, Some(1), now).is_empty());
        assert_eq!(s.surface_processes(), [50]);
    }

    #[test]
    fn hello_roles_name_children() {
        assert_eq!(Child::of(Role::Island, None), Some(Child::Island));
        assert_eq!(Child::of(Role::App, Some(AppId::Music)), Some(Child::App(AppId::Music)));
        assert_eq!(Child::of(Role::App, None), None);
        assert_eq!(Child::of(Role::Web, Some(AppId::Music)), None);
        assert_eq!(Child::App(AppId::Music).args(), ["--app", "music"]);
    }
}
