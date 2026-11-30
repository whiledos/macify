//! Local diagnostics (PLAN.md sections 8 and 13): which processes belong to Macify and what each of them uses.
//! Everything here only reads, with the rights any program has over the user's own processes; nothing is changed,
//! nothing leaves the machine, and no window titles, paths or file names are collected.

use std::collections::HashMap;

use serde::Serialize;
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE},
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2},
        Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources, GetProcessHandleCount, GetProcessTimes, OpenProcess,
            PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

/// One running process, as the system lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// The file name only (`macify.exe`).
    pub name: String,
    pub threads: u32,
}

/// What a process of the family is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// `macify.exe`, the shell.
    Shell,
    /// Another Macify program (the guard, the island, the apps, the temporary window host).
    Part,
    /// A WebView2 process started, directly or not, by a Macify program.
    WebView,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Member {
    pub process: Process,
    pub kind: Kind,
}

/// What a process uses right now. Memory is in bytes, CPU time in 100 ns units since the process started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// The memory only this process uses and that is in RAM: what Task Manager calls "Memory".
    pub private_working_set: u64,
    pub working_set: u64,
    /// Committed memory that is the process's own.
    pub commit: u64,
    pub handles: u32,
    pub gdi_objects: u32,
    pub user_objects: u32,
    pub cpu_time: u64,
}

/// Every running process.
pub fn processes() -> Vec<Process> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return list };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            list.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                threads: entry.cntThreads,
            });
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    list
}

/// Whether a file name is one of Macify's own programs (the measuring tool itself is not: it would count itself).
pub fn is_macify(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".exe") else { return false };
    stem == "macify" || stem.starts_with("macify-") && stem != "macify-measure"
}

/// Macify's programs and the WebView2 processes under them. `started` gives a process's creation time, and keeps
/// a parent id that Windows has since given to a newer process from adopting strangers.
pub fn family(all: &[Process], started: impl Fn(u32) -> Option<u64>) -> Vec<Member> {
    let by_pid: HashMap<u32, &Process> = all.iter().map(|process| (process.pid, process)).collect();
    all.iter()
        .filter_map(|process| {
            let kind = if process.name.eq_ignore_ascii_case("macify.exe") {
                Kind::Shell
            } else if is_macify(&process.name) {
                Kind::Part
            } else if process.name.eq_ignore_ascii_case("msedgewebview2.exe") && descends_from_macify(process, &by_pid, &started) {
                Kind::WebView
            } else {
                return None;
            };
            Some(Member { process: process.clone(), kind })
        })
        .collect()
}

fn descends_from_macify(process: &Process, by_pid: &HashMap<u32, &Process>, started: &impl Fn(u32) -> Option<u64>) -> bool {
    let mut child = process;
    // a real chain is a few steps long; the bound also ends a cycle made by reused ids
    for _ in 0..16 {
        let Some(&parent) = by_pid.get(&child.parent) else { return false };
        if parent.pid == child.pid {
            return false;
        }
        // a "parent" younger than its child only has the old parent's number
        if let (Some(parent_started), Some(child_started)) = (started(parent.pid), started(child.pid))
            && parent_started > child_started
        {
            return false;
        }
        if is_macify(&parent.name) {
            return true;
        }
        child = parent;
    }
    false
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// What the process `pid` uses now. `None` when it is gone or not ours to look at.
pub fn usage(pid: u32) -> Option<Usage> {
    unsafe {
        // the GUI object counts need the wider right; the rest works with the limited one
        let (process, full) = match OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) {
            Ok(process) => (process, true),
            Err(_) => (OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?, false),
        };
        let usage = read(process, full);
        let _ = CloseHandle(process);
        usage
    }
}

unsafe fn read(process: HANDLE, full: bool) -> Option<Usage> {
    unsafe {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
        K32GetProcessMemoryInfo(process, (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(), memory.cb).ok().ok()?;
        let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).ok()?;
        let mut handles = 0;
        let _ = GetProcessHandleCount(process, &mut handles);
        Some(Usage {
            private_working_set: memory.PrivateWorkingSetSize as u64,
            working_set: memory.WorkingSetSize as u64,
            commit: memory.PrivateUsage as u64,
            handles,
            gdi_objects: if full { GetGuiResources(process, GR_GDIOBJECTS) } else { 0 },
            user_objects: if full { GetGuiResources(process, GR_USEROBJECTS) } else { 0 },
            cpu_time: ticks(kernel) + ticks(user),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process { pid, parent, name: name.into(), threads: 1 }
    }

    #[test]
    fn macify_programs_are_known_by_name() {
        for name in ["macify.exe", "Macify.EXE", "macify-guard.exe", "macify-island.exe", "macify-apps.exe", "macify-legacy.exe"] {
            assert!(is_macify(name), "{name}");
        }
        for name in ["macify-measure.exe", "macify", "notmacify.exe", "macifyx.exe", "msedgewebview2.exe"] {
            assert!(!is_macify(name), "{name}");
        }
    }

    #[test]
    fn only_webviews_under_macify_are_counted() {
        let all = [
            process(1, 0, "explorer.exe"),
            process(10, 1, "macify.exe"),
            process(11, 10, "macify-guard.exe"),
            process(12, 10, "msedgewebview2.exe"),
            process(13, 12, "msedgewebview2.exe"),
            process(20, 1, "msedgewebview2.exe"),
            process(30, 1, "teams.exe"),
            process(31, 30, "msedgewebview2.exe"),
        ];
        let found: Vec<(u32, Kind)> = family(&all, |pid| Some(u64::from(pid))).iter().map(|m| (m.process.pid, m.kind)).collect();
        assert_eq!(found, [(10, Kind::Shell), (11, Kind::Part), (12, Kind::WebView), (13, Kind::WebView)]);
    }

    #[test]
    fn a_reused_parent_id_adopts_nobody() {
        // the WebView's real parent ended and Macify was given its number later
        let all = [process(50, 1, "macify.exe"), process(40, 50, "msedgewebview2.exe")];
        assert_eq!(family(&all, |pid| Some(u64::from(pid))).len(), 1);
    }

    #[test]
    fn a_cycle_of_ids_ends() {
        let all = [process(5, 6, "msedgewebview2.exe"), process(6, 5, "msedgewebview2.exe")];
        assert!(family(&all, |_| None).is_empty());
    }

    #[test]
    fn this_process_can_be_measured() {
        let me = std::process::id();
        assert!(processes().iter().any(|process| process.pid == me));
        let usage = usage(me).expect("our own process");
        assert!(usage.private_working_set > 0 && usage.working_set >= usage.private_working_set, "{usage:?}");
        assert!(usage.handles > 0 && usage.commit > 0, "{usage:?}");
    }
}
