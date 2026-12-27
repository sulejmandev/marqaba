use super::{ACTIONS, Chord, Event};
use crate::hotkeys::Key;
use std::ptr::null_mut;
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
            UnregisterHotKey, VK_DOWN, VK_ESCAPE, VK_F1, VK_LEFT, VK_RIGHT, VK_SPACE, VK_UP,
        },
        WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
        },
    },
};

pub(super) struct Backend;
pub(super) struct Wake(u32);

impl Wake {
    pub(super) fn signal(&self) -> bool {
        unsafe { PostThreadMessageW(self.0, WM_APP, 0, 0) != 0 }
    }
}

impl Backend {
    pub(super) fn open() -> Option<(Self, Wake)> {
        // Create the thread message queue before publishing its ID. A null HWND keeps
        // all registrations tied to this worker even when the island is hidden.
        unsafe {
            PeekMessageW(&mut MSG::default(), null_mut(), 0, 0, PM_NOREMOVE);
            Some((Self, Wake(GetCurrentThreadId())))
        }
    }

    pub(super) fn wait(&mut self) -> Option<Event> {
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
            match msg.message {
                WM_APP => return Some(Event::Configure),
                WM_HOTKEY if msg.wParam < ACTIONS.len() => return Some(Event::Press(msg.wParam)),
                _ => (),
            }
        }
        None
    }

    pub(super) fn set(&mut self, i: usize, key: Option<Chord>) -> bool {
        let Some(chord) = key else {
            return unsafe { UnregisterHotKey(null_mut(), i as i32) != 0 };
        };
        let mut mods = MOD_NOREPEAT;
        if chord.ctrl {
            mods |= MOD_CONTROL;
        }
        if chord.alt {
            mods |= MOD_ALT;
        }
        if chord.shift {
            mods |= MOD_SHIFT;
        }
        if chord.meta {
            mods |= MOD_WIN;
        }
        let vk = match chord.key {
            Key::LetterOrDigit(c) => c.into(),
            Key::Function(n) => VK_F1 + u16::from(n - 1),
            Key::Space => VK_SPACE,
            Key::Escape => VK_ESCAPE,
            Key::Left => VK_LEFT,
            Key::Right => VK_RIGHT,
            Key::Up => VK_UP,
            Key::Down => VK_DOWN,
        };
        unsafe { RegisterHotKey(null_mut(), i as i32, mods, vk.into()) != 0 }
    }
}
