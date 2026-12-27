use super::{Batch, Event};
use slint::winit_030::winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};
use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND, POINTL, S_OK},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, TYMED_GDI, TYMED_HGLOBAL},
            Ole::{
                CF_BITMAP, CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY,
                DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize,
                OleUninitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{Ref, Result, implement},
};

/// Keep this guard on the island's event-loop thread until shutdown.
/// The HWND is thread-bound and the Arc keeps it alive for revocation.
#[must_use]
pub struct Registration {
    hwnd: HWND,
    _window: Arc<Window>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: The registration and OleInitialize both succeeded on this
        // thread. Revoke releases OLE's reference to our COM object.
        unsafe {
            if let Err(error) = RevokeDragDrop(self.hwnd) {
                eprintln!("Unable to revoke drop target: {error}");
            }
            OleUninitialize();
        }
    }
}

/// Install once on the UI thread with winit's own drag-and-drop disabled.
pub fn install(
    window: &Arc<Window>,
    emit: impl Fn(Event) + 'static,
) -> std::result::Result<Registration, Box<dyn std::error::Error>> {
    let RawWindowHandle::Win32(native) = window.window_handle()?.as_raw() else {
        return Err("Expected a Win32 window".into());
    };
    let hwnd = HWND(native.hwnd.get() as _);
    let target: IDropTarget = Target {
        emit: Box::new(emit),
        hovering: Cell::new(false),
    }
    .into();

    // SAFETY: Slint pumps messages for this live HWND on the calling thread.
    // Both S_OK and S_FALSE require a balancing OleUninitialize.
    unsafe {
        OleInitialize(None)?;
        if let Err(error) = RegisterDragDrop(hwnd, &target) {
            OleUninitialize();
            return Err(error.into());
        }
    }
    Ok(Registration {
        hwnd,
        _window: window.clone(),
    })
}

// The callback and hover state belong to Slint's single-threaded apartment.
#[implement(IDropTarget, Agile = false)]
struct Target {
    emit: Box<dyn Fn(Event)>,
    hovering: Cell<bool>,
}

// Never indicate a move: a source may delete its original on success.
fn preview_effect(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.contains(DROPEFFECT_COPY) {
        DROPEFFECT_COPY
    } else if allowed.contains(DROPEFFECT_LINK) {
        DROPEFFECT_LINK
    } else {
        DROPEFFECT_NONE
    }
}

impl Target {
    fn notify(&self, event: Event) -> bool {
        // A panic in UI code must not unwind through the COM ABI.
        catch_unwind(AssertUnwindSafe(|| (self.emit)(event))).is_ok()
    }

    fn cancel(&self) {
        if self.hovering.replace(false) {
            self.notify(Event::Cancel);
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: OLE supplies a writable in/out effect for this call.
        let effect = unsafe { effect.as_mut() }.ok_or(E_POINTER)?;
        let requested = preview_effect(*effect);
        *effect = DROPEFFECT_NONE;
        self.cancel();
        if requested != DROPEFFECT_NONE
            && data.as_ref().is_some_and(supported)
            && self.notify(Event::Hover)
        {
            self.hovering.set(true);
            *effect = requested;
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: OLE supplies a writable in/out effect for this call.
        let effect = unsafe { effect.as_mut() }.ok_or(E_POINTER)?;
        *effect = if self.hovering.get() {
            preview_effect(*effect)
        } else {
            DROPEFFECT_NONE
        };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.cancel();
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: OLE supplies a writable in/out effect for this call.
        let effect = unsafe { effect.as_mut() }.ok_or(E_POINTER)?;
        let requested = preview_effect(*effect);
        *effect = DROPEFFECT_NONE;
        if requested != DROPEFFECT_NONE
            && let Some(batch) = data.as_ref().and_then(read_batch)
            && self.notify(Event::Dropped(batch))
        {
            self.hovering.set(false);
            *effect = requested;
        } else {
            self.cancel();
        }
        Ok(())
    }
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: if id == CF_BITMAP.0 {
            TYMED_GDI
        } else {
            TYMED_HGLOBAL
        }
        .0 as u32,
        ..Default::default()
    }
}

fn supported(data: &IDataObject) -> bool {
    // SAFETY: Query format availability only. Rendering can be expensive.
    formats().any(|id| unsafe { data.QueryGetData(&format(id)) == S_OK })
}

struct Medium(STGMEDIUM);

impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: Each successful GetData transfers one STGMEDIUM, including
        // any pUnkForRelease. Never call DragFinish or free the handle directly.
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}

mod rich;

fn formats() -> impl Iterator<Item = u16> {
    // A single drag can advertise the same item in several representations.
    // Prefer real paths and image metadata over an accompanying link or text.
    let (png, url_w, url_a) = rich::registered_formats();
    [
        CF_HDROP.0,
        png,
        CF_DIBV5.0,
        CF_DIB.0,
        CF_BITMAP.0,
        url_w,
        url_a,
        CF_UNICODETEXT.0,
    ]
    .into_iter()
    .filter(|id| *id != 0)
}

fn read_batch(data: &IDataObject) -> Option<Batch> {
    formats().find_map(|id| {
        let request = format(id);
        // SAFETY: The data object is borrowed for this call and FORMATETC is valid.
        let medium = Medium(unsafe { data.GetData(&request) }.ok()?);
        if medium.0.tymed != request.tymed {
            return None;
        }
        if id == CF_HDROP.0 {
            files(&medium)
        } else {
            rich::preview(id, &medium)
        }
    })
}

fn files(medium: &Medium) -> Option<Batch> {
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return None;
    }
    // SAFETY: CF_HDROP uses the HGLOBAL handle itself. DragQueryFileW manages
    // the lock, handles ANSI/Unicode conversion and reports lengths without NUL.
    unsafe {
        let drop = HDROP(medium.0.u.hGlobal.0);
        if drop.is_invalid() {
            return None;
        }
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::new();
        for index in 0..count {
            let len = DragQueryFileW(drop, index, None);
            if !(1..=32767).contains(&len) {
                return None;
            }
            let mut wide = vec![0; len as usize + 1];
            if DragQueryFileW(drop, index, Some(&mut wide)) != len {
                return None;
            }
            paths.push(PathBuf::from(OsString::from_wide(&wide[..len as usize])));
        }
        (!paths.is_empty()).then_some(Batch::Files(paths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::{
            Com::STGMEDIUM_0,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::DROPEFFECT_MOVE,
        },
        UI::Shell::DROPFILES,
    };

    #[test]
    fn previews_never_authorize_move() {
        assert_eq!(preview_effect(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert_eq!(
            preview_effect(DROPEFFECT_COPY | DROPEFFECT_MOVE),
            DROPEFFECT_COPY
        );
        assert_eq!(preview_effect(DROPEFFECT_LINK), DROPEFFECT_LINK);
    }

    #[test]
    fn ole_file_list_preserves_order_and_unicode() {
        let names = ["C:\\صور\\واحد.png", "D:\\📁\\second file.txt"];
        let wide: Vec<_> = (names.join("\0") + "\0\0").encode_utf16().collect();
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        };
        // SAFETY: Allocate a complete DROPFILES header and double-NUL list,
        // unlock before passing the handle to the same path as GetData.
        let medium = unsafe {
            let handle =
                GlobalAlloc(GMEM_MOVEABLE, size_of::<DROPFILES>() + wide.len() * 2).unwrap();
            let ptr = GlobalLock(handle).cast::<DROPFILES>();
            assert!(!ptr.is_null());
            ptr.write(header);
            ptr.add(1)
                .cast::<u16>()
                .copy_from_nonoverlapping(wide.as_ptr(), wide.len());
            let _ = GlobalUnlock(handle);
            Medium(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: handle },
                ..Default::default()
            })
        };
        assert_eq!(
            files(&medium),
            Some(Batch::Files(names.map(PathBuf::from).to_vec()))
        );
    }
}
