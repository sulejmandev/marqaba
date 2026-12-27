//! Runtime policy only. Always store the original motion and blur preferences.
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Performance {
    Eco,
    Smooth,
    #[default]
    #[serde(other)]
    Balanced,
}

impl From<i32> for Performance {
    fn from(index: i32) -> Self {
        match index {
            0 => Self::Eco,
            2 => Self::Smooth,
            _ => Self::Balanced,
        }
    }
}

impl Performance {
    pub fn index(self) -> i32 {
        match self {
            Self::Eco => 0,
            Self::Balanced => 1,
            Self::Smooth => 2,
        }
    }

    pub fn effective_motion(self, enabled: bool) -> bool {
        enabled && self != Self::Eco
    }

    pub fn effective_blur(self, enabled: bool) -> bool {
        enabled && self != Self::Eco
    }

    /// Sample open/close transitions at this interval. Their duration, including
    /// the instant transition at zero, remains a separate user preference.
    pub fn frame_ms(self) -> i32 {
        match self {
            Self::Eco => 32,
            Self::Balanced => 16,
            Self::Smooth => 10,
        }
    }

    pub fn monitor_scan_interval(self) -> Duration {
        Duration::from_secs(match self {
            Self::Eco => 6,
            Self::Balanced | Self::Smooth => 3,
        })
    }

    /// This timer also handles second launches, fullscreen rules and resume.
    /// Limit the expensive display scan separately so Eco stays responsive.
    pub fn maintenance_tick(self) -> Duration {
        Duration::from_millis(750)
    }

    pub fn pointer_follow_interval(self) -> Duration {
        Duration::from_millis(match self {
            Self::Eco => 270,
            Self::Balanced => 180,
            Self::Smooth => 90,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Performance::{self, Balanced, Eco, Smooth};
    use std::time::Duration;

    #[test]
    fn dashboard_indices_and_settings_names_are_stable() {
        for (mode, index, name) in [
            (Eco, 0, "eco"),
            (Balanced, 1, "balanced"),
            (Smooth, 2, "smooth"),
        ] {
            assert_eq!(mode.index(), index);
            assert_eq!(Performance::from(index), mode);
            assert_eq!(serde_json::to_value(mode).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<Performance>(name.into()).unwrap(),
                mode
            );
        }
        assert_eq!(Performance::default(), Balanced);
        assert_eq!(Performance::from(-1), Balanced);
        assert_eq!(Performance::from(3), Balanced);
        assert_eq!(
            serde_json::from_str::<Performance>(r#""future""#).unwrap(),
            Balanced
        );
    }

    #[test]
    fn modes_never_enable_disabled_effects() {
        for mode in [Eco, Balanced, Smooth] {
            assert!(!mode.effective_motion(false));
            assert!(!mode.effective_blur(false));
            assert_eq!(mode.effective_motion(true), mode != Eco);
            assert_eq!(mode.effective_blur(true), mode != Eco);
        }
    }

    #[test]
    fn keep_launch_latency_constant_and_limit_background_scans() {
        for (mode, frame, follow, scan) in [
            (Eco, 32, 270, 6),
            (Balanced, 16, 180, 3),
            (Smooth, 10, 90, 3),
        ] {
            assert_eq!(mode.frame_ms(), frame);
            assert_eq!(
                mode.pointer_follow_interval(),
                Duration::from_millis(follow)
            );
            assert_eq!(mode.monitor_scan_interval(), Duration::from_secs(scan));
            assert_eq!(mode.maintenance_tick(), Duration::from_millis(750));
        }
    }
}
