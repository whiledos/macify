//! Spotlight's backend: the list of installed apps (classic and Store), fuzzy matching, searching them with actions,
//! files, copied texts and sums, and an in-memory clipboard history. The panel and the hotkey live in the shell.

pub mod apps;
pub mod calc;
pub mod clipboard;
pub mod score;
pub mod search;
