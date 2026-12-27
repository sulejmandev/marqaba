use super::{Batch, Medium};

use windows::Win32::{
    Foundation::HGLOBAL,
    System::{
        Com::TYMED_HGLOBAL,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
};

struct Locked(HGLOBAL);

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: Balance one successful GlobalLock before ReleaseStgMedium.
        // The normal final unlock returns zero too.
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

pub(super) fn preview(_id: u16, medium: &Medium) -> Option<Batch> {
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return None;
    }

    // Bound the preview even if the source advertises a very large allocation.
    // Nothing borrowed from OLE escapes the lock or reaches the UI callback.
    const PREVIEW_BYTES: usize = 16 * 1024;
    // SAFETY: The checked union member is an HGLOBAL owned by the live
    // STGMEDIUM. GlobalSize bounds the slice, Locked guards its lifetime.
    let handle = unsafe { medium.0.u.hGlobal };
    if handle.is_invalid() {
        return None;
    }
    let size = unsafe { GlobalSize(handle) };
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        return None;
    }
    let _lock = Locked(handle);
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size.min(PREVIEW_BYTES)) };

    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&u| u != 0)
        .collect::<Vec<_>>();
    let text = String::from_utf16_lossy(&units);
    (!text.trim().is_empty()).then_some(Batch::Text(text))
}
