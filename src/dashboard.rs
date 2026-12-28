use crate::{Dashboard, desktop, displays, settings::Settings};
use slint::{ComponentHandle, Timer, TimerMode, winit_030::WinitWindowAccessor};
use std::{
    cell::RefCell,
    io::{self, BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    rc::Rc,
    thread,
    time::Duration,
};

// Keep the dashboard's rendering context and textures out of the resident process.
#[derive(Default)]
pub struct Panel(Option<Child>);

impl Panel {
    pub fn notify(&mut self, line: &str) {
        if let Some(child) = self.0.as_mut()
            && let Some(input) = child.stdin.as_mut()
        {
            let _ = writeln!(input, "{line}");
        }
    }

    pub fn pid(&mut self) -> Option<u32> {
        let process = self.0.as_mut()?;
        process.try_wait().ok()?.is_none().then(|| process.id())
    }
    pub fn open(
        &mut self,
        tx: async_channel::Sender<desktop::Command>,
        settings: &Settings,
    ) -> io::Result<()> {
        if let Some(process) = self.0.as_mut()
            && process.try_wait()?.is_none()
        {
            return writeln!(process.stdin.as_mut().unwrap(), "focus");
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--dashboard")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().unwrap();
        let input = child.stdin.as_mut().unwrap();
        serde_json::to_writer(&mut *input, settings)?;
        writeln!(input)?;
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if line == "test-notification" {
                    let _ = tx.send_blocking(desktop::Command::TestNotification);
                    continue;
                }
                if let Some(minutes) = line
                    .strip_prefix("pause ")
                    .and_then(|s| s.parse::<i32>().ok())
                {
                    if tx.send_blocking(desktop::Command::Pause(minutes)).is_err() {
                        break;
                    }
                    continue;
                }
                if let Ok(settings) = serde_json::from_str::<Settings>(&line)
                    && tx
                        .send_blocking(desktop::Command::Configure(Box::new(settings)))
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
    ui.set_notifications((&value.notifications).into());
    ui.set_themes((&value.themes).into());
    ui.set_performance(value.performance.index());
    ui.set_widgets((&value.widgets).into());
    ui.set_island_layout((&value.island_layout).into());
    ui.set_hotkeys((&value.hotkeys).into());
    ui.set_visibility((&value.visibility).into());
    ui.set_display_mode(value.displays.mode.index());
    ui.set_behavior(value.behavior.into());
    ui.set_appearance((&value.appearance).into());
    ui.set_arabic(value.arabic);
    value.sources.populate(ui);
    ui.set_source_error(Default::default());
    ui.set_size_pct(value.size);
    ui.set_menu_size(value.menu_size);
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

#[derive(Default)]
struct Editor {
    saved: Settings,
    displayed_id: Option<String>,
}

impl Editor {
    fn refresh(&mut self, ui: &Dashboard, cycle: bool) {
        let screens = displays::inventory(ui.window());
        ui.set_monitor_count(screens.len() as i32);
        if screens.is_empty() {
            return;
        }
        let config = &mut self.saved;
        config.displays.remember_legacy(&screens, config.monitor);
        let Some(mut display) = config.displays.selected(&screens, config.monitor) else {
            return;
        };
        let fallback = config
            .displays
            .preferred
            .as_ref()
            .is_some_and(|id| *id != display.id);
        if cycle {
            if !fallback {
                display = &screens[(display.index + 1) % screens.len()];
            }
            config.displays.preferred = Some(display.id.clone());
            config.monitor = display.index;
        }
        ui.set_fallback(fallback && !cycle);
        ui.set_monitor_number(display.index as i32 + 1);
        ui.set_resolution(format!("{} × {}", display.width, display.height).into());
        if self.displayed_id.as_ref() != Some(&display.id) {
            let layout = displays::layout(config, &display.id);
            ui.set_size_pct(layout.size);
            ui.set_gap(layout.gap);
            ui.set_position_index(layout.position);
            ui.set_notch(layout.notch);
            ui.set_transparency(layout.transparency);
            self.displayed_id = Some(display.id.clone());
        }
    }

    fn publish(&mut self, ui: &Dashboard) {
        let layout = displays::Layout {
            position: ui.get_position_index(),
            size: ui.get_size_pct(),
            transparency: ui.get_transparency(),
            gap: ui.get_gap(),
            notch: ui.get_notch(),
        };
        let settings = &mut self.saved;
        if let Some(id) = &self.displayed_id {
            if displays::layout(settings, id) != layout {
                settings.displays.profiles.insert(id.clone(), layout);
            }
        } else {
            layout.apply(settings);
        }
        settings.menu_size = ui.get_menu_size();
        settings.displays.mode = ui.get_display_mode().into();
        settings.notifications = ui.get_notifications().into();
        settings.themes = ui.get_themes().into();
        settings.performance = ui.get_performance().into();
        settings.widgets = ui.get_widgets().into();
        settings.island_layout = ui.get_island_layout().into();
        settings.hotkeys = ui.get_hotkeys().into();
        settings.visibility = ui.get_visibility().into();
        settings.appearance = ui.get_appearance().into();
        settings.behavior = ui.get_behavior().into();
        settings.sources = crate::sources::Sources::from_ui(ui);
        if settings.arabic != ui.get_arabic() {
            settings.sources.populate(ui);
        }
        settings.arabic = ui.get_arabic();
        settings.assistant = ui.get_assistant();
        settings.motion = ui.get_motion();
        settings.accent = ui.get_accent().as_argb_encoded() & 0xffffff;
        // The dashboard owns edits. Acknowledge them only after the atomic write succeeds.
        let result = settings.save();
        ui.set_saved(result.is_ok());
        ui.set_save_error(result.is_err());
        if let Err(error) = result {
            eprintln!("Saving settings: {error}");
        }
        send_settings(settings);
    }
}

// A restored file must be validated and saved before either window sees its contents.
fn send_settings(settings: &Settings) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{}", serde_json::to_string(settings).unwrap()).is_err() {
        let _ = slint::quit_event_loop();
    }
}
fn backup_status(ui: &Dashboard, result: io::Result<()>, import: bool) {
    use io::ErrorKind;
    let (en, ar) = match result.as_ref().err().map(io::Error::kind) {
        None if import => ("Preferences restored.", "تمت استعادة التفضيلات."),
        None => ("Backup exported.", "تم تصدير النسخة."),
        Some(ErrorKind::AlreadyExists) => (
            "File already exists. Choose a new name.",
            "الملف موجود. اختر اسمًا آخر.",
        ),
        Some(ErrorKind::InvalidInput) => (
            "Enter an absolute path ending in .json.",
            "أدخل مسارًا كاملاً ينتهي بـ .json",
        ),
        Some(ErrorKind::InvalidData) => (
            "Invalid or unsupported backup.",
            "نسخة غير صالحة أو غير مدعومة.",
        ),
        Some(ErrorKind::NotFound) => (
            "File or folder not found.",
            "تعذّر العثور على الملف أو المجلد.",
        ),
        _ => (
            "Unable to read or write this file.",
            "تعذّرت قراءة الملف أو كتابته.",
        ),
    };
    ui.set_backup_failed(result.is_err());
    ui.set_backup_status(if ui.get_arabic() { ar } else { en }.into());
}

fn bind_backup(ui: &Dashboard, editor: Rc<RefCell<Editor>>) {
    ui.set_backup_path(
        crate::backup::default_path()
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    let current = editor.clone();
    let weak = ui.as_weak();
    ui.on_export_file(move || {
        let ui = weak.unwrap();
        let result = crate::backup::export(
            std::path::Path::new(ui.get_backup_path().as_str()),
            &current.borrow().saved,
        );
        backup_status(&ui, result, false);
    });
    let weak = ui.as_weak();
    ui.on_import_file(move || {
        let ui = weak.unwrap();
        let result = crate::backup::read(std::path::Path::new(ui.get_backup_path().as_str()))
            .and_then(|settings| {
                settings.save()?;
                populate(&ui, &settings);
                let mut editor = editor.borrow_mut();
                *editor = Editor {
                    saved: settings,
                    displayed_id: None,
                };
                editor.refresh(&ui, false);
                send_settings(&editor.saved);
                ui.set_saved(true);
                ui.set_save_error(false);
                Ok(())
            });
        backup_status(&ui, result, true);
    });
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut first_line = String::new();
    io::stdin().read_line(&mut first_line)?;
    let current = serde_json::from_str(&first_line)?;
    let ui = Dashboard::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    populate(&ui, &current);
    crate::hotkeys::bind(&ui);
    crate::sources::bind(&ui);
    crate::search::bind(&ui);
    crate::themes::bind(&ui);
    let parent_pid = std::env::args()
        .nth(2)
        .and_then(|id| id.parse().ok())
        .unwrap_or_default();
    crate::overview::bind(&ui, parent_pid);
    let startup = crate::startup::enabled();
    ui.set_startup_available(startup.is_ok());
    ui.set_startup(startup.unwrap_or(false));
    let weak = ui.as_weak();
    ui.on_change_startup(move |enabled| {
        let ui = weak.unwrap();
        let result = crate::startup::set(enabled);
        let actual = crate::startup::enabled();
        ui.set_startup_failed(result.is_err() || !matches!(&actual, Ok(v) if *v == enabled));
        ui.set_startup_available(actual.is_ok());
        ui.set_startup(actual.unwrap_or(!enabled));
    });

    let editor = Rc::new(RefCell::new(Editor {
        saved: current,
        displayed_id: None,
    }));
    bind_backup(&ui, editor.clone());
    let edits = editor.clone();
    let weak = ui.as_weak();
    ui.on_updated(move || edits.borrow_mut().publish(&weak.unwrap()));
    let reset = editor.clone();
    let weak = ui.as_weak();
    ui.on_restore(move || {
        let ui = weak.unwrap();
        // Restoring visual preferences must not delete named themes.
        let sources = reset.borrow().saved.sources.clone();
        let themes = reset.borrow().saved.themes.clone();
        *reset.borrow_mut() = Editor::default();
        reset.borrow_mut().saved.themes = themes;
        reset.borrow_mut().saved.sources = sources;
        populate(&ui, &reset.borrow().saved);
        reset.borrow_mut().refresh(&ui, false);
        ui.invoke_updated();
    });
    let weak = ui.as_weak();
    ui.on_choose_color(move |color| {
        let ui = weak.unwrap();
        ui.set_accent(color);
        ui.set_hex(format!("#{:06X}", color.as_argb_encoded() & 0xffffff).into());
        ui.set_valid(true);
        ui.invoke_updated();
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
            ui.invoke_updated();
        }
    });
    let weak = ui.as_weak();
    let next = editor.clone();
    ui.on_next_monitor(move || {
        let ui = weak.unwrap();
        next.borrow_mut().refresh(&ui, true);
        ui.invoke_updated();
    });
    ui.on_test_notification(|| {
        let _ = writeln!(io::stdout().lock(), "test-notification");
    });
    ui.on_pause(|minutes| {
        let _ = writeln!(io::stdout().lock(), "pause {minutes}");
    });
    ui.on_finish(|| {
        let _ = slint::quit_event_loop();
    });
    let time = Timer::default();
    let weak = ui.as_weak();
    let monitor = editor.clone();
    let refresh = move || {
        let ui = weak.unwrap();
        ui.set_clock(crate::clock());
        monitor.borrow_mut().refresh(&ui, false);
    };
    ui.set_clock(crate::clock());
    let weak = ui.as_weak();
    slint::spawn_local(async move {
        if let Some(ui) = weak.upgrade()
            && ui.window().winit_window().await.is_ok()
        {
            editor.borrow_mut().refresh(&ui, false);
        }
    })?;
    ui.show()?;
    time.start(TimerMode::Repeated, Duration::from_secs(3), refresh);

    let weak = ui.as_weak();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if weak
                .upgrade_in_event_loop(move |ui| {
                    if line == "capsule" {
                        ui.invoke_show_capsule();
                        return;
                    }
                    if line == "assistant" {
                        ui.invoke_show_assistant();
                        return;
                    }
                    if let Some(error) = line.strip_prefix("shortcuts ") {
                        ui.set_hotkey_error(error.into());
                        return;
                    }
                    if let Some(status) = line.strip_prefix("paused ") {
                        ui.set_paused(status == "true");
                        return;
                    }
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
