//! Local island notices. Sound is opt-in and independent of the number of displays.

use crate::NotificationOptions;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    pub sound: bool,
    pub timer_completed: bool,
    pub items_received: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: false,
            timer_completed: true,
            items_received: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Timer,
    Drop,
    Test,
}

impl Notifications {
    /// A manual preview respects the master switch even when both categories are off.
    pub fn allows(&self, event: Event) -> bool {
        self.enabled
            && match event {
                Event::Timer => self.timer_completed,
                Event::Drop => self.items_received,
                Event::Test => true,
            }
    }

    fn should_play_sound(&self, event: Event) -> bool {
        cfg!(windows) && self.sound && self.allows(event)
    }

    /// Call once per delivered event, outside the loop over island windows.
    pub fn play_sound(&self, event: Event) {
        if self.should_play_sound(event) {
            system_chime();
        }
    }
}

#[cfg(all(windows, not(test)))]
fn system_chime() {
    use windows_sys::Win32::{
        System::Diagnostics::Debug::MessageBeep, UI::WindowsAndMessaging::MB_OK,
    };

    // SAFETY: MB_OK requests the default system sound and takes no pointers.
    // Windows queues it asynchronously. A failed request leaves the notice silent.
    unsafe {
        MessageBeep(MB_OK);
    }
}

#[cfg(any(not(windows), test))]
fn system_chime() {}

impl From<&Notifications> for NotificationOptions {
    fn from(value: &Notifications) -> Self {
        Self {
            enabled: value.enabled,
            sound: value.sound,
            timer_completed: value.timer_completed,
            items_received: value.items_received,
            sound_available: cfg!(windows),
        }
    }
}

impl From<NotificationOptions> for Notifications {
    fn from(value: NotificationOptions) -> Self {
        Self {
            enabled: value.enabled,
            sound: value.sound,
            timer_completed: value.timer_completed,
            items_received: value.items_received,
        }
    }
}

pub fn notify(ui: &crate::Island, event: Event) {
    use slint::ComponentHandle;
    let prefs = Notifications::from(ui.get_notifications());
    if ui.get_suspended() || !prefs.allows(event) {
        return;
    }
    let ar = ui.get_arabic();
    let label = match event {
        Event::Drop if ar => "تم الاستلام",
        Event::Drop => "Received",
        Event::Timer if ar => "انتهى الوقت",
        Event::Timer => "Time’s up",
        Event::Test if ar => "إشعار تجريبي",
        Event::Test => "Test notice",
    };
    let generation = ui.get_notice_id().wrapping_add(1);
    ui.set_notice_id(generation);
    ui.set_notice(label.into());
    prefs.play_sound(event);
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(3), move || {
        if let Some(ui) = weak.upgrade()
            && ui.get_notice_id() == generation
        {
            ui.set_notice("".into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_preferences_default_to_visual_notices_only() {
        let prefs: Notifications = serde_json::from_str("{}").unwrap();
        assert!(prefs.allows(Event::Timer));
        assert!(prefs.allows(Event::Drop));
        assert!(!prefs.sound);
        assert!(!prefs.should_play_sound(Event::Test));

        let partial: Notifications = serde_json::from_str(r#"{"timer_completed":false}"#).unwrap();
        assert!(!partial.allows(Event::Timer));
        assert!(partial.allows(Event::Drop));
        assert!(!partial.sound);
    }

    #[test]
    fn master_switch_and_categories_gate_both_channels() {
        let mut prefs = Notifications {
            sound: true,
            ..Default::default()
        };
        for (timer, items) in [(true, false), (false, true), (false, false), (true, true)] {
            prefs.timer_completed = timer;
            prefs.items_received = items;
            for (event, allowed) in [
                (Event::Timer, timer),
                (Event::Drop, items),
                (Event::Test, true),
            ] {
                prefs.enabled = true;
                assert_eq!(prefs.allows(event), allowed);
                assert_eq!(prefs.should_play_sound(event), cfg!(windows) && allowed);
                prefs.enabled = false;
                assert!(!prefs.allows(event));
                assert!(!prefs.should_play_sound(event));
            }
        }
    }

    #[test]
    fn disabled_preferences_survive_ui_and_json_round_trip() {
        let prefs = Notifications {
            enabled: false,
            sound: true,
            timer_completed: false,
            items_received: true,
        };
        let view = NotificationOptions::from(&prefs);
        assert_eq!(view.sound_available, cfg!(windows));
        assert!(!view.timer_completed && view.items_received);
        let saved = serde_json::to_value(Notifications::from(view)).unwrap();
        assert!(saved.get("sound_available").is_none());
        assert_eq!(
            serde_json::from_value::<Notifications>(saved).unwrap(),
            prefs
        );
    }
}
