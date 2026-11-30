//! The shell's side: accepts children, greets them and passes on what they say.

use std::{
    io,
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::Value;

use crate::{
    apps::AppId,
    connection::Connection,
    message::{Call, Event, Hello, Incoming, Message, PROTOCOL, Role},
    pipe::{Listener, Pipe},
};

/// A child must say hello within this time of connecting.
const HELLO: Duration = Duration::from_secs(5);

/// A greeted child.
#[derive(Clone)]
pub struct Peer {
    /// Unique for this server's lifetime.
    pub id: u64,
    pub role: Role,
    pub pid: u32,
    pub app: Option<AppId>,
    pub connection: Connection,
}

/// What the shell does with its children. Called on a thread per child.
pub trait Handler: Send + Sync + 'static {
    /// Let a newcomer in (`Ok` holds the settings it is welcomed with) or say why not. `hello.pid` is already known
    /// to be the process at the other end.
    fn welcome(&self, hello: &Hello) -> Result<Value, String>;
    fn connected(&self, peer: Peer);
    fn call(&self, peer: u64, call: Call) -> Result<Value, String>;
    fn event(&self, peer: u64, event: Event);
    fn disconnected(&self, peer: u64);
}

pub struct Server {
    listener: Arc<Listener>,
    name: String,
    accepting: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(name: &str, handler: Arc<dyn Handler>) -> io::Result<Server> {
        let listener = Arc::new(Listener::bind(name)?);
        let accepting = thread::Builder::new().name("macify-ipc-accept".into()).spawn({
            let listener = listener.clone();
            move || {
                let mut next = 1;
                let mut failures = 0;
                loop {
                    match listener.accept() {
                        Ok(Some(pipe)) => {
                            failures = 0;
                            if let Err(error) = serve(next, pipe, handler.clone()) {
                                macify_core::log::error(format!("ipc: could not serve a process: {error}"));
                            }
                            next += 1;
                        }
                        Ok(None) => return,
                        Err(error) => {
                            macify_core::log::warn(format!("ipc: {error}"));
                            failures += 1;
                            if failures > 20 {
                                macify_core::log::error("ipc: the pipe keeps failing; no more processes can connect");
                                return;
                            }
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            }
        })?;
        Ok(Server { listener, name: name.to_owned(), accepting: Some(accepting) })
    }

    /// What children are given to connect to.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.listener.stop();
        if let Some(thread) = self.accepting.take() {
            let _ = thread.join();
        }
    }
}

enum Step {
    Incoming(Incoming),
    Closed,
}

fn serve(id: u64, pipe: Pipe, handler: Arc<dyn Handler>) -> io::Result<()> {
    let process = pipe.client_process();
    let (steps, next) = mpsc::channel();
    let closed = steps.clone();
    let connection = Connection::start(
        pipe,
        "macify-ipc",
        move |incoming| {
            let _ = steps.send(Step::Incoming(incoming));
        },
        move || {
            let _ = closed.send(Step::Closed);
        },
    )?;
    thread::Builder::new().name("macify-ipc-child".into()).spawn(move || {
        let refuse = |reason: String| {
            macify_core::log::warn(format!("ipc: refused a process: {reason}"));
            connection.send(&Message::Reject { reason });
            connection.close();
        };
        let hello = match next.recv_timeout(HELLO) {
            Ok(Step::Incoming(Incoming::Message(message))) => match *message {
                Message::Hello(hello) => hello,
                _ => return refuse("it did not say hello first".into()),
            },
            Ok(Step::Incoming(_)) => return refuse("its first message could not be read".into()),
            Ok(Step::Closed) => return,
            Err(_) => return refuse("it did not say hello".into()),
        };
        if hello.protocol != PROTOCOL {
            return refuse(format!("it speaks protocol {}, this Macify {PROTOCOL}", hello.protocol));
        }
        if process != Some(hello.pid) {
            return refuse("it is not the process it says it is".into());
        }
        let settings = match handler.welcome(&hello) {
            Ok(settings) => settings,
            Err(reason) => return refuse(reason),
        };
        connection.send(&Message::Welcome { protocol: PROTOCOL, version: env!("CARGO_PKG_VERSION").into(), settings });
        handler.connected(Peer { id, role: hello.role, pid: hello.pid, app: hello.app, connection: connection.clone() });
        for step in next {
            let incoming = match step {
                Step::Incoming(incoming) => incoming,
                Step::Closed => break,
            };
            match incoming {
                Incoming::Message(message) => match *message {
                    Message::Call { id: call_id, call } => {
                        let result = handler.call(id, call);
                        connection.send(&Message::Reply { id: call_id, result });
                    }
                    Message::Event { event } => handler.event(id, event),
                    Message::Hello(_) | Message::Welcome { .. } | Message::Reject { .. } | Message::Command { .. } | Message::Reply { .. } => {
                        macify_core::log::warn("ipc: a process sent a message that only the shell sends");
                    }
                },
                Incoming::Unknown { id: Some(call_id), .. } => {
                    connection.send(&Message::Reply { id: call_id, result: Err("unknown request".into()) });
                }
                Incoming::Unknown { kind, .. } => macify_core::log::warn(format!("ipc: skipped an unknown message ({kind})")),
                Incoming::Garbage => {}
            }
        }
        handler.disconnected(id);
    })?;
    Ok(())
}
