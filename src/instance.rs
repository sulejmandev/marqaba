//! Only the island acquires this guard. The dashboard child uses its parent's pipes.
use directories::ProjectDirs;
use std::{
    fs::{self, File, TryLockError},
    io,
    path::Path,
};

pub struct Instance {
    // Never unlink a lock file. A new inode could be locked by a second owner.
    _owner: File,
    request: File,
}

/// Keep the guard for the island's lifetime. None means we notified the owner.
pub fn acquire() -> io::Result<Option<Instance>> {
    let dirs = ProjectDirs::from("dev", "Marqaba", "Marqaba")
        .ok_or_else(|| io::Error::other("Missing local state directory"))?;
    acquire_in(dirs.state_dir().unwrap_or_else(|| dirs.data_local_dir()))
}

fn acquire_in(dir: &Path) -> io::Result<Option<Instance>> {
    fs::create_dir_all(dir)?;
    let open = |name: &str| {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(name))
    };
    let owner = open("island.lock")?;
    let request = open("dashboard.request")?;

    // Serialize election and resetting the flag so a simultaneous second
    // launch cannot be mistaken for a stale request after a crash.
    request.lock()?;
    match owner.try_lock() {
        Ok(()) => {
            request.set_len(0)?;
            request.unlock()?;
            Ok(Some(Instance {
                _owner: owner,
                request,
            }))
        }
        Err(TryLockError::WouldBlock) => {
            // Only the length matters. Any number of launches coalesce to one request.
            request.set_len(1)?;
            Ok(None)
        }
        Err(TryLockError::Error(error)) => Err(error),
    }
}

impl Instance {
    /// Check once per maintenance tick, including when all islands are hidden.
    /// Idle ticks only query metadata on an already open handle.
    pub fn take_dashboard_request(&self) -> bool {
        self.request.metadata().is_ok_and(|info| info.len() != 0) && self.request.set_len(0).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_coalesces_and_restart_discards_stale_requests() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("marqaba-instance-test-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let primary = acquire_in(&dir)?.unwrap();
        assert!(!primary.take_dashboard_request());
        for _ in 0..3 {
            assert!(acquire_in(&dir)?.is_none());
        }
        assert!(primary.take_dashboard_request());
        assert!(!primary.take_dashboard_request());
        assert!(acquire_in(&dir)?.is_none());
        drop(primary);
        let restarted = acquire_in(&dir)?.unwrap();
        assert!(!restarted.take_dashboard_request());
        drop(restarted);
        fs::remove_file(dir.join("dashboard.request"))?;
        fs::remove_file(dir.join("island.lock"))?;
        fs::remove_dir(dir)
    }
}
