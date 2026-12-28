//! Read-only, device-local developer activity. A process says only that a tool
//! is open. Project state must come from an explicit developer.json snapshot.
use crate::{DevItem, Island};
use chrono::{DateTime, Local};
use directories::ProjectDirs;
use serde::Deserialize;
use slint::{ComponentHandle, Model, VecModel};
use std::{
    fs::File,
    io::Read,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

pub fn bind(ui: &Island) {
    let target = ui.as_weak();
    let busy = Arc::new(AtomicBool::new(false));
    ui.on_refresh_developer(move || {
        if busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let target = target.clone();
        let done = busy.clone();
        if std::thread::Builder::new()
            .name("developer".into())
            .spawn(move || {
                let mut rows = inbox().unwrap_or_default();
                tools(&mut rows);
                let _ = target.upgrade_in_event_loop(move |ui| {
                    if !ui.get_dev_items().iter().eq(rows.iter().cloned()) {
                        ui.set_dev_items(VecModel::from_slice(&rows));
                    }
                    done.store(false, Ordering::Relaxed);
                });
            })
            .is_err()
        {
            busy.store(false, Ordering::Relaxed);
        }
    });
}

// Only these exact names can reach the UI. Electron subprocesses are counted
// together, never presented as distinct projects or agent tasks.
#[cfg(any(windows, target_os = "linux", test))]
fn record(rows: &mut Vec<DevItem>, executable: &str) {
    let (name, kind) = match executable.to_ascii_lowercase().as_str() {
        "t3 code.exe" | "t3 code (nightly).exe" | "t3-code" | "t3 code" => ("T3 Code", "agent"),
        "codex.exe" | "codex" | "codex-x86_64-pc-windows-msvc.exe" => ("Codex", "agent"),
        "claude.exe" | "claude" => ("Claude", "agent"),
        "gemini.exe" | "gemini" => ("Gemini", "agent"),
        "opencode.exe" | "opencode" => ("OpenCode", "agent"),
        "code.exe" | "code" => ("VS Code", "tool"),
        "code - insiders.exe" | "code-insiders" => ("VS Code Insiders", "tool"),
        "cursor.exe" | "cursor" => ("Cursor", "tool"),
        "devenv.exe" => ("Visual Studio", "tool"),
        "idea64.exe" | "idea" => ("IntelliJ IDEA", "tool"),
        "docker desktop.exe" | "docker desktop" | "docker-desktop" => ("Docker Desktop", "tool"),
        _ => return,
    };
    if let Some(item) = rows
        .iter_mut()
        .find(|row| row.count > 0 && row.name == name)
    {
        item.count += 1;
    } else {
        rows.push(DevItem {
            name: name.into(),
            kind: kind.into(),
            state: "running".into(),
            count: 1,
            percent: -1,
            expires: Default::default(),
        });
    }
}

#[cfg(windows)]
fn tools(rows: &mut Vec<DevItem>) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    };

    // SAFETY: the entry has the required size, lives through enumeration and
    // the snapshot is closed exactly once. No individual process is opened.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot, &mut entry);
        while ok != 0 {
            let name = entry
                .szExeFile
                .split(|&c| c == 0)
                .next()
                .unwrap_or_default();
            record(rows, &String::from_utf16_lossy(name));
            ok = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
}

#[cfg(target_os = "linux")]
fn tools(rows: &mut Vec<DevItem>) {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
            && let Ok(name) = std::fs::read_to_string(entry.path().join("comm"))
        {
            record(rows, name.strip_suffix('\n').unwrap_or(&name));
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn tools(_: &mut Vec<DevItem>) {}

const MAX_BYTES: usize = 16 * 1024;
const MAX_ENTRIES: usize = 32;
const MAX_TTL: u64 = 3600;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    kind: String,
    state: String,
    percent: Option<u8>,
    ttl: Option<u64>,
}

// A producer replaces the complete array on update. Reading never extends
// lifetime. A missing, stale or malformed file cannot hide detected tools.
fn inbox() -> Option<Vec<DevItem>> {
    let dirs = ProjectDirs::from("dev", "Marqaba", "Marqaba")?;
    let path = dirs.data_local_dir().join("developer.json");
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
        // FILE_FLAG_OPEN_REPARSE_POINT: don't follow a redirected inbox.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return None;
    }
    let modified = meta.modified().ok()?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    parse(&bytes, modified, SystemTime::now())
}

fn parse(bytes: &[u8], modified: SystemTime, now: SystemTime) -> Option<Vec<DevItem>> {
    let age = now.duration_since(modified).ok()?;
    if bytes.len() > MAX_BYTES || age.as_secs() >= MAX_TTL {
        return None;
    }
    let entries: Vec<Entry> =
        serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).ok()?;
    if entries.len() > MAX_ENTRIES {
        return None;
    }
    let mut rows = Vec::new();
    for entry in entries {
        let ttl = entry.ttl.unwrap_or(300);
        let name = entry.name.trim();
        if !(1..=MAX_TTL).contains(&ttl)
            || age.as_secs() >= ttl
            || !(1..=48).contains(&name.chars().count())
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._()-+#".contains(c))
            || !matches!(
                entry.kind.as_str(),
                "project" | "build" | "approval" | "deployment"
            )
            || !matches!(
                entry.state.as_str(),
                "running" | "waiting" | "succeeded" | "failed"
            )
            || entry.percent.is_some_and(|p| p > 100)
        {
            continue;
        }
        let expiry: DateTime<Local> = modified.checked_add(Duration::from_secs(ttl))?.into();
        rows.push(DevItem {
            name: name.into(),
            kind: entry.kind.into(),
            state: entry.state.into(),
            count: 0,
            percent: entry.percent.map_or(-1, i32::from),
            expires: expiry.format("%H:%M").to_string().into(),
        });
    }
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_names_are_exact_and_grouped() {
        let mut rows = Vec::new();
        for name in [
            "node.exe",
            "code-helper.exe",
            "mycodex",
            "codex --help",
            "Code.exe",
            "code.EXE",
            "Claude",
            "T3 Code.exe",
            "T3 Code (Nightly).exe",
            "codex-code-mode-host.exe",
            "Docker Desktop.exe",
            "Gemini.exe",
        ] {
            record(&mut rows, name);
        }
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].name, "VS Code");
        assert_eq!(rows[0].count, 2);
        assert_eq!(rows[1].kind, "agent");
        assert_eq!(rows[2].count, 2);
        assert!(
            rows.iter()
                .all(|row| row.percent == -1 && row.expires.is_empty())
        );
    }

    fn snapshot(input: &str, age: u64) -> Option<Vec<DevItem>> {
        let now = SystemTime::now();
        parse(input.as_bytes(), now - Duration::from_secs(age), now)
    }

    #[test]
    fn expiry_is_per_entry_and_never_extended_by_reading() {
        let json = r#"[{"name":"مرقبة","kind":"approval","state":"waiting","ttl":10},
            {"name":"API","kind":"deployment","state":"running","percent":0}]"#;
        let rows = snapshot(json, 9).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "مرقبة");
        assert_eq!(rows[0].percent, -1);
        assert_eq!(rows[1].percent, 0);
        assert_eq!(rows[1].expires.len(), 5);
        assert_eq!(snapshot(json, 10).unwrap().len(), 1);
        assert!(snapshot(json, 300).unwrap().is_empty());
        let now = SystemTime::now();
        assert!(parse(json.as_bytes(), now + Duration::from_secs(1), now).is_none());
    }

    #[test]
    fn reject_bad_schema_and_bound_inbox() {
        let entry = r#"{"name":"API","kind":"build","state":"running","percent":42,"ttl":300}"#;
        let rows = snapshot(&format!("\u{feff}[{entry}]"), 0).unwrap();
        assert_eq!(rows[0].percent, 42);
        assert_eq!(rows[0].count, 0);
        assert!(snapshot(&format!("[{}]", [entry; MAX_ENTRIES + 1].join(",")), 0).is_none());
        assert!(snapshot(&format!("[]{}", " ".repeat(MAX_BYTES)), 0).is_none());
        for (key, value) in [
            ("build", "tool"),
            ("API", "x\\ny"),
            ("running", "unknown"),
            ("42", "101"),
            ("42", "\"50\""),
            ("300", "0"),
            ("300", "3601"),
            ("ttl", "command"),
        ] {
            let json = format!("[{}]", entry.replace(key, value));
            assert!(snapshot(&json, 0).unwrap_or_default().is_empty());
        }
    }
}
