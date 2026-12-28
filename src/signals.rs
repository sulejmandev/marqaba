//! Read-only snapshots. Producers replace a complete JSON array on update.
//! Only explicit records can signal activity, including for AI agents.
use directories::ProjectDirs;
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

const MAX_BYTES: u64 = 16 * 1024;
const MAX_ENTRIES: usize = 32;
const MAX_TTL: u64 = 3600;

#[derive(PartialEq, Eq, Clone, Debug)]
pub struct Signal {
    pub id: String,
    pub name: String,
    pub state: String,
    pub detail: String,
}

pub fn directory() -> Option<PathBuf> {
    Some(
        ProjectDirs::from("dev", "Marqaba", "Marqaba")?
            .data_local_dir()
            .to_owned(),
    )
}

pub fn read() -> Vec<Signal> {
    directory()
        .map(|dir| read_from(&dir, SystemTime::now()))
        .unwrap_or_default()
}

fn read_from(dir: &Path, now: SystemTime) -> Vec<Signal> {
    let mut signals = Vec::new();
    // Preserve producer order. The first valid, unexpired ID wins.
    let mut insert = |signal: Signal| {
        if !signals.iter().any(|s: &Signal| s.id == signal.id) {
            signals.push(signal);
        }
    };
    if let Some((entries, age)) = snapshot::<Entry>(&dir.join("capsule.json"), now) {
        for signal in entries.into_iter().filter_map(|e| e.signal(age)) {
            insert(signal);
        }
    }
    // A separate file per integration prevents different publishers from overwriting one another.
    let folder = dir.join("signals");
    if folder
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir() && !m.is_symlink())
        && let Ok(files) = folder.read_dir()
    {
        let mut paths: Vec<_> = files
            .take(128)
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        paths.sort();
        for file in paths.into_iter().take(MAX_ENTRIES) {
            if let Some((mut entries, age)) = snapshot::<Entry>(&file, now)
                && entries.len() == 1
                && let Some(signal) = entries.pop().and_then(|e| e.signal(age))
                && file.file_stem().and_then(|s| s.to_str()) == Some(signal.id.as_str())
            {
                insert(signal);
            }
        }
    }
    if let Some((entries, age)) = snapshot::<Developer>(&dir.join("developer.json"), now) {
        for signal in entries.into_iter().filter_map(|e| e.signal(age)) {
            insert(signal);
        }
    }
    signals
}

fn snapshot<T: DeserializeOwned>(path: &Path, now: SystemTime) -> Option<(Vec<T>, u64)> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            // FILE_ATTRIBUTE_REPARSE_POINT
            return None;
        }
    }
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let age = now.duration_since(meta.modified().ok()?).ok()?.as_secs();
    if age >= MAX_TTL {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let entries: Vec<T> =
        serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()?;
    (entries.len() <= MAX_ENTRIES).then_some((entries, age))
}

fn fresh(state: &str, ttl: Option<u64>, age: u64) -> bool {
    let ttl = ttl.unwrap_or(if state == "completed" { 15 } else { 120 });
    age < ttl && ttl <= MAX_TTL
}

fn display_text(value: &str, limit: usize) -> bool {
    value.chars().count() <= limit
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    name: String,
    state: String,
    #[serde(default)]
    detail: String,
    #[serde(default, deserialize_with = "explicit_ttl")]
    ttl: Option<u64>,
}

// Missing uses the state default. A supplied TTL must be a whole number.
fn explicit_ttl<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(input).map(Some)
}

impl Entry {
    fn signal(self, age: u64) -> Option<Signal> {
        if !matches!(
            self.state.as_str(),
            "idle"
                | "thinking"
                | "working"
                | "approval"
                | "completed"
                | "music"
                | "error"
                | "custom"
        ) || !fresh(&self.state, self.ttl, age)
            || !(1..=64).contains(&self.id.len())
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
            || self.name.trim().is_empty()
            || !display_text(&self.name, 48)
            || !display_text(&self.detail, 160)
        {
            return None;
        }
        Some(Signal {
            id: self.id,
            name: self.name.trim().to_owned(),
            state: self.state,
            detail: self.detail.trim().to_owned(),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Developer {
    name: String,
    kind: String,
    state: String,
    percent: Option<u8>,
    ttl: Option<u64>,
}

impl Developer {
    fn signal(self, age: u64) -> Option<Signal> {
        let name = self.name.trim();
        if !matches!(
            self.kind.as_str(),
            "project" | "build" | "approval" | "deployment"
        ) || !display_text(&self.name, 48)
            || name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._()-+#".contains(c))
            || self.percent.is_some_and(|p| p > 100)
        {
            return None;
        }
        let state = match self.state.as_str() {
            "succeeded" => "completed",
            "failed" => "error",
            "running" | "waiting" if self.kind == "approval" => "approval",
            "running" => "working",
            "waiting" => "idle",
            _ => return None,
        };
        fresh(state, self.ttl, age).then(|| Signal {
            id: format!("developer:{}:{name}", self.kind),
            name: name.to_owned(),
            state: state.to_owned(),
            detail: self.percent.map(|p| format!("{p}%")).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "marqaba-signals-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, file: &str, contents: &str) -> SystemTime {
            let path = self.0.join(file);
            fs::write(&path, contents).unwrap();
            fs::metadata(path).unwrap().modified().unwrap()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn per_app_files_are_independent_and_expire() {
        let dir = TempDir::new();
        fs::create_dir(dir.0.join("signals")).unwrap();
        dir.write(
            "signals/one.json",
            r#"[{"id":"one","name":"Codex","state":"thinking","ttl":60}]"#,
        );
        dir.write(
            "signals/other.json",
            r#"[{"id":"wrong","name":"Wrong","state":"working"}]"#,
        );
        let now = dir.write(
            "signals/two.json",
            r#"[{"id":"two","name":"Deploy","state":"completed"}]"#,
        );
        assert_eq!(read_from(&dir.0, now).len(), 2);
        assert_eq!(
            read_from(&dir.0, now + Duration::from_secs(16))[0].id,
            "one"
        );
        assert!(read_from(&dir.0, now + Duration::from_secs(61)).is_empty());
    }

    #[test]
    fn explicit_sources_expire_from_mtime() {
        let dir = TempDir::new();
        let modified = dir.write(
            "capsule.json",
            concat!(
                "\u{feff}",
                r#"[
            {"id":"c","name":"Codex","state":"thinking"},
            {"id":"a","name":"Claude","state":"completed"},
            {"id":"g","name":"Gemini","state":"approval","ttl":3600},
            {"id":"my.app","name":"مُشغّل 🎶","state":"music","detail":"أغنية • ١","ttl":10},
            {"id":"c","name":"Duplicate","state":"idle"}
        ]"#
            ),
        );
        let at = |age| read_from(&dir.0, modified + Duration::from_secs(age));
        let rows = at(9);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].name, "Codex");
        assert_eq!(rows[3].detail, "أغنية • ١");
        assert_eq!(at(10).len(), 3);
        assert_eq!(at(15).len(), 2);
        assert_eq!(at(120)[0].name, "Gemini");
        assert_eq!(at(3599).len(), 1);
        assert!(at(3600).is_empty());
        assert!(read_from(&dir.0, modified - Duration::from_secs(1)).is_empty());
    }

    #[test]
    fn developer_states_survive_a_malformed_primary_file() {
        let dir = TempDir::new();
        dir.write("capsule.json", "[");
        let modified = dir.write(
            "developer.json",
            r#"[
            {"name":"API","kind":"build","state":"running","percent":0},
            {"name":"API","kind":"approval","state":"waiting"},
            {"name":"Deploy","kind":"deployment","state":"failed"},
            {"name":"مرقبة","kind":"project","state":"succeeded"},
            {"name":"Test","kind":"build","state":"waiting"},
            {"name":"Bogus","kind":"agent","state":"running"},
            {"name":"Test","kind":"project","state":"running","percent":101}
        ]"#,
        );
        let rows = read_from(&dir.0, modified);
        assert_eq!(rows[0].detail, "0%");
        assert_eq!(
            rows.iter().map(|s| s.state.as_str()).collect::<Vec<_>>(),
            ["working", "approval", "error", "completed", "idle"]
        );
    }

    #[test]
    fn primary_overrides_legacy_only_while_fresh() {
        let dir = TempDir::new();
        let legacy = dir.write(
            "developer.json",
            r#"[{"name":"API","kind":"build","state":"running"}]"#,
        );
        let primary = dir.write(
            "capsule.json",
            r#"[{"id":"developer:build:API","name":"Compiler","state":"custom","ttl":10}]"#,
        );
        let now = primary.max(legacy);
        let rows = read_from(&dir.0, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Compiler");
        assert_eq!(
            read_from(&dir.0, now + Duration::from_secs(10))[0].name,
            "API"
        );
    }

    #[test]
    fn invalid_snapshots_and_unsafe_text_are_ignored() {
        let dir = TempDir::new();
        let entry = r#"{"id":"app","name":"Source","state":"custom","detail":"Text","ttl":42}"#;
        let count = |input: &str| {
            let modified = dir.write("capsule.json", input);
            read_from(&dir.0, modified).len()
        };
        let valid = format!("[{entry}]");
        assert_eq!(count(&valid), 1);
        for (from, to) in [
            ("Source", "  "),
            ("Source", "\\nSource"),
            ("Text", "x\\u0000"),
            ("Text", "\\u202E"),
            ("custom", "running"),
            ("app", "../bad"),
            ("42", "0"),
            ("42", "3601"),
            ("42", "-1"),
            ("42", "null"),
            ("ttl", "command"),
        ] {
            assert_eq!(count(&valid.replace(from, to)), 0, "{from} -> {to}");
        }
        assert_eq!(count(&valid.replace("Text", &"x".repeat(161))), 0);
        assert_eq!(
            count(&format!("[{}]", [entry; MAX_ENTRIES + 1].join(","))),
            0
        );
        assert_eq!(
            count(&format!("{valid}{}", " ".repeat(MAX_BYTES as usize))),
            0
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn redirected_snapshot_is_ignored() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_file as symlink;
        let dir = TempDir::new();
        let modified = dir.write("other.json", r#"[{"id":"x","name":"X","state":"idle"}]"#);
        let result = symlink(dir.0.join("other.json"), dir.0.join("capsule.json"));
        #[cfg(windows)]
        if result
            .as_ref()
            .is_err_and(|e| e.raw_os_error() == Some(1314))
        {
            return; // Windows may require a privilege to create symlinks.
        }
        result.unwrap();
        assert!(read_from(&dir.0, modified).is_empty());
    }
}
