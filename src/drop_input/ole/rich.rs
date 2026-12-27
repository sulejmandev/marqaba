use super::{Batch, Medium};
use std::sync::OnceLock;
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        System::{
            Com::TYMED_HGLOBAL,
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::Shell::{CFSTR_INETURLA, CFSTR_INETURLW, SHAnsiToUnicode},
    },
    core::PCSTR,
};

pub(super) fn registered_formats() -> (u16, u16) {
    static FORMATS: OnceLock<(u16, u16)> = OnceLock::new();
    // SAFETY: Each name is a static NUL-terminated UTF-16 string. Registration
    // returns a 16-bit clipboard format or zero, filtered out by the caller.
    *FORMATS.get_or_init(|| unsafe {
        (
            RegisterClipboardFormatW(CFSTR_INETURLW) as u16,
            RegisterClipboardFormatW(CFSTR_INETURLA) as u16,
        )
    })
}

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

pub(super) fn preview(id: u16, medium: &Medium) -> Option<Batch> {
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

    let (url_w, url_a) = registered_formats();
    let text = if id == url_a {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        // Some producers supply UTF-8 in this legacy format. Fall back to
        // Windows' current ANSI code page if it is not valid UTF-8.
        if let Ok(url) = std::str::from_utf8(&bytes[..end]) {
            url.to_owned()
        } else {
            let mut terminated = bytes[..end].to_vec();
            terminated.push(0);
            let mut wide = vec![0; terminated.len()];
            // SAFETY: Source is explicitly terminated, output is bounded.
            if unsafe { SHAnsiToUnicode(PCSTR(terminated.as_ptr()), &mut wide) } == 0 {
                return None;
            }
            let len = wide.iter().position(|&unit| unit == 0)?;
            String::from_utf16_lossy(&wide[..len])
        }
    } else {
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|&unit| unit != 0)
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    };
    classify(text, id == url_w || id == url_a)
}

fn classify(text: String, native_url: bool) -> Option<Batch> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Selected browser text may arrive only as CF_UNICODETEXT. Classify a
    // standalone link for display without interpreting or opening the URI.
    let is_link = trimmed.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ["http", "https", "ftp", "file"]
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
    });
    if native_url || (is_link && !trimmed.contains(char::is_whitespace)) {
        Some(Batch::Url(trimmed.to_owned()))
    } else {
        Some(Batch::Text(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_selected_text_from_standalone_or_native_links() {
        for (input, native) in [
            ("HTTPS://example.org/مرحبا", false),
            ("mailto:a@example.org", true),
        ] {
            assert_eq!(
                classify(format!(" {input}\r\n"), native),
                Some(Batch::Url(input.into()))
            );
        }
        for text in ["مرحبا 🌙\n", "https://example.org some text", "https://"] {
            assert_eq!(classify(text.into(), false), Some(Batch::Text(text.into())));
        }
        assert_eq!(classify(" \n".into(), false), None);
    }

    #[test]
    fn text_preview_stops_at_the_first_utf16_terminator() {
        use windows::Win32::System::{
            Com::{STGMEDIUM, STGMEDIUM_0},
            Memory::{GMEM_MOVEABLE, GlobalAlloc},
            Ole::CF_UNICODETEXT,
        };
        let units: Vec<_> = "تجربة 🪴\0hidden".encode_utf16().collect();
        // SAFETY: Allocate and initialize all units, then transfer ownership
        // to the medium after releasing our write lock.
        let handle = unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).unwrap();
            let dest = GlobalLock(handle).cast::<u16>();
            assert!(!dest.is_null());
            dest.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(handle);
            handle
        };
        let medium = Medium(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: handle },
            ..Default::default()
        });
        assert_eq!(
            preview(CF_UNICODETEXT.0, &medium),
            Some(Batch::Text("تجربة 🪴".into()))
        );
    }
}
