//! Spotlight's backend (PLAN.md phase 9): the list of installed apps (classic and Store), fuzzy
//! matching, and an in-memory clipboard history. The window and the hotkey live in the app crate.

pub mod apps;
pub mod clipboard;
pub mod score;
