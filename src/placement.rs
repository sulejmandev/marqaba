use crate::Island;
use slint::{
    ComponentHandle,
    winit_030::{WinitWindowAccessor, winit::window::Window},
};

pub fn place(ui: &Island) {
    update_geometry(ui, false);
}

pub fn refresh_outline(ui: &Island) {
    update_geometry(ui, true);
}

fn update_geometry(ui: &Island, force: bool) {
    ui.window().with_winit_window(|window| {
        let monitor = window
            .available_monitors()
            .nth(ui.get_monitor() as usize)
            .or_else(|| window.primary_monitor())
            .or_else(|| window.current_monitor());
        // Use the same logical-to-physical conversion as the rendered content.
        // The monitor's native DPI can differ from Slint's effective scale.
        let scale = ui.window().scale_factor();
        let top_offset = if ui.get_notch() { 0 } else { ui.get_gap() };
        if let Some(screen) = &monitor {
            ui.set_max_body_height(
                (screen.size().height as f32 / scale - top_offset as f32 - 2.0).max(1.0),
            );
            ui.set_max_body_width(
                (screen.size().width as f32 / scale - 2.0 * ui.get_shoulder() - 2.0).max(1.0),
            );
        }
        let outline = Outline {
            shoulder: (ui.get_shoulder() * scale).round() as i32,
            radius: (ui.get_radius() * scale).round() as i32,
        };
        let width = (ui.get_body_width() * scale).round() as u32 + 2 * outline.shoulder as u32;
        let height = (ui.get_body_height() * scale).round() as u32;
        let (left, top) = if let Some(m) = monitor {
            let origin = m.position();
            let space = (m.size().width as i32 - width as i32).max(0);
            let inset = ((16.0 * scale).round() as i32 - outline.shoulder).max(0);
            let dx = match ui.get_position_index() {
                0 => inset.min(space),
                2 => (space - inset).max(0),
                _ => space / 2,
            };
            (
                origin.x + dx,
                origin.y + (top_offset as f32 * scale).round() as i32,
            )
        } else {
            (0, 0)
        };
        let size = slint::PhysicalSize::new(width, height);
        if !force
            && ui.window().size() == size
            && window.outer_position().ok() == Some((left, top).into())
        {
            return;
        }
        if ui.window().size() != size {
            ui.window().set_size(size);
            ui.window().request_redraw();
        }
        resize(window, left, top, width, height, outline);
    });
}

struct Outline {
    shoulder: i32,
    #[cfg_attr(not(windows), allow(dead_code))]
    radius: i32,
}

#[cfg(not(windows))]
fn resize(window: &Window, x: i32, y: i32, w: u32, h: u32, _outline: Outline) {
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
pub use win32::install_borderless_frame;
#[cfg(windows)]
use win32::resize;

#[cfg(windows)]
mod win32 {
    use super::{Outline, Window};
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            CreatePolygonRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, WINDING,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GWL_STYLE, GetWindowLongW, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongW, SetWindowPos, WM_NCACTIVATE,
                WM_NCDESTROY, WM_NCPAINT, WM_STYLECHANGING, WS_OVERLAPPEDWINDOW, WS_POPUP,
            },
        },
    };

    fn hwnd(window: &Window) -> Option<HWND> {
        let RawWindowHandle::Win32(native) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        Some(native.hwnd.get() as HWND)
    }

    fn borderless(style: u32) -> u32 {
        (style & !WS_OVERLAPPEDWINDOW) | WS_POPUP
    }

    // Winit can restore caption bits for Aero Snap without a resize. A rounded
    // window region then lets Windows paint the classic caption over our content.
    unsafe extern "system" fn island_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: Installed on the island's UI thread for the lifetime of this HWND.
        unsafe {
            match msg {
                WM_STYLECHANGING if wparam as i32 == GWL_STYLE && lparam != 0 => {
                    // Windows supplies a writable STYLESTRUCT for this message.
                    let change = lparam as *mut STYLESTRUCT;
                    (*change).styleNew = borderless((*change).styleNew);
                }
                WM_NCPAINT => return 0,
                // Let winit track activation, but ask DefWindowProc to skip frame painting.
                WM_NCACTIVATE => return DefSubclassProc(hwnd, msg, wparam, -1),
                WM_NCDESTROY => {
                    RemoveWindowSubclass(hwnd, Some(island_proc), id);
                }
                _ => {}
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }

    pub fn install_borderless_frame(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        // SAFETY: The caller owns the live winit window on the event-loop thread.
        // The subclass has no borrowed data and removes itself on WM_NCDESTROY.
        unsafe {
            if SetWindowSubclass(hwnd, Some(island_proc), 1, 0) == 0 {
                eprintln!("Unable to install the island window style handler");
            }
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            SetWindowLongW(hwnd, GWL_STYLE, borderless(style) as i32);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }

    // Match the two concave shoulders and rounded base of IslandSurface so
    // clicks outside the painted notch reach the window underneath it.
    fn notch_outline(width: i32, height: i32, shape: &Outline) -> Vec<POINT> {
        let s = shape.shoulder;
        let r = shape.radius;
        let mut points = Vec::with_capacity(52);
        for i in 0..=12 {
            let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(i) / 12.0).sin_cos();
            points.push(POINT {
                x: (f64::from(s) * sin).round() as i32,
                y: s - (f64::from(s) * cos).round() as i32,
            });
        }
        for i in 0..=12 {
            let (sin, cos) = (std::f64::consts::FRAC_PI_2 * f64::from(i) / 12.0).sin_cos();
            points.push(POINT {
                x: s + r - (f64::from(r) * cos).round() as i32,
                y: height - r + (f64::from(r) * sin).round() as i32,
            });
        }
        for i in (0..points.len()).rev() {
            points.push(POINT {
                x: width - points[i].x,
                y: points[i].y,
            });
        }
        points
    }

    pub(super) fn resize(window: &Window, x: i32, y: i32, w: u32, h: u32, shape: Outline) {
        let Some(hwnd) = hwnd(window) else { return };
        // SAFETY: The borrowed window is live on its UI thread. Windows owns the
        // region only after a successful SetWindowRgn.
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                w as i32,
                h as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let region = if shape.shoulder > 0 {
                let points = notch_outline(w as i32, h as i32, &shape);
                CreatePolygonRgn(points.as_ptr(), points.len() as i32, WINDING)
            } else {
                let diameter = 2 * shape.radius;
                CreateRoundRectRgn(0, 0, w as i32 + 1, h as i32 + 1, diameter, diameter)
            };
            if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
        }
    }
}
