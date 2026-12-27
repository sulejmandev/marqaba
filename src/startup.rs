//! Per-user login registration. Read the OS entry on demand, never a settings flag.
use std::io;

pub fn enabled() -> io::Result<bool> {
    platform::enabled()
}

pub fn set(enabled: bool) -> io::Result<()> {
    platform::set(enabled)
}

#[cfg(windows)]
mod platform {
    use std::{ffi::OsStr, io, mem::size_of_val, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::{
        Win32::{
            Foundation::{
                ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
            },
            System::Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
                RegSetKeyValueW,
            },
        },
        core::{PCWSTR, w},
    };

    const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
    const NAME: PCWSTR = w!("Marqaba");
    const MAX_COMMAND: usize = 260; // Run's command-line limit, excluding the terminator.

    fn command(exe: &OsStr) -> io::Result<Vec<u16>> {
        let mut value = vec![b'"' as u16];
        value.extend(exe.encode_wide());
        value.extend([b'"' as u16, 0]);
        if value.len() > MAX_COMMAND + 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Executable path too long for Run",
            ));
        }
        Ok(value)
    }

    pub(super) fn enabled() -> io::Result<bool> {
        let mut value = [0u16; MAX_COMMAND + 1];
        let mut bytes = size_of_val(&value) as u32;
        // SAFETY: both names are terminated, and bytes describes the writable buffer.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                value.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match status {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_MORE_DATA => Ok(false),
            ERROR_SUCCESS => {
                let expected = command(std::env::current_exe()?.as_os_str())?;
                Ok(bytes as usize == size_of_val(expected.as_slice())
                    && value.starts_with(&expected))
            }
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    pub(super) fn set(enabled: bool) -> io::Result<()> {
        let status = if enabled {
            let value = command(std::env::current_exe()?.as_os_str())?;
            // SAFETY: REG_SZ data includes its terminating NUL and stays alive through the call.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    RUN,
                    NAME,
                    REG_SZ,
                    value.as_ptr().cast(),
                    size_of_val(value.as_slice()) as u32,
                )
            }
        } else {
            // SAFETY: delete only our named value, leaving the shared key intact.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
        };
        match status {
            ERROR_SUCCESS => Ok(()),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND if !enabled => Ok(()),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    #[cfg(test)]
    #[test]
    fn run_command_is_one_quoted_wide_path() {
        let path = OsStr::new(r"C:\Program Files\مرقبة\marqaba.exe");
        let value = command(path).unwrap();
        assert_eq!(
            String::from_utf16(&value).unwrap(),
            "\"C:\\Program Files\\مرقبة\\marqaba.exe\"\0"
        );
        assert!(command(OsStr::new(&"x".repeat(MAX_COMMAND))).is_err());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod platform {
    use super::files;
    use directories::BaseDirs;
    use std::{io, path::PathBuf};

    fn path() -> io::Result<PathBuf> {
        let dirs = BaseDirs::new().ok_or_else(|| io::Error::other("Missing home directory"))?;
        #[cfg(target_os = "linux")]
        return Ok(dirs
            .config_dir()
            .join("autostart/dev.marqaba.Marqaba.desktop"));
        #[cfg(target_os = "macos")]
        return Ok(dirs
            .home_dir()
            .join("Library/LaunchAgents/dev.marqaba.Marqaba.plist"));
    }

    fn entry() -> io::Result<String> {
        let exe = std::env::current_exe()?;
        let path = exe
            .to_str()
            .filter(|s| !s.contains(char::is_control))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Invalid login item path")
            })?;
        #[cfg(target_os = "linux")]
        return Ok(files::desktop(path));
        #[cfg(target_os = "macos")]
        return Ok(files::launch_agent(path));
    }

    pub(super) fn enabled() -> io::Result<bool> {
        files::matches(&path()?, &entry()?)
    }

    pub(super) fn set(enabled: bool) -> io::Result<()> {
        let path = path()?;
        if enabled {
            files::install(&path, &entry()?)
        } else {
            files::remove(&path)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
mod files {
    use std::{
        fs,
        io::{self, Write},
        path::Path,
    };

    #[cfg(any(target_os = "linux", test))]
    pub(super) fn desktop(exe: &str) -> String {
        // Escape the quoted Exec argument first, then escape backslashes for the key file.
        let mut arg = String::new();
        for ch in exe.chars() {
            match ch {
                '\\' | '"' | '$' | '`' => arg.push('\\'),
                '%' => arg.push('%'), // literal percent, never an Exec field code
                _ => {}
            }
            arg.push(ch);
        }
        let arg = arg.replace('\\', "\\\\");
        format!("[Desktop Entry]\nType=Application\nName=Marqaba\nExec=\"{arg}\"\n")
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn launch_agent(exe: &str) -> String {
        let arg = exe
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>dev.marqaba.Marqaba</string>
    <key>ProgramArguments</key><array><string>{arg}</string></array>
    <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
        )
    }

    pub(super) fn matches(path: &Path, expected: &str) -> io::Result<bool> {
        match fs::symlink_metadata(path) {
            Ok(info) if !info.is_file() || info.len() != expected.len() as u64 => Ok(false),
            Ok(_) => Ok(fs::read(path)? == expected.as_bytes()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(super) fn install(path: &Path, entry: &str) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut options = fs::File::options();
        options.write(true).create_new(true);
        // launchd rejects group- or world-writable files, even with a permissive umask.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp)?;
        let written = file.write_all(entry.as_bytes());
        drop(file);
        let result = written.and_then(|()| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }

    pub(super) fn remove(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn desktop_escapes_exec_and_key_file_metacharacters() {
            let entry = desktop("/a b/\"$`\\%f/مرقبة");
            assert_eq!(
                entry.lines().last(),
                Some(r#"Exec="/a b/\\"\\$\\`\\\\%%f/مرقبة""#)
            );
        }

        #[test]
        fn plist_contains_one_xml_escaped_program_argument() {
            let entry = launch_agent("/A & B/<bin>/Marqaba");
            assert!(
                entry.contains("<array><string>/A &amp; B/&lt;bin&gt;/Marqaba</string></array>")
            );
        }

        #[test]
        fn registration_tracks_external_edits_and_preserves_neighbors() -> io::Result<()> {
            let dir =
                std::env::temp_dir().join(format!("marqaba-startup-test-{}", std::process::id()));
            fs::create_dir(&dir)?;
            let path = dir.join("test.desktop");
            let neighbor = dir.join("other.desktop");
            fs::write(&neighbor, "other")?;
            let entry = desktop("/opt/Marqaba");
            remove(&path)?;
            assert!(!matches(&path, &entry)?);
            install(&path, &entry)?;
            assert!(matches(&path, &entry)?);
            fs::write(&path, desktop("/opt/OldPath"))?;
            assert!(!matches(&path, &entry)?);
            fs::write(&path, format!("{entry}Hidden=true\n"))?;
            assert!(!matches(&path, &entry)?);
            install(&path, &entry)?;
            assert!(matches(&path, &entry)?);
            remove(&path)?;
            remove(&path)?;
            assert!(!matches(&path, &entry)?);
            assert_eq!(fs::read_to_string(&neighbor)?, "other");
            fs::remove_file(neighbor)?;
            fs::remove_dir(dir)
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use std::io;

    pub(super) fn enabled() -> io::Result<bool> {
        Ok(false)
    }

    pub(super) fn set(enabled: bool) -> io::Result<()> {
        if enabled {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Login items are unsupported",
            ));
        }
        Ok(())
    }
}
