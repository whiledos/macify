//! Window class and messages shared by the compositor's windows.

use windows::{
    Win32::UI::WindowsAndMessaging::WM_APP,
    core::{PCWSTR, w},
};

/// Class of every compositor window. Deliberately still `Tahoe`: the optional Windhawk
/// companion (app tray) recognises Tahoe's windows by it, and by `Tahoe.TrayHost.v1`.
/// It is renamed together with the tray rewrite (PLAN.md phase 4.7).
pub const CLASS: PCWSTR = w!("Tahoe");

pub const WM_FRAME: u32 = WM_APP + 1;
pub const WM_APPBAR: u32 = WM_APP + 2;
pub const WM_STATUS: u32 = WM_APP + 3;
pub const WM_TRAY: u32 = WM_APP + 5;
