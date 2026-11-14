//! The one "Open at login" switch: a value under `HKCU\...\Run`.

use std::io;

use winreg::{RegKey, enums::*};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Macify";

fn command() -> io::Result<String> {
    Ok(format!("\"{}\"", std::env::current_exe()?.display()))
}

pub fn is_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|key| key.get_value::<String, _>(VALUE))
        .is_ok()
}

/// Make the registry match `enabled`. Rewrites the value when the executable has moved, and
/// does nothing when it is already right.
pub fn sync(enabled: bool) -> io::Result<()> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_SET_VALUE)?;
    let current = key.get_value::<String, _>(VALUE).ok();
    if enabled {
        let wanted = command()?;
        if current.as_deref() != Some(wanted.as_str()) {
            key.set_value(VALUE, &wanted)?;
        }
    } else if current.is_some() {
        key.delete_value(VALUE)?;
    }
    Ok(())
}
