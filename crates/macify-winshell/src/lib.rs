//! Windows shell integration shared by every native surface: which apps and windows exist,
//! the taskbar / appbar handling, and the tray host. Plus the window messages and class name
//! the surfaces share (`msg`).

pub mod appmenu;
pub mod apps;
pub mod msg;
pub mod pc;
mod reserve;
pub mod shell;
pub mod tray;
