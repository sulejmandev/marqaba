//! Drop previews only. No file I/O, clipboard changes or source deletion.

use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Hover,
    Cancel,
    Dropped(Batch),
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))] // winit delivers only files on these platforms.
pub enum Batch {
    Files(Vec<PathBuf>),
    Text(String),
    Url(String),
    Image { width: u32, height: u32 },
}

#[cfg(windows)]
mod ole;
#[cfg(windows)]
pub use ole::{Registration, install};

#[cfg(not(windows))]
mod fallback;
#[cfg(not(windows))]
pub use fallback::FileDrops;
