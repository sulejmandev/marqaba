use super::{Batch, Medium};
use std::sync::OnceLock;
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        Graphics::Gdi::{BITMAP, GetObjectW},
        System::{
            Com::{TYMED_GDI, TYMED_HGLOBAL},
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_BITMAP, CF_DIB, CF_DIBV5},
        },
        UI::Shell::{CFSTR_INETURLA, CFSTR_INETURLW, SHAnsiToUnicode},
    },
    core::{PCSTR, w},
};

pub(super) fn registered_formats() -> (u16, u16, u16) {
    static FORMATS: OnceLock<(u16, u16, u16)> = OnceLock::new();
    // SAFETY: Each name is a static NUL-terminated UTF-16 string. Registration
    // returns a 16-bit clipboard format or zero, filtered out by the caller.
    *FORMATS.get_or_init(|| unsafe {
        (
            RegisterClipboardFormatW(w!("PNG")) as u16,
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
    if id == CF_BITMAP.0 && medium.0.tymed == TYMED_GDI.0 as u32 {
        let mut bitmap = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        // SAFETY: CF_BITMAP + TYMED_GDI supplies an HBITMAP owned by the
        // medium. GetObjectW copies only the descriptor into our stack value.
        let copied = unsafe {
            GetObjectW(
                medium.0.u.hBitmap.into(),
                size,
                Some((&raw mut bitmap).cast()),
            )
        };
        if copied != size {
            return None;
        }
        return image(bitmap.bmWidth, bitmap.bmHeight);
    }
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

    let (png, url_w, url_a) = registered_formats();
    if id == png {
        return png_size(bytes);
    }
    if id == CF_DIB.0 || id == CF_DIBV5.0 {
        return dib_size(bytes);
    }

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

fn image(width: i32, height: i32) -> Option<Batch> {
    if width <= 0 || height == 0 {
        return None;
    }
    Some(Batch::Image {
        width: width as u32,
        height: height.checked_abs()? as u32,
    })
}

// Only metadata is needed. Never decode pixels or allocate based on dimensions.
fn dib_size(bytes: &[u8]) -> Option<Batch> {
    let size = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
    let header = bytes.get(..size as usize)?;
    match size {
        12 => image(
            u16::from_le_bytes(header[4..6].try_into().ok()?).into(),
            u16::from_le_bytes(header[6..8].try_into().ok()?).into(),
        ),
        40 | 52 | 56 | 108 | 124 => image(
            i32::from_le_bytes(header[4..8].try_into().ok()?),
            i32::from_le_bytes(header[8..12].try_into().ok()?),
        ),
        _ => None,
    }
}

fn png_size(bytes: &[u8]) -> Option<Batch> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    image(
        i32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
        i32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?).max(0),
    )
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
    fn metadata_handles_top_down_bitmaps_and_rejects_bad_sizes() {
        let mut header = [0u8; 124];
        header[..4].copy_from_slice(&124u32.to_le_bytes());
        header[4..8].copy_from_slice(&320i32.to_le_bytes());
        header[8..12].copy_from_slice(&(-240i32).to_le_bytes());
        let expected = Some(Batch::Image {
            width: 320,
            height: 240,
        });
        assert_eq!(dib_size(&header), expected);
        assert_eq!(dib_size(&header[..12]), None);
        header[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
        assert_eq!(dib_size(&header), None);
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\x40\0\0\0\xf0";
        assert_eq!(png_size(png), expected);
        assert_eq!(png_size(&png[..20]), None);
    }

    #[test]
    fn bitmap_preview_reads_dimensions_from_a_real_gdi_handle() {
        use windows::Win32::{
            Graphics::Gdi::CreateBitmap,
            System::Com::{STGMEDIUM, STGMEDIUM_0},
        };
        // SAFETY: Create an unselected, monochrome bitmap. The medium owns it.
        let bitmap = unsafe { CreateBitmap(18, 24, 1, 1, None) };
        assert!(!bitmap.is_invalid());
        let medium = Medium(STGMEDIUM {
            tymed: TYMED_GDI.0 as u32,
            u: STGMEDIUM_0 { hBitmap: bitmap },
            ..Default::default()
        });
        assert_eq!(
            preview(CF_BITMAP.0, &medium),
            Some(Batch::Image {
                width: 18,
                height: 24
            })
        );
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
