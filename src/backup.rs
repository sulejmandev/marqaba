//! Local preferences only. Import returns a candidate and never touches live state.
use crate::{displays::Layout, settings::Settings};
use directories::UserDirs;
use serde::{Deserialize, Serialize, de};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const FORMAT: &str = "marqaba-preferences";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup<T> {
    format: String,
    version: u32,
    settings: T,
}

pub fn default_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Some(dirs) = UserDirs::new() else {
        return PathBuf::new();
    };
    let folder = dirs.document_dir().unwrap_or_else(|| dirs.home_dir());
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    folder.join(format!(
        "Marqaba-{stamp}-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn check_path(path: &Path) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Expected a local .json path");
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.as_encoded_bytes().eq_ignore_ascii_case(b"json"))
    {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else {
            return Err(invalid());
        };
        // Exclude UNC servers, device namespaces and alternate data streams.
        if !matches!(prefix.kind(), Prefix::Disk(_))
            || parts.any(|part| part.as_os_str().as_encoded_bytes().contains(&b':'))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn invalid_data(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

// serde_json::Value silently keeps the last duplicate key. Reject ambiguity
// even inside dynamic maps (display IDs) and lists of saved themes.
struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Json;
        impl<'de> de::Visitor<'de> for Json {
            type Value = Unique;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON with unique object keys")
            }
            fn visit_unit<E>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Unique, E> {
                if v.contains(char::is_control) {
                    return Err(E::custom("Control character in preferences"));
                }
                Ok(Unique(v.into()))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
                let mut values = Vec::new();
                while let Some(Unique(value)) = seq.next_element()? {
                    values.push(value);
                }
                Ok(Unique(Value::Array(values)))
            }
            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if key.contains(char::is_control) || values.contains_key(&key) {
                        return Err(de::Error::custom("Invalid or duplicate key"));
                    }
                    values.insert(key, map.next_value::<Unique>()?.0);
                }
                Ok(Unique(Value::Object(values)))
            }
        }
        d.deserialize_any(Json)
    }
}

fn decode(bytes: &[u8]) -> io::Result<Settings> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(invalid_data("Empty or oversized backup"));
    }
    let Unique(raw) = serde_json::from_slice(bytes).map_err(invalid_data)?;
    if !raw.is_object() {
        return Err(invalid_data("Expected a preferences backup object"));
    }
    let mut backup: Backup<Value> = serde_json::from_value(raw).map_err(invalid_data)?;
    if backup.format != FORMAT || backup.version != VERSION {
        return Err(invalid_data("Unsupported preferences backup"));
    }
    // Early v1 exports used only the collapsed island scale.
    if let Some(fields) = backup.settings.as_object_mut() {
        if !fields.contains_key("sources") {
            fields.insert(
                "sources".into(),
                serde_json::to_value(crate::sources::Sources::default())?,
            );
        }
        if !fields.contains_key("widgets") {
            fields.insert(
                "widgets".into(),
                serde_json::to_value(crate::widgets::Widgets::default())?,
            );
        }
        fields
            .entry("menu_size")
            .or_insert_with(|| Value::from(Settings::default().menu_size));
    }
    // Check the original JSON against the normalized output to catch ignored
    // fields, missing fields, fallback enums and clamping without a field list.
    let settings = Settings::parse(&serde_json::to_vec(&backup.settings)?).map_err(invalid_data)?;
    if backup.settings != serde_json::to_value(&settings)?
        || settings.accent > 0xffffff
        || settings.monitor >= i32::MAX as usize
        || settings
            .displays
            .preferred
            .as_ref()
            .is_some_and(|id| id.trim().is_empty())
        || settings.island_layout != settings.island_layout.normalized()
        || !settings.hotkeys.is_valid()
    {
        return Err(invalid_data("Invalid preferences"));
    }
    let mut bounded = Settings::default();
    for (id, layout) in &settings.displays.profiles {
        layout.apply(&mut bounded);
        if id.trim().is_empty() || Layout::from(&bounded) != *layout {
            return Err(invalid_data("Invalid display profile"));
        }
    }
    Ok(settings)
}

/// Create a new backup without replacing an existing file, including live settings.
pub fn export(path: &Path, settings: &Settings) -> io::Result<()> {
    check_path(path)?;
    let backup = Backup {
        format: FORMAT.into(),
        version: VERSION,
        settings,
    };
    // Bound serialization as well as reads, even for oversized text fields.
    let mut buffer = vec![0; MAX_BYTES];
    let mut remaining = buffer.as_mut_slice();
    serde_json::to_writer_pretty(&mut remaining, &backup).map_err(invalid_data)?;
    let length = MAX_BYTES - remaining.len();
    let bytes = &buffer[..length];
    // Do not leave the user with a backup this version cannot restore.
    decode(bytes)?;
    let mut file = File::create_new(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

/// Read a candidate only. The dashboard owns confirmation and persistence.
pub fn read(path: &Path) -> io::Result<Settings> {
    check_path(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return Err(invalid_data("Expected a regular backup file up to 256 KiB"));
    }
    let mut bytes = Vec::new();
    // A writer can grow the file after the metadata check.
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    decode(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "marqaba-backup-{}-{}-{}",
                std::process::id(),
                chrono::Utc::now().timestamp_micros(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir.join("نسخة Marqaba.JSON"))
        }

        fn reject(&self, bytes: &[u8]) {
            fs::write(&self.0, bytes).unwrap();
            assert_eq!(
                read(&self.0).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(fs::read(&self.0).unwrap(), bytes);
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = fs::remove_dir(self.0.parent().unwrap());
        }
    }

    #[test]
    fn round_trip_only_preferences_and_never_overwrite() {
        let file = Temp::new();
        let mut prefs = Settings {
            arabic: false,
            accent: 0x107abc,
            size: 123,
            ..Settings::default()
        };
        prefs.visibility.game_apps = "game.exe، لعبة.exe".into();
        prefs
            .displays
            .profiles
            .insert("display".into(), Layout::default());
        export(&file.0, &prefs).unwrap();
        assert_eq!(read(&file.0).unwrap(), prefs);
        let bytes = fs::read(&file.0).unwrap();
        let backup: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            backup,
            json!({"format":"marqaba-preferences", "version":1, "settings":prefs})
        );
        for key in ["agenda", "startup", "activity", "meeting", "history"] {
            assert!(backup["settings"].get(key).is_none());
        }
        assert_eq!(
            export(&file.0, &Settings::default()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&file.0).unwrap(), bytes);
    }

    #[test]
    fn reject_corrupt_incomplete_unrecognized_or_ambiguous_backups() {
        let file = Temp::new();
        export(&file.0, &Settings::default()).unwrap();
        let text = fs::read_to_string(&file.0).unwrap();
        let original: Value = serde_json::from_str(&text).unwrap();
        for invalid in ["", "{", "null", "{}", "[]", r#"{"size":99}"#] {
            file.reject(invalid.as_bytes());
        }
        file.reject(&[0xff, 0xfe]);
        file.reject(format!("{text} null").as_bytes());
        file.reject(text.replacen('{', r#"{"version":1,"#, 1).as_bytes());
        file.reject(
            text.replace(r#""size": 100"#, r#""size": 90, "s\u0069ze": 100"#)
                .as_bytes(),
        );
        let layout = serde_json::to_string(&Layout::default()).unwrap();
        let duplicate_id = format!(r#""profiles": {{"a":{layout},"a":{layout}}}"#);
        file.reject(text.replace(r#""profiles": {}"#, &duplicate_id).as_bytes());
        let mut legacy = original.clone();
        legacy["settings"]
            .as_object_mut()
            .unwrap()
            .remove("menu_size");
        legacy["settings"]
            .as_object_mut()
            .unwrap()
            .remove("widgets");
        legacy["settings"]
            .as_object_mut()
            .unwrap()
            .remove("sources");
        let restored = decode(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(restored.menu_size, 150);
        let mut missing = original.clone();
        missing["settings"]
            .as_object_mut()
            .unwrap()
            .remove("motion");
        file.reject(&serde_json::to_vec(&missing).unwrap());
        for (field, value) in [
            ("format", json!("other-app")),
            ("version", json!(2)),
            ("startup", json!(true)),
            ("agenda", json!([])),
            ("settings", json!({})),
            ("settings", json!({"size":100})),
        ] {
            let mut bad = original.clone();
            bad[field] = value;
            file.reject(&serde_json::to_vec(&bad).unwrap());
        }
    }

    #[test]
    fn reject_values_the_normal_loader_would_ignore_default_or_clamp() {
        let file = Temp::new();
        export(&file.0, &Settings::default()).unwrap();
        let original: Value = serde_json::from_slice(&fs::read(&file.0).unwrap()).unwrap();
        for (path, value) in [
            ("/size", json!(126)),
            ("/menu_size", json!(201)),
            ("/motion", json!(0)),
            ("/accent", json!(0x1000000)),
            ("/monitor", json!(i32::MAX)),
            ("/behavior/animation_ms", json!(-1)),
            ("/appearance/width_pct", json!(42)),
            ("/displays/mode", json!("unknown")),
            (
                "/displays/profiles",
                json!({"display": Layout {gap: 73, ..Layout::default()}}),
            ),
            ("/hotkeys/next", json!("A")),
            ("/hotkeys/next", json!("Ctrl+Alt+Shift+M")),
            ("/island_layout/cards", json!([0, 0])),
            ("/visibility/game_apps", json!("app\nname")),
        ] {
            let mut bad = original.clone();
            *bad["settings"].pointer_mut(path).unwrap() = value;
            file.reject(&serde_json::to_vec(&bad).unwrap());
        }
        let mut extra = original;
        extra["settings"]["agenda"] = json!([]);
        file.reject(&serde_json::to_vec(&extra).unwrap());
        extra["settings"].as_object_mut().unwrap().remove("agenda");
        extra["settings"]["behavior"]["startup"] = json!(true);
        file.reject(&serde_json::to_vec(&extra).unwrap());
    }

    #[test]
    fn enforce_byte_limit_in_both_directions() {
        let file = Temp::new();
        let mut prefs = Settings::default();
        export(&file.0, &prefs).unwrap();
        let mut bytes = fs::read(&file.0).unwrap();
        bytes.resize(MAX_BYTES, b' ');
        fs::write(&file.0, &bytes).unwrap();
        assert_eq!(read(&file.0).unwrap(), prefs);
        bytes.push(b' ');
        file.reject(&bytes);

        let output = Temp::new();
        prefs.visibility.video_apps = "a".repeat(MAX_BYTES);
        assert_eq!(
            export(&output.0, &prefs).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!output.0.exists());
    }

    #[test]
    fn check_paths_before_opening() {
        let file = Temp::new();
        assert!(check_path(Path::new("relative.json")).is_err());
        assert!(check_path(&file.0.with_extension("txt")).is_err());
        assert_eq!(read(&file.0).unwrap_err().kind(), io::ErrorKind::NotFound);
        #[cfg(windows)]
        for path in [
            r"\\server\share\file.json",
            r"\\.\pipe\file.json",
            r"C:\file:stream.json",
        ] {
            assert!(check_path(Path::new(path)).is_err());
        }
    }
}
