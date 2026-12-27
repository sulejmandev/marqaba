//! Process-local counters, sampled only by the mounted Overview page.
use slint::ComponentHandle;
use std::{cell::Cell, time::Instant};

struct Usage {
    resident_bytes: u64,
    cpu_seconds: f64,
}

fn combined(parent: u32, dashboard: u32, read: impl Fn(u32) -> Option<Usage>) -> Option<Usage> {
    // Never present a partial reading as the total for both processes.
    if parent == 0 || parent == dashboard {
        return None;
    }
    let island = read(parent)?;
    let panel = read(dashboard)?;
    Some(Usage {
        // Like summed working sets in Measure-Marqaba, this can count shared pages twice.
        resident_bytes: island.resident_bytes.checked_add(panel.resident_bytes)?,
        cpu_seconds: island.cpu_seconds + panel.cpu_seconds,
    })
}

fn cpu_percent(previous: (Instant, f64), current: (Instant, f64), cores: usize) -> Option<f64> {
    let elapsed = current
        .0
        .saturating_duration_since(previous.0)
        .as_secs_f64();
    let used = current.1 - previous.1;
    // Discard stale baselines after leaving Overview, suspend, or a counter reset.
    if !(0.5..=5.0).contains(&elapsed) || used < 0.0 || cores == 0 {
        return None;
    }
    Some((100.0 * used / elapsed / cores as f64).min(100.0))
}

pub fn bind(ui: &crate::Dashboard, parent_pid: u32) {
    let weak = ui.as_weak();
    let previous = Cell::new(None);
    ui.on_sample_overview(move || {
        let Some(ui) = weak.upgrade() else { return };
        let Some(total) = combined(parent_pid, std::process::id(), process_usage) else {
            previous.set(None);
            ui.set_overview_ram("".into());
            ui.set_overview_cpu("".into());
            return;
        };
        let current = (Instant::now(), total.cpu_seconds);
        let last = previous.replace(Some(current));
        let mib = total.resident_bytes as f64 / 1_048_576.0;
        ui.set_overview_ram(format!("{mib:.1} MiB").into());
        let cpu = match std::thread::available_parallelism() {
            Ok(cores) => last
                .and_then(|start| cpu_percent(start, current, cores.get()))
                .map_or_else(|| "…".to_owned(), |pct| format!("{pct:.1}%")),
            Err(_) => String::new(),
        };
        ui.set_overview_cpu(cpu.into());
    });
}

#[cfg(windows)]
fn process_usage(pid: u32) -> Option<Usage> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
        },
    };
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: All output buffers are sized and live through the calls. The handle is
    // owned here and closed before testing either result, including on query failure.
    let ok = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = K32GetProcessMemoryInfo(handle, &mut memory, size) != 0
            && GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        CloseHandle(handle);
        ok
    };
    let ticks = |time: FILETIME| ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64;
    ok.then(|| Usage {
        resident_bytes: memory.WorkingSetSize as u64,
        cpu_seconds: (ticks(kernel) + ticks(user)) as f64 / 10_000_000.0,
    })
}

#[cfg(target_os = "linux")]
fn process_usage(pid: u32) -> Option<Usage> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // SAFETY: sysconf takes integer selectors and has no pointer arguments.
    let (hz, page) = unsafe {
        (
            libc::sysconf(libc::_SC_CLK_TCK),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    parse_stat(&stat, hz.try_into().ok()?, page.try_into().ok()?)
}

#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &str, hz: u64, page: u64) -> Option<Usage> {
    if hz == 0 || page == 0 {
        return None;
    }
    // The command (field 2) can itself contain spaces and closing parentheses.
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    let user = fields.nth(11)?.parse::<u64>().ok()?; // field 14
    let system = fields.next()?.parse::<u64>().ok()?; // field 15, excludes children
    let rss = fields.nth(8)?.parse::<u64>().ok()?; // field 24
    Some(Usage {
        resident_bytes: rss.checked_mul(page)?,
        cpu_seconds: user.checked_add(system)? as f64 / hz as f64,
    })
}

#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc exposes the Mach timebase API used by proc_taskinfo.
fn process_usage(pid: u32) -> Option<Usage> {
    let pid = i32::try_from(pid).ok()?;
    let size = size_of::<libc::proc_taskinfo>() as i32;
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let mut scale = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: PROC_PIDTASKINFO writes a proc_taskinfo. Require the full structure
    // and a valid timebase before reading either output.
    let info = unsafe {
        if libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
            || libc::mach_timebase_info(&mut scale) != 0
            || scale.denom == 0
        {
            return None;
        }
        info.assume_init()
    };
    let ticks = info.pti_total_user.checked_add(info.pti_total_system)?;
    Some(Usage {
        resident_bytes: info.pti_resident_size,
        cpu_seconds: ticks as f64 * scale.numer as f64 / scale.denom as f64 / 1e9,
    })
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn process_usage(_: u32) -> Option<Usage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn totals_require_both_distinct_processes() {
        let read = |pid| match pid {
            10 | 20 => Some(Usage {
                resident_bytes: pid as u64 * 1024,
                cpu_seconds: pid as f64,
            }),
            _ => None,
        };
        let usage = combined(10, 20, read).unwrap();
        assert_eq!(usage.resident_bytes, 30 * 1024);
        assert_eq!(usage.cpu_seconds, 30.0);
        assert!(combined(10, 10, read).is_none());
        assert!(combined(0, 20, read).is_none());
        assert!(combined(10, 30, read).is_none());
    }

    #[test]
    fn cpu_is_a_delta_normalized_to_available_capacity() {
        let now = Instant::now();
        let start = (now, 32.0);
        let later = now + Duration::from_secs(2);
        assert_eq!(cpu_percent(start, (later, 33.0), 4), Some(12.5));
        assert_eq!(cpu_percent(start, (later, 32.0), 4), Some(0.0));
        assert_eq!(cpu_percent(start, (later, 41.0), 4), Some(100.0));
        assert_eq!(cpu_percent(start, (later, 31.0), 4), None);
        assert_eq!(cpu_percent(start, start, 4), None);
        assert_eq!(cpu_percent(start, (later, 33.0), 0), None);
        assert_eq!(
            cpu_percent(start, (now + Duration::from_secs(60), 33.0), 4),
            None
        );
    }

    #[test]
    fn linux_stat_uses_process_ticks_and_resident_pages() {
        let stat = "42 (name ) here) S 1 2 3 4 5 6 7 8 9 10 125 25 999 888 0 0 1 0 22 409600 3 0";
        let usage = parse_stat(stat, 100, 4096).unwrap();
        assert_eq!(usage.cpu_seconds, 1.5);
        assert_eq!(usage.resident_bytes, 12_288);
        assert!(parse_stat(stat, 0, 4096).is_none());
        assert!(parse_stat("42 (incomplete) S", 100, 4096).is_none());
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn reads_this_test_process() {
        let usage = process_usage(std::process::id()).unwrap();
        assert!(usage.resident_bytes > 0);
        assert!(usage.cpu_seconds.is_finite() && usage.cpu_seconds >= 0.0);
    }
}
