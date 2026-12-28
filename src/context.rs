//! The island owns the refresh cadence. Keep only CPU counters between samples.
use crate::{Island, visibility::Visibility};
use slint::ComponentHandle;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

#[cfg(any(windows, test))]
fn page(name: &str, visibility: &Visibility) -> i32 {
    // Same exact names, separators and user overrides as the fullscreen rules.
    let matches = |list: &str| {
        list.split([',', ';', '،'])
            .any(|entry| entry.trim().eq_ignore_ascii_case(name))
    };
    if name.is_empty() {
        return 0;
    }
    if matches(&visibility.game_apps) {
        return 16;
    }
    if matches(&visibility.video_apps) {
        return 0;
    }
    if matches(
        "cs2.exe,dota2.exe,FortniteClient-Win64-Shipping.exe,League of Legends.exe,\
                VALORANT-Win64-Shipping.exe,RobloxPlayerBeta.exe,Minecraft.Windows.exe",
    ) {
        return 16;
    }
    if matches(
        "T3 Code.exe,T3 Code (Nightly).exe,T3Code.exe,Code.exe,Code - Insiders.exe,\
                VSCodium.exe,Cursor.exe,Windsurf.exe,Zed.exe,devenv.exe,idea64.exe,\
                webstorm64.exe,pycharm64.exe,rider64.exe,clion64.exe,goland64.exe,\
                rustrover64.exe,phpstorm64.exe,studio64.exe,sublime_text.exe,neovide.exe,\
                WindowsTerminal.exe,OpenConsole.exe,cmd.exe,powershell.exe,pwsh.exe,\
                mintty.exe,alacritty.exe,wezterm-gui.exe,Hyper.exe,ConEmu64.exe",
    ) {
        return 14;
    }
    0
}

#[cfg(any(windows, test))]
fn external(pid: u32, dashboard_pid: Option<u32>) -> bool {
    pid != 0 && pid != std::process::id() && Some(pid) != dashboard_pid
}

/// None leaves the last external context intact during island/dashboard focus
/// and transient failures. A recognized external window can explicitly clear it.
#[cfg(windows)]
pub fn foreground(visibility: &Visibility, dashboard_pid: Option<u32>) -> Option<i32> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: HWND is borrowed, pid and path are writable. Release the limited
    // query handle on both success and failure before decoding the basename.
    unsafe {
        let window = GetForegroundWindow();
        let mut pid = 0;
        if window.is_null()
            || GetWindowThreadProcessId(window, &mut pid) == 0
            || !external(pid, dashboard_pid)
        {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
    }
    let name = path[..len as usize]
        .rsplit(|&unit| unit == b'\\' as u16)
        .next()?;
    let name = String::from_utf16(name).ok()?;
    (!name.is_empty()).then(|| page(&name, visibility))
}

#[cfg(not(windows))]
pub fn foreground(_: &Visibility, _: Option<u32>) -> Option<i32> {
    None
}

#[derive(Clone, Copy)]
struct Cpu {
    total: u64,
    idle: u64,
}

fn used_percent(total: u64, free: u64) -> Option<i32> {
    if total == 0 || free > total {
        return None;
    }
    Some(((total - free) as f64 * 100.0 / total as f64).round() as i32)
}

fn usage(previous: Option<(Instant, Cpu)>, now: Instant, current: Cpu) -> Option<i32> {
    let (time, previous) = previous?;
    // Don't average over a long period while the card was closed.
    if now.duration_since(time) > Duration::from_secs(10) {
        return None;
    }
    used_percent(
        current.total.checked_sub(previous.total)?,
        current.idle.checked_sub(previous.idle)?,
    )
}

pub fn bind(ui: &Island) {
    let weak = ui.as_weak();
    let previous = Cell::new(None);
    ui.on_refresh_system(move || {
        let Some(ui) = weak.upgrade() else { return };
        let (cpu, ram) = sample();
        let now = Instant::now();
        let last = previous.replace(cpu.map(|cpu| (now, cpu)));
        ui.set_cpu_pct(cpu.and_then(|cpu| usage(last, now, cpu)).unwrap_or(-1));
        ui.set_ram_pct(ram.unwrap_or(-1));
    });
}

#[cfg(windows)]
fn sample() -> (Option<Cpu>, Option<i32>) {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: Each call writes only to distinct, correctly sized local buffers.
    let cpu = (unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0).then(|| Cpu {
        // Windows kernel time already includes idle time.
        total: ticks(kernel) + ticks(user),
        idle: ticks(idle),
    });
    let ram = (unsafe { GlobalMemoryStatusEx(&mut memory) } != 0)
        .then_some(memory.dwMemoryLoad)
        .filter(|&percent| percent <= 100)
        .map(|percent| percent as i32);
    (cpu, ram)
}

#[cfg(any(target_os = "linux", test))]
fn linux_cpu(line: &str) -> Option<Cpu> {
    let mut fields = line.split_ascii_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    // user, nice, system, idle, iowait, irq, softirq, steal. Guest is
    // already counted in user/nice. Read only the aggregate CPU line.
    let mut counts = [0u64; 8];
    for count in &mut counts {
        *count = fields.next()?.parse().ok()?;
    }
    Some(Cpu {
        total: counts.iter().copied().try_fold(0u64, u64::checked_add)?,
        idle: counts[3].checked_add(counts[4])?,
    })
}

#[cfg(any(target_os = "linux", test))]
fn linux_ram(info: &str) -> Option<i32> {
    let kib = |key: &str| -> Option<u64> {
        info.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_ascii_whitespace()
            .next()?
            .parse()
            .ok()
    };
    used_percent(kib("MemTotal:")?, kib("MemAvailable:")?)
}

#[cfg(target_os = "linux")]
fn sample() -> (Option<Cpu>, Option<i32>) {
    use std::{
        fs,
        io::{BufRead, BufReader},
    };
    let cpu = fs::File::open("/proc/stat").ok().and_then(|file| {
        let mut line = String::new();
        BufReader::new(file).read_line(&mut line).ok()?;
        linux_cpu(&line)
    });
    let ram = fs::read_to_string("/proc/meminfo")
        .ok()
        .as_deref()
        .and_then(linux_ram);
    (cpu, ram)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn sample() -> (Option<Cpu>, Option<i32>) {
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_basenames_and_user_overrides() {
        let visibility = Visibility {
            game_apps: " My GAME.exe،Code.exe;custom.exe,other.exe".into(),
            video_apps: "cs2.exe,custom.exe".into(),
            ..Default::default()
        };
        for name in [
            "T3 Code.exe",
            "T3 Code (Nightly).exe",
            "CODE - Insiders.exe",
            "pwsh.exe",
            "WindowsTerminal.exe",
        ] {
            assert_eq!(page(name, &visibility), 14);
        }
        for name in [
            "dota2.EXE",
            "my game.exe",
            "code.exe",
            "custom.exe",
            "other.exe",
        ] {
            assert_eq!(page(name, &visibility), 16);
        }
        for name in ["cs2.exe", "dota2.exe.bak", "MyCode.exe", "chrome.exe", ""] {
            assert_eq!(page(name, &visibility), 0);
        }
        assert_eq!(page("Code.exe", &Visibility::default()), 14);
    }

    #[test]
    fn skip_our_windows_and_unavailable_pid() {
        let other = if std::process::id() == 1 { 2 } else { 1 };
        assert!(!external(0, None));
        assert!(!external(std::process::id(), None));
        assert!(!external(other, Some(other)));
        assert!(external(other, None));
    }

    #[test]
    fn cpu_uses_only_valid_recent_deltas() {
        let now = Instant::now();
        let start = Cpu {
            total: 100,
            idle: 80,
        };
        let end = Cpu {
            total: 300,
            idle: 130,
        };
        let last = Some((now, start));
        assert_eq!(usage(None, now, end), None);
        assert_eq!(usage(last, now, end), Some(75));
        assert_eq!(usage(last, now, start), None);
        assert_eq!(usage(Some((now, end)), now, start), None);
        assert_eq!(usage(last, now + Duration::from_secs(30), end), None);
        assert_eq!(used_percent(100, 100), Some(0));
        assert_eq!(used_percent(100, 0), Some(100));
        assert_eq!(used_percent(100, 101), None);
    }

    #[test]
    fn procfs_excludes_guest_and_counts_reclaimable_memory_as_available() {
        let cpu = linux_cpu("cpu  20 10 5 45 5 5 5 5 10 2").unwrap();
        assert_eq!((cpu.total, cpu.idle), (100, 50));
        assert!(linux_cpu("cpu0 1 2 3 4 5 6 7 8").is_none());
        assert!(linux_cpu("cpu 10 5").is_none());
        assert_eq!(
            linux_ram("MemTotal: 4000 kB\nMemFree: 120 kB\nMemAvailable: 1000 kB"),
            Some(75)
        );
        assert_eq!(linux_ram("MemTotal: 4096 kB"), None);
    }
}
