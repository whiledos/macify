//! Updates: a few seconds after every start Macify asks its release page for the newest version. When there is a
//! newer one, an alert says what is new and offers to update; "Update" downloads the setup and runs it quietly
//! (`/P /UPDATE /R`: a progress bar only, no new shortcuts, Macify started again afterwards). Nothing is shown when
//! Macify is up to date or the page cannot be reached.

use std::time::Duration;

use macify_core::log;
use serde::Deserialize;
use windows::{
    Foundation::Uri,
    Storage::Streams::DataReader,
    Web::Http::HttpClient,
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    core::{HSTRING, w},
};

/// The newest release of Macify (Forgejo's API). It has to be readable without signing in.
const LATEST: &str = "https://git.whiledo.xyz/api/v1/repos/whileAI/macify/releases/latest";
/// How long after start the check waits: the shell comes up first.
const DELAY: Duration = Duration::from_secs(12);

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Start the check on its own thread (`MACIFY_NO_UPDATE_CHECK` skips it, for development).
pub fn start() {
    if std::env::var_os("MACIFY_NO_UPDATE_CHECK").is_some() {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(DELAY);
        unsafe {
            let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
        }
        if let Err(error) = check() {
            // offline, or the page is not public: not worth bothering anyone with
            log::info(format!("update check: {error}"));
        }
    });
}

fn check() -> Result<(), String> {
    let text = fetch(&format!("{LATEST}?t={}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())))?;
    let release: Release = serde_json::from_str(&text).map_err(|error| format!("unexpected answer: {error}"))?;
    let current = env!("CARGO_PKG_VERSION");
    if !newer(&release.tag_name, current) {
        log::info(format!("update check: {current} is the newest ({})", release.tag_name));
        return Ok(());
    }
    let Some(asset) = release.assets.into_iter().find(|asset| asset.name.to_lowercase().ends_with(".exe")) else {
        return Err(format!("{} has no setup to download", release.tag_name));
    };
    let version = release.tag_name.trim_start_matches(['v', 'V']).to_owned();
    log::info(format!("update check: {version} is available (this is {current})"));
    let notes = plain(&release.body);
    let message = if notes.is_empty() { format!("You have {current}.") } else { format!("You have {current}.\n\n{notes}") };
    macify_compositor::ask(
        &format!("Macify {version} is available"),
        &message,
        &[("Later", false), ("Update", true)],
        move |choice| {
            if choice == 1 {
                std::thread::spawn(move || install(&version, &asset.name, &asset.browser_download_url));
            }
        },
    );
    Ok(())
}

/// Download the setup and run it; it stops this Macify, installs the new one and starts it.
fn install(version: &str, name: &str, url: &str) {
    unsafe {
        let _ = windows::Win32::System::Com::CoIncrementMTAUsage();
    }
    macify_compositor::notify("", &format!("Updating to Macify {version}"), "Downloading the update. Macify restarts by itself when it is installed.");
    let folder = std::env::temp_dir().join("Macify-update");
    let file = folder.join(sanitized(name));
    let saved = std::fs::create_dir_all(&folder)
        .map_err(|error| error.to_string())
        .and_then(|_| download(url))
        .and_then(|bytes| std::fs::write(&file, bytes).map_err(|error| error.to_string()));
    if let Err(error) = saved {
        log::error(format!("could not download the update: {error}"));
        macify_compositor::notify("", "The update could not be downloaded", &format!("Macify {version} can be installed from its release page later. ({error})"));
        return;
    }
    log::info(format!("running the setup of Macify {version}"));
    let started = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(file.as_os_str()), w!("/P /UPDATE /R"), None, SW_SHOWNORMAL) };
    if started.0 as isize <= 32 {
        log::error(format!("could not start the setup ({})", started.0 as isize));
        macify_compositor::notify("", "The update could not be started", &format!("The setup is in {}.", folder.display()));
        return;
    }
    // leave the way Quit does (the taskbar and the work area given back properly) before the setup replaces the
    // files; it starts the new Macify when it is done
    if let Some(app) = crate::APP.get() {
        app.exit(0);
    }
}

fn client() -> Result<HttpClient, String> {
    HttpClient::new().map_err(|error| error.to_string())
}

fn uri(url: &str) -> Result<Uri, String> {
    Uri::CreateUri(&HSTRING::from(url)).map_err(|error| error.to_string())
}

fn fetch(url: &str) -> Result<String, String> {
    let answer = client()?.GetStringAsync(&uri(url)?).and_then(|pending| pending.join()).map_err(|error| error.message().to_string())?;
    Ok(answer.to_string())
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let buffer = client()?.GetBufferAsync(&uri(url)?).and_then(|pending| pending.join()).map_err(|error| error.message().to_string())?;
    let length = buffer.Length().map_err(|error| error.to_string())? as usize;
    if length < 1024 {
        return Err("the download is empty".into());
    }
    let mut bytes = vec![0u8; length];
    DataReader::FromBuffer(&buffer).and_then(|reader| reader.ReadBytes(&mut bytes)).map_err(|error| error.to_string())?;
    Ok(bytes)
}

/// Whether the release tag (`v1.1.3`) is a newer version than `current` (`1.1.2`).
fn newer(tag: &str, current: &str) -> bool {
    let (tag, current) = (macify_winshell::apps::version_of(tag), macify_winshell::apps::version_of(current));
    !tag.is_empty() && tag > current
}

/// A file name that cannot leave the update folder.
fn sanitized(name: &str) -> String {
    let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
    if clean.to_lowercase().ends_with(".exe") && clean.len() > 4 { clean } else { "Macify-setup.exe".into() }
}

/// Release notes as plain text for the alert: no Markdown marks, bullets as "•", without the install line (the
/// alert is the way to install), at most a dozen lines.
fn plain(markdown: &str) -> String {
    let lines: Vec<String> = markdown
        .lines()
        .map(str::trim)
        .filter(|line| !line.to_lowercase().starts_with("install:"))
        .map(|line| {
            let text = line.replace("**", "").replace('`', "");
            let text = text.trim_start_matches('#').trim();
            match text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
                Some(item) => format!("• {}", item.replace('*', "")),
                None => text.replace('*', ""),
            }
        })
        .collect();
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if line.is_empty() && out.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    if out.len() > 12 {
        out.truncate(12);
        out.push("…".into());
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_release_is_offered() {
        assert!(newer("v1.1.3", "1.1.2"));
        assert!(newer("v1.2", "1.1.9"));
        assert!(newer("v1.1.10", "1.1.9"), "numbers, not text");
        assert!(!newer("v1.1.2", "1.1.2"), "the same version");
        assert!(!newer("v1.1.1", "1.1.2"), "an older one");
        assert!(!newer("latest", "1.1.2"), "a tag that is no version");
    }

    #[test]
    fn release_notes_become_plain_text() {
        let notes = "**Windows stay clear.**\n\n- The Dock *shrinks*.\n- `Update` works.\n\nInstall: download `Macify-1.1.3.exe` below.";
        assert_eq!(plain(notes), "Windows stay clear.\n\n• The Dock shrinks.\n• Update works.");
        assert_eq!(plain(""), "");
    }

    #[test]
    fn the_setup_keeps_a_safe_name() {
        assert_eq!(sanitized("Macify-1.1.3.exe"), "Macify-1.1.3.exe");
        assert_eq!(sanitized("..\\..\\evil.exe"), "....evil.exe");
        assert_eq!(sanitized("notes.txt"), "Macify-setup.exe");
    }
}
