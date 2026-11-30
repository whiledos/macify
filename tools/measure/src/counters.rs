//! Windows performance counters per process: GPU memory, GPU engine use, context switches.

use std::collections::HashMap;

use windows::{
    Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW,
        PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    },
    core::{HSTRING, PCWSTR},
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Extra {
    pub gpu_dedicated: f64,
    pub gpu_shared: f64,
    /// Percent of one GPU engine, summed over the engines the process used.
    pub gpu_percent: f64,
    /// Context switches per second over all threads: how often the process wakes.
    pub wakeups: f64,
}

pub struct Counters {
    query: PDH_HQUERY,
    dedicated: Option<PDH_HCOUNTER>,
    shared: Option<PDH_HCOUNTER>,
    engine: Option<PDH_HCOUNTER>,
    switches: Option<PDH_HCOUNTER>,
    owners: Option<PDH_HCOUNTER>,
}

/// `pid_1234_luid_0x..._phys_0` -> 1234.
fn pid_of(instance: &str) -> Option<u32> {
    instance.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

impl Counters {
    pub fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        // a counter a machine does not have (no GPU counters, say) is simply left out
        let add = |path: &str| {
            let mut counter = PDH_HCOUNTER::default();
            (unsafe { PdhAddEnglishCounterW(query, &HSTRING::from(path), 0, &mut counter) } == 0).then_some(counter)
        };
        let counters = Self {
            query,
            dedicated: add(r"\GPU Process Memory(*)\Dedicated Usage"),
            shared: add(r"\GPU Process Memory(*)\Shared Usage"),
            engine: add(r"\GPU Engine(*)\Utilization Percentage"),
            switches: add(r"\Thread(*)\Context Switches/sec"),
            owners: add(r"\Thread(*)\ID Process"),
        };
        // the first collection only gives the rate counters their starting point
        unsafe { PdhCollectQueryData(query) };
        Some(counters)
    }

    /// The values since the last call, by process id.
    pub fn collect(&self) -> HashMap<u32, Extra> {
        let mut by_pid: HashMap<u32, Extra> = HashMap::new();
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return by_pid;
        }
        for (counter, apply) in [
            (self.dedicated, (|extra: &mut Extra, value| extra.gpu_dedicated += value) as fn(&mut Extra, f64)),
            (self.shared, |extra, value| extra.gpu_shared += value),
            (self.engine, |extra, value| extra.gpu_percent += value),
        ] {
            for (instance, value) in counter.map(values).unwrap_or_default() {
                if let Some(pid) = pid_of(&instance) {
                    apply(by_pid.entry(pid).or_default(), value);
                }
            }
        }
        // both thread counters list the same instances in the same order: the owner tells whose switches those are.
        // (A thread that has just started has no rate yet, so the lists are paired before bad values are dropped.)
        let switches = self.switches.map(instances).unwrap_or_default();
        let owners = self.owners.map(instances).unwrap_or_default();
        if switches.len() == owners.len() {
            for ((name, rate), (owner_name, pid)) in switches.into_iter().zip(owners) {
                if let (Some(rate), Some(pid)) = (rate, pid)
                    && name == owner_name
                    && !name.starts_with("_Total")
                {
                    by_pid.entry(pid as u32).or_default().wakeups += rate;
                }
            }
        }
        by_pid
    }
}

/// The instances of a wildcard counter that have a value.
fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    instances(counter).into_iter().filter_map(|(name, value)| Some((name, value?))).collect()
}

/// Every instance of a wildcard counter, with its value when it has one.
fn instances(counter: PDH_HCOUNTER) -> Vec<(String, Option<f64>)> {
    let (mut bytes, mut count) = (0u32, 0u32);
    unsafe {
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) != PDH_MORE_DATA {
            return Vec::new();
        }
        // u64 elements keep the buffer aligned for the items; the names are stored behind them
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items)) != 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(items, count as usize)
            .iter()
            .map(|item| {
                // CStatus 0 and 1 are valid data
                let value = (item.FmtValue.CStatus <= 1).then(|| item.FmtValue.Anonymous.doubleValue);
                (item.szName.to_string().unwrap_or_default(), value)
            })
            .collect()
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[cfg(test)]
mod tests {
    use super::{Counters, pid_of};

    #[test]
    fn the_counters_of_this_process_can_be_read() {
        let counters = Counters::open().expect("performance counters");
        // some threads wake in between, so there is a rate to read
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let sleeper = std::thread::spawn(move || {
            while wait.recv_timeout(std::time::Duration::from_millis(2)).is_err_and(|error| error == std::sync::mpsc::RecvTimeoutError::Timeout) {}
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        let values = counters.collect();
        drop(done);
        sleeper.join().unwrap();
        let me = values.get(&std::process::id()).expect("this process has threads");
        assert!(me.wakeups > 0.0, "{me:?}");
    }

    #[test]
    fn the_process_is_read_from_the_instance_name() {
        assert_eq!(pid_of("pid_1234_luid_0x00000000_0x0000C95B_phys_0"), Some(1234));
        assert_eq!(pid_of("pid_8_luid_0x0_0x1_phys_0_eng_3_engtype_3D"), Some(8));
        assert_eq!(pid_of("_Total"), None);
        assert_eq!(pid_of("pid_x_"), None);
    }
}
