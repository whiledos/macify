//! The channel between two real processes: this test binary starts itself as the child.

use std::{
    process::Command,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use macify_ipc::{
    Call, Command as Order, Event, Handler, Hello, Peer, Role, Server, client::Received, message::Message, pipe,
};
use serde_json::{Value, json};

const CHILD: &str = "MACIFY_IPC_TEST_CHILD";
const WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq)]
enum Seen {
    Connected(u32),
    Call(Call),
    Event(Event),
    Gone,
}

struct Shell {
    seen: Mutex<mpsc::Sender<Seen>>,
    peer: Mutex<Option<Peer>>,
    /// The role this shell lets in.
    expects: Role,
}

impl Shell {
    fn note(&self, seen: Seen) {
        let _ = self.seen.lock().unwrap().send(seen);
    }
}

impl Handler for Shell {
    fn welcome(&self, hello: &Hello) -> Result<Value, String> {
        if hello.role == self.expects { Ok(json!({ "welcome": hello.pid })) } else { Err("not expected".into()) }
    }

    fn connected(&self, peer: Peer) {
        let pid = peer.pid;
        *self.peer.lock().unwrap() = Some(peer);
        self.note(Seen::Connected(pid));
    }

    fn call(&self, _: u64, call: Call) -> Result<Value, String> {
        self.note(Seen::Call(call.clone()));
        match call {
            Call::SettingsReset { section } => Ok(json!([format!("reset {section}")])),
            _ => Err("not here".into()),
        }
    }

    fn event(&self, _: u64, event: Event) {
        self.note(Seen::Event(event));
    }

    fn disconnected(&self, _: u64) {
        self.note(Seen::Gone);
    }
}

fn shell(expects: Role) -> (Server, Arc<Shell>, mpsc::Receiver<Seen>) {
    let (sender, seen) = mpsc::channel();
    let handler = Arc::new(Shell { seen: Mutex::new(sender), peer: Mutex::new(None), expects });
    let server = Server::start(&pipe::unique_name("Macify.test"), handler.clone()).unwrap();
    (server, handler, seen)
}

fn note() -> Event {
    Event::Notify { app: "Island".into(), title: "x".into(), body: String::new() }
}

fn child(mode: &str, pipe: &str) -> std::process::Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_process", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{mode} {} {pipe}", std::process::id()))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// What the test binary does when started as a child. Without the variable it is an empty test.
#[test]
fn child_process() {
    let Ok(spec) = std::env::var(CHILD) else { return };
    let mut words = spec.splitn(3, ' ');
    let (mode, shell, pipe) = (words.next().unwrap(), words.next().unwrap().parse().unwrap(), words.next().unwrap());
    let connected = macify_ipc::Client::connect(pipe, shell, Role::Island, None);
    if mode == "refused" {
        assert!(connected.err().unwrap().contains("not expected"));
        return;
    }
    let welcomed = connected.unwrap();
    assert_eq!(welcomed.settings, json!({ "welcome": std::process::id() }));
    let client = welcomed.client;
    match mode {
        "talk" => {
            assert_eq!(client.call(Call::SettingsReset { section: "x".into() }), Ok(json!(["reset x"])));
            assert_eq!(client.call(Call::SettingsSet { path: "a".into(), value: json!(1) }), Err("not here".into()));
            client.event(note());
            assert_eq!(welcomed.received.recv_timeout(WAIT).unwrap(), Received::Command(Order::IslandTimer { seconds: 60 }));
            assert_eq!(welcomed.received.recv_timeout(WAIT).unwrap(), Received::Command(Order::Quit));
        }
        // the shell is killed or goes away: the child is told
        "wait" => {
            // Server::connected only means Welcome was queued. Acknowledge receiving
            // it so abort() tests a broken live connection, not a cancelled handshake.
            client.event(note());
            assert_eq!(welcomed.received.recv_timeout(WAIT).unwrap(), Received::Closed);
        }
        "die" => std::process::exit(3),
        other => panic!("unknown mode {other}"),
    }
}

#[test]
fn a_child_calls_reports_and_obeys() {
    let (server, handler, seen) = shell(Role::Island);
    let mut process = child("talk", server.name());
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Connected(process.id()));
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Call(Call::SettingsReset { section: "x".into() }));
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Call(Call::SettingsSet { path: "a".into(), value: json!(1) }));
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Event(note()));
    let peer = handler.peer.lock().unwrap().clone().unwrap();
    assert!(peer.connection.send(&Message::Command { command: Order::IslandTimer { seconds: 60 } }));
    assert!(peer.connection.send(&Message::Command { command: Order::Quit }));
    assert!(process.wait().unwrap().success(), "the child saw what it expected");
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Gone);
    assert!(!peer.connection.send(&Message::Command { command: Order::Quit }), "closed after the child left");
}

#[test]
fn a_child_that_dies_is_noticed_and_the_shell_keeps_serving() {
    let (server, _handler, seen) = shell(Role::Island);
    let mut process = child("die", server.name());
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Connected(process.id()));
    assert_eq!(process.wait().unwrap().code(), Some(3));
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Gone);
    let mut next = child("talk", server.name());
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Connected(next.id()));
    next.kill().unwrap();
    let _ = next.wait();
}

#[test]
fn an_unexpected_process_is_turned_away() {
    let (server, _handler, seen) = shell(Role::App);
    let mut process = child("refused", server.name());
    assert!(process.wait().unwrap().success());
    assert!(seen.try_recv().is_err(), "never counted as connected");
}

#[test]
fn a_child_is_told_when_the_shell_lets_go() {
    let (server, handler, seen) = shell(Role::Island);
    let mut process = child("wait", server.name());
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Connected(process.id()));
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Event(note()));
    handler.peer.lock().unwrap().take().unwrap().connection.abort();
    assert!(process.wait().unwrap().success());
    assert_eq!(seen.recv_timeout(WAIT).unwrap(), Seen::Gone);
}
