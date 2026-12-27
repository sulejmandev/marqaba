//! Additional island settings. Scale and transparency stay at the top level
//! so existing settings files and the dashboard keep their original values.
use crate::{Material, SurfaceStyle};
use serde::{Deserialize, Serialize};
use slint::winit_030::winit::window::Window;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub width_pct: i32,
    pub height_pct: i32,
    pub roundness: i32,
    pub shadow: i32,
    pub material: Material,
    pub blur: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            width_pct: 100,
            height_pct: 100,
            roundness: 100,
            shadow: 0,
            material: Material::Dark,
            blur: false,
        }
    }
}

impl Appearance {
    pub fn normalize(&mut self) {
        // The compact bar already fits the English title tightly at 100%.
        self.width_pct = self.width_pct.clamp(100, 150);
        self.height_pct = self.height_pct.clamp(80, 150);
        self.roundness = self.roundness.clamp(0, 100);
        self.shadow = self.shadow.clamp(0, 100);
    }
}

impl From<&Appearance> for SurfaceStyle {
    fn from(value: &Appearance) -> Self {
        let mut value = value.clone();
        value.normalize();
        Self {
            width_pct: value.width_pct,
            height_pct: value.height_pct,
            roundness: value.roundness,
            shadow: value.shadow,
            material: value.material,
            blur: value.blur,
        }
    }
}

impl From<SurfaceStyle> for Appearance {
    fn from(style: SurfaceStyle) -> Self {
        let mut value = Self {
            width_pct: style.width_pct,
            height_pct: style.height_pct,
            roundness: style.roundness,
            shadow: style.shadow,
            material: style.material,
            blur: style.blur,
        };
        value.normalize();
        value
    }
}

/// Request background acrylic on Windows 11 22H2+. DWM may ignore the
/// request, e.g. with transparency effects disabled. Slint always paints
/// the selected fill independently. Do not change the region or frame.
pub fn apply_backdrop(window: &Window, blur: bool) {
    #[cfg(windows)]
    {
        use slint::winit_030::winit::platform::windows::{BackdropType, WindowExtWindows};
        window.set_system_backdrop(if blur {
            BackdropType::TransientWindow
        } else {
            BackdropType::None
        });
    }
    #[cfg(not(windows))]
    let _ = (window, blur);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_keep_the_original_island() {
        let defaults = Appearance::default();
        assert_eq!(serde_json::from_str::<Appearance>("{}").unwrap(), defaults);
        let edited: Appearance =
            serde_json::from_str(r#"{"material":"glass","blur":true}"#).unwrap();
        assert_eq!(
            edited,
            Appearance {
                material: Material::Glass,
                blur: true,
                ..defaults
            }
        );
        assert_eq!(Appearance::from(SurfaceStyle::from(&edited)), edited);
    }

    #[test]
    fn limits_apply_in_both_directions() {
        let invalid = Appearance {
            width_pct: 1,
            height_pct: 999,
            roundness: -1,
            shadow: 240,
            ..Appearance::default()
        };
        let mut style = SurfaceStyle::from(&invalid);
        assert_eq!(
            (
                style.width_pct,
                style.height_pct,
                style.roundness,
                style.shadow
            ),
            (100, 150, 0, 100)
        );
        style.width_pct = 200;
        style.height_pct = 0;
        let value = Appearance::from(style);
        assert_eq!((value.width_pct, value.height_pct), (150, 80));
    }
}
