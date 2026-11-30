//! What the children ask of the shell. Each child may only do what its job needs: the island nothing but report,
//! the web window host also change settings, read the clipboard history and the notifications, and ask for glass
//! under its own windows.

use std::{
    collections::HashMap,
    sync::{PoisonError, RwLock},
};

use macify_compositor::{Region, Variant};
use macify_core::settings;
use macify_ipc::{Call, Event, Glass, Handler, Hello, Peer, message::MAX_REGIONS};
use serde_json::Value;
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};

use crate::{children::Children, supervisor::Child};

/// The clipboard entries a search shows.
const CLIPBOARD_HITS: usize = 20;

pub struct Shell {
    children: Children,
    /// The child and process of each greeted connection.
    peers: RwLock<HashMap<u64, (Child, u32)>>,
}

impl Shell {
    pub fn new(children: Children) -> Self {
        Self { children, peers: Default::default() }
    }

    fn peer(&self, id: u64) -> Option<(Child, u32)> {
        self.peers.read().unwrap_or_else(PoisonError::into_inner).get(&id).copied()
    }
}

fn to_value(value: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn answer(child: Child, call: Call) -> Result<Value, String> {
    match (child, call) {
        (Child::Web | Child::App(_), Call::SettingsSet { path, value }) => to_value(settings::global().set_path(&path, value)?),
        (Child::Web | Child::App(_), Call::SettingsReset { section }) => to_value(settings::global().reset_section(&section)?),
        (Child::Web, Call::ClipboardRecent { query }) => {
            to_value(macify_spotlight::clipboard::recent(&query).into_iter().take(CLIPBOARD_HITS).collect::<Vec<_>>())
        }
        (Child::Web, Call::NotificationHistory) => to_value(macify_notify::history()),
        (Child::Web, Call::ClearNotifications) => {
            macify_notify::clear_history();
            Ok(Value::Null)
        }
        _ => Err("this process may not ask for that".into()),
    }
}

/// One shape of glass in physical pixels, if it is a shape at all.
fn region(glass: Glass, scale: f32) -> Option<Region> {
    let finite = [glass.x, glass.y, glass.width, glass.height, glass.radius].iter().all(|v| v.is_finite());
    if !finite || glass.width < 1.0 || glass.height < 1.0 {
        return None;
    }
    let mut region = Region::new(
        [glass.x * scale, glass.y * scale, glass.width * scale, glass.height * scale],
        glass.radius.max(0.0) * scale,
    );
    region.variant = if glass.variant.as_deref() == Some("clear") { Variant::Clear } else { Variant::Regular };
    region.frost = glass.frost.filter(|v| v.is_finite());
    region.adapt = glass.adapt.filter(|v| v.is_finite()).unwrap_or(1.0);
    region.opacity = glass.opacity.filter(|v| v.is_finite()).unwrap_or(1.0);
    Some(region)
}

/// Whether the window belongs to the process.
fn owns(pid: u32, window: i64) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(HWND(window as isize as _), Some(&mut owner)) };
    owner == pid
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
            self.peers.write().unwrap_or_else(PoisonError::into_inner).insert(peer.id, (child, peer.pid));
        }
        self.children.connected(peer);
    }

    fn call(&self, peer: u64, call: Call) -> Result<Value, String> {
        let (child, _) = self.peer(peer).ok_or("not connected")?;
        answer(child, call)
    }

    fn event(&self, peer: u64, event: Event) {
        let Some((child, pid)) = self.peer(peer) else { return };
        match event {
            Event::GlassRegions { window, scale, regions } => {
                if child == Child::Web && scale.is_finite() && regions.len() <= MAX_REGIONS && owns(pid, window) {
                    let scale = scale.clamp(0.25, 8.0);
                    let regions = regions.into_iter().filter_map(|glass| region(glass, scale)).collect();
                    macify_compositor::set_glass_regions(window as isize, scale, regions);
                }
            }
            Event::Notify { app, title, body } => {
                if child != Child::Island {
                    macify_compositor::notify(&app, &title, &body);
                }
            }
            Event::Surfaces { open } => self.children.open_windows(peer, open),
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
        for call in [
            Call::SettingsSet { path: "dock.size".into(), value: 1.into() },
            Call::ClipboardRecent { query: String::new() },
            Call::NotificationHistory,
            Call::ClearNotifications,
        ] {
            assert!(answer(Child::Island, call).is_err());
        }
    }

    #[test]
    fn apps_get_neither_the_clipboard_nor_the_notifications() {
        let app = Child::App(macify_ipc::AppId::Notes);
        assert!(answer(app, Call::ClipboardRecent { query: String::new() }).is_err());
        assert!(answer(app, Call::NotificationHistory).is_err());
        assert!(answer(Child::Web, Call::ClipboardRecent { query: String::new() }).is_ok());
    }

    #[test]
    fn glass_is_scaled_and_nonsense_dropped() {
        let glass = |x: f32, width: f32| Glass { x, y: 2.0, width, height: 10.0, radius: -3.0, variant: Some("clear".into()), frost: Some(f32::NAN), adapt: None, opacity: Some(0.5) };
        let shape = region(glass(4.0, 20.0), 1.5).unwrap();
        assert_eq!(shape.rect, [6.0, 3.0, 30.0, 15.0]);
        assert_eq!((shape.radius, shape.frost, shape.adapt, shape.opacity), (0.0, None, 1.0, 0.5));
        assert_eq!(shape.variant, Variant::Clear);
        assert!(region(glass(4.0, 0.5), 1.0).is_none() && region(glass(f32::INFINITY, 20.0), 1.0).is_none());
    }

    #[test]
    fn a_window_is_only_its_owners() {
        // a handle that names no window belongs to nobody
        assert!(!owns(std::process::id(), 0));
        assert!(!owns(std::process::id(), 0x7fff_fff0));
    }
}
