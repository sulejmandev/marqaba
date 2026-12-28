#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

slint::slint! {
    #[edition = "1.19"]
    export { IslandLayoutView } from "ui/island-layout.slint";
    export { Material, SurfaceStyle } from "ui/surface.slint";
    export { ActivityView } from "ui/activity.slint";
    export { Assistant } from "ui/companion.slint";
    export { Island } from "ui/island.slint";
    export { BehaviorOptions } from "ui/behavior-options.slint";
    export { VisibilityOptions } from "ui/visibility.slint";
    export { HotkeyOptions } from "ui/hotkeys.slint";
    export { NotificationOptions } from "ui/notifications.slint";
    export { ThemeEntry, ThemeList } from "ui/themes.slint";
    export { SearchResult } from "ui/search.slint";
    export { TaskItem } from "ui/tasks.slint";
    export { DevItem } from "ui/developer.slint";
    export { WidgetOptions } from "ui/widgets.slint";
    export { SourceRow } from "ui/capsule-settings.slint";
    export { Dashboard } from "ui/dashboard.slint";
}
mod activity;
mod agenda;
mod appearance;
mod audio;
mod backup;
mod behavior;
mod capsule;
mod context;
mod dashboard;
mod desktop;
mod developer;
mod displays;
mod drop_input;
mod feed;
mod hotkeys;
mod instance;
mod island_layout;
mod media;
mod notifications;
mod overview;
mod performance;
mod placement;
mod power;
mod search;
mod settings;
mod signals;
mod sources;
mod startup;
mod tasks;
mod themes;
mod tray;
mod visibility;
mod widgets;

use desktop::Command;
use settings::Settings;
use slint::{
    ComponentHandle, Timer, TimerMode,
    winit_030::{
        EventResult, WinitWindowAccessor,
        winit::{
            event::{ElementState, WindowEvent},
            keyboard::{Key, NamedKey},
        },
    },
};
#[cfg(windows)]
use std::cell::RefCell;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

fn clock() -> slint::SharedString {
    chrono::Local::now().format("%H:%M").to_string().into()
}

fn configure(ui: &Island, settings: &Settings) {
    ui.set_notifications((&settings.notifications).into());
    if !settings.notifications.enabled {
        ui.set_notice("".into());
    }
    ui.set_widgets((&settings.widgets).into());
    ui.set_more_tools(slint::VecModel::from_slice(
        &settings.widgets.more_tools(&settings.island_layout),
    ));
    let mut appearance = SurfaceStyle::from(&settings.appearance);
    appearance.blur = settings.performance.effective_blur(appearance.blur);
    ui.set_appearance(appearance);
    ui.set_frame_ms(settings.performance.frame_ms());
    ui.set_capsule_music(settings.sources.allows("music"));
    ui.set_u(settings.size as f32 / 100.0);
    ui.set_menu_unit(settings.menu_size as f32 / 100.0);
    ui.set_alpha(1.0 - settings.transparency as f32 / 100.0);
    ui.set_arabic(settings.arabic);
    agenda::refresh(ui);
    if ui.get_power_visible() {
        ui.invoke_refresh_power();
    }
    ui.set_accent(settings.color());
    ui.set_assistant(settings.assistant);
    ui.set_motion(settings.performance.effective_motion(settings.motion));
    ui.set_gap(settings.gap);
    ui.set_notch(settings.notch);
    ui.set_position_index(settings.position);
    ui.set_monitor(settings.monitor as i32);
    ui.set_animation_ms(settings.behavior.animation_ms);
    ui.set_pinned(settings.behavior.pinned);
    ui.invoke_configure_behavior(settings.behavior.into());
}

fn apply(ui: &Island, settings: &Settings) {
    configure(ui, settings);
    placement::refresh_outline(ui);
    ui.window()
        .with_winit_window(|window| appearance::apply_backdrop(window, ui.get_appearance().blur));
}

fn animate(ui: &Island, animation: &Rc<Timer>, opening: bool) {
    ui.set_expanded(opening);
    let duration = ui.get_animation_ms() as f32 / 1000.0;
    let start = ui.get_progress();
    let end = if opening { 1.0 } else { 0.0 };
    if duration == 0.0 {
        animation.stop();
        ui.set_progress(end);
        placement::place(ui);
        return;
    }
    let epoch = Instant::now();
    let weak = ui.as_weak();
    let active = Rc::downgrade(animation);
    animation.start(
        TimerMode::Repeated,
        Duration::from_millis(ui.get_frame_ms() as u64),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let t = (epoch.elapsed().as_secs_f32() / duration).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            ui.set_progress(start + (end - start) * eased);
            placement::place(&ui);
            if t >= 1.0
                && let Some(timer) = active.upgrade()
            {
                timer.stop();
            }
        },
    );
}

struct Host {
    deck: Rc<std::cell::RefCell<capsule::Deck>>,
    display_id: String,
    hidden: bool,
    #[cfg(windows)]
    _drop_registration: Rc<RefCell<Option<drop_input::Registration>>>,
    ui: Island,
}

impl Host {
    fn new(
        settings: &Settings,
        commands: async_channel::Sender<Command>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let ui = Island::new()?;
        audio::bind(&ui);
        developer::bind(&ui);
        context::bind(&ui);
        power::bind(&ui);
        #[cfg(windows)]
        {
            ui.set_camera_supported(true);
            let weak = ui.as_weak();
            ui.on_open_camera(move || {
                use std::ptr::{null, null_mut};
                use windows_sys::Win32::UI::{
                    Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL,
                };
                // Only an explicit confirmation opens the fixed system URI. No capture in Marqaba.
                let result = unsafe {
                    ShellExecuteW(
                        null_mut(),
                        windows_sys::w!("open"),
                        windows_sys::w!("microsoft.windows.camera:"),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    )
                };
                if let Some(ui) = weak.upgrade() {
                    ui.set_camera_error(result as isize <= 32);
                }
            });
        }
        media::bind(&ui);

        let controller = behavior::Controller::new(&ui, settings.behavior, |ui, action| {
            if !ui.get_hovering_file() && ui.get_expanded() != (action == behavior::Action::Expand)
            {
                ui.invoke_toggle();
            }
        });
        let options = controller.clone();
        let current = Rc::new(std::cell::Cell::new(settings.behavior));
        let prefs = current.clone();
        ui.on_configure_behavior(move |value| {
            prefs.set(value.into());
            options.configure(prefs.get());
        });
        let pin = controller.clone();
        ui.on_pin(move |pinned| {
            let mut behavior = current.get();
            behavior.pinned = pinned;
            pin.configure(behavior);
        });
        configure(&ui, settings);
        ui.set_clock(clock());
        agenda::bind(&ui);
        tasks::bind(&ui);
        let tasks_tx = commands.clone();
        ui.on_tasks_changed(move || {
            let _ = tasks_tx.try_send(Command::TasksChanged);
        });
        let changes = commands.clone();
        ui.on_agenda_changed(move || {
            let _ = changes.try_send(Command::AgendaChanged);
        });
        let animation = Rc::new(Timer::default());
        let weak = ui.as_weak();

        let behavior = controller.clone();
        ui.on_animate(move |opening| {
            behavior.expanded(opening);
            animate(&weak.unwrap(), &animation, opening);
        });
        let feed = feed::Feed::bind(&ui);
        let weak = ui.as_weak();
        let toggle_feed = feed.clone();
        ui.on_toggle(move || toggle_feed.toggle(&weak.unwrap()));

        let capsule = commands.clone();
        ui.on_edit_capsule(move || {
            let _ = capsule.try_send(Command::EditCapsule);
        });
        let assistant = commands.clone();
        let weak = ui.as_weak();
        ui.on_assistant_settings(move || {
            let _ = assistant.try_send(Command::AssistantSettings);
            if let Some(ui) = weak.upgrade()
                && ui.get_expanded()
            {
                ui.invoke_toggle();
            }
        });
        let on_ready = commands.clone();
        let weak = ui.as_weak();
        ui.on_settings(move || {
            let ui = weak.unwrap();
            let _ = commands.try_send(Command::Dashboard);
            if ui.get_expanded() {
                ui.invoke_toggle();
            }
        });
        ui.window().on_close_requested(|| {
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
        ui.on_exit_app(|| {
            let _ = slint::quit_event_loop();
        });

        let weak = ui.as_weak();
        let drop_target = ui.as_weak();
        let on_drop = move |event| {
            if let Some(ui) = drop_target.upgrade() {
                feed.receive(&ui, event);
            }
        };
        #[cfg(not(windows))]
        let drops = drop_input::FileDrops::new(on_drop);
        ui.window().on_winit_window_event(move |_, event| {
            #[cfg(not(windows))]
            drops.handle(event);
            let Some(ui) = weak.upgrade() else {
                return EventResult::Propagate;
            };
            match event {
                WindowEvent::Focused(focused) => controller.focus(*focused),
                WindowEvent::CursorEntered { .. } => controller.hover(true),
                WindowEvent::CursorLeft { .. } => controller.hover(false),
                WindowEvent::ScaleFactorChanged { .. } => {
                    let weak = ui.as_weak();
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            placement::place(&ui);
                        }
                    });
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed && !event.repeat =>
                {
                    match &event.logical_key {
                        Key::Named(NamedKey::Escape) if ui.get_expanded() => ui.invoke_toggle(),
                        _ if ui.get_expanded() && matches!(ui.get_page(), 0 | 3 | 7 | 9) => {
                            return EventResult::Propagate;
                        }
                        Key::Named(NamedKey::Enter | NamedKey::Space) => ui.invoke_toggle(),
                        Key::Character(c) if c == "," => ui.invoke_settings(),
                        _ => return EventResult::Propagate,
                    }
                    return EventResult::PreventDefault;
                }
                _ => {}
            }
            EventResult::Propagate
        });
        let weak = ui.as_weak();
        #[cfg(windows)]
        let registration = Rc::new(RefCell::new(None::<drop_input::Registration>));
        #[cfg(windows)]
        let active_drop = registration.clone();
        slint::spawn_local(async move {
            if let Some(ui) = weak.upgrade()
                && let Ok(_window) = ui.window().winit_window().await
            {
                #[cfg(windows)]
                {
                    placement::install_borderless_frame(&_window);
                    match drop_input::install(&_window, on_drop) {
                        Ok(handle) => *active_drop.borrow_mut() = Some(handle),
                        Err(error) => ui.set_filename(error.to_string().into()),
                    }
                }
                appearance::apply_backdrop(&_window, ui.get_appearance().blur);
                placement::place(&ui);
                let _ = on_ready.try_send(Command::Ready);
            }
        })?;
        ui.show()?;

        Ok(Self {
            deck: capsule::Deck::bind(&ui, &settings.sources),
            display_id: String::new(),
            hidden: false,
            #[cfg(windows)]
            _drop_registration: registration,
            ui,
        })
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let panel = std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--dashboard"));
    let renderer = std::env::var("MARQABA_RENDERER").unwrap_or_else(|_| "software".into());
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer)
        .with_winit_window_attributes_hook(move |attrs| {
            if panel {
                return attrs.with_theme(Some(slint::winit_030::winit::window::Theme::Dark));
            }
            #[cfg(windows)]
            let attrs = {
                use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
                attrs
                    .with_drag_and_drop(false)
                    .with_skip_taskbar(true)
                    .with_undecorated_shadow(false)
            };
            attrs
                .with_decorations(false)
                .with_resizable(false)
                .with_active(false)
        })
        .select()?;
    if panel {
        dashboard::run()
    } else {
        desktop::run()
    }
}
