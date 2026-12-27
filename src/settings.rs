use crate::Assistant;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use slint::Color;
use std::{fs, io, path::PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub hotkeys: crate::hotkeys::Hotkeys,
    pub visibility: crate::visibility::Visibility,
    pub displays: crate::displays::DisplaySettings,
    pub appearance: crate::appearance::Appearance,
    pub behavior: crate::behavior::Behavior,
    pub size: i32,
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
            hotkeys: Default::default(),
            visibility: Default::default(),
            displays: Default::default(),
            appearance: Default::default(),
            behavior: Default::default(),
            size: 100,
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

    pub fn load() -> Self {
        let mut value: Self = Self::path()
            .and_then(fs::read)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        value.behavior = value.behavior.normalized();
        value.appearance.normalize();
        value.size = value.size.clamp(80, 125);
        value.transparency = value.transparency.clamp(0, 60);
        value.position = value.position.clamp(0, 2);
        value.gap = value.gap.clamp(0, 72);
        value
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
