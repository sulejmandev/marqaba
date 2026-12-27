//! Native X11 passive grabs. XWayland grabs do not cover native Wayland clients.
use super::{ACTIONS, Chord, Event};
use crate::hotkeys::Key;
use rustix::event::{PollFd, PollFlags, poll};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
};
use x11rb::{
    connection::Connection,
    protocol::{
        Event as XEvent,
        xproto::{ConnectionExt, GrabMode, ModMask, Window},
    },
    rust_connection::RustConnection,
};

pub(super) struct Backend {
    connection: RustConnection,
    root: Window,
    control: UnixStream,
    keys: [Option<(u8, u16)>; ACTIONS.len()],
    released: Option<(u8, u32)>,
}

pub(super) struct Wake(UnixStream);

impl Wake {
    pub(super) fn signal(&self) -> bool {
        (&self.0).write_all(&[1]).is_ok()
    }
}

// Standard X11 Caps Lock and Num Lock masks. Never use AnyModifier, which
// would intercept unrelated keystrokes.
const LOCKS: [u16; 4] = [0, 2, 16, 18];

impl Backend {
    pub(super) fn open() -> Option<(Self, Wake)> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        {
            return None;
        }
        let (connection, screen) = RustConnection::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let (control, wake) = UnixStream::pair().ok()?;
        Some((
            Self {
                connection,
                root,
                control,
                keys: [None; ACTIONS.len()],
                released: None,
            },
            Wake(wake),
        ))
    }

    pub(super) fn wait(&mut self) -> Option<Event> {
        loop {
            while let Some(event) = self.connection.poll_for_event().ok()? {
                match event {
                    XEvent::KeyRelease(e) => self.released = Some((e.detail, e.time)),
                    XEvent::KeyPress(e) if e.response_type & 0x80 == 0 => {
                        // X11 repeat produces a release and press with the same timestamp.
                        if self.released.take() == Some((e.detail, e.time)) {
                            continue;
                        }
                        let mods = u16::from(e.state) & 0xff & !LOCKS[3];
                        if let Some(i) = self
                            .keys
                            .iter()
                            .position(|key| *key == Some((e.detail, mods)))
                        {
                            return Some(Event::Press(i));
                        }
                    }
                    _ => (),
                }
            }
            let mut fds = [
                PollFd::new(&self.control, PollFlags::IN),
                PollFd::new(self.connection.stream(), PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) if !fds[0].revents().is_empty() => {
                    self.control.read_exact(&mut [0]).ok()?;
                    return Some(Event::Configure);
                }
                Ok(_) | Err(rustix::io::Errno::INTR) => (),
                Err(_) => return None,
            }
        }
    }

    fn resolve(&self, chord: Chord) -> Option<(u8, u16)> {
        // X11 keysym values for the editor's supported non-printing keys.
        let symbol = match chord.key {
            Key::LetterOrDigit(c) => u32::from(c.to_ascii_lowercase()),
            Key::Function(n) => 0xffbd + u32::from(n),
            Key::Space => 0x20,
            Key::Escape => 0xff1b,
            Key::Left => 0xff51,
            Key::Up => 0xff52,
            Key::Right => 0xff53,
            Key::Down => 0xff54,
        };
        let setup = self.connection.setup();
        let first = setup.min_keycode;
        let count = setup.max_keycode - first + 1;
        let mapping = self
            .connection
            .get_keyboard_mapping(first, count)
            .ok()?
            .reply()
            .ok()?;
        let width = usize::from(mapping.keysyms_per_keycode).max(1);
        let offset = mapping
            .keysyms
            .chunks(width)
            .position(|group| group.contains(&symbol))?;
        let mut mods = 0;
        for (enabled, mask) in [
            (chord.ctrl, ModMask::CONTROL),
            (chord.alt, ModMask::M1),
            (chord.shift, ModMask::SHIFT),
            (chord.meta, ModMask::M4),
        ] {
            if enabled {
                mods |= u16::from(mask);
            }
        }
        Some((first + offset as u8, mods))
    }

    fn ungrab(&self, code: u8, modifiers: u16) -> bool {
        self.connection
            .ungrab_key(code, self.root, modifiers.into())
            .is_ok_and(|cookie| cookie.check().is_ok())
    }

    pub(super) fn set(&mut self, i: usize, key: Option<Chord>) -> bool {
        let Some(chord) = key else {
            let Some((code, mods)) = self.keys[i] else {
                return true;
            };
            let mut ok = true;
            for lock in LOCKS {
                ok &= self.ungrab(code, mods | lock);
            }
            if ok {
                self.keys[i] = None;
            }
            return ok;
        };
        let Some((code, mods)) = self.resolve(chord) else {
            return false;
        };
        if self.keys.contains(&Some((code, mods))) {
            return false;
        }
        for (n, lock) in LOCKS.into_iter().enumerate() {
            let grabbed = self
                .connection
                .grab_key(
                    false,
                    self.root,
                    (mods | lock).into(),
                    code,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .is_ok_and(|cookie| cookie.check().is_ok());
            if !grabbed {
                for previous in &LOCKS[..n] {
                    self.ungrab(code, mods | previous);
                }
                return false;
            }
        }
        self.keys[i] = Some((code, mods));
        true
    }
}
