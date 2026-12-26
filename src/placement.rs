use crate::Island;
use slint::{
    ComponentHandle,
    winit_030::{WinitWindowAccessor, winit::window::Window},
};

pub fn place(ui: &Island) {
    ui.window().with_winit_window(|window| {
        let monitor = window
            .available_monitors()
            .nth(ui.get_monitor() as usize)
            .or_else(|| window.primary_monitor())
            .or_else(|| window.current_monitor());
        let scale = monitor
            .as_ref()
            .map(|m| m.scale_factor())
            .unwrap_or(window.scale_factor()) as f32;
        let unit = ui.get_u() * scale;
        let progress = ui.get_progress();
        let collapsed = ui.get_compact_width() * scale;
        let width = (collapsed + (368.0 * unit - collapsed) * progress).round() as u32;
        let height = ((54.0 + 134.0 * progress) * unit).round() as u32;
        let (left, top) = if let Some(m) = monitor {
            let origin = m.position();
            let space = (m.size().width as i32 - width as i32).max(0);
            let inset = (16.0 * scale).round() as i32;
            let dx = match ui.get_position_index() {
                0 => inset.min(space),
                2 => (space - inset).max(0),
                _ => space / 2,
            };
            (
                origin.x + dx,
                origin.y + (ui.get_gap() as f32 * scale).round() as i32,
            )
        } else {
            (0, 0)
        };
        let size = slint::PhysicalSize::new(width, height);
        if ui.window().size() == size && window.outer_position().ok() == Some((left, top).into()) {
            return;
        }
        if ui.window().size() != size {
            ui.window().set_size(size);
            ui.window().request_redraw();
        }
        resize(
            window,
            left,
            top,
            width,
            height,
            (52.0 * unit).round() as i32,
        );
    });
}

#[cfg(not(windows))]
fn resize(window: &Window, x: i32, y: i32, w: u32, h: u32, _diameter: i32) {
    use slint::winit_030::winit::dpi::{PhysicalPosition, PhysicalSize};
    let size = PhysicalSize::new(w, h);
    if window.inner_size() != size {
        let _ = window.request_inner_size(size);
    }
    let pos = PhysicalPosition::new(x, y);
    if window.outer_position().ok() != Some(pos) {
        window.set_outer_position(pos);
    }
}

#[cfg(windows)]
fn resize(window: &Window, x: i32, y: i32, w: u32, h: u32, diameter: i32) {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
        UI::WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
            SetWindowLongW, SetWindowPos, WS_OVERLAPPEDWINDOW, WS_POPUP,
        },
    };
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(native) = handle.as_raw() else {
        return;
    };
    let hwnd = native.hwnd.get() as *mut _;

    // Move and resize together to keep the island anchored throughout the animation.
    // SAFETY: the borrowed native window is live on its owning UI thread. Windows
    // assumes ownership of the rounded region only after a successful SetWindowRgn.
    unsafe {
        // Winit keeps the caption style on borderless windows for Aero Snap.
        // Clipping a window with that style exposes a classic title bar.
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
        if style & WS_OVERLAPPEDWINDOW != 0 {
            SetWindowLongW(
                hwnd,
                GWL_STYLE,
                ((style & !WS_OVERLAPPEDWINDOW) | WS_POPUP) as i32,
            );
            flags |= SWP_FRAMECHANGED;
        }
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, w as i32, h as i32, flags);
        let region = CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, diameter, diameter);
        if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}
