use crate::Assistant;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use slint::Color;
use std::{fs, io, path::PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub sources: crate::sources::Sources,
    pub widgets: crate::widgets::Widgets,
    pub performance: crate::performance::Performance,
    pub themes: crate::themes::Themes,
    pub notifications: crate::notifications::Notifications,
    pub island_layout: crate::island_layout::IslandLayout,
    pub hotkeys: crate::hotkeys::Hotkeys,
    pub visibility: crate::visibility::Visibility,
    pub displays: crate::displays::DisplaySettings,
    pub appearance: crate::appearance::Appearance,
    pub behavior: crate::behavior::Behavior,
    pub size: i32,
    pub menu_size: i32,
    pub transparency: i32,
    pub gap: i32,
    pub notch: bool,
    pub position: i32,
    pub monitor: usize,
    pub arabic: bool,
    pub accent: u32,
    pub assistant: Assistant,
    pub motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sources: Default::default(),
            widgets: Default::default(),
            notifications: Default::default(),
            themes: Default::default(),
            performance: Default::default(),
            island_layout: Default::default(),
            hotkeys: Default::default(),
            visibility: Default::default(),
            displays: Default::default(),
            appearance: Default::default(),
            behavior: Default::default(),
            size: 100,
            menu_size: 150,
            transparency: 8,
            gap: 12,
            notch: false,
            position: 1,
            monitor: 0,
            arabic: true,
            accent: 0xff7428,
            assistant: Assistant::Mark,
            motion: true,
        }
    }
}

impl Settings {
    fn path() -> io::Result<PathBuf> {
        ProjectDirs::from("dev", "Marqaba", "Marqaba")
            .map(|dirs| dirs.config_dir().join("settings.json"))
            .ok_or_else(|| io::Error::other("Missing configuration directory"))
    }

    pub fn load() -> io::Result<Self> {
        let data = match fs::read(Self::path()?) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Self::parse(&data)
    }

    pub(crate) fn parse(data: &[u8]) -> io::Result<Self> {
        let mut value: Self = serde_json::from_slice(data)?;
        value.sources = value.sources.normalized();
        value.widgets = value.widgets.normalized();
        value.behavior = value.behavior.normalized();
        value.appearance.normalize();
        value.size = value.size.clamp(80, 125);
        value.menu_size = value.menu_size.clamp(100, 200);
        value.transparency = value.transparency.clamp(0, 60);
        value.position = value.position.clamp(0, 2);
        value.gap = value.gap.clamp(0, 72);
        Ok(value)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)
    }

    pub fn color(&self) -> Color {
        Color::from_argb_encoded(0xff000000 | self.accent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_scale_is_independent_and_bounded() {
        let legacy = Settings::parse(br#"{"size":91}"#).unwrap();
        assert_eq!((legacy.size, legacy.menu_size), (91, 150));
        for (requested, expected) in [(0, 100), (175, 175), (300, 200)] {
            let json = serde_json::json!({"size":80, "menu_size":requested});
            let parsed = Settings::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
            assert_eq!((parsed.size, parsed.menu_size), (80, expected));
        }
    }

    #[test]
    fn only_valid_legacy_settings_are_eligible_for_migration() {
        assert!(Settings::parse(br#"{"size":"invalid"}"#).is_err());
        assert!(Settings::parse(br#"{"size":"#).is_err());
        assert_eq!(Settings::parse(br#"{"size":91}"#).unwrap().size, 91);
    }
}
