//! Named island finishes. Placement, scale and the selected display stay independent.
use crate::{Dashboard, Material, ThemeEntry, ThemeList, appearance::Appearance};
use serde::{Deserialize, Deserializer, Serialize, de};
use slint::{Color, ComponentHandle, Model, VecModel};

const CAPACITY: usize = 12;
const NAME_LIMIT: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Themes {
    #[serde(deserialize_with = "read_saved")]
    saved: Vec<Theme>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Theme {
    name: String,
    accent: u32,
    appearance: Appearance,
    transparency: i32,
}

struct Preset {
    name: &'static str,
    arabic: &'static str,
    accent: u32,
    appearance: Appearance,
    transparency: i32,
}

const PRESETS: [Preset; 4] = [
    Preset {
        name: "Ember",
        arabic: "جمر",
        accent: 0xff7428,
        appearance: Appearance {
            material: Material::Dark,
            width_pct: 100,
            height_pct: 100,
            roundness: 100,
            shadow: 0,
            blur: false,
        },
        transparency: 8,
    },
    Preset {
        name: "Porcelain",
        arabic: "خزف",
        accent: 0x3563ca,
        appearance: Appearance {
            material: Material::Light,
            width_pct: 104,
            height_pct: 100,
            roundness: 65,
            shadow: 13,
            blur: false,
        },
        transparency: 0,
    },
    Preset {
        name: "Lagoon",
        arabic: "بحيرة",
        accent: 0x65dfc1,
        appearance: Appearance {
            material: Material::Glass,
            width_pct: 110,
            height_pct: 106,
            roundness: 88,
            shadow: 24,
            blur: true,
        },
        transparency: 32,
    },
    Preset {
        name: "Dusk",
        arabic: "غسق",
        accent: 0xb69aff,
        appearance: Appearance {
            material: Material::Dark,
            width_pct: 104,
            height_pct: 92,
            roundness: 45,
            shadow: 42,
            blur: false,
        },
        transparency: 16,
    },
];

fn unsafe_name_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}'
        )
}

impl Themes {
    // Every input path uses the same rules. First valid occurrence wins on import.
    fn add(&mut self, mut theme: Theme) -> Result<(), &'static str> {
        if self.saved.len() >= CAPACITY {
            return Err("full");
        }
        let name = &theme.name;
        if name.len() > NAME_LIMIT * 4
            || name.chars().count() > NAME_LIMIT
            || !name.chars().any(char::is_alphanumeric)
            || name.chars().any(unsafe_name_char)
            || theme.accent > 0xffffff
        {
            return Err("invalid");
        }
        theme.name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let key = theme.name.to_lowercase();
        if PRESETS
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&key) || p.arabic == key)
            || self
                .saved
                .iter()
                .any(|other| other.name.to_lowercase() == key)
        {
            return Err("duplicate");
        }
        theme.appearance.normalize();
        theme.transparency = theme.transparency.clamp(0, 60);
        self.saved.push(theme);
        Ok(())
    }

    fn delete(&mut self, index: i32) -> bool {
        let Ok(index) = usize::try_from(index) else {
            return false;
        };
        if index >= self.saved.len() {
            return false;
        }
        self.saved.remove(index);
        true
    }
}

// Stream the array so an oversized library never creates an unbounded Vec.
// A malformed entry must not invalidate the user's other dashboard settings.
fn read_saved<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Theme>, D::Error> {
    struct Saved;
    impl<'de> de::Visitor<'de> for Saved {
        type Value = Vec<Theme>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a list of island themes")
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut themes = Themes::default();
            for _ in 0..CAPACITY {
                let Some(row) = seq.next_element::<serde_json::Value>()? else {
                    return Ok(themes.saved);
                };
                if let Ok(theme) = serde_json::from_value(row) {
                    let _ = themes.add(theme);
                }
            }
            while seq.next_element::<de::IgnoredAny>()?.is_some() {}
            Ok(themes.saved)
        }
    }
    d.deserialize_seq(Saved)
}

fn rgb(accent: u32) -> Color {
    Color::from_argb_encoded(0xff000000 | accent)
}

impl From<&Themes> for ThemeList {
    fn from(themes: &Themes) -> Self {
        let presets = PRESETS.map(|p| ThemeEntry {
            name: p.name.into(),
            arabic_name: p.arabic.into(),
            accent: rgb(p.accent),
            appearance: (&p.appearance).into(),
            transparency: p.transparency,
        });
        let saved: Vec<_> = themes
            .saved
            .iter()
            .map(|theme| ThemeEntry {
                name: theme.name.as_str().into(),
                arabic_name: theme.name.as_str().into(),
                accent: rgb(theme.accent),
                appearance: (&theme.appearance).into(),
                transparency: theme.transparency,
            })
            .collect();
        Self {
            presets: VecModel::from_slice(&presets),
            saved: VecModel::from_slice(&saved),
            capacity: CAPACITY as i32,
            name_limit: NAME_LIMIT as i32,
            error: Default::default(),
        }
    }
}

impl From<ThemeList> for Themes {
    fn from(list: ThemeList) -> Self {
        let mut themes = Self::default();
        for entry in list.saved.iter().take(CAPACITY) {
            let _ = themes.add(Theme {
                name: entry.name.chars().take(NAME_LIMIT + 1).collect(),
                accent: entry.accent.as_argb_encoded() & 0xffffff,
                appearance: entry.appearance.into(),
                transparency: entry.transparency,
            });
        }
        themes
    }
}

// Presets use -(row + 1). Only saved themes have non-negative indices.
fn lookup(list: &ThemeList, index: i32) -> Option<ThemeEntry> {
    let (model, row) = if index < 0 {
        (&list.presets, index.unsigned_abs() as usize - 1)
    } else {
        (&list.saved, index as usize)
    };
    if row >= model.row_count() {
        return None;
    }
    model.row_data(row)
}

pub fn bind(ui: &Dashboard) {
    let weak = ui.as_weak();
    ui.on_save_theme(move |name| {
        let ui = weak.unwrap();
        let mut list = ui.get_themes();
        let mut themes = Themes::from(list.clone());
        if let Err(error) = themes.add(Theme {
            // Read one extra character so an oversized paste is rejected, never truncated.
            name: name.chars().take(NAME_LIMIT + 1).collect(),
            accent: ui.get_accent().as_argb_encoded() & 0xffffff,
            appearance: ui.get_appearance().into(),
            transparency: ui.get_transparency(),
        }) {
            list.error = error.into();
            ui.set_themes(list);
            return;
        }
        ui.set_themes((&themes).into());
        ui.invoke_updated();
    });

    let weak = ui.as_weak();
    ui.on_apply_theme(move |index| {
        let ui = weak.unwrap();
        let Some(theme) = lookup(&ui.get_themes(), index) else {
            return;
        };
        ui.set_appearance(theme.appearance);
        ui.set_transparency(theme.transparency);
        ui.set_accent(theme.accent);
        let accent = theme.accent.as_argb_encoded() & 0xffffff;
        ui.set_hex(format!("#{accent:06X}").into());
        ui.set_valid(true);
        ui.invoke_updated();
    });

    let weak = ui.as_weak();
    ui.on_delete_theme(move |index| {
        let ui = weak.unwrap();
        let mut themes = Themes::from(ui.get_themes());
        if themes.delete(index) {
            ui.set_themes((&themes).into());
            ui.invoke_updated();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Theme {
        Theme {
            name: name.into(),
            accent: 0x017fc2,
            appearance: PRESETS[2].appearance.clone(),
            transparency: 21,
        }
    }

    #[test]
    fn custom_library_round_trips_without_persisting_presets() {
        let mut themes: Themes = serde_json::from_str("{}").unwrap();
        assert_eq!(themes, Themes::default());
        themes.add(sample("  ليل   عمّان ")).unwrap();
        themes.add(sample("Studio")).unwrap();
        let list = ThemeList::from(&themes);
        let first = lookup(&list, 0).unwrap();
        assert_eq!(first.name, "ليل عمّان");
        assert_eq!(first.accent.as_argb_encoded(), 0xff017fc2);
        assert_eq!(first.transparency, 21);
        assert_eq!(Appearance::from(first.appearance), PRESETS[2].appearance);
        let json = serde_json::to_string(&Themes::from(list)).unwrap();
        assert!(!json.contains("Ember"));
        assert_eq!(serde_json::from_str::<Themes>(&json).unwrap(), themes);
    }

    #[test]
    fn names_are_bounded_unique_and_visible() {
        let mut themes = Themes::default();
        for invalid in ["", "   ", "\u{200b}", "one\nline", "name\u{202e}", "a\0b"] {
            assert_eq!(themes.add(sample(invalid)), Err("invalid"));
        }
        assert_eq!(
            themes.add(sample(&"ب".repeat(NAME_LIMIT + 1))),
            Err("invalid")
        );
        themes.add(sample(&"ب".repeat(NAME_LIMIT))).unwrap();
        themes.add(sample("Blue Sky")).unwrap();
        for duplicate in [" BLUE   sky ", "Ember", "بحيرة"] {
            assert_eq!(themes.add(sample(duplicate)), Err("duplicate"));
        }
        assert_eq!(themes.saved.len(), 2);
    }

    #[test]
    fn import_skips_invalid_rows_and_clamps_appearance() {
        let mut theme = sample("Night");
        theme.transparency = 99;
        theme.appearance.width_pct = 10;
        let mut bad_rgb = sample("Bad");
        bad_rgb.accent = 0x1000000;
        let json = serde_json::json!({"saved":[null, {}, bad_rgb, theme, sample("night")]});
        let themes: Themes = serde_json::from_value(json).unwrap();
        assert_eq!(themes.saved.len(), 1);
        assert_eq!(themes.saved[0].transparency, 60);
        assert_eq!(themes.saved[0].appearance.width_pct, 100);
    }

    #[test]
    fn invalid_view_entries_cannot_bypass_save_rules() {
        let mut list = ThemeList::from(&Themes::default());
        let mut custom = lookup(&list, -1).unwrap();
        custom.name = "  Work ".into();
        custom.appearance.height_pct = 999;
        custom.transparency = -5;
        let mut duplicate = custom.clone();
        duplicate.name = "WORK".into();
        let mut oversized = custom.clone();
        oversized.name = "a".repeat(NAME_LIMIT + 1).into();
        list.saved = [custom, duplicate, oversized, lookup(&list, -2).unwrap()].into();
        let themes = Themes::from(list);
        assert_eq!(themes.saved.len(), 1);
        assert_eq!(themes.saved[0].name, "Work");
        assert_eq!(themes.saved[0].appearance.height_pct, 150);
        assert_eq!(themes.saved[0].transparency, 0);
    }

    #[test]
    fn capacity_is_enforced_and_only_custom_rows_can_be_deleted() {
        let entries: Vec<_> = (0..CAPACITY + 1).map(|i| sample(&i.to_string())).collect();
        let mut themes: Themes =
            serde_json::from_value(serde_json::json!({"saved":entries})).unwrap();
        assert_eq!(themes.saved.len(), CAPACITY);
        assert_eq!(themes.add(sample("Extra")), Err("full"));
        let list = ThemeList::from(&themes);
        for i in [i32::MIN, -5, CAPACITY as i32, i32::MAX] {
            assert!(lookup(&list, i).is_none());
            assert!(!themes.delete(i));
        }
        for (i, preset) in PRESETS.iter().enumerate() {
            let index = -1 - i as i32;
            let entry = lookup(&list, index).unwrap();
            assert_eq!(entry.name, preset.name);
            assert_eq!(Appearance::from(entry.appearance), preset.appearance);
            assert_eq!(entry.transparency, preset.transparency);
            assert!(!themes.delete(index));
        }
        assert!(themes.delete(0));
        assert_eq!(themes.saved[0].name, "1");
        themes.add(sample("Extra")).unwrap();
    }
}
