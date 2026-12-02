//! What the children ask of the shell. Each child may only do what its job needs: the island nothing but report,
//! an app also change settings and show notifications.

use std::{
    collections::HashMap,
    sync::{PoisonError, RwLock},
};

use macify_core::settings;
use macify_ipc::{Call, Event, Handler, Hello, Peer};
use serde_json::Value;

use crate::{children::Children, supervisor::Child};

pub struct Shell {
    children: Children,
    /// The child of each greeted connection.
    peers: RwLock<HashMap<u64, Child>>,
}

impl Shell {
    pub fn new(children: Children) -> Self {
        Self { children, peers: Default::default() }
    }

    fn peer(&self, id: u64) -> Option<Child> {
        self.peers.read().unwrap_or_else(PoisonError::into_inner).get(&id).copied()
    }
}

fn to_value(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn answer(child: Child, call: Call) -> Result<Value, String> {
    match (child, call) {
        (Child::App(_), Call::SettingsSet { path, value }) => to_value(settings::global().set_path(&path, value)?),
        (Child::App(_), Call::SettingsReset { section }) => to_value(settings::global().reset_section(&section)?),
        (Child::Island, _) => Err("this process may not ask for that".into()),
    }
}

impl Handler for Shell {
    fn welcome(&self, hello: &Hello) -> Result<Value, String> {
        let child = Child::of(hello.role, hello.app).ok_or("not a process of Macify")?;
        if !self.children.expects(child, hello.pid) {
            return Err("Macify did not start this process".into());
        }
        to_value(settings::get())
    }

    fn connected(&self, peer: Peer) {
        if let Some(child) = Child::of(peer.role, peer.app) {
            self.peers.write().unwrap_or_else(PoisonError::into_inner).insert(peer.id, child);
        }
        self.children.connected(peer);
    }

    fn call(&self, peer: u64, call: Call) -> Result<Value, String> {
        let child = self.peer(peer).ok_or("not connected")?;
        answer(child, call)
    }

    fn event(&self, peer: u64, event: Event) {
        let Some(child) = self.peer(peer) else { return };
        match event {
            Event::Notify { app, title, body } => {
                if child != Child::Island {
                    macify_compositor::notify(&app, &title, &body);
                }
            }
        }
    }

    fn disconnected(&self, peer: u64) {
        self.peers.write().unwrap_or_else(PoisonError::into_inner).remove(&peer);
        self.children.disconnected(peer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_may_ask_for_nothing() {
        for call in [Call::SettingsSet { path: "dock.size".into(), value: 1.into() }, Call::SettingsReset { section: "dock".into() }] {
            assert!(answer(Child::Island, call).is_err());
        }
    }
}
