//! Runtime display indices are valid for one winit snapshot only. Persist the
//! preferred device and its layout independently from temporary fallback choices.
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use slint::winit_030::{WinitWindowAccessor, winit::monitor::MonitorHandle};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    All,
    FollowMouse,
    #[default]
    #[serde(other)]
    Selected,
}

impl DisplayMode {
    pub fn index(self) -> i32 {
        match self {
            Self::Selected => 0,
            Self::All => 1,
            Self::FollowMouse => 2,
        }
    }
}

impl From<i32> for DisplayMode {
    fn from(value: i32) -> Self {
        match value {
            1 => Self::All,
            2 => Self::FollowMouse,
            _ => Self::Selected,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub size: i32,
    pub position: i32,
    pub gap: i32,
    pub notch: bool,
    pub transparency: i32,
}

impl Default for Layout {
    fn default() -> Self {
        Self::from(&Settings::default())
    }
}

impl From<&Settings> for Layout {
    fn from(settings: &Settings) -> Self {
        Self {
            size: settings.size,
            position: settings.position,
            gap: settings.gap,
            notch: settings.notch,
            transparency: settings.transparency,
        }
    }
}

impl Layout {
    fn bounded(self) -> Self {
        Self {
            size: self.size.clamp(80, 125),
            position: self.position.clamp(0, 2),
            gap: self.gap.clamp(0, 72),
            transparency: self.transparency.clamp(0, 60),
            ..self
        }
    }

    pub fn apply(self, settings: &mut Settings) {
        let layout = self.bounded();
        settings.size = layout.size;
        settings.position = layout.position;
        settings.gap = layout.gap;
        settings.notch = layout.notch;
        settings.transparency = layout.transparency;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub mode: DisplayMode,
    pub preferred: Option<String>,
    pub profiles: BTreeMap<String, Layout>,
}

impl DisplaySettings {
    /// Migrate an index only while it is available. Never persist a substitute
    /// for an unplugged display, even if another monitor now has its index.
    pub fn remember_legacy(&mut self, screens: &[Display], legacy: usize) -> bool {
        if self.preferred.is_none()
            && let Some(screen) = screens.iter().find(|s| s.index == legacy)
        {
            self.preferred = Some(screen.id.clone());
            return true;
        }
        false
    }

    pub fn selected<'a>(&self, screens: &'a [Display], legacy: usize) -> Option<&'a Display> {
        let requested = match &self.preferred {
            Some(id) => screens.iter().find(|s| &s.id == id),
            None => screens.iter().find(|s| s.index == legacy),
        };
        requested
            .or_else(|| screens.iter().find(|s| s.primary))
            .or_else(|| screens.first())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub id: String,
    pub index: usize,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Display {
    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        // Compare physical pixels, including desktops left of or above the origin.
        (0..i64::from(self.width)).contains(&(i64::from(x) - i64::from(self.x)))
            && (0..i64::from(self.height)).contains(&(i64::from(y) - i64::from(self.y)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub index: usize,
    pub layout: Layout,
}

impl Target {
    /// Apply to a working copy for a single island. Leave persisted settings intact.
    pub fn apply(&self, settings: &mut Settings) {
        self.layout.apply(settings);
        settings.monitor = self.index;
    }
}

pub fn layout(settings: &Settings, id: &str) -> Layout {
    settings
        .displays
        .profiles
        .get(id)
        .copied()
        .unwrap_or_else(|| Layout::from(settings))
        .bounded()
}

/// Pure desired window set, keyed by device identity. If enumeration is temporarily
/// empty, keep the window used to query winit alive and retry on the next refresh.
pub fn plan(settings: &Settings, screens: &[Display], cursor: Option<(i32, i32)>) -> Vec<Target> {
    let target = |screen: &Display| Target {
        id: screen.id.clone(),
        index: screen.index,
        layout: layout(settings, &screen.id),
    };
    let hovered = match settings.displays.mode {
        DisplayMode::All => return screens.iter().map(target).collect(),
        DisplayMode::Selected => None,
        DisplayMode::FollowMouse => cursor.and_then(|p| screens.iter().find(|s| s.contains(p))),
    };
    hovered
        .or_else(|| settings.displays.selected(screens, settings.monitor))
        .into_iter()
        .map(target)
        .collect()
}

pub fn inventory(window: &slint::Window) -> Vec<Display> {
    window
        .with_winit_window(|window| {
            let primary = window.primary_monitor();
            let mut screens = Vec::new();
            for (index, monitor) in window.available_monitors().enumerate() {
                let Some(screen) = describe(&monitor, index, primary.as_ref() == Some(&monitor))
                else {
                    // A partial snapshot could bind a legacy index to the wrong device.
                    return Vec::new();
                };
                if screen.width == 0 || screen.height == 0 {
                    return Vec::new();
                }
                screens.push(screen);
            }
            disambiguate(&mut screens);
            screens
        })
        .unwrap_or_default()
}

// If an OS exposes identical names, giving the first screen an unsuffixed
// key could transfer its profile to a different device after reordering.
fn disambiguate(screens: &mut [Display]) {
    let mut groups = BTreeMap::<String, Vec<usize>>::new();
    for (i, screen) in screens.iter().enumerate() {
        groups.entry(screen.id.clone()).or_default().push(i);
    }
    for group in groups.values().filter(|group| group.len() > 1) {
        for &i in group {
            let screen = &screens[i];
            let mirrored = group
                .iter()
                .any(|&j| i != j && (screen.x, screen.y) == (screens[j].x, screens[j].y));
            let mut key = format!("{}@{},{}", screen.id, screen.x, screen.y);
            if mirrored {
                key.push_str(&format!("#{}", screen.index));
            }
            screens[i].id = key;
        }
    }
}

#[cfg(not(windows))]
fn describe(monitor: &MonitorHandle, index: usize, primary: bool) -> Option<Display> {
    let origin = monitor.position();
    let size = monitor.size();
    let id = monitor
        .name()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("unnamed@{},{}", origin.x, origin.y));
    Some(Display {
        id,
        index,
        primary,
        x: origin.x,
        y: origin.y,
        width: size.width,
        height: size.height,
    })
}

#[cfg(windows)]
fn describe(monitor: &MonitorHandle, index: usize, primary: bool) -> Option<Display> {
    use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
    use windows_sys::Win32::{
        Graphics::Gdi::{
            DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, HMONITOR,
            MONITORINFOEXW,
        },
        UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
    };

    fn wide(value: &[u16]) -> String {
        let end = value.iter().position(|&c| c == 0).unwrap_or(value.len());
        String::from_utf16_lossy(&value[..end])
    }

    // winit's Windows name/position/size getters unwrap GetMonitorInfoW.
    // A handle can become invalid between enumeration and this query.
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: MONITORINFO is the first field of MONITORINFOEXW. The system
    // validates the borrowed monitor handle and fills this local buffer.
    if unsafe {
        GetMonitorInfoW(
            monitor.hmonitor() as HMONITOR,
            std::ptr::from_mut(&mut info).cast(),
        )
    } == 0
    {
        return None;
    }
    let bounds = info.monitorInfo.rcMonitor;
    let adapter = wide(&info.szDevice);
    if adapter.is_empty() {
        return None;
    }

    // The PnP interface survives changes to the order, resolution and desktop
    // origin. Remote/virtual displays may expose just a GDI adapter name.
    let mut id = format!("adapter:{adapter}");
    for ordinal in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: szDevice is the system-provided nul-terminated adapter name,
        // and device is a writable structure with its byte count initialized.
        if unsafe {
            EnumDisplayDevicesW(
                info.szDevice.as_ptr(),
                ordinal,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        } == 0
        {
            break;
        }
        if device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 && device.DeviceID[0] != 0 {
            id = format!("pnp:{}", wide(&device.DeviceID).to_ascii_lowercase());
            break;
        }
    }
    Some(Display {
        id,
        index,
        primary,
        x: bounds.left,
        y: bounds.top,
        width: bounds.right.checked_sub(bounds.left)?.try_into().ok()?,
        height: bounds.bottom.checked_sub(bounds.top)?.try_into().ok()?,
    })
}

#[cfg(windows)]
pub fn pointer() -> Option<(i32, i32)> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT::default();
    // SAFETY: GetCursorPos writes one POINT. A locked desktop can reject the query.
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

#[cfg(not(windows))]
pub fn pointer() -> Option<(i32, i32)> {
    // Winit exposes only window-local cursor events on these platforms.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screens() -> Vec<Display> {
        vec![
            Display {
                id: "external".into(),
                index: 0,
                primary: false,
                x: -1920,
                y: -200,
                width: 1920,
                height: 1080,
            },
            Display {
                id: "internal".into(),
                index: 1,
                primary: true,
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            },
        ]
    }

    #[test]
    fn duplicate_names_do_not_swap_profiles_when_enumeration_changes() {
        let mut monitors = screens();
        monitors[1].id = monitors[0].id.clone();
        let mut reordered = monitors.clone();
        reordered.reverse();
        reordered[0].index = 0;
        reordered[1].index = 1;
        disambiguate(&mut monitors);
        disambiguate(&mut reordered);
        assert_ne!(monitors[0].id, monitors[1].id);
        assert_eq!(monitors[0].id, reordered[1].id);
        assert_eq!(monitors[1].id, reordered[0].id);
    }

    #[test]
    fn legacy_settings_keep_their_layout_and_wait_for_missing_index() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"monitor":1,"size":110,"notch":true}"#).unwrap();
        let screens = screens();
        assert_eq!(settings.displays, DisplaySettings::default());
        assert!(
            !settings
                .displays
                .remember_legacy(&screens[..1], settings.monitor)
        );
        assert_eq!(plan(&settings, &screens[..1], None)[0].id, "external");
        assert!(
            settings
                .displays
                .remember_legacy(&screens, settings.monitor)
        );
        let target = &plan(&settings, &screens, None)[0];
        assert_eq!(target.id, "internal");
        assert_eq!(target.layout.size, 110);
        assert!(target.layout.notch);
    }

    #[test]
    fn unplug_falls_back_without_overwriting_and_replug_restores_by_id() {
        let mut settings = Settings::default();
        let mut screens = screens();
        assert!(settings.displays.remember_legacy(&screens, 0));
        let custom = Layout {
            position: 2,
            gap: 31,
            size: 96,
            transparency: 24,
            notch: true,
        };
        settings.displays.profiles.insert("external".into(), custom);
        let mut external = screens.remove(0);
        screens[0].index = 0;
        assert!(!settings.displays.remember_legacy(&screens, 0));
        let fallback = plan(&settings, &screens, None);
        assert_eq!(fallback[0].id, "internal");
        assert_eq!(fallback[0].layout, Layout::default());
        external.index = 1;
        external.x = 2560;
        external.width = 3840;
        screens.push(external);
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        let targets = plan(&restored, &screens, None);
        assert_eq!(
            targets,
            [Target {
                id: "external".into(),
                index: 1,
                layout: custom
            }]
        );
        let mut applied = restored.clone();
        targets[0].apply(&mut applied);
        assert_eq!(Layout::from(&applied), custom);
        assert_eq!(applied.monitor, 1);
        assert_eq!(applied.displays, settings.displays);
    }

    #[test]
    fn all_monitors_have_independent_profiles_and_bounded_values() {
        let settings: Settings = serde_json::from_str(
            r#"{
            "displays":{"mode":"all","profiles":{
                "external":{"size":-1,"position":5,"gap":100,"transparency":85},
                "internal":{"notch":true}
            }}
        }"#,
        )
        .unwrap();
        let screens = screens();
        let targets = plan(&settings, &screens, None);
        assert_eq!(targets.len(), 2);
        assert_eq!(
            targets[0].layout,
            Layout {
                size: 80,
                position: 2,
                gap: 72,
                notch: false,
                transparency: 60
            }
        );
        assert_eq!(
            targets[1].layout,
            Layout {
                notch: true,
                ..Layout::default()
            }
        );
        assert_eq!(plan(&settings, &screens[..1], None), targets[..1]);
        assert_eq!(plan(&settings, &screens, None), targets);
    }

    #[test]
    fn follow_mouse_uses_half_open_physical_bounds_and_safe_fallbacks() {
        let mut settings = Settings::default();
        settings.displays.mode = DisplayMode::FollowMouse;
        settings.displays.preferred = Some("offline".into());
        let screens = screens();
        for p in [(-1920, -200), (-1, 879)] {
            assert_eq!(plan(&settings, &screens, Some(p))[0].id, "external");
        }
        for p in [None, Some((0, 0)), Some((-1, 880)), Some((-1921, 0))] {
            assert_eq!(plan(&settings, &screens, p)[0].id, "internal");
        }
        settings.displays.preferred = Some("external".into());
        assert_eq!(plan(&settings, &screens, None)[0].id, "external");
        assert_eq!(plan(&settings, &screens, Some((0, 0)))[0].id, "internal");
    }

    #[test]
    fn empty_inventory_and_unknown_modes_are_safe() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"displays":{"mode":"unknown"}}"#).unwrap();
        assert_eq!(settings.displays.mode, DisplayMode::Selected);
        for index in 0..=2 {
            settings.displays.mode = DisplayMode::from(index);
            assert_eq!(settings.displays.mode.index(), index);
            assert!(plan(&settings, &[], Some((0, 0))).is_empty());
        }
    }
}
