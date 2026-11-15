//! The one "Open at login" switch. Macify starts the way a service would: a Task Scheduler task of the
//! current user that runs at sign-in (at once, without the delay Windows gives `Run` entries), is started
//! again by the scheduler when Macify ends with an error, and never runs twice. If the task cannot be made
//! (a locked-down PC), a value under `HKCU\...\Run` does the plain job instead.

use std::{io, os::windows::process::CommandExt, process::Command};

use winreg::{RegKey, enums::*};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Macify";
const TASK: &str = "Macify";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn exe() -> io::Result<String> {
    Ok(std::env::current_exe()?.display().to_string())
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The definition of the task: at this user's sign-in, restart up to 99 times a minute apart when the
/// program fails, no time limit, no second copy, on battery too.
fn task_xml(exe: &str, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Macify when you sign in, and again if it stops with an error.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <RestartOnFailure><Interval>PT1M</Interval><Count>99</Count></RestartOnFailure>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command></Exec></Actions>
</Task>
"#,
        exe = xml_escape(exe),
        user = xml_escape(user),
    )
}

fn schtasks(args: &[&str]) -> io::Result<std::process::Output> {
    Command::new("schtasks").args(args).creation_flags(CREATE_NO_WINDOW).output()
}

/// The task's definition as the scheduler holds it, if there is one.
fn task_definition() -> Option<String> {
    let out = schtasks(&["/Query", "/TN", TASK, "/XML"]).ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_value() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN_KEY).and_then(|key| key.get_value::<String, _>(VALUE)).ok()
}

fn remove_run_value() {
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE) {
        let _ = key.delete_value(VALUE);
    }
}

pub fn is_enabled() -> bool {
    task_definition().is_some() || run_value().is_some()
}

fn make_task(exe: &str) -> io::Result<()> {
    let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    // The scheduler reads UTF-16 with a byte-order mark.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(task_xml(exe, &user).encode_utf16().flat_map(u16::to_le_bytes));
    let file = std::env::temp_dir().join("macify-task.xml");
    std::fs::write(&file, bytes)?;
    let made = schtasks(&["/Create", "/TN", TASK, "/XML", &file.display().to_string(), "/F"]);
    let _ = std::fs::remove_file(&file);
    if made?.status.success() { Ok(()) } else { Err(io::Error::other("the task could not be created")) }
}

/// Make the system match `enabled`. Rewrites the task when the executable has moved, and does nothing
/// when it is already right.
pub fn sync(enabled: bool) -> io::Result<()> {
    if !enabled {
        if task_definition().is_some() {
            let _ = schtasks(&["/Delete", "/TN", TASK, "/F"]);
        }
        remove_run_value();
        return Ok(());
    }
    let exe = exe()?;
    let current = task_definition();
    if current.as_deref().is_some_and(|xml| xml.contains(&xml_escape(&exe))) {
        remove_run_value();
        return Ok(());
    }
    match make_task(&exe) {
        Ok(()) => {
            remove_run_value();
            Ok(())
        }
        Err(_) => {
            // no task: the plain registry entry
            let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_SET_VALUE)?;
            let wanted = format!("\"{exe}\"");
            if run_value().as_deref() != Some(wanted.as_str()) {
                key.set_value(VALUE, &wanted)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_starts_at_sign_in_and_restarts_after_a_failure() {
        let xml = task_xml(r"C:\Apps\A&B\macify.exe", r"PC\me");
        assert!(xml.contains("<LogonTrigger>") && xml.contains("<RestartOnFailure>"));
        assert!(xml.contains("C:\\Apps\\A&amp;B\\macify.exe"), "the path is escaped");
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    }
}
