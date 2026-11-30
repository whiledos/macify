//! The channel between the shell (`macify.exe`) and the other Macify processes (PLAN.md section 3).
//!
//! The shell listens on a named pipe that only the current user can open; each child connects, says what it is
//! ([`message::Hello`]) and is welcomed with the settings, or refused. After that the shell sends commands, the
//! child sends calls (which are answered) and events. No network port is opened.

pub mod apps;
pub mod args;
pub mod client;
pub mod connection;
pub mod frame;
pub mod message;
pub mod pipe;
pub mod server;

pub use apps::AppId;
pub use client::Client;
pub use message::{Call, Command, Event, Glass, Hello, Message, PROTOCOL, Role, SpotlightMode, Window};
pub use server::{Handler, Peer, Server};
