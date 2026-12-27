//! One invisible top-level window receives Explorer broadcasts even when every
//! island is hidden. Its blocking message loop keeps modal menus off the UI thread.
use super::{Action, State};
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::{null, null_mut},
    rc::{Rc, Weak},
    sync::mpsc,
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLICK: u32 = WM_APP + 1;
const UPDATE: u32 = WM_APP + 2;
const STOP: u32 = WM_APP + 3;

pub struct Tray {
    window: HWND,
    state: State,
    worker: Option<thread::JoinHandle<()>>,
}

impl Tray {
    /// The handler runs on the tray thread. Queue actions for the desktop.
    pub fn new(handler: impl Fn(Action) + Send + 'static) -> Option<Self> {
        let (ready, startup) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("marqaba-tray".into())
            .spawn(move || run(Box::new(handler), ready))
            .ok()?;
        Some(Self {
            window: startup.recv().ok()? as HWND,
            state: State::default(),
            worker: Some(worker),
        })
    }

    pub fn update(&mut self, arabic: bool, hidden: bool, paused: bool) {
        let next = State {
            arabic,
            hidden,
            paused,
        };
        if self.state != next && unsafe { PostMessageW(self.window, UPDATE, next.flags(), 0) } != 0
        {
            self.state = next;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // A window message also reaches the nested loop in TrackPopupMenu.
        if unsafe { PostMessageW(self.window, STOP, 0, 0) } != 0
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
    }
}

impl State {
    fn flags(self) -> WPARAM {
        self.arabic as usize | (self.hidden as usize) << 1 | (self.paused as usize) << 2
    }

    fn from_flags(flags: WPARAM) -> Self {
        Self {
            arabic: flags & 1 != 0,
            hidden: flags & 2 != 0,
            paused: flags & 4 != 0,
        }
    }
}

struct Host {
    icon: HICON,
    restart: u32,
    state: Cell<State>,
    menu_open: Cell<bool>,
    stopped: Cell<bool>,
    handler: Box<dyn Fn(Action)>,
}

// The callback can be reentered by a native menu. No borrowed mutable state
// or Rust pointers cross the window procedure boundary.
thread_local! {
    static HOST: RefCell<Weak<Host>> = const { RefCell::new(Weak::new()) };
}

fn run(handler: Box<dyn Fn(Action)>, ready: mpsc::Sender<usize>) {
    // A message-only HWND would miss TaskbarCreated broadcasts.
    unsafe {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpszClassName: w!("Marqaba.Tray"),
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        let restart = RegisterWindowMessageW(w!("TaskbarCreated"));
        if restart == 0 || class.hInstance.is_null() || RegisterClassW(&class) == 0 {
            return;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if !hwnd.is_null() {
            if let Some(host) = Host::new(handler, restart) {
                let host = Rc::new(host);
                HOST.set(Rc::downgrade(&host));
                host.listen(hwnd, ready);
            }
            DestroyWindow(hwnd);
        }
        UnregisterClassW(class.lpszClassName, class.hInstance);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.icon) };
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(host) = HOST.with_borrow(Weak::upgrade)
        && !host.stopped.get()
        && host.handle(hwnd, msg, w, l)
    {
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

impl Host {
    fn new(handler: Box<dyn Fn(Action)>, restart: u32) -> Option<Self> {
        // Windows accepts the PNG payload of an icon resource directly, DWORD aligned.
        #[repr(align(4))]
        struct Aligned<T>(T);
        let png = Aligned(*include_bytes!("../../assets/marqaba.png"));
        let icon = unsafe {
            CreateIconFromResourceEx(
                png.0.as_ptr(),
                png.0.len() as u32,
                1,
                0x00030000,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
        };
        if icon.is_null() {
            return None;
        }
        Some(Self {
            icon,
            restart,
            state: Cell::default(),
            menu_open: Cell::default(),
            stopped: Cell::default(),
            handler,
        })
    }

    fn listen(&self, hwnd: HWND, ready: mpsc::Sender<usize>) {
        if ready.send(hwnd as usize).is_err() {
            return;
        }
        // At login Explorer may be absent. TaskbarCreated also covers its first start.
        self.notify(hwnd, NIM_ADD);
        let mut msg = MSG::default();
        unsafe {
            while !self.stopped.get() && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        self.stopped.set(true);
        self.notify(hwnd, NIM_DELETE);
    }

    fn notify(&self, hwnd: HWND, command: NOTIFY_ICON_MESSAGE) {
        let mut tip = [0; 128];
        let title = if self.state.get().arabic {
            "مرقبة"
        } else {
            "Marqaba"
        };
        for (c, unit) in tip.iter_mut().zip(title.encode_utf16()) {
            *c = unit;
        }
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: CLICK,
            hIcon: self.icon,
            szTip: tip,
            ..Default::default()
        };
        // Keep the default Shell callback protocol (button messages in lParam).
        unsafe { Shell_NotifyIconW(command, &data) };
    }

    fn handle(&self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        match msg {
            // Only the desktop owns this window's lifetime.
            WM_CLOSE => return true,
            STOP => {
                self.stopped.set(true);
                if self.menu_open.get() {
                    unsafe { EndMenu() };
                }
            }
            UPDATE => {
                let next = State::from_flags(w);
                let old = self.state.replace(next);
                if old.arabic != next.arabic {
                    self.notify(hwnd, NIM_MODIFY);
                }
                if self.menu_open.get() && old != next {
                    unsafe { EndMenu() };
                }
            }
            CLICK if w == 1 && !self.menu_open.get() => {
                let action = match l as u32 {
                    WM_LBUTTONUP => Some(Action::Dashboard),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        self.menu_open.set(true);
                        let selected = popup(hwnd, self.state.get());
                        self.menu_open.set(false);
                        if !self.stopped.get() {
                            self.notify(hwnd, NIM_SETFOCUS);
                        }
                        selected
                    }
                    _ => None,
                };
                if let Some(action) = action
                    && !self.stopped.get()
                {
                    let _ = catch_unwind(AssertUnwindSafe(|| (self.handler)(action)));
                }
            }
            _ if msg == self.restart => self.notify(hwnd, NIM_ADD),
            _ => return false,
        }
        true
    }
}

fn popup(hwnd: HWND, state: State) -> Option<Action> {
    let items = state.items();
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point) == 0 {
            return None;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (i, (action, title)) in items.iter().enumerate() {
            if *action == Action::Quit {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            let wide: Vec<_> = title.encode_utf16().chain([0]).collect();
            AppendMenuW(menu, MF_STRING, i + 1, wide.as_ptr());
        }
        SetMenuDefaultItem(menu, 1, 0);
        let layout = if state.arabic {
            TPM_LAYOUTRTL | TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        // Explorer requires a foreground owner and a posted message after dismissal.
        SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | layout,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        items.get((id as usize).checked_sub(1)?).map(|item| item.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_state_combinations_survive_the_window_message() {
        for flags in 0..8 {
            assert_eq!(State::from_flags(flags).flags(), flags);
        }
    }
}
