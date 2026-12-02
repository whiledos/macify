//! Macify's native UI engine (PLAN.md section 4). An app builds a tree of [`node::Node`]s from its state; the
//! [`engine::Engine`] places it, keeps focus, carets, scroll positions and animations between builds, and turns
//! input into [`app::Event`]s. Painting is Direct2D, windows are Win32 on DirectComposition, and UI Automation
//! reads the same tree.

pub mod app;
pub mod clipboard;
pub mod demo;
pub mod dnd;
pub mod dwrite;
pub mod edit;
pub mod engine;
pub mod geometry;
pub mod i18n;
pub mod icons;
pub mod layout;
pub mod node;
pub mod paint;
pub mod render;
pub mod snapshot;
pub mod spring;
pub mod text;
pub mod theme;
pub mod widgets;
pub mod window;

pub use app::{App, Breakpoint, Cx, Event, Key, MenuItem, Mods, Pixels, Request, ViewCx};
pub use geometry::{Insets, Point, Rect, Size};
pub use i18n::Lang;
pub use icons::Symbol;
pub use node::{Align, ButtonKind, Draw, FieldKind, Glass, Ink, Justify, Kind, Len, Node, Paint, Role, TextStyle, Track};
pub use theme::{Color, Theme};
pub use window::{Hooks, Material, Proxy, Spec, Style, Ui, WindowId};
