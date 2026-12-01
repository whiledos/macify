//! `--app settings`: the Settings app in this process. The shell owns the settings: changes made here go to it one
//! after another on a worker thread, and what it announces (including changes made elsewhere) comes back to the app.

use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use macify_core::{
    log,
    settings::{self, Settings},
};
use macify_ipc::{
    Call, Client, Command, Window,
    client::{Received, Welcomed, leave_soon},
};
use macify_settings::{Backend, Message, SettingsApp, system};
use macify_ui::{Hooks, Lang, Proxy, Size, Spec, Theme, Ui, WindowId, render::Driver};
use serde_json::Value;

/// Shown anyway if the shell asks for nothing this long after connecting.
const WAIT_FOR_OPEN: Duration = Duration::from_secs(3);

enum Job {
    Set(String, Value),
    Reset(String),
}

/// The newest value of each path, in the order the paths were first changed: a dragged slider sends many values and
/// only the last one matters. Nothing moves across a reset.
fn coalesce(jobs: impl IntoIterator<Item = Job>) -> VecDeque<Job> {
    let mut queue: VecDeque<Job> = VecDeque::new();
    for job in jobs {
        if let Job::Set(path, value) = &job {
            let same = queue
                .iter_mut()
                .rev()
                .take_while(|waiting| matches!(waiting, Job::Set(..)))
                .find(|waiting| matches!(waiting, Job::Set(waiting, _) if waiting == path));
            if let Some(Job::Set(_, old)) = same {
                old.clone_from(value);
                continue;
            }
        }
        queue.push_back(job);
    }
    queue
}

struct Shell {
    jobs: mpsc::Sender<Job>,
    proxy: Proxy,
    window: Arc<std::sync::OnceLock<WindowId>>,
}

impl Backend for Shell {
    fn set(&mut self, path: &str, value: Value) {
        let _ = self.jobs.send(Job::Set(path.to_owned(), value));
    }

    fn reset(&mut self, section: &str) {
        let _ = self.jobs.send(Job::Reset(section.to_owned()));
    }

    fn open(&mut self, target: &str) {
        let target = target.to_owned();
        // starting a program can take a moment
        thread::spawn(move || macify_winshell::apps::open(&target));
    }

    fn status(&mut self, page: &'static str) {
        let (proxy, window) = (self.proxy.clone(), self.window.clone());
        thread::spawn(move || {
            let facts = system::read(page);
            if let Some(&window) = window.get() {
                proxy.message(window, Message::Status { page, facts });
            }
        });
    }
}

/// The settings changed: the app and the window follow.
fn changed(proxy: &Proxy, window: WindowId, next: Settings) {
    settings::global().replace(next.clone());
    proxy.run(move |ui| {
        ui.set_theme(&Theme::current(&next), Lang::of(next.general.language));
        ui.message(window, Box::new(Message::Settings(Box::new(next))));
    });
}

fn send_changes(client: Arc<Client>, jobs: mpsc::Receiver<Job>, proxy: Proxy, window: WindowId) {
    while let Ok(first) = jobs.recv() {
        let mut waiting = coalesce(std::iter::once(first).chain(jobs.try_iter()));
        let mut latest = None;
        while let Some(job) = waiting.pop_front() {
            let call = match job {
                Job::Set(path, value) => Call::SettingsSet { path, value },
                Job::Reset(section) => Call::SettingsReset { section },
            };
            match client.call(call) {
                Ok(answer) => latest = settings::from_value(&answer),
                Err(error) => log::warn(format!("settings: {error}")),
            }
        }
        if let Some(next) = latest {
            changed(&proxy, window, next);
        }
    }
}

fn follow(received: mpsc::Receiver<Received>, proxy: Proxy, window: WindowId, smoke: bool) {
    for message in received {
        match message {
            Received::Command(Command::Settings { settings: sent }) => {
                if let Some(next) = settings::from_value(&sent) {
                    changed(&proxy, window, next);
                }
            }
            Received::Command(Command::Open { window: Window::Settings { panel } }) if !smoke => proxy.run(move |ui| {
                if let Some(panel) = panel {
                    ui.message(window, Box::new(Message::Goto(panel)));
                }
                ui.show(window);
            }),
            Received::Command(Command::Quit) | Received::Closed => break,
            Received::Command(_) => {}
        }
    }
    leave_soon();
    proxy.quit();
}

/// Run until the window is closed or the shell says to quit. In a smoke test nothing is shown.
pub fn run(welcomed: Welcomed, smoke: bool) -> Result<(), String> {
    settings::init_mirror(settings::from_value(&welcomed.settings).unwrap_or_default());
    let current = settings::get();
    let client = Arc::new(welcomed.client);
    let ui = Ui::new(Driver::Hardware).map_err(|error| error.message())?;
    let window = Arc::new(std::sync::OnceLock::new());
    let (jobs, queue) = mpsc::channel();
    let backend = Shell { jobs, proxy: ui.proxy(), window: window.clone() };
    let app = SettingsApp::new(&current, Box::new(backend));
    let lang = Lang::of(current.general.language);
    let mut spec = Spec::window(lang.text("Macify Settings"), Size::new(macify_settings::SIZE.0, macify_settings::SIZE.1));
    spec.min = Size::new(macify_settings::MIN_SIZE.0, macify_settings::MIN_SIZE.1);
    let closing = client.clone();
    let hooks = Hooks {
        created: Some(Box::new(|hwnd| macify_winshell::apps::mark_settings(windows::Win32::Foundation::HWND(hwnd as *mut _)))),
        closed: Some(Box::new(move |ui: &Ui| {
            // the shell hears at once, so a new request starts a new window
            closing.close();
            ui.quit();
        })),
        ..Hooks::default()
    };
    let id = ui.open(spec, Box::new(app), Theme::current(&current), lang, hooks).map_err(|error| error.message())?;
    let _ = window.set(id);
    ui.on_system_change(|ui| {
        let current = settings::get();
        ui.set_theme(&Theme::current(&current), Lang::of(current.general.language));
    });

    let proxy = ui.proxy();
    let sender = client.clone();
    thread::spawn(move || send_changes(sender, queue, proxy, id));
    let proxy = ui.proxy();
    thread::spawn(move || follow(welcomed.received, proxy, id, smoke));
    if !smoke {
        let proxy = ui.proxy();
        thread::spawn(move || proxy.message(id, Message::Available(system::available())));
        let proxy = ui.proxy();
        thread::spawn(move || {
            thread::sleep(WAIT_FOR_OPEN);
            proxy.run(move |ui| {
                if !ui.visible(id) {
                    ui.show(id);
                }
            });
        });
    }
    ui.run();
    client.close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_slider_sends_its_last_value_only() {
        let set = |path: &str, value: i32| Job::Set(path.into(), value.into());
        let queue = coalesce([set("dock.size", 1), set("dock.autohide", 5), set("dock.size", 2), Job::Reset("dock".into()), set("dock.size", 3)]);
        let seen: Vec<String> = queue
            .iter()
            .map(|job| match job {
                Job::Set(path, value) => format!("{path}={value}"),
                Job::Reset(section) => format!("reset {section}"),
            })
            .collect();
        assert_eq!(seen, ["dock.size=2", "dock.autohide=5", "reset dock", "dock.size=3"]);
    }
}
