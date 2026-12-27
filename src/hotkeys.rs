//! System shortcuts belong to the resident process. The dashboard only edits their names.
use crate::{Dashboard, HotkeyOptions};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

mod manager;
pub use manager::Manager;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Visibility,
    Dashboard,
    Next,
    Previous,
    Cancel,
}

// This order is also used by the editor in ui/hotkeys.slint.
const ACTIONS: [Action; 6] = [
    Action::Toggle,
    Action::Visibility,
    Action::Dashboard,
    Action::Next,
    Action::Previous,
    Action::Cancel,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    toggle: String,
    visibility: String,
    dashboard: String,
    next: String,
    previous: String,
    cancel: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            toggle: "Ctrl+Alt+Shift+M".into(),
            visibility: "Ctrl+Alt+Shift+H".into(),
            dashboard: "Ctrl+Alt+Shift+D".into(),
            next: "Ctrl+Alt+Shift+Right".into(),
            previous: "Ctrl+Alt+Shift+Left".into(),
            cancel: "Ctrl+Alt+Shift+X".into(),
        }
    }
}

impl From<&Hotkeys> for HotkeyOptions {
    fn from(value: &Hotkeys) -> Self {
        Self {
            toggle: value.toggle.as_str().into(),
            visibility: value.visibility.as_str().into(),
            dashboard: value.dashboard.as_str().into(),
            next: value.next.as_str().into(),
            previous: value.previous.as_str().into(),
            cancel: value.cancel.as_str().into(),
        }
    }
}

impl From<HotkeyOptions> for Hotkeys {
    fn from(value: HotkeyOptions) -> Self {
        Self {
            toggle: value.toggle.into(),
            visibility: value.visibility.into(),
            dashboard: value.dashboard.into(),
            next: value.next.into(),
            previous: value.previous.into(),
            cancel: value.cancel.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    LetterOrDigit(u8),
    Function(u8),
    Space,
    Escape,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chord {
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    key: Key,
}

impl Chord {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('+').map(str::trim);
        let key = parts.next_back()?.to_ascii_uppercase();
        let key = match key.as_str() {
            "SPACE" => Key::Space,
            "ESC" | "ESCAPE" => Key::Escape,
            "LEFT" => Key::Left,
            "RIGHT" => Key::Right,
            "UP" => Key::Up,
            "DOWN" => Key::Down,
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                Key::LetterOrDigit(s.as_bytes()[0])
            }
            s => {
                let number = s.strip_prefix('F')?;
                // F12 is reserved by Windows for the debugger.
                let n = number.parse::<u8>().ok()?;
                if !(1..=11).contains(&n) || number.starts_with('0') {
                    return None;
                }
                Key::Function(n)
            }
        };
        let mut chord = Self {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            key,
        };
        for part in parts {
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut chord.ctrl,
                "alt" => &mut chord.alt,
                "shift" => &mut chord.shift,
                "win" | "super" | "meta" => &mut chord.meta,
                _ => return None,
            };
            if *flag {
                return None;
            }
            *flag = true;
        }
        // Never steal bare keys or shifted text from other apps.
        (chord.ctrl || chord.alt || chord.meta).then_some(chord)
    }

    fn name(self) -> String {
        let mut s = String::new();
        for (active, part) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.meta, "Super+"),
        ] {
            if active {
                s.push_str(part);
            }
        }
        match self.key {
            Key::LetterOrDigit(c) => s.push(c as char),
            Key::Function(n) => s.push_str(&format!("F{n}")),
            Key::Space => s.push_str("Space"),
            Key::Escape => s.push_str("Esc"),
            Key::Left => s.push_str("Left"),
            Key::Right => s.push_str("Right"),
            Key::Up => s.push_str("Up"),
            Key::Down => s.push_str("Down"),
        }
        s
    }
}

type Bindings = [Option<Chord>; ACTIONS.len()];

impl Hotkeys {
    fn names(&self) -> [&str; ACTIONS.len()] {
        [
            &self.toggle,
            &self.visibility,
            &self.dashboard,
            &self.next,
            &self.previous,
            &self.cancel,
        ]
    }

    pub(crate) fn is_valid(&self) -> bool {
        !self.bindings().1
    }

    fn bindings(&self) -> (Bindings, bool) {
        let mut keys = [None; ACTIONS.len()];
        let mut invalid = false;
        for (i, name) in self.names().iter().enumerate() {
            if !name.trim().is_empty() {
                match Chord::parse(name) {
                    Some(key) if !keys.contains(&Some(key)) => keys[i] = Some(key),
                    _ => invalid = true,
                }
            }
        }
        (keys, invalid)
    }

    fn edit(&mut self, index: i32, text: &str, arabic: bool) -> Result<(), &'static str> {
        if index == -1 {
            *self = Self::default();
            return Ok(());
        }
        let i = index as usize;
        let value = if text.trim().is_empty() {
            String::new()
        } else {
            let key = Chord::parse(text).ok_or(if arabic {
                "اكتب اختصارًا مثل Ctrl+Alt+M. استخدم حرفًا إنجليزيًا أو رقمًا أو سهمًا أو F1–F11 أو Space أو Esc."
            } else {
                "Try Ctrl+Alt+M. Use A–Z, 0–9, arrows, F1–F11, Space or Esc."
            })?;
            if self
                .names()
                .iter()
                .enumerate()
                .any(|(j, name)| i != j && Chord::parse(name) == Some(key))
            {
                return Err(if arabic {
                    "هذا الاختصار مستخدم لإجراء آخر في مرقبة."
                } else {
                    "Another Marqaba action already uses this shortcut."
                });
            }
            key.name()
        };
        let slots = [
            &mut self.toggle,
            &mut self.visibility,
            &mut self.dashboard,
            &mut self.next,
            &mut self.previous,
            &mut self.cancel,
        ];
        if let Some(slot) = slots.into_iter().nth(i) {
            *slot = value;
        }
        Ok(())
    }
}

pub fn bind(ui: &Dashboard) {
    let weak = ui.as_weak();
    ui.on_edit_hotkey(move |index, text| {
        let Some(ui) = weak.upgrade() else { return };
        let mut next = Hotkeys::from(ui.get_hotkeys());
        match next.edit(index, &text, ui.get_arabic()) {
            Err(error) => ui.set_hotkey_error(error.into()),
            Ok(()) => {
                ui.set_hotkey_error("".into());
                ui.set_hotkeys((&next).into());
                ui.invoke_updated();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_preserves_defaults_and_explicit_disables() {
        let value: Hotkeys = serde_json::from_str(r#"{"dashboard":""}"#).unwrap();
        assert_eq!(value.toggle, Hotkeys::default().toggle);
        assert_eq!(value.bindings().0[2], None);
        assert_eq!(value, Hotkeys::from(HotkeyOptions::from(&value)));
        assert_eq!(
            value,
            serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap()
        );
    }

    #[test]
    fn canonical_and_duplicate_edits() {
        let mut config = Hotkeys::default();
        assert!(config.bindings().0.iter().all(Option::is_some));
        config.edit(0, " shift + ctrl + m ", false).unwrap();
        assert_eq!(config.toggle, "Ctrl+Shift+M");
        let saved = config.clone();
        assert!(config.edit(1, "CONTROL+Shift+m", true).is_err());
        assert_eq!(config, saved);
        config.edit(0, "", false).unwrap();
        config.edit(1, "Shift+Ctrl+M", false).unwrap();
        config.edit(-1, "", false).unwrap();
        assert_eq!(config, Hotkeys::default());
    }

    #[test]
    fn malformed_settings_only_disable_bad_bindings() {
        let config = Hotkeys {
            toggle: "abc".into(),
            cancel: "Alt+Shift+Ctrl+d".into(),
            ..Hotkeys::default()
        };
        let (keys, invalid) = config.bindings();
        assert!(invalid && keys[0].is_none() && keys[5].is_none());
        assert!(keys[1..5].iter().all(Option::is_some));
    }

    #[test]
    fn parse_safe_keys() {
        for invalid in [
            "",
            "M",
            "Esc",
            "Shift+9",
            "Alt+F12",
            "Ctrl+Alt",
            "Ctrl+Ctrl+K",
            "Ctrl++M",
            "Ctrl+F01",
            "Ctrl+M+N",
        ] {
            assert_eq!(Chord::parse(invalid), None, "{invalid}");
        }
        for name in [
            "Ctrl+F1",
            "Alt+F11",
            "Ctrl+Space",
            "Alt+Esc",
            "Super+Right",
            "Ctrl+Alt+9",
        ] {
            assert_eq!(Chord::parse(name).unwrap().name(), name);
        }
    }
}
