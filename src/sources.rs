//! Editable source order. Runtime activity, media titles and file contents never enter settings.
use crate::{Dashboard, SourceRow};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, VecModel};

pub const BUILTINS: [&str; 6] = ["local", "meeting", "music", "tasks", "inbox", "clock"];
const MAX_CUSTOM: usize = 12;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub enabled: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub detail: String,
}
impl Source {
    fn builtin(id: &str) -> Self {
        Self {
            id: id.into(),
            enabled: true,
            title: String::new(),
            detail: String::new(),
        }
    }
    pub fn custom(&self) -> bool {
        self.id.starts_with("card-")
    }
    fn view(&self, ar: bool) -> SourceRow {
        let (title, detail) = match (self.id.as_str(), ar) {
            ("local", true) => ("التطبيقات والوكلاء", "حالات مباشرة من ملفات مرقبة المحلية"),
            ("local", false) => ("Apps and agents", "Live updates from local Marqaba files"),
            ("music", true) => ("الموسيقى", "عنوان المقطع والفنان عند التشغيل"),
            ("music", false) => ("Music", "Track and artist during playback"),
            ("meeting", true) => ("المواعيد", "قبل موعد الاجتماع بربع ساعة"),
            ("meeting", false) => ("Meetings", "Starting 15 minutes before the meeting"),
            ("tasks", true) => ("المهام", "عدد المهام المتبقية"),
            ("tasks", false) => ("Tasks", "Remaining tasks"),
            ("inbox", true) => ("الوارد", "العناصر المستلمة دون محتواها"),
            ("inbox", false) => ("Inbox", "Received items without their contents"),
            ("clock", true) => ("الساعة", "التاريخ والوقت المحلي"),
            ("clock", false) => ("Clock", "Local date and time"),
            _ => (self.title.as_str(), self.detail.as_str()),
        };
        SourceRow {
            id: self.id.as_str().into(),
            title: title.into(),
            detail: detail.into(),
            enabled: self.enabled,
            custom: self.custom(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sources(pub Vec<Source>);
impl Default for Sources {
    fn default() -> Self {
        Self(BUILTINS.into_iter().map(Source::builtin).collect())
    }
}
fn valid(title: &str, detail: &str) -> bool {
    !title.trim().is_empty()
        && title.chars().count() <= 40
        && detail.chars().count() <= 80
        && !title
            .chars()
            .chain(detail.chars())
            .any(|c| c.is_control() || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
impl Sources {
    pub fn allows(&self, id: &str) -> bool {
        self.0.iter().any(|s| s.enabled && s.id == id)
    }
    fn index(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|s| s.id == id)
    }
    pub fn normalized(&self) -> Self {
        let mut clean = Self(vec![]);
        let mut count = 0;
        for s in &self.0 {
            if clean.index(&s.id).is_some() {
                continue;
            }
            if BUILTINS.contains(&s.id.as_str()) {
                clean.0.push(Source {
                    enabled: s.enabled,
                    ..Source::builtin(&s.id)
                });
            } else if count < MAX_CUSTOM
                && s.custom()
                && s.id.len() <= 32
                && s.id.is_ascii()
                && valid(&s.title, &s.detail)
            {
                clean.0.push(s.clone());
                count += 1;
            }
        }
        for id in BUILTINS {
            if clean.index(id).is_none() {
                clean.0.push(Source::builtin(id));
            }
        }
        clean
    }
    fn save(&mut self, id: &str, title: &str, detail: &str) -> bool {
        let title = title.trim();
        let detail = detail.trim();
        if !valid(title, detail) {
            return false;
        }
        if id.is_empty() {
            if self.0.len() >= BUILTINS.len() + MAX_CUSTOM {
                return false;
            }
            let Some(id) = (1..=MAX_CUSTOM)
                .map(|i| format!("card-{i}"))
                .find(|key| self.index(key).is_none())
            else {
                return false;
            };
            self.0.insert(
                0,
                Source {
                    id,
                    enabled: true,
                    title: title.into(),
                    detail: detail.into(),
                },
            );
        } else if let Some(s) = self.0.iter_mut().find(|s| s.custom() && s.id == id) {
            s.title = title.into();
            s.detail = detail.into();
        } else {
            return false;
        }
        true
    }
    pub fn populate(&self, ui: &Dashboard) {
        let rows: Vec<_> = self.0.iter().map(|s| s.view(ui.get_arabic())).collect();
        ui.set_source_rows(VecModel::from_slice(&rows));
    }
    pub fn from_ui(ui: &Dashboard) -> Self {
        Self(
            ui.get_source_rows()
                .iter()
                .map(|r| {
                    let mut source = Source::builtin(&r.id);
                    source.enabled = r.enabled;
                    if source.custom() {
                        source.title = r.title.to_string();
                        source.detail = r.detail.to_string()
                    }
                    source
                })
                .collect(),
        )
    }
}

fn update(ui: &Dashboard, edit: impl FnOnce(&mut Sources) -> bool) {
    let mut sources = Sources::from_ui(ui);
    if !edit(&mut sources) {
        ui.set_source_error(
            if ui.get_arabic() {
                "تحقق من العنوان والتفاصيل وعدد البطاقات."
            } else {
                "Check the title, details and card limit."
            }
            .into(),
        );
        return;
    }
    ui.set_source_error(Default::default());
    sources.populate(ui);
    ui.invoke_updated();
}

fn open_folder() -> std::io::Result<()> {
    let dir = crate::signals::directory()
        .ok_or_else(|| std::io::Error::other("Missing local data directory"))?;
    std::fs::create_dir_all(&dir)?;
    let opener = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn bind(ui: &Dashboard) {
    let weak = ui.as_weak();
    ui.on_toggle_source(move |id| {
        update(&weak.unwrap(), |s| {
            let Some(i) = s.index(&id) else { return false };
            s.0[i].enabled = !s.0[i].enabled;
            true
        })
    });
    let weak = ui.as_weak();
    ui.on_move_source(move |id, delta| {
        update(&weak.unwrap(), |s| {
            let Some(i) = s.index(&id) else { return false };
            let target = i.saturating_add_signed(delta as isize).min(s.0.len() - 1);
            s.0.swap(i, target);
            true
        })
    });
    let weak = ui.as_weak();
    ui.on_save_card(move |id, title, detail| {
        update(&weak.unwrap(), |s| s.save(&id, &title, &detail))
    });
    let weak = ui.as_weak();
    ui.on_delete_card(move |id| {
        update(&weak.unwrap(), |s| {
            s.0.retain(|source| !source.custom() || source.id != id.as_str());
            true
        })
    });
    let weak = ui.as_weak();
    ui.on_reset_sources(move || {
        update(&weak.unwrap(), |s| {
            s.0.sort_by_key(|source| {
                BUILTINS
                    .iter()
                    .position(|id| *id == source.id)
                    .unwrap_or(BUILTINS.len())
            });
            true
        })
    });
    let weak = ui.as_weak();
    ui.on_open_sources(move || {
        let ui = weak.unwrap();
        let error = if open_folder().is_ok() {
            ""
        } else if ui.get_arabic() {
            "تعذّر فتح المجلد"
        } else {
            "Could not open the data folder"
        };
        ui.set_source_error(error.into());
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_cards_keep_order_and_content() {
        let mut s = Sources::default();
        assert!(s.save("", "  المشروع  ", "تجربة"));
        assert!(s.save("", "Deploy", ""));
        assert!(s.save("card-1", "العمل", "منزلي"));
        s.0[2].enabled = false;
        let saved: Sources = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(saved.normalized(), s);
        assert_eq!(s.0[1].title, "العمل");
        assert!(!s.allows("local"));
    }
    #[test]
    fn reject_overflow_duplicates_and_invalid_cards() {
        let mut s = Sources::default();
        assert!(!s.save("", "  ", "X"));
        assert!(!s.save("music", "Title", ""));
        assert!(!s.save("", "Title", "test\nnext"));
        assert!(!s.save("", "Title", &"x".repeat(81)));
        for _ in 0..MAX_CUSTOM {
            assert!(s.save("", "x", ""));
        }
        assert!(!s.save("", "overflow", ""));
        s.0.push(s.0[0].clone());
        assert_eq!(s.normalized().0.len(), MAX_CUSTOM + BUILTINS.len());
    }
}
