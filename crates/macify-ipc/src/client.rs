//! The side of a child process.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use serde_json::Value;

use crate::{
    apps::AppId,
    connection::Connection,
    message::{Call, Command, Event, Hello, Incoming, Message, PROTOCOL, Role},
    pipe,
};

const CONNECT: Duration = Duration::from_secs(5);
const WELCOME: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(5);
/// A child that has been told to leave and is still running after this long is ended.
const LEAVE: Duration = Duration::from_secs(6);

/// Call when the shell said to quit or went away: whatever a stuck window thread does, the process is gone soon.
pub fn leave_soon() {
    thread::spawn(|| {
        thread::sleep(LEAVE);
        macify_core::log::warn("did not leave in time; ending");
        std::process::exit(0);
    });
}

/// What comes from the shell after the welcome, in order. `Closed` is last: the shell is gone or let this process go.
#[derive(Debug, PartialEq)]
pub enum Received {
    Command(Command),
    Closed,
}

type Waiting = Arc<Mutex<HashMap<u64, Sender<Result<Value, String>>>>>;

fn lock(waiting: &Waiting) -> std::sync::MutexGuard<'_, HashMap<u64, Sender<Result<Value, String>>>> {
    waiting.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Client {
    connection: Connection,
    waiting: Waiting,
    next: AtomicU64,
}

/// A connected client, the settings it was welcomed with, and what the shell sends from then on.
pub struct Welcomed {
    pub client: Client,
    pub settings: Value,
    pub received: Receiver<Received>,
}

impl Client {
    /// Connect to the shell's pipe `name`, served by the process `shell`.
    pub fn connect(name: &str, shell: u32, role: Role, app: Option<AppId>) -> Result<Welcomed, String> {
        let pipe = pipe::connect(name, CONNECT).map_err(|error| format!("could not reach Macify: {error}"))?;
        if pipe.server_process() != Some(shell) {
            return Err("the pipe is not served by the Macify that started this process".into());
        }
        let waiting: Waiting = Default::default();
        let (welcome, welcomed) = mpsc::channel::<Result<Value, String>>();
        let (forward, received) = mpsc::channel();
        let connection = Connection::start(
            pipe,
            "macify-ipc",
            {
                let waiting = waiting.clone();
                let forward = forward.clone();
                move |incoming| match incoming {
                    Incoming::Message(message) => match *message {
                        Message::Welcome { protocol, settings, .. } => {
                            let _ = welcome.send(if protocol == PROTOCOL { Ok(settings) } else { Err(format!("Macify speaks protocol {protocol}, this process {PROTOCOL}")) });
                        }
                        Message::Reject { reason } => {
                            let _ = welcome.send(Err(reason));
                        }
                        Message::Command { command } => {
                            let _ = forward.send(Received::Command(command));
                        }
                        Message::Reply { id, result } => {
                            if let Some(waiter) = lock(&waiting).remove(&id) {
                                let _ = waiter.send(result);
                            }
                        }
                        Message::Hello(_) | Message::Call { .. } | Message::Event { .. } => {}
                    },
                    Incoming::Unknown { kind, .. } => macify_core::log::warn(format!("ipc: skipped an unknown message ({kind})")),
                    Incoming::Garbage => {}
                }
            },
            {
                let waiting = waiting.clone();
                move || {
                    // dropping the senders answers everyone still waiting
                    lock(&waiting).clear();
                    let _ = forward.send(Received::Closed);
                }
            },
        )
        .map_err(|error| error.to_string())?;
        let hello = Hello { protocol: PROTOCOL, role, pid: std::process::id(), version: env!("CARGO_PKG_VERSION").into(), app };
        connection.send(&Message::Hello(hello));
        let settings = match welcomed.recv_timeout(WELCOME) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => Err("Macify did not answer".into()),
            Err(RecvTimeoutError::Disconnected) => Err("Macify closed the connection".into()),
        };
        match settings {
            Ok(settings) => Ok(Welcomed { client: Client { connection, waiting, next: AtomicU64::new(1) }, settings, received }),
            Err(error) => {
                connection.abort();
                Err(error)
            }
        }
    }

    /// Ask the shell for something and wait for the answer (at most 5 s). Not to be called on the thread that
    /// handles [`Received`] commands if that thread must stay responsive.
    pub fn call(&self, call: Call) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = mpsc::channel();
        lock(&self.waiting).insert(id, answer);
        if !self.connection.send(&Message::Call { id, call }) {
            lock(&self.waiting).remove(&id);
            return Err("Macify is not connected".into());
        }
        match answered.recv_timeout(ANSWER) {
            Ok(result) => result,
            Err(error) => {
                lock(&self.waiting).remove(&id);
                Err(match error {
                    RecvTimeoutError::Timeout => "Macify did not answer".into(),
                    RecvTimeoutError::Disconnected => "Macify is not connected".into(),
                })
            }
        }
    }

    pub fn event(&self, event: Event) {
        self.connection.send(&Message::Event { event });
    }

    /// Send what is queued and end the connection.
    pub fn close(&self) {
        self.connection.close();
    }
}
