//! Opening Macify's windows: the panels in this process, the apps in theirs.

use macify_ipc::Window;

use crate::{children::Children, panels::Panels};

#[derive(Clone)]
pub struct Opener {
    children: Children,
    /// `None` when the panels could not start.
    panels: Option<Panels>,
}

impl Opener {
    pub fn new(children: Children, panels: Option<Panels>) -> Self {
        Self { children, panels }
    }

    /// Show a window (or hide a panel that is shown). Returns at once.
    pub fn open(&self, window: Window) {
        match &self.panels {
            Some(panels) if Panels::makes(&window) => panels.open(window),
            _ => self.children.open(window),
        }
    }
}
