//! Carries out what the [`Supervisor`] decides: starts the child programs, passes messages to them and ends them.
//! One thread owns all of it, so a caller (the compositor's frame loop included) only queues a job and never waits
//! for a program to start. The thread sleeps until a job arrives or a deadline passes.

use std::{
    collections::{HashMap, VecDeque},
    io,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    process::Command as Program,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use macify_core::{log, settings};
use macify_ipc::{AppId, Command, Message, Peer, Window, connection::Connection};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::TerminateProcess,
    UI::WindowsAndMessaging::{AllowSetForegroundWindow, GetWindowThreadProcessId},
};

use crate::supervisor::{Action, Child, Supervisor};

/// Settings changes closer together than this are sent once (a slider being dragged changes them many times a second).
const SETTINGS_PAUSE: Duration = Duration::from_millis(30);

/// How a child's program is started.
pub type Starter = Box<dyn Fn(Child) -> Program + Send>;

/// The programs next to `macify.exe`, told where to connect.
pub fn starter(folder: PathBuf, pipe: String) -> Starter {
    Box::new(move |child| {
        let mut program = Program::new(folder.join(child.exe()));
        program.args(child.args()).args(["--ipc", &pipe, "--shell", &std::process::id().to_string()]);
        program
    })
}

enum Job {
    Ask(Child, Command),
    WantIsland(bool),
    Expects(Child, u32, Sender<bool>),
    Connected(Peer),
    Disconnected(u64),
    OpenWindows(u64, u32),
    Exclude(isize, bool),
    Settings,
    Exited(Child, u32, Option<i32>),
    Shutdown(Duration, Sender<()>),
}

/// The handle of the thread that runs the children. Cheap to clone; every method returns at once unless it says so.
#[derive(Clone)]
pub struct Children {
    jobs: Sender<Job>,
}

impl Children {
    pub fn start(starter: Starter) -> io::Result<Children> {
        let (jobs, queue) = mpsc::channel();
        let actor = Actor {
            plan: Supervisor::new(),
            starter,
            processes: HashMap::new(),
            peers: HashMap::new(),
            retries: Vec::new(),
            settings_due: None,
            jobs: jobs.clone(),
        };
        thread::Builder::new().name("macify-children".into()).spawn(move || actor.run(queue))?;
        Ok(Children { jobs })
    }

    fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Show a window, starting the process that makes it first if needed.
    pub fn open(&self, window: Window) {
        self.send(Job::Ask(host_of(&window, web_ui()), Command::Open { window }));
    }

    /// Start an app (only tests ask for apps this version does not have).
    #[cfg(test)]
    pub fn ask_app(&self, app: AppId) {
        self.send(Job::Ask(Child::App(app), Command::Open { window: Window::Settings { panel: None } }));
    }

    pub fn island_timer(&self, seconds: u32) {
        self.send(Job::Ask(Child::Island, Command::IslandTimer { seconds }));
    }

    /// Keep the island running (or not), as the setting says.
    pub fn want_island(&self, wanted: bool) {
        self.send(Job::WantIsland(wanted));
    }

    /// Whether the process `pid` is the `child` that was started and has not connected yet. Waits for the answer.
    pub fn expects(&self, child: Child, pid: u32) -> bool {
        let (answer, answered) = mpsc::channel();
        self.send(Job::Expects(child, pid, answer));
        answered.recv_timeout(Duration::from_secs(5)).unwrap_or(false)
    }

    pub fn connected(&self, peer: Peer) {
        self.send(Job::Connected(peer));
    }

    pub fn disconnected(&self, peer: u64) {
        self.send(Job::Disconnected(peer));
    }

    pub fn open_windows(&self, peer: u64, open: u32) {
        self.send(Job::OpenWindows(peer, open));
    }

    /// The glass under another process's window needs that window kept out of screen capture (or let back in).
    pub fn exclude(&self, window: isize, excluded: bool) {
        self.send(Job::Exclude(window, excluded));
    }

    /// The settings changed: every child gets them.
    pub fn settings_changed(&self) {
        self.send(Job::Settings);
    }

    /// Ask every child to quit, wait for them at most `limit`, then end those left. Waits until that is done.
    pub fn shutdown(&self, limit: Duration) {
        let (done, finished) = mpsc::channel();
        self.send(Job::Shutdown(limit, done));
        let _ = finished.recv_timeout(limit + Duration::from_secs(2));
    }
}

/// Whether the old web screens are shown in place of the native ones, for comparing them (until PLAN.md phase 4).
pub fn web_ui() -> bool {
    static WEB: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WEB.get_or_init(|| std::env::var_os("MACIFY_WEB_UI").is_some_and(|value| value == "1"))
}

/// The process that makes a window: Settings is a native app, what is still a web page comes from the web host.
fn host_of(window: &Window, web: bool) -> Child {
    match window {
        Window::Settings { .. } if !web => Child::App(AppId::Settings),
        _ => Child::Web,
    }
}

struct Process {
    pid: u32,
    /// Owned by the thread that waits for the process, which also ends the entry here before closing it.
    program: std::sync::Arc<std::process::Child>,
}

impl Process {
    fn end(&self) {
        // the handle stays open while `program` is alive, so it cannot name another process
        let handle = HANDLE(self.program.as_raw_handle());
        if let Err(error) = unsafe { TerminateProcess(handle, 1) } {
            log::warn(format!("could not end process {}: {error}", self.pid));
        }
    }
}

struct Actor {
    plan: Supervisor,
    starter: Starter,
    processes: HashMap<Child, Process>,
    peers: HashMap<u64, (Child, u32, Connection)>,
    retries: Vec<(Instant, Child)>,
    settings_due: Option<Instant>,
    jobs: Sender<Job>,
}

impl Actor {
    fn run(mut self, queue: Receiver<Job>) {
        loop {
            let due = self
                .plan
                .next_deadline()
                .into_iter()
                .chain(self.retries.iter().map(|&(at, _)| at))
                .chain(self.settings_due)
                .min();
            let job = match due {
                Some(at) => match queue.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(job) => Some(job),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match queue.recv() {
                    Ok(job) => Some(job),
                    Err(_) => return,
                },
            };
            match job {
                Some(Job::Shutdown(limit, done)) => {
                    self.leave(&queue, limit);
                    let _ = done.send(());
                    return;
                }
                Some(job) => self.handle(job),
                None => {}
            }
            self.timers();
        }
    }

    fn handle(&mut self, job: Job) {
        let now = Instant::now();
        let actions = match job {
            Job::Ask(child, command) => self.plan.ask(child, command, now),
            Job::WantIsland(wanted) => self.plan.want_island(wanted, now),
            Job::Expects(child, pid, answer) => {
                let _ = answer.send(self.plan.expects(child, pid));
                Vec::new()
            }
            Job::Connected(peer) => {
                let Some(child) = Child::of(peer.role, peer.app) else {
                    peer.connection.abort();
                    return;
                };
                if !self.plan.expects(child, peer.pid) {
                    // it was switched off while it connected
                    peer.connection.send(&Message::Command { command: Command::Quit });
                    peer.connection.close();
                    return;
                }
                self.peers.insert(peer.id, (child, peer.pid, peer.connection.clone()));
                log::info(format!("{} connected (process {})", child.exe(), peer.pid));
                self.plan.connected(child, peer.pid, settings_command())
            }
            Job::Disconnected(id) => {
                if let Some((child, pid, _)) = self.peers.remove(&id)
                    && self.processes.get(&child).is_some_and(|process| process.pid == pid)
                {
                    self.plan.disconnected(child, now);
                }
                Vec::new()
            }
            Job::OpenWindows(id, open) => {
                if let Some(&(child, _, _)) = self.peers.get(&id) {
                    self.plan.open_windows(child, open, now);
                }
                Vec::new()
            }
            Job::Exclude(window, excluded) => {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(windows::Win32::Foundation::HWND(window as _), Some(&mut pid)) };
                match self.plan.child_of(pid) {
                    Some(child) => vec![Action::Send(child, Command::Exclude { window: window as i64, excluded })],
                    None => Vec::new(),
                }
            }
            Job::Settings => {
                self.settings_due.get_or_insert(now + SETTINGS_PAUSE);
                Vec::new()
            }
            Job::Exited(child, pid, code) => {
                if self.processes.get(&child).is_some_and(|process| process.pid == pid) {
                    self.processes.remove(&child);
                }
                self.peers.retain(|_, (of, own, _)| !(*of == child && *own == pid));
                log::info(format!("{} ended (process {pid}, exit code {code:?})", child.exe()));
                self.plan.exited(child, pid, code, now)
            }
            Job::Shutdown(..) => Vec::new(),
        };
        self.perform(actions);
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if self.settings_due.is_some_and(|due| now >= due) {
            self.settings_due = None;
            let message = Message::Command { command: settings_command() };
            for (_, _, connection) in self.peers.values() {
                connection.send(&message);
            }
        }
        let due: Vec<Child> = self.retries.iter().filter(|&&(at, _)| now >= at).map(|&(_, child)| child).collect();
        self.retries.retain(|&(at, _)| now < at);
        for child in due {
            let actions = self.plan.retry(child, now);
            self.perform(actions);
        }
        if self.plan.next_deadline().is_some_and(|deadline| now >= deadline) {
            let actions = self.plan.tick(now);
            self.perform(actions);
        }
    }

    fn perform(&mut self, actions: Vec<Action>) {
        let mut queue: VecDeque<Action> = actions.into();
        while let Some(action) = queue.pop_front() {
            match action {
                Action::Launch(child) => match self.spawn(child) {
                    Ok(process) => {
                        let pid = process.pid;
                        log::info(format!("started {} (process {pid})", child.exe()));
                        self.processes.insert(child, process);
                        queue.extend(self.plan.launched(child, pid));
                    }
                    Err(error) => {
                        log::error(format!("could not start {}: {error}", child.exe()));
                        queue.extend(self.plan.launch_failed(child, Instant::now()));
                    }
                },
                Action::Send(child, command) => {
                    let message = Message::Command { command };
                    for (of, _, connection) in self.peers.values() {
                        if *of == child {
                            connection.send(&message);
                        }
                    }
                }
                Action::AllowForeground(child) => {
                    if let Some(process) = self.processes.get(&child) {
                        let _ = unsafe { AllowSetForegroundWindow(process.pid) };
                    }
                }
                Action::Kill(child) => {
                    if let Some(process) = self.processes.get(&child) {
                        process.end();
                    }
                }
                Action::Later(child, delay) => self.retries.push((Instant::now() + delay, child)),
                Action::Surfaces => macify_winshell::apps::set_surface_processes(&self.plan.surface_processes()),
                Action::Notify(text) => macify_compositor::notify("", "Macify", &text),
            }
        }
    }

    fn spawn(&self, child: Child) -> io::Result<Process> {
        let program = std::sync::Arc::new((self.starter)(child).spawn()?);
        let pid = program.id();
        let jobs = self.jobs.clone();
        let watched = program.clone();
        thread::Builder::new().name("macify-child".into()).spawn(move || {
            let code = wait(&watched);
            drop(watched);
            let _ = jobs.send(Job::Exited(child, pid, code));
        })?;
        Ok(Process { pid, program })
    }

    /// Macify is leaving: ask everyone to quit, give them `limit`, end the rest.
    fn leave(&mut self, queue: &Receiver<Job>, limit: Duration) {
        let actions = self.plan.quit_all(Instant::now());
        self.perform(actions);
        let end = Instant::now() + limit;
        while !self.processes.is_empty() {
            match queue.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(job @ (Job::Exited(..) | Job::Disconnected(_))) => self.handle(job),
                Ok(Job::Connected(peer)) => {
                    peer.connection.send(&Message::Command { command: Command::Quit });
                    peer.connection.close();
                }
                Ok(Job::Expects(_, _, answer)) => {
                    let _ = answer.send(false);
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        for process in self.processes.values() {
            log::warn(format!("process {} did not quit in time; ending it", process.pid));
            process.end();
        }
    }
}

fn settings_command() -> Command {
    Command::Settings { settings: serde_json::to_value(settings::get()).unwrap_or_default() }
}

/// Wait for the process behind `program` to end, without taking it (the actor may need its handle to end it).
fn wait(program: &std::process::Child) -> Option<i32> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    let handle = HANDLE(program.as_raw_handle());
    unsafe {
        WaitForSingleObject(handle, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(handle, &mut code).ok()?;
        Some(code as i32)
    }
}

#[cfg(test)]
mod tests {
    //! The supervisor with real processes: this test binary is started as the island and talks over a real pipe.

    use super::*;
    use std::sync::Arc;

    use macify_core::settings::Settings;
    use macify_ipc::{Call, Client, Event, Handler, Hello, Role, Server, client::Received, pipe};

    #[test]
    fn settings_is_native_unless_the_web_screens_are_asked_for() {
        let settings = Window::Settings { panel: Some("dock".into()) };
        assert_eq!(host_of(&settings, false), Child::App(AppId::Settings));
        assert_eq!(host_of(&settings, true), Child::Web);
        assert_eq!(host_of(&Window::Finder { path: None }, false), Child::Web);
    }

    const CHILD: &str = "MACIFY_SHELL_TEST_CHILD";
    const WAIT: Duration = Duration::from_secs(20);

    /// What the test binary does when started as a child: connect, report each start in a file, and obey.
    #[test]
    fn fake_child() {
        let Ok(spec) = std::env::var(CHILD) else { return };
        let mut words = spec.splitn(3, '|');
        let (pipe, shell, report) = (words.next().unwrap(), words.next().unwrap().parse().unwrap(), words.next().unwrap());
        let welcomed = Client::connect(pipe, shell, Role::Island, None).unwrap();
        // one line per start, so the test sees restarts
        let note = |line: &str| {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).create(true).open(report).unwrap();
            writeln!(file, "{line} {}", std::process::id()).unwrap();
        };
        note("started");
        for received in welcomed.received {
            match received {
                Received::Command(Command::IslandTimer { seconds: 13 }) => std::process::exit(7),
                Received::Command(Command::IslandTimer { .. }) => note("timer"),
                Received::Command(Command::Quit) | Received::Closed => break,
                Received::Command(_) => {}
            }
        }
        note("quit");
    }

    fn lines(report: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(report).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    fn wait_for(report: &std::path::Path, what: &str, count: usize) {
        let start = Instant::now();
        while lines(report).iter().filter(|line| line.starts_with(what)).count() < count {
            assert!(start.elapsed() < WAIT, "waiting for {count} x {what}: {:?}", lines(report));
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Records who connected and who left, and otherwise is the shell's handler.
    struct Watched {
        shell: crate::ipc::Shell,
        seen: std::sync::Mutex<std::sync::mpsc::Sender<(Option<Role>, u64)>>,
    }

    impl Handler for Watched {
        fn welcome(&self, hello: &Hello) -> Result<serde_json::Value, String> {
            self.shell.welcome(hello)
        }
        fn connected(&self, peer: Peer) {
            let _ = self.seen.lock().unwrap().send((Some(peer.role), peer.id));
            self.shell.connected(peer);
        }
        fn call(&self, peer: u64, call: Call) -> Result<serde_json::Value, String> {
            self.shell.call(peer, call)
        }
        fn event(&self, peer: u64, event: Event) {
            self.shell.event(peer, event);
        }
        fn disconnected(&self, peer: u64) {
            let _ = self.seen.lock().unwrap().send((None, peer));
            self.shell.disconnected(peer);
        }
    }

    /// The real programs, as built: they connect to a real pipe, take the settings and leave when asked, without
    /// showing anything (`--smoke`). Run after `cargo build`:
    /// `cargo test -p macify -- --ignored the_built_programs`
    #[test]
    #[ignore = "needs the built programs (cargo build first)"]
    fn the_built_programs_connect_and_leave_when_asked() {
        settings::init_mirror(Settings::default());
        // this test binary is target/<profile>/deps/macify-<hash>.exe
        let folder = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().to_owned();
        for child in [Child::Island, Child::Web, Child::App(AppId::Notes)] {
            assert!(folder.join(child.exe()).is_file(), "build {} first", child.exe());
        }
        let name = pipe::unique_name("Macify.test");
        let normal = starter(folder, name.clone());
        let children = Children::start(Box::new(move |child| {
            let mut program = normal(child);
            // nothing is shown
            program.arg("--smoke");
            program
        }))
        .unwrap();
        let (sender, seen) = std::sync::mpsc::channel();
        let shell = crate::ipc::Shell::new(children.clone());
        let server = Server::start(&name, Arc::new(Watched { shell, seen: std::sync::Mutex::new(sender) })).unwrap();

        children.want_island(true);
        children.open(Window::Finder { path: None });
        children.open(Window::Settings { panel: None });
        let mut roles = Vec::new();
        while roles.len() < 3 {
            let (role, _) = seen.recv_timeout(WAIT).expect("all three connect");
            roles.push(role.expect("nobody leaves yet"));
        }
        assert!([Role::Island, Role::Web, Role::App].iter().all(|role| roles.contains(role)), "{roles:?}");

        // an app that is not in this build connects and says so by leaving
        children.ask_app(AppId::Notes);
        assert_eq!(seen.recv_timeout(WAIT).unwrap().0, Some(Role::App));
        assert_eq!(seen.recv_timeout(WAIT).unwrap().0, None);

        // the island leaves when it is switched off, the windows when the shell leaves
        children.want_island(false);
        assert_eq!(seen.recv_timeout(WAIT).expect("the island leaves").0, None);
        let started = Instant::now();
        children.shutdown(Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_secs(8), "the windows left by themselves, not ended");
        for _ in 0..2 {
            assert_eq!(seen.recv_timeout(WAIT).expect("Settings and the window host leave").0, None);
        }
        drop(server);
    }

    #[test]
    fn the_island_is_started_restarted_after_a_crash_and_quit() {
        settings::init_mirror(Settings::default());
        let report = std::env::temp_dir().join(format!("macify-shell-children-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&report);
        let name = pipe::unique_name("Macify.test");
        let spec = format!("{name}|{}|{}", std::process::id(), report.display());
        let children = Children::start(Box::new(move |_| {
            let mut program = Program::new(std::env::current_exe().unwrap());
            program
                .args(["--exact", "children::tests::fake_child", "--nocapture", "--test-threads=1"])
                .env(CHILD, &spec)
                .stdout(std::process::Stdio::null());
            program
        }))
        .unwrap();
        let server = Server::start(&name, Arc::new(crate::ipc::Shell::new(children.clone()))).unwrap();

        children.want_island(true);
        wait_for(&report, "started", 1);
        children.island_timer(60);
        wait_for(&report, "timer", 1);

        // the island crashes: the shell notices and starts it again after a second
        children.island_timer(13);
        wait_for(&report, "started", 2);
        let pids: Vec<String> = lines(&report).iter().filter(|line| line.starts_with("started")).cloned().collect();
        assert_ne!(pids[0], pids[1], "a new process");

        // switched off: asked to quit, and it does
        children.want_island(false);
        wait_for(&report, "quit", 1);

        children.want_island(true);
        wait_for(&report, "started", 3);
        children.shutdown(Duration::from_secs(5));
        wait_for(&report, "quit", 2);
        drop(server);
        let _ = std::fs::remove_file(report);
    }
}
