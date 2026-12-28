//! Default output only. The island owns the visibility timer. There is no
//! playback, background polling or restoration of saved audio preferences.
use crate::Island;
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc, sync::mpsc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Request {
    volume: Option<i32>,
    toggle: bool,
}

impl Request {
    fn merge(mut self, next: Self) -> Self {
        // A refresh must never erase a drag's final position. Two queued
        // mute presses cancel without an intermediate blast of sound.
        self.volume = next.volume.or(self.volume);
        self.toggle ^= next.toggle;
        self
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Output {
    volume: i32,
    muted: bool,
}

pub fn bind(ui: &Island) {
    let weak = ui.as_weak();
    let worker = RefCell::new(None::<mpsc::Sender<Request>>);
    let submit = Rc::new(move |request: Request| {
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_audio_visible() || (request != Request::default() && !ui.get_audio_available()) {
            return;
        }
        let mut sender = worker.borrow_mut();
        if sender.is_none() {
            let (tx, rx) = mpsc::channel();
            let target = ui.as_weak();
            if std::thread::Builder::new()
                .name("island-audio".into())
                .spawn(move || run(target, rx))
                .is_err()
            {
                ui.set_audio_available(false);
                return;
            }
            *sender = Some(tx);
        }
        if sender.as_ref().is_some_and(|tx| tx.send(request).is_err()) {
            *sender = None;
            ui.set_audio_available(false);
        }
    });

    let refresh = submit.clone();
    ui.on_refresh_audio(move || refresh(Request::default()));
    let set = submit.clone();
    ui.on_set_volume(move |value| {
        set(Request {
            volume: Some(value.clamp(0, 100)),
            toggle: false,
        });
    });
    ui.on_toggle_mute(move || {
        submit(Request {
            volume: None,
            toggle: true,
        })
    });
}

fn run(ui: slint::Weak<Island>, rx: mpsc::Receiver<Request>) {
    while let Ok(first) = rx.recv() {
        let request = rx.try_iter().fold(first, Request::merge);
        let state = platform::apply(request);
        if ui
            .upgrade_in_event_loop(move |ui| {
                if !ui.get_audio_visible() {
                    return;
                }
                if let Some(output) = state {
                    ui.set_volume(output.volume);
                    ui.set_audio_muted(output.muted);
                    ui.set_audio_available(true);
                } else {
                    ui.set_audio_available(false);
                }
            })
            .is_err()
        {
            break;
        }
    }
}

#[cfg(any(windows, target_os = "linux", test))]
fn percent(scalar: f32) -> i32 {
    (scalar.clamp(0.0, 1.0) * 100.0).round() as i32
}

#[cfg(windows)]
mod platform {
    use super::{Output, Request, percent};
    use std::ptr::null;
    use windows::Win32::{
        Media::Audio::{
            Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole,
            eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
    };

    pub(super) fn apply(request: Request) -> Option<Output> {
        // SAFETY: This worker owns its COM apartment. update() drops every
        // interface before the matching CoUninitialize, including on error.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let output = update(request);
            CoUninitialize();
            output.ok()
        }
    }

    fn update(request: Request) -> windows::core::Result<Output> {
        // SAFETY: Called only on the initialized worker. Resolve the current
        // render endpoint every time so switching outputs needs no restart.
        // The optional event context GUID can be null for both setters.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            if let Some(volume) = request.volume {
                endpoint.SetMasterVolumeLevelScalar(volume as f32 / 100.0, null())?;
            }
            if request.toggle {
                endpoint.SetMute(!endpoint.GetMute()?.as_bool(), null())?;
            }
            Ok(Output {
                volume: percent(endpoint.GetMasterVolumeLevelScalar()?),
                muted: endpoint.GetMute()?.as_bool(),
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Output, Request, percent};
    use std::process::Command;

    const DEFAULT: &str = "@DEFAULT_AUDIO_SINK@";

    fn wpctl(args: &[&str]) -> Option<String> {
        let result = Command::new("/usr/bin/wpctl")
            .env("LC_ALL", "C")
            .args(args)
            .output()
            .ok()?;
        if !result.status.success() {
            return None;
        }
        String::from_utf8(result.stdout).ok()
    }

    pub(super) fn apply(request: Request) -> Option<Output> {
        if let Some(volume) = request.volume {
            wpctl(&["set-volume", DEFAULT, &format!("{volume}%")])?;
        }
        if request.toggle {
            wpctl(&["set-mute", DEFAULT, "toggle"])?;
        }
        let state = wpctl(&["get-volume", DEFAULT])?;
        let mut parts = state.strip_prefix("Volume: ")?.split_whitespace();
        Some(Output {
            volume: percent(parts.next()?.parse().ok()?),
            muted: parts.next() == Some("[MUTED]"),
        })
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{Output, Request};
    use std::process::Command;

    pub(super) fn apply(request: Request) -> Option<Output> {
        let mut script = Command::new("/usr/bin/osascript");
        if let Some(volume) = request.volume {
            script
                .arg("-e")
                .arg(format!("set volume output volume {volume}"));
        }
        if request.toggle {
            script.args([
                "-e",
                "set volume output muted (not (output muted of (get volume settings)))",
            ]);
        }
        let result = script
            .args([
                "-e",
                "set settingsRecord to get volume settings",
                "-e",
                "return {output volume of settingsRecord, output muted of settingsRecord}",
            ])
            .output()
            .ok()?;
        if !result.status.success() {
            return None;
        }
        let state = std::str::from_utf8(&result.stdout).ok()?.trim();
        let (volume, muted) = state.split_once(", ")?;
        Some(Output {
            volume: volume.parse().ok()?,
            muted: muted.parse().ok()?,
        })
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    pub(super) fn apply(_: super::Request) -> Option<super::Output> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_has_no_side_effects_and_does_not_overwrite_a_drag() {
        let read = Request::default();
        assert_eq!(
            read.merge(read),
            Request {
                volume: None,
                toggle: false
            }
        );
        let drag = |level| Request {
            volume: Some(level),
            toggle: false,
        };
        assert_eq!(drag(50).merge(drag(0)).merge(read), drag(0));
    }

    #[test]
    fn mute_is_independent_of_volume() {
        let press = Request {
            volume: None,
            toggle: true,
        };
        let drag = Request {
            volume: Some(40),
            toggle: false,
        };
        assert_eq!(
            press.merge(drag),
            Request {
                volume: Some(40),
                toggle: true
            }
        );
        assert_eq!(press.merge(drag).merge(press), drag);
    }

    #[test]
    fn scalar_rounds_and_stays_within_the_slider() {
        assert_eq!(percent(-0.1), 0);
        assert_eq!(percent(0.596), 60);
        assert_eq!(percent(1.4), 100);
    }
}
