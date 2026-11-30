//! `macify-measure`: samples what Macify's processes (its WebView2 processes included) use, and writes the samples
//! and their median and 95th percentile. It only reads: nothing is started, stopped, clicked or changed, so the
//! scenario is whatever the machine is doing while it runs. Frame times need PresentMon and are not taken here.
//!
//! `macify-measure [--scenario idle] [--seconds 60] [--interval 1000] [--runs 5] [--pause 10] [--out folder]`

mod counters;
mod stats;

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use macify_core::{
    diagnostics::{self, Kind},
    rollback,
};
use serde::Serialize;
use stats::{Summary, summarize};
use windows::Win32::System::SystemInformation::{GetNativeSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};
use winreg::{RegKey, enums::HKEY_LOCAL_MACHINE};

struct Options {
    scenario: String,
    seconds: u64,
    interval: Duration,
    runs: u32,
    pause: u64,
    out: Option<PathBuf>,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options { scenario: "idle".into(), seconds: 60, interval: Duration::from_millis(1000), runs: 5, pause: 10, out: None };
    while let Some(arg) = args.next() {
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        let number = || value.parse::<u64>().map_err(|_| format!("{arg}: '{value}' is not a number"));
        match arg.as_str() {
            "--scenario" => {
                if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                    return Err("--scenario takes letters, digits, '-' and '_'".into());
                }
                options.scenario = value;
            }
            "--seconds" => options.seconds = number()?.clamp(1, 86_400),
            "--interval" => options.interval = Duration::from_millis(number()?.clamp(100, 60_000)),
            "--runs" => options.runs = number()?.clamp(1, 100) as u32,
            "--pause" => options.pause = number()?.min(3600),
            "--out" => options.out = Some(PathBuf::from(value)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(options)
}

/// The machine the numbers were taken on. No computer or user name.
#[derive(Serialize)]
struct Machine {
    os: String,
    cpu: String,
    logical_processors: u32,
    memory_bytes: u64,
    gpus: Vec<String>,
}

fn registry_text(path: &str, name: &str) -> Option<String> {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()?.get_value::<String, _>(name).ok().map(|text| text.trim().to_owned())
}

fn machine() -> Machine {
    let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let mut info = SYSTEM_INFO::default();
    unsafe { GetNativeSystemInfo(&mut info) };
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let gpus = (0..8)
        .filter_map(|index| {
            let key = format!(r"{class}\{index:04}");
            let name = registry_text(&key, "DriverDesc")?;
            Some(match registry_text(&key, "DriverVersion") {
                Some(driver) => format!("{name} (driver {driver})"),
                None => name,
            })
        })
        .collect();
    Machine {
        os: format!(
            "Windows build {}.{}",
            registry_text(version, "CurrentBuild").unwrap_or_default(),
            RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(version).and_then(|key| key.get_value::<u32, _>("UBR")).unwrap_or(0)
        ),
        cpu: registry_text(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default(),
        logical_processors: info.dwNumberOfProcessors,
        memory_bytes: memory.ullTotalPhys,
        gpus,
    }
}

/// One sample of the whole family: the sums over its processes.
#[derive(Clone, Copy, Default)]
struct Total {
    processes: f64,
    webviews: f64,
    private_working_set: f64,
    commit: f64,
    handles: f64,
    gdi: f64,
    user: f64,
    threads: f64,
    /// Percent of the whole processor.
    cpu: f64,
    gpu_dedicated: f64,
    gpu_shared: f64,
    gpu_percent: f64,
    wakeups: f64,
}

type Field = (&'static str, fn(&Total) -> f64);

const FIELDS: &[Field] = &[
    ("processes", |t| t.processes),
    ("webview_processes", |t| t.webviews),
    ("private_working_set_bytes", |t| t.private_working_set),
    ("commit_bytes", |t| t.commit),
    ("handles", |t| t.handles),
    ("gdi_objects", |t| t.gdi),
    ("user_objects", |t| t.user),
    ("threads", |t| t.threads),
    ("cpu_percent_of_all", |t| t.cpu),
    ("gpu_dedicated_bytes", |t| t.gpu_dedicated),
    ("gpu_shared_bytes", |t| t.gpu_shared),
    ("gpu_engine_percent", |t| t.gpu_percent),
    ("context_switches_per_s", |t| t.wakeups),
];

#[derive(Serialize)]
struct Run {
    run: u32,
    samples: usize,
    values: Vec<(&'static str, Summary)>,
}

#[derive(Serialize)]
struct Report {
    scenario: String,
    started_unix: u64,
    seconds_per_run: u64,
    interval_ms: u64,
    macify_version: Option<String>,
    machine: Machine,
    runs: Vec<Run>,
    /// The median and 95th percentile of the runs' medians: what budgets are compared with.
    across_runs: Vec<(&'static str, Summary)>,
}

/// The version of the running shell, from its file's version resource when it has one.
fn running_version(pid: u32) -> Option<String> {
    use windows::{
        Win32::{
            Foundation::CloseHandle,
            Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW},
            System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        core::{HSTRING, PWSTR, w},
    };
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        found.ok()?;
        let path = HSTRING::from_wide(&path[..len as usize]);
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut value = std::ptr::null_mut();
        let mut value_len = 0;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut value, &mut value_len).as_bool() {
            return None;
        }
        let info = &*(value as *const VS_FIXEDFILEINFO);
        Some(format!("{}.{}.{}", info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xFFFF, info.dwFileVersionLS >> 16))
    }
}

fn measure(options: &Options) -> Result<(Report, String), String> {
    let machine = machine();
    let cores = f64::from(machine.logical_processors.max(1));
    let shell = diagnostics::processes().into_iter().find(|process| process.name.eq_ignore_ascii_case("macify.exe"));
    let Some(shell) = shell else { return Err("macify.exe is not running; start it and put the scenario on screen first".into()) };
    let counters = counters::Counters::open();
    let started_unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
    let mut csv = String::from(
        "run,time_ms,pid,name,kind,private_working_set,commit,working_set,handles,gdi,user,threads,cpu_percent,gpu_dedicated,gpu_shared,gpu_percent,context_switches_per_s\n",
    );
    let mut runs = Vec::new();
    let mut medians: Vec<Vec<f64>> = vec![Vec::new(); FIELDS.len()];
    for run in 1..=options.runs {
        if run > 1 {
            thread::sleep(Duration::from_secs(options.pause));
        }
        eprintln!("run {run} of {}: {} s", options.runs, options.seconds);
        let mut totals = Vec::new();
        // CPU time at the previous sample, per (process id, creation time)
        let mut before: HashMap<(u32, u64), (u64, Instant)> = HashMap::new();
        let begin = Instant::now();
        let mut first = true;
        loop {
            let now = Instant::now();
            let extra = counters.as_ref().map(counters::Counters::collect).unwrap_or_default();
            let family = diagnostics::family(&diagnostics::processes(), rollback::process_started);
            let mut total = Total::default();
            for member in &family {
                let pid = member.process.pid;
                let Some(usage) = diagnostics::usage(pid) else { continue };
                let key = (pid, rollback::process_started(pid).unwrap_or(0));
                let cpu = before.get(&key).map_or(0.0, |&(time, at)| {
                    let wall = now.duration_since(at).as_secs_f64();
                    if wall > 0.0 { usage.cpu_time.saturating_sub(time) as f64 / 1e7 / wall / cores * 100.0 } else { 0.0 }
                });
                before.insert(key, (usage.cpu_time, now));
                let more = extra.get(&pid).copied().unwrap_or_default();
                total.processes += 1.0;
                total.webviews += f64::from(u8::from(member.kind == Kind::WebView));
                total.private_working_set += usage.private_working_set as f64;
                total.commit += usage.commit as f64;
                total.handles += f64::from(usage.handles);
                total.gdi += f64::from(usage.gdi_objects);
                total.user += f64::from(usage.user_objects);
                total.threads += f64::from(member.process.threads);
                total.cpu += cpu;
                total.gpu_dedicated += more.gpu_dedicated;
                total.gpu_shared += more.gpu_shared;
                total.gpu_percent += more.gpu_percent;
                total.wakeups += more.wakeups;
                if !first {
                    let _ = writeln!(
                        csv,
                        "{run},{},{pid},{},{:?},{},{},{},{},{},{},{},{cpu:.3},{:.0},{:.0},{:.3},{:.1}",
                        begin.elapsed().as_millis(),
                        member.process.name,
                        member.kind,
                        usage.private_working_set,
                        usage.commit,
                        usage.working_set,
                        usage.handles,
                        usage.gdi_objects,
                        usage.user_objects,
                        member.process.threads,
                        more.gpu_dedicated,
                        more.gpu_shared,
                        more.gpu_percent,
                        more.wakeups,
                    );
                }
            }
            // the first round only gives CPU use its starting point
            if !first {
                totals.push(total);
            }
            if !first && begin.elapsed() >= Duration::from_secs(options.seconds) {
                break;
            }
            first = false;
            thread::sleep(options.interval);
        }
        let values: Vec<(&'static str, Summary)> = FIELDS.iter().map(|(name, get)| (*name, summarize(totals.iter().map(get)))).collect();
        for (index, (_, summary)) in values.iter().enumerate() {
            medians[index].push(summary.median);
        }
        runs.push(Run { run, samples: totals.len(), values });
    }
    let across_runs = FIELDS.iter().zip(medians).map(|((name, _), values)| (*name, summarize(values))).collect();
    let report = Report {
        scenario: options.scenario.clone(),
        started_unix,
        seconds_per_run: options.seconds,
        interval_ms: options.interval.as_millis() as u64,
        macify_version: running_version(shell.pid),
        machine,
        runs,
        across_runs,
    };
    Ok((report, csv))
}

fn run() -> Result<(), String> {
    let options = options(std::env::args().skip(1))?;
    let (report, csv) = measure(&options)?;
    let folder = options.out.clone().unwrap_or_else(|| PathBuf::from("measurements").join(format!("{}-{}", report.started_unix, report.scenario)));
    std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let json = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
    std::fs::write(folder.join("samples.csv"), csv).map_err(|error| error.to_string())?;
    std::fs::write(folder.join("summary.json"), json).map_err(|error| error.to_string())?;
    println!("{} — median / p95 of the runs' medians", report.scenario);
    for (name, summary) in &report.across_runs {
        let scale = if name.ends_with("_bytes") { 1024.0 * 1024.0 } else { 1.0 };
        let unit = if name.ends_with("_bytes") { " MiB" } else { "" };
        println!("  {:<28} {:>10.2} / {:>10.2}{unit}", name.trim_end_matches("_bytes"), summary.median / scale, summary.p95 / scale);
    }
    println!("written to {}", folder.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("macify-measure: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        options(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn options_have_defaults_and_limits() {
        let plain = parse(&[]).unwrap();
        assert_eq!((plain.scenario.as_str(), plain.seconds, plain.runs), ("idle", 60, 5));
        let set = parse(&["--scenario", "music-play", "--seconds", "0", "--interval", "5", "--runs", "3"]).unwrap();
        assert_eq!((set.scenario.as_str(), set.seconds, set.interval.as_millis(), set.runs), ("music-play", 1, 100, 3));
    }

    #[test]
    fn a_scenario_name_cannot_leave_the_folder() {
        assert!(parse(&["--scenario", "..\\..\\x"]).is_err());
        assert!(parse(&["--seconds", "soon"]).is_err());
        assert!(parse(&["--seconds"]).is_err());
        assert!(parse(&["--other", "1"]).is_err());
    }
}
