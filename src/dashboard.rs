use crate::{Dashboard, Island, settings::Settings};
use slint::{ComponentHandle, Timer, TimerMode, winit_030::WinitWindowAccessor};
use std::{
    io::{self, BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

// Keep the dashboard's rendering context and textures out of the resident process.
#[derive(Default)]
pub struct Panel(Option<Child>);

impl Panel {
    pub fn open(&mut self, island: &Island, settings: &Settings) -> io::Result<()> {
        if let Some(process) = self.0.as_mut()
            && process.try_wait()?.is_none()
        {
            return writeln!(process.stdin.as_mut().unwrap(), "focus");
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--dashboard")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().unwrap();
        let input = child.stdin.as_mut().unwrap();
        serde_json::to_writer(&mut *input, settings)?;
        writeln!(input)?;
        let weak = island.as_weak();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(settings) = serde_json::from_str::<Settings>(&line)
                    && weak
                        .upgrade_in_event_loop(move |ui| crate::apply(&ui, settings))
                        .is_err()
                {
                    break;
                }
            }
        });
        self.0 = Some(child);
        Ok(())
    }
}

fn populate(ui: &Dashboard, value: &Settings) {
    ui.set_behavior(value.behavior.into());
    ui.set_appearance((&value.appearance).into());
    ui.set_arabic(value.arabic);
    ui.set_size_pct(value.size);
    ui.set_transparency(value.transparency);
    ui.set_position_index(value.position);
    ui.set_gap(value.gap);
    ui.set_notch(value.notch);
    ui.set_monitor_number(value.monitor as i32 + 1);
    ui.set_accent(value.color());
    ui.set_assistant(value.assistant);
    ui.set_motion(value.motion);
    ui.set_hex(format!("#{:06X}", value.accent).into());
    ui.set_valid(true);
}

fn publish(ui: &Dashboard) {
    let settings = Settings {
        appearance: ui.get_appearance().into(),
        behavior: ui.get_behavior().into(),
        arabic: ui.get_arabic(),
        assistant: ui.get_assistant(),
        motion: ui.get_motion(),
        position: ui.get_position_index(),
        size: ui.get_size_pct(),
        transparency: ui.get_transparency(),
        gap: ui.get_gap(),
        notch: ui.get_notch(),
        monitor: (ui.get_monitor_number() - 1).max(0) as usize,
        accent: ui.get_accent().as_argb_encoded() & 0xffffff,
    };
    // The dashboard owns edits. Acknowledge them only after the atomic write succeeds.
    let result = settings.save();
    ui.set_saved(result.is_ok());
    ui.set_save_error(result.is_err());
    if let Err(error) = result {
        eprintln!("Saving settings: {error}");
    }
    let mut out = io::stdout().lock();
    if writeln!(out, "{}", serde_json::to_string(&settings).unwrap()).is_err() {
        let _ = slint::quit_event_loop();
    }
}

fn refresh_monitor(ui: &Dashboard) {
    ui.window().with_winit_window(|window| {
        let displays: Vec<_> = window.available_monitors().collect();
        ui.set_monitor_count(displays.len() as i32);
        let requested = (ui.get_monitor_number() - 1).max(0) as usize;
        if displays.is_empty() {
            ui.set_resolution("".into());
            return;
        }
        if requested >= displays.len() {
            let primary = window.primary_monitor();
            let index = displays
                .iter()
                .position(|display| Some(display) == primary.as_ref())
                .unwrap_or(0);
            ui.set_monitor_number(index as i32 + 1);
        }
        let size = displays[(ui.get_monitor_number() - 1) as usize].size();
        ui.set_resolution(format!("{} × {}", size.width, size.height).into());
    });
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut first_line = String::new();
    io::stdin().read_line(&mut first_line)?;
    let current = serde_json::from_str(&first_line)?;
    let ui = Dashboard::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    populate(&ui, &current);

    let weak = ui.as_weak();
    ui.on_updated(move || publish(&weak.unwrap()));
    let weak = ui.as_weak();
    ui.on_restore(move || {
        let ui = weak.unwrap();
        populate(&ui, &Settings::default());
        refresh_monitor(&ui);
        publish(&ui);
    });
    let weak = ui.as_weak();
    ui.on_choose_color(move |color| {
        let ui = weak.unwrap();
        ui.set_accent(color);
        ui.set_hex(format!("#{:06X}", color.as_argb_encoded() & 0xffffff).into());
        ui.set_valid(true);
        publish(&ui);
    });
    let weak = ui.as_weak();
    ui.on_edit_color(move |text| {
        let ui = weak.unwrap();
        let text = text.trim();
        let hex = text.strip_prefix('#').unwrap_or(text);
        let color = u32::from_str_radix(hex, 16)
            .ok()
            .filter(|_| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        ui.set_valid(color.is_some());
        if let Some(color) = color {
            ui.set_accent(slint::Color::from_argb_encoded(0xff000000 | color));
            publish(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_next_monitor(move || {
        let ui = weak.unwrap();
        ui.set_monitor_number(ui.get_monitor_number() % ui.get_monitor_count().max(1) + 1);
        refresh_monitor(&ui);
        publish(&ui);
    });
    ui.on_finish(|| {
        let _ = slint::quit_event_loop();
    });
    let time = Timer::default();
    let weak = ui.as_weak();
    let refresh = move || {
        let ui = weak.unwrap();
        ui.set_clock(crate::clock());
        refresh_monitor(&ui);
    };
    ui.set_clock(crate::clock());
    let weak = ui.as_weak();
    slint::spawn_local(async move {
        if let Some(ui) = weak.upgrade()
            && ui.window().winit_window().await.is_ok()
        {
            refresh_monitor(&ui);
        }
    })?;
    ui.show()?;
    time.start(TimerMode::Repeated, Duration::from_secs(3), refresh);

    let weak = ui.as_weak();
    thread::spawn(move || {
        for _ in io::stdin().lock().lines().map_while(Result::ok) {
            if weak
                .upgrade_in_event_loop(|ui| {
                    ui.window().set_minimized(false);
                    ui.window().with_winit_window(|w| w.focus_window());
                })
                .is_err()
            {
                return;
            }
        }
        // The island owns stdin. EOF means it has exited.
        let _ = slint::quit_event_loop();
    });
    slint::run_event_loop()?;
    Ok(())
}
