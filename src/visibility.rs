//! One foreground check per maintenance tick, shared by all island windows.
//! Windows compares the foreground client area to the full physical monitor.
//! Other platforms leave islands visible when no native detector is available.

use crate::VisibilityOptions;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visibility {
    pub hide_fullscreen: bool,
}

impl Default for Visibility {
    fn default() -> Self {
        Self {
            hide_fullscreen: true,
        }
    }
}

impl From<&Visibility> for VisibilityOptions {
    fn from(value: &Visibility) -> Self {
        Self {
            hide_fullscreen: value.hide_fullscreen,
        }
    }
}

impl From<VisibilityOptions> for Visibility {
    fn from(value: VisibilityOptions) -> Self {
        Self {
            hide_fullscreen: value.hide_fullscreen,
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
}

#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    fullscreen: Option<Bounds>,
}

impl State {
    /// Use any point on the target display, in physical virtual-desktop pixels.
    pub fn hidden_at(&self, x: i32, y: i32) -> bool {
        self.fullscreen.is_some_and(|screen| screen.contains(x, y))
    }
}

impl Controller {
    pub fn set_dashboard_pid(&self, pid: Option<u32>) {
        self.dashboard_pid.set(pid);
    }

    pub fn poll(&self, settings: &Visibility) -> State {
        let fullscreen = if settings.hide_fullscreen {
            native::foreground(self.dashboard_pid.get())
        } else {
            None
        };
        State { fullscreen }
    }
}

#[cfg(not(windows))]
mod native {
    pub(super) fn foreground(_: Option<u32>) -> Option<super::Bounds> {
        None
    }
}

#[cfg(windows)]
mod native {
    use super::Bounds;
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow},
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

    pub(super) fn foreground(dashboard_pid: Option<u32>) -> Option<Bounds> {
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
            Some(bounds)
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
}
