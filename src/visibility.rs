//! One foreground check per maintenance tick, shared by all island windows.
//! Windows compares the foreground client area to the full physical monitor.
//! Other platforms leave islands visible when no native detector is available.

use crate::VisibilityOptions;
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    time::{Duration, SystemTime},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visibility {
    pub hide_fullscreen: bool,
    pub games: Policy,
    pub video: Policy,
    pub game_apps: String,
    pub video_apps: String,
}

impl Default for Visibility {
    fn default() -> Self {
        Self {
            hide_fullscreen: true,
            games: Policy::Default,
            video: Policy::Default,
            game_apps: String::new(),
            video_apps: String::new(),
        }
    }
}

/// Per-category behavior applies only to fullscreen apps. Unknown executables
/// and protected processes always follow the general fullscreen preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    #[default]
    Default,
    Hide,
    Show,
}

impl Policy {
    fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Hide,
            2 => Self::Show,
            _ => Self::Default,
        }
    }

    fn hides(self, default: bool) -> bool {
        match self {
            Self::Default => default,
            Self::Hide => true,
            Self::Show => false,
        }
    }
}

impl Visibility {
    fn needs_name(&self) -> bool {
        [self.games, self.video]
            .iter()
            .any(|rule| rule.hides(self.hide_fullscreen) != self.hide_fullscreen)
    }

    #[cfg(any(windows, test))]
    pub fn hides_fullscreen(&self, executable: Option<&str>) -> bool {
        let Some(name) = executable.filter(|name| !name.is_empty()) else {
            return self.hide_fullscreen;
        };
        // User entries take precedence over built-ins. A duplicate in both
        // user lists is a game. No titles, URLs or playback state are read.
        let matches = |list: &str| {
            list.split([',', ';', '،'])
                .any(|item| item.trim().eq_ignore_ascii_case(name))
        };
        let rule = if matches(&self.game_apps) {
            self.games
        } else if matches(&self.video_apps) {
            self.video
        } else if matches(
            "cs2.exe,dota2.exe,FortniteClient-Win64-Shipping.exe,League of Legends.exe,VALORANT-Win64-Shipping.exe,RobloxPlayerBeta.exe,Minecraft.Windows.exe",
        ) {
            self.games
        } else if matches(
            "vlc.exe,mpv.exe,mpvnet.exe,mpc-hc.exe,mpc-hc64.exe,mpc-be.exe,mpc-be64.exe,PotPlayerMini64.exe,wmplayer.exe,Video.UI.exe",
        ) {
            self.video
        } else {
            Policy::Default
        };
        rule.hides(self.hide_fullscreen)
    }
}

impl From<&Visibility> for VisibilityOptions {
    fn from(value: &Visibility) -> Self {
        Self {
            hide_fullscreen: value.hide_fullscreen,
            games: value.games as i32,
            video: value.video as i32,
            game_apps: value.game_apps.as_str().into(),
            video_apps: value.video_apps.as_str().into(),
        }
    }
}

impl From<VisibilityOptions> for Visibility {
    fn from(value: VisibilityOptions) -> Self {
        Self {
            hide_fullscreen: value.hide_fullscreen,
            games: Policy::from_index(value.games),
            video: Policy::from_index(value.video),
            game_apps: value.game_apps.to_string(),
            video_apps: value.video_apps.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Bounds {
    fn contains(self, x: i32, y: i32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    // Allow one physical pixel of rounding. Checking the client rectangle
    // excludes maximized frames whose invisible borders extend past the screen.
    #[cfg(any(windows, test))]
    fn filled_by(self, client: Self) -> bool {
        self.left < self.right
            && self.top < self.bottom
            && self.left.abs_diff(client.left) <= 1
            && self.top.abs_diff(client.top) <= 1
            && self.right.abs_diff(client.right) <= 1
            && self.bottom.abs_diff(client.bottom) <= 1
    }
}

#[derive(Default)]
pub struct Controller {
    dashboard_pid: Cell<Option<u32>>,
    // Session-only. Count time spent asleep as part of the pause.
    pause_window: Cell<Option<(SystemTime, Duration)>>,
    last_poll: Cell<Option<SystemTime>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    fullscreen: Option<Bounds>,
    paused: bool,
    /// Refresh placement, display inventory and clock after a long gap.
    pub resumed: bool,
}

impl State {
    /// Use any point on the target display, in physical virtual-desktop pixels.
    pub fn hidden_at(&self, x: i32, y: i32) -> bool {
        self.paused || self.fullscreen.is_some_and(|screen| screen.contains(x, y))
    }
}

impl Controller {
    pub fn set_dashboard_pid(&self, pid: Option<u32>) {
        self.dashboard_pid.set(pid);
    }

    /// Pause all islands for up to an hour. Zero resumes normal policy now.
    pub fn pause(&self, minutes: i32) {
        self.pause_at(SystemTime::now(), minutes);
    }

    fn pause_at(&self, now: SystemTime, minutes: i32) {
        let seconds = minutes.clamp(0, 60) as u64 * 60;
        self.pause_window
            .set((seconds > 0).then_some((now, Duration::from_secs(seconds))));
    }

    pub fn paused(&self) -> bool {
        self.paused_at(SystemTime::now())
    }

    fn paused_at(&self, now: SystemTime) -> bool {
        // A backwards clock change must not leave an unreachable island.
        if let Some((start, duration)) = self.pause_window.get()
            && now
                .duration_since(start)
                .is_ok_and(|elapsed| elapsed < duration)
        {
            return true;
        }
        self.pause_window.set(None);
        false
    }

    // The regular UI timer also covers platforms without power events. A
    // suspend, blocked event loop or clock change can all warrant a refresh.
    fn resumed_at(&self, now: SystemTime) -> bool {
        self.last_poll.replace(Some(now)).is_some_and(|previous| {
            !matches!(now.duration_since(previous), Ok(gap) if gap < Duration::from_secs(5))
        })
    }

    /// Call once per maintenance tick, at a cadence well below five seconds.
    pub fn poll(&self, settings: &Visibility) -> State {
        let now = SystemTime::now();
        let resumed = self.resumed_at(now);
        let paused = self.paused_at(now);
        let fullscreen = if !paused && (settings.hide_fullscreen || settings.needs_name()) {
            native::foreground(self.dashboard_pid.get(), settings)
        } else {
            None
        };
        State {
            fullscreen,
            paused,
            resumed,
        }
    }
}

#[cfg(not(windows))]
mod native {
    pub(super) fn foreground(_: Option<u32>, _: &super::Visibility) -> Option<super::Bounds> {
        None
    }
}

#[cfg(windows)]
mod native {
    use super::{Bounds, Visibility};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, RECT},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow},
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{
            GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowInfo,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, WINDOWINFO,
        },
    };

    impl From<RECT> for Bounds {
        fn from(rect: RECT) -> Self {
            Self {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            }
        }
    }

    // Ask only for the active fullscreen app's basename, and only when a
    // category can change the outcome. Keep neither a process list nor a log.
    fn basename(pid: u32) -> Option<String> {
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        // SAFETY: The limited query handle is checked and closed exactly once.
        // Windows writes at most len UTF-16 units to the supplied array.
        unsafe {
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
        String::from_utf16(name).ok()
    }

    pub(super) fn foreground(dashboard_pid: Option<u32>, settings: &Visibility) -> Option<Bounds> {
        // SAFETY: The window/monitor handles are borrowed from Windows. All
        // output buffers are local, sized as advertised, and checked on failure.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null()
                || hwnd == GetDesktopWindow()
                || hwnd == GetShellWindow()
                || IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
            {
                return None;
            }
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, &mut pid) == 0
                || pid == 0
                || pid == std::process::id()
                || Some(pid) == dashboard_pid
            {
                return None;
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
            let mut screen = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut window = WINDOWINFO {
                cbSize: size_of::<WINDOWINFO>() as u32,
                ..Default::default()
            };
            if monitor.is_null()
                || GetMonitorInfoW(monitor, &mut screen) == 0
                || GetWindowInfo(hwnd, &mut window) == 0
            {
                return None;
            }
            let bounds = Bounds::from(screen.rcMonitor);
            if !bounds.filled_by(window.rcClient.into()) {
                return None;
            }
            // Secondary desktop surfaces may be WorkerW instead of the shell HWND.
            let mut class = [0u16; 256];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if len == 0
                || [
                    "Progman",
                    "WorkerW",
                    "Shell_TrayWnd",
                    "Shell_SecondaryTrayWnd",
                ]
                .iter()
                .any(|name| {
                    name.encode_utf16()
                        .eq(class[..len as usize].iter().copied())
                })
            {
                return None;
            }
            let name = if settings.needs_name() {
                basename(pid)
            } else {
                None
            };
            settings.hides_fullscreen(name.as_deref()).then_some(bounds)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Bounds = Bounds {
        left: -1920,
        top: -120,
        right: 0,
        bottom: 960,
    };

    #[test]
    fn fullscreen_uses_monitor_not_work_area_or_outer_frame() {
        assert!(LEFT.filled_by(LEFT));
        assert!(LEFT.filled_by(Bounds {
            bottom: 959,
            ..LEFT
        }));
        assert!(!LEFT.filled_by(Bounds {
            bottom: 920,
            ..LEFT
        }));
        assert!(!LEFT.filled_by(Bounds { top: -90, ..LEFT }));
        assert!(!LEFT.filled_by(Bounds {
            right: 1920,
            ..LEFT
        }));
    }

    #[test]
    fn hides_only_the_foreground_display() {
        let state = State {
            fullscreen: Some(LEFT),
            ..State::default()
        };
        assert!(state.hidden_at(-1920, -120));
        assert!(state.hidden_at(-1, 959));
        assert!(!state.hidden_at(0, 0));
        assert!(!state.hidden_at(-20, 960));
        assert!(!State::default().hidden_at(-1, 0));
    }

    #[test]
    fn missing_settings_take_defaults() {
        let settings: Visibility = serde_json::from_str("{}").unwrap();
        assert!(settings.hide_fullscreen);
        assert_eq!(settings, VisibilityOptions::from(&settings).into());
    }

    #[test]
    fn explicit_names_override_builtins_but_never_match_substrings() {
        let settings = Visibility {
            games: Policy::Show,
            video: Policy::Hide,
            game_apps: " MY Game.exe،vlc.EXE; Another.exe ".into(),
            video_apps: "cs2.exe,Another.exe".into(),
            ..Default::default()
        };
        for name in ["my game.exe", "VLC.exe", "Another.exe", "DOTA2.exe"] {
            assert!(!settings.hides_fullscreen(Some(name)));
        }
        for name in ["my game.exe.bak", "CS2.exe", "chrome.exe", ""] {
            assert!(settings.hides_fullscreen(Some(name)));
        }
        assert_eq!(settings, VisibilityOptions::from(&settings).into());
    }

    #[test]
    fn category_can_hide_when_fullscreen_normally_shows() {
        let mut settings = Visibility {
            hide_fullscreen: false,
            ..Default::default()
        };
        assert!(!settings.needs_name());
        settings.video = Policy::Hide;
        assert!(settings.needs_name());
        assert!(settings.hides_fullscreen(Some("mpv.exe")));
        assert!(!settings.hides_fullscreen(Some("cs2.exe")));
        assert!(!settings.hides_fullscreen(None));
        assert_eq!(Policy::from_index(42), Policy::Default);
    }

    #[test]
    fn pause_expires_across_sleep_and_can_be_cancelled() {
        let controller = Controller::default();
        let start = SystemTime::UNIX_EPOCH;
        controller.pause_at(start, 15);
        assert!(controller.paused_at(start + Duration::from_secs(899)));
        assert!(!controller.paused_at(start + Duration::from_secs(900)));
        assert!(!controller.paused_at(start));
        controller.pause_at(start + Duration::from_secs(30), 60);
        assert!(!controller.paused_at(start));
        controller.pause_at(start, 60);
        controller.pause_at(start, 0);
        assert!(!controller.paused_at(start));
    }

    #[test]
    fn pause_overrides_all_monitors_and_app_rules() {
        let controller = Controller::default();
        controller.pause(30);
        let state = controller.poll(&Visibility::default());
        assert!(state.hidden_at(-1920, -120));
        assert!(state.hidden_at(0, 0));
        controller.pause(0);
        assert!(!controller.paused());
    }

    #[test]
    fn wake_requests_one_refresh_then_returns_to_regular_cadence() {
        let controller = Controller::default();
        let start = SystemTime::UNIX_EPOCH;
        assert!(!controller.resumed_at(start));
        assert!(!controller.resumed_at(start + Duration::from_secs(1)));
        assert!(controller.resumed_at(start + Duration::from_secs(2000)));
        assert!(!controller.resumed_at(start + Duration::from_secs(2001)));
        assert!(controller.resumed_at(start));
    }
}
