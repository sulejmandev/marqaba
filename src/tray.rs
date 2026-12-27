#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub enum Action {
    Dashboard,
    Toggle,
    Pause,
    Resume,
    Quit,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Tray;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod status_item;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use status_item::Tray;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub struct Tray;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl Tray {
    pub fn new(_: impl Fn(Action) + Send + 'static) -> Option<Self> {
        None
    }

    pub fn update(&mut self, _: bool, _: bool, _: bool) {}
}

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    arabic: bool,
    hidden: bool,
    paused: bool,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
impl State {
    fn items(self) -> [(Action, &'static str); 4] {
        let local = |en, ar| if self.arabic { ar } else { en };
        let visibility = if self.hidden || self.paused {
            local("Show island", "إظهار الجزيرة")
        } else {
            local("Hide island", "إخفاء الجزيرة")
        };
        let pause = if self.paused {
            (Action::Resume, local("Resume", "استئناف"))
        } else {
            (
                Action::Pause,
                local("Pause for 15 minutes", "إيقاف مؤقت لمدة ١٥ دقيقة"),
            )
        };
        [
            (
                Action::Dashboard,
                local("Open dashboard", "فتح لوحة التحكم"),
            ),
            (Action::Toggle, visibility),
            pause,
            (Action::Quit, local("Quit", "خروج")),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_is_distinct_from_a_timed_pause() {
        let mut state = State::default();
        assert_eq!(state.items()[1], (Action::Toggle, "Hide island"));
        state.hidden = true;
        assert_eq!(state.items()[1], (Action::Toggle, "Show island"));
        assert_eq!(state.items()[2].0, Action::Pause);
        state.hidden = false;
        state.paused = true;
        assert_eq!(state.items()[1], (Action::Toggle, "Show island"));
        assert_eq!(state.items()[2], (Action::Resume, "Resume"));
    }

    #[test]
    fn arabic_preserves_menu_commands() {
        let mut state = State {
            arabic: true,
            ..State::default()
        };
        assert_eq!(state.items()[0], (Action::Dashboard, "فتح لوحة التحكم"));
        assert_eq!(state.items()[1], (Action::Toggle, "إخفاء الجزيرة"));
        assert_eq!(state.items()[2].0, Action::Pause);
        assert_eq!(state.items()[3], (Action::Quit, "خروج"));
        state.paused = true;
        assert_eq!(state.items()[1], (Action::Toggle, "إظهار الجزيرة"));
        assert_eq!(state.items()[2], (Action::Resume, "استئناف"));
    }
}
