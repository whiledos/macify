//! `macify-apps.exe --app <id>`: the host of Macify's native apps (PLAN.md section 3). Each open app is a process of
//! its own, known to Windows by its AppUserModelID, so the Dock, the App Switcher and Mission Control see separate
//! apps. Finder and Settings are built in; the other apps come in PLAN.md phases 5 to 9, and until then this connects
//! to the shell and says so. `--demo gallery|prototype` shows the UI engine's screens without the shell.

#![windows_subsystem = "windows"]

mod demo;
mod finder;
mod settings;

use macify_core::log;
use macify_ipc::{AppId, Client, Role, args::Args};
use windows::{Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID, core::HSTRING};

/// The exit code that tells the shell the app is not in this build (`supervisor::EXIT_UNAVAILABLE`).
const UNAVAILABLE: i32 = 2;

fn fail(error: impl std::fmt::Display) -> ! {
    log::error(format!("apps: {error}"));
    std::process::exit(1)
}

fn app_of(args: &Args) -> Result<AppId, String> {
    args.app.ok_or_else(|| "--app says which app to run".into())
}

fn main() {
    std::panic::set_hook(Box::new(|info| fail(format!("panic: {info}"))));
    let mut words = std::env::args().skip(1);
    if words.next().as_deref() == Some("--demo") {
        demo::run(words.next().as_deref().unwrap_or("prototype")).unwrap_or_else(|error| fail(error));
        return;
    }
    let args = Args::from_env().unwrap_or_else(|error| fail(error));
    let app = app_of(&args).unwrap_or_else(|error| fail(error));
    // before any window: Windows groups the windows and the shortcut by this
    if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app.user_model_id())) } {
        log::warn(format!("apps: could not set the app's id: {error}"));
    }
    let welcomed = Client::connect(&args.pipe, args.shell, Role::App, Some(app)).unwrap_or_else(|error| fail(error));
    match app {
        AppId::Finder => finder::run(welcomed, args.smoke).unwrap_or_else(|error| fail(error)),
        AppId::Settings => settings::run(welcomed, args.smoke).unwrap_or_else(|error| fail(error)),
        _ => {
            log::info(format!("apps: {} is not part of this version yet", app.name()));
            welcomed.client.close();
            std::process::exit(UNAVAILABLE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_must_be_named() {
        let args = |app| Args { pipe: r"\\.\pipe\x".into(), shell: 1, app, smoke: false };
        assert!(app_of(&args(None)).is_err());
        assert_eq!(app_of(&args(Some(AppId::Notes))), Ok(AppId::Notes));
    }
}
