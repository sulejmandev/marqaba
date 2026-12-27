use crate::{BehaviorOptions, Island};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Behavior {
    pub open_on_hover: bool,
    pub hover_delay_ms: i32,
    pub close_on_leave: bool,
    pub close_delay_ms: i32,
    pub close_on_outside: bool,
    pub pinned: bool,
    pub animation_ms: i32,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            open_on_hover: false,
            hover_delay_ms: 350,
            close_on_leave: false,
            close_delay_ms: 500,
            close_on_outside: true,
            pinned: false,
            animation_ms: 210,
        }
    }
}

impl Behavior {
    pub fn normalized(self) -> Self {
        Self {
            hover_delay_ms: self.hover_delay_ms.clamp(0, 2000),
            close_delay_ms: self.close_delay_ms.clamp(0, 3000),
            animation_ms: self.animation_ms.clamp(0, 600),
            ..self
        }
    }
}

impl From<BehaviorOptions> for Behavior {
    fn from(value: BehaviorOptions) -> Self {
        Self {
            open_on_hover: value.open_on_hover,
            hover_delay_ms: value.hover_delay_ms,
            close_on_leave: value.close_on_leave,
            close_delay_ms: value.close_delay_ms,
            close_on_outside: value.close_on_outside,
            pinned: value.pinned,
            animation_ms: value.animation_ms,
        }
        .normalized()
    }
}

impl From<Behavior> for BehaviorOptions {
    fn from(value: Behavior) -> Self {
        let value = value.normalized();
        Self {
            open_on_hover: value.open_on_hover,
            hover_delay_ms: value.hover_delay_ms,
            close_on_leave: value.close_on_leave,
            close_delay_ms: value.close_delay_ms,
            close_on_outside: value.close_on_outside,
            pinned: value.pinned,
            animation_ms: value.animation_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Expand,
    Collapse,
}

#[derive(Clone, Copy, Default)]
struct State {
    options: Behavior,
    inside: bool,
    expanded: bool,
    pending: Option<Action>,
}

impl State {
    fn hover(&mut self, inside: bool) {
        if self.inside != inside {
            self.inside = inside;
            self.pending = match (inside, self.expanded) {
                (true, false) if self.options.open_on_hover => Some(Action::Expand),
                (false, true) if self.options.close_on_leave && !self.options.pinned => {
                    Some(Action::Collapse)
                }
                _ => None,
            };
        }
    }

    fn configure(&mut self, options: Behavior) {
        self.options = options.normalized();
        match self.pending {
            Some(Action::Expand) if !options.open_on_hover => self.pending = None,
            Some(Action::Collapse) if !options.close_on_leave || options.pinned => {
                self.pending = None
            }
            _ => {}
        }
    }

    fn expanded(&mut self, expanded: bool) {
        // Closing manually under the pointer must wait for a fresh entry.
        self.expanded = expanded;
        self.pending = None;
    }

    fn delay(self) -> Option<(Action, Duration)> {
        let action = self.pending?;
        let ms = match action {
            Action::Expand => self.options.hover_delay_ms,
            Action::Collapse => self.options.close_delay_ms,
        };
        Some((action, Duration::from_millis(ms as u64)))
    }

    fn watch_outside(self) -> bool {
        self.expanded && self.options.close_on_outside && !self.options.pinned
    }
}

type Request = dyn Fn(&Island, Action);

/// One controller per island. Timers hold weak references only.
pub struct Controller {
    ui: slint::Weak<Island>,
    request: Box<Request>,
    state: Cell<State>,
    delay: Timer,
    #[cfg(windows)]
    poll: Timer,
    #[cfg(windows)]
    buttons: Cell<u8>,
}

impl Controller {
    pub fn new(
        ui: &Island,
        options: Behavior,
        request: impl Fn(&Island, Action) + 'static,
    ) -> Rc<Self> {
        let this = Rc::new(Self {
            ui: ui.as_weak(),
            request: Box::new(request),
            state: Cell::default(),
            delay: Timer::default(),
            #[cfg(windows)]
            poll: Timer::default(),
            #[cfg(windows)]
            buttons: Cell::default(),
        });
        this.configure(options);
        this.expanded(ui.get_expanded());
        this
    }

    pub fn configure(self: &Rc<Self>, options: Behavior) {
        self.update(|state| state.configure(options));
    }

    pub fn hover(self: &Rc<Self>, inside: bool) {
        self.update(|state| state.hover(inside));
    }

    /// Call after setting the expansion target, including manual and keyboard changes.
    pub fn expanded(self: &Rc<Self>, expanded: bool) {
        self.update(|state| state.expanded(expanded));
    }

    pub fn focus(self: &Rc<Self>, focused: bool) {
        if !focused && self.state.get().watch_outside() {
            // On Windows distinguish a pointer press from switching apps via Alt+Tab.
            #[cfg(windows)]
            self.sample_click();
            #[cfg(not(windows))]
            self.send(Action::Collapse);
        }
    }

    fn send(self: &Rc<Self>, action: Action) {
        if let Some(ui) = self.ui.upgrade() {
            (self.request)(&ui, action);
        }
    }

    fn update(self: &Rc<Self>, change: impl FnOnce(&mut State)) {
        let old = self.state.get();
        let mut new = old;
        change(&mut new);
        self.state.set(new);
        #[cfg(windows)]
        if old.watch_outside() != new.watch_outside() {
            self.poll.stop();
            if new.watch_outside() {
                // Ignore an already held button, including drags across the island.
                self.buttons.set(win32::buttons());
                let weak = Rc::downgrade(self);
                self.poll
                    .start(TimerMode::Repeated, Duration::from_millis(16), move || {
                        if let Some(controller) = weak.upgrade() {
                            controller.sample_click();
                        }
                    });
            }
        }
        if old.delay() != new.delay() {
            self.delay.stop();
            if let Some((action, duration)) = new.delay() {
                let weak = Rc::downgrade(self);
                self.delay.start(TimerMode::SingleShot, duration, move || {
                    if let Some(controller) = weak.upgrade()
                        && controller.state.get().pending == Some(action)
                    {
                        // The one-shot timer has fired. Clear it directly before the
                        // callback, which can synchronously change the expansion state.
                        let mut state = controller.state.get();
                        state.pending = None;
                        controller.state.set(state);
                        controller.send(action);
                    }
                });
            }
        }
    }

    #[cfg(windows)]
    fn sample_click(self: &Rc<Self>) {
        let down = win32::buttons();
        let previous = self.buttons.replace(down);
        if down & !previous != 0
            && let Some(ui) = self.ui.upgrade()
            && win32::outside(&ui)
        {
            self.send(Action::Collapse);
        }
    }
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use slint::winit_030::{
        WinitWindowAccessor,
        winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, POINT},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
            WindowsAndMessaging::{GetCursorPos, IsChild, WindowFromPoint},
        },
    };

    pub(super) fn buttons() -> u8 {
        let mut mask = 0;
        for (i, key) in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().enumerate() {
            // SAFETY: Valid virtual mouse keys. Only the high bit represents current state.
            if unsafe { GetAsyncKeyState(i32::from(key)) } < 0 {
                mask |= 1 << i;
            }
        }
        mask
    }

    pub(super) fn outside(ui: &Island) -> bool {
        ui.window()
            .with_winit_window(|window| {
                let Ok(handle) = window.window_handle() else {
                    return false;
                };
                let RawWindowHandle::Win32(native) = handle.as_raw() else {
                    return false;
                };
                let hwnd = native.hwnd.get() as HWND;
                // SAFETY: The window handle is borrowed on its UI thread. Hit testing
                // honors the island's shaped region, including transparent corners.
                unsafe {
                    let mut point = POINT::default();
                    if GetCursorPos(&mut point) == 0 {
                        return false;
                    }
                    let hit = WindowFromPoint(point);
                    !hit.is_null() && hit != hwnd && IsChild(hwnd, hit) == 0
                }
            })
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_settings_retain_defaults_and_bound_durations() {
        let parsed: Behavior = serde_json::from_str(
            r#"{"open_on_hover":true,"hover_delay_ms":-1,"close_delay_ms":5000}"#,
        )
        .unwrap();
        assert_eq!(parsed.animation_ms, 210);
        assert!(parsed.close_on_outside);
        let ui = BehaviorOptions::from(parsed);
        assert_eq!(ui.hover_delay_ms, 0);
        assert_eq!(ui.close_delay_ms, 3000);
        assert_eq!(Behavior::from(ui), parsed.normalized());
    }

    #[test]
    fn click_mode_never_opens_on_hover() {
        let mut state = State::default();
        state.hover(true);
        assert_eq!(state.delay(), None);
        state.expanded(true);
        state.hover(false);
        assert_eq!(state.delay(), None);
        assert!(state.watch_outside());
        state.expanded(false);
        assert!(!state.watch_outside());
    }

    #[test]
    fn hover_is_cancelled_by_leave_or_manual_toggle() {
        let mut state = State::default();
        state.configure(Behavior {
            open_on_hover: true,
            ..Behavior::default()
        });
        state.hover(true);
        assert_eq!(
            state.delay(),
            Some((Action::Expand, Duration::from_millis(350)))
        );
        state.hover(false);
        assert_eq!(state.delay(), None);
        state.hover(true);
        state.expanded(true);
        assert_eq!(state.delay(), None);
        state.expanded(false);
        state.hover(true);
        assert_eq!(state.delay(), None);
        state.hover(false);
        state.hover(true);
        assert_eq!(state.pending, Some(Action::Expand));
    }

    #[test]
    fn reentry_and_pinning_cancel_leave_without_losing_preferences() {
        let mut state = State::default();
        state.configure(Behavior {
            close_on_leave: true,
            ..Behavior::default()
        });
        state.hover(true);
        state.expanded(true);
        state.hover(false);
        assert_eq!(
            state.delay(),
            Some((Action::Collapse, Duration::from_millis(500)))
        );
        state.hover(true);
        assert_eq!(state.delay(), None);
        state.hover(false);
        state.configure(Behavior {
            pinned: true,
            ..state.options
        });
        assert_eq!(state.delay(), None);
        assert!(!state.watch_outside());
        state.hover(true);
        state.hover(false);
        assert_eq!(state.delay(), None);
        state.configure(Behavior {
            pinned: false,
            ..state.options
        });
        assert!(state.watch_outside());
        assert_eq!(state.delay(), None);
        state.hover(true);
        state.hover(false);
        assert_eq!(state.pending, Some(Action::Collapse));
    }

    #[test]
    fn active_delays_follow_settings_and_cancel_when_disabled() {
        let mut state = State::default();
        state.configure(Behavior {
            open_on_hover: true,
            ..Behavior::default()
        });
        state.hover(true);
        state.configure(Behavior {
            hover_delay_ms: 0,
            ..state.options
        });
        assert_eq!(state.delay(), Some((Action::Expand, Duration::ZERO)));
        state.configure(Behavior::default());
        assert_eq!(state.pending, None);
        state.configure(Behavior {
            close_on_leave: true,
            close_on_outside: false,
            ..state.options
        });
        state.expanded(true);
        assert!(!state.watch_outside());
        state.hover(false);
        assert_eq!(state.pending, Some(Action::Collapse));
        state.configure(Behavior::default());
        assert_eq!(state.pending, None);
    }
}
