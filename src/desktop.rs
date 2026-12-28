use crate::{Host, dashboard, displays, instance, settings::Settings};
use slint::{ComponentHandle, Timer, TimerMode, winit_030::WinitWindowAccessor};
use std::{cell::RefCell, rc::Rc, time::Instant};

pub enum Command {
    Ready,
    AgendaChanged,
    EditCapsule,
    Signals(Vec<crate::signals::Signal>),
    TasksChanged,
    TestNotification,
    Tray(crate::tray::Action),
    AssistantSettings,
    Shortcut(crate::hotkeys::Action),
    Pause(i32),
    Dashboard,
    Configure(Box<Settings>),
}

// Keep a single command receiver and settings process even when the active display changes.
struct Desktop {
    commands: async_channel::Sender<Command>,
    panel: dashboard::Panel,
    signals: Vec<crate::signals::Signal>,
    sample: std::sync::mpsc::SyncSender<()>,
    tray: Option<crate::tray::Tray>,
    settings: Settings,
    allow_migration: bool,
    screens: Vec<displays::Display>,
    last_inventory: Option<Instant>,
    mouse: Timer,
    hosts: Vec<Host>,
    visibility: crate::visibility::Controller,
    paused: bool,
    manually_hidden: bool,
    shortcuts: crate::hotkeys::Manager,
    shortcut_error: String,
}

impl Desktop {
    fn shortcut(&mut self, action: crate::hotkeys::Action) {
        use crate::hotkeys::Action;
        let index = displays::pointer()
            .and_then(|point| {
                let screen = self.screens.iter().find(|s| s.contains(point))?;
                self.hosts
                    .iter()
                    .position(|host| host.display_id == screen.id)
            })
            .unwrap_or(0);
        let host = &self.hosts[index];
        match action {
            Action::Dashboard => self.process(Command::Dashboard),
            Action::Visibility => {
                if self.visibility.paused() {
                    self.visibility.pause(0);
                    self.manually_hidden = false;
                } else {
                    self.manually_hidden = !self.manually_hidden;
                }
                self.update_visibility();
            }
            _ if host.hidden => {}
            Action::Toggle => host.ui.invoke_toggle(),
            Action::Cancel => {
                if host.ui.get_expanded() {
                    host.ui.invoke_toggle();
                }
            }
            Action::Next if !host.ui.get_expanded() => host.ui.invoke_cycle_capsule(1),
            Action::Previous if !host.ui.get_expanded() => host.ui.invoke_cycle_capsule(-1),
            Action::Next => host.ui.invoke_next_activity(),
            Action::Previous => host.ui.invoke_previous_activity(),
        }
    }

    fn process(&mut self, command: Command) {
        match command {
            Command::Shortcut(action) => self.shortcut(action),
            Command::TasksChanged => {
                if self.hosts.len() > 1 {
                    for host in &self.hosts {
                        crate::tasks::reload(&host.ui);
                    }
                }
            }
            Command::Signals(next) => {
                self.signals = next;
                self.refresh_capsules();
            }
            Command::AgendaChanged => {
                for host in &self.hosts {
                    crate::agenda::reload(&host.ui);
                }
            }
            Command::Tray(action) => {
                use crate::tray::Action;
                match action {
                    Action::Dashboard => self.process(Command::Dashboard),
                    Action::Toggle => self.shortcut(crate::hotkeys::Action::Visibility),
                    Action::Pause => self.process(Command::Pause(15)),
                    Action::Resume => self.process(Command::Pause(0)),
                    Action::Quit => {
                        let _ = slint::quit_event_loop();
                    }
                }
            }
            Command::TestNotification => {
                if let Some(host) = self.hosts.iter().find(|h| !h.hidden) {
                    crate::notifications::notify(&host.ui, crate::notifications::Event::Test);
                }
            }
            Command::Ready => self.refresh(false),
            Command::Pause(minutes) => {
                self.visibility.pause(minutes);
                self.manually_hidden = false;
                self.update_visibility();
            }
            Command::EditCapsule => {
                self.process(Command::Dashboard);
                self.panel.notify("capsule");
            }
            Command::AssistantSettings => {
                self.process(Command::Dashboard);
                self.panel.notify("assistant");
            }
            Command::Dashboard => {
                if let Err(error) = self.panel.open(self.commands.clone(), &self.settings) {
                    self.hosts[0].ui.set_filename(error.to_string().into());
                }
                self.panel.notify(&format!(
                    "paused {}",
                    self.visibility.paused() || self.manually_hidden
                ));
                self.panel
                    .notify(&format!("shortcuts {}", self.shortcut_error));
            }
            Command::Configure(next) => {
                if self.settings.hotkeys != next.hotkeys
                    || self.settings.arabic != next.arabic
                    || !self.shortcut_error.is_empty()
                {
                    self.shortcut_error = self.shortcuts.apply(&next.hotkeys, next.arabic);
                    self.panel
                        .notify(&format!("shortcuts {}", self.shortcut_error));
                }
                if self.settings.performance != next.performance {
                    self.mouse
                        .set_interval(next.performance.pointer_follow_interval());
                }
                self.settings = *next;
                self.refresh(true);
                self.refresh_capsules();
            }
        }
    }

    fn refresh(&mut self, force: bool) {
        self.last_inventory = Some(Instant::now());
        let screens = displays::inventory(self.hosts[0].ui.window());
        if screens.is_empty() {
            return;
        }
        let changed = screens != self.screens;
        if !changed && !force {
            return;
        }
        self.screens = screens;
        if cfg!(windows)
            && self.screens.len() > 1
            && self.settings.displays.mode == displays::DisplayMode::FollowMouse
        {
            if !self.mouse.running() {
                self.mouse.restart();
            }
        } else {
            self.mouse.stop();
        }
        if self
            .settings
            .displays
            .remember_legacy(&self.screens, self.settings.monitor)
            && self.allow_migration
            && let Err(e) = self.settings.save()
        {
            eprintln!("Display preference migration: {e}");
        }
        let targets = displays::plan(&self.settings, &self.screens, displays::pointer());
        self.layout(&targets);
    }

    fn layout(&mut self, targets: &[displays::Target]) {
        if targets.is_empty() {
            return;
        }
        // Reuse each window for its monitor even if the system reorders them.
        // A single window also keeps its activity queue when its destination changes.
        for (index, target) in targets.iter().enumerate() {
            let mut settings = self.settings.clone();
            target.apply(&mut settings);
            if let Some(found) = self.hosts.iter().position(|h| h.display_id == target.id) {
                self.hosts.swap(index, found);
            } else if self
                .hosts
                .get(index)
                .is_none_or(|h| targets.iter().any(|t| t.id == h.display_id))
            {
                match Host::new(&settings, self.commands.clone()) {
                    Ok(host) => self.hosts.insert(index, host),
                    Err(error) => {
                        eprintln!("Cannot create display island: {error}");
                        return;
                    }
                }
            }
            let host = &mut self.hosts[index];
            host.display_id.clone_from(&target.id);
            settings.motion &= !host.hidden;
            crate::apply(&host.ui, &settings);
        }
        for host in self.hosts.drain(targets.len()..) {
            let _ = host.ui.hide();
        }
    }

    fn follow_mouse(&mut self) {
        if self.settings.displays.mode != displays::DisplayMode::FollowMouse
            || self.screens.len() < 2
        {
            return;
        }
        let Some(point) = displays::pointer() else {
            return;
        };
        if self
            .screens
            .iter()
            .any(|screen| screen.id == self.hosts[0].display_id && screen.contains(point))
        {
            return;
        }
        let targets = displays::plan(&self.settings, &self.screens, Some(point));
        self.layout(&targets);
    }

    fn update_visibility(&mut self) {
        self.visibility.set_dashboard_pid(self.panel.pid());
        let state = self.visibility.poll(&self.settings.visibility);
        if state.resumed {
            self.refresh(true);
        }
        if let Some(tray) = &mut self.tray {
            tray.update(
                self.settings.arabic,
                self.manually_hidden,
                self.visibility.paused(),
            );
        }
        let paused = self.visibility.paused() || self.manually_hidden;
        if self.paused != paused {
            self.paused = paused;
            self.panel.notify(&format!("paused {}", self.paused));
        }
        for host in &mut self.hosts {
            let Some(screen) = self.screens.iter().find(|s| s.id == host.display_id) else {
                continue;
            };
            let hide = self.manually_hidden || state.hidden_at(screen.x, screen.y);
            if hide != host.hidden {
                if host
                    .ui
                    .window()
                    .with_winit_window(|window| window.set_visible(!hide))
                    .is_none()
                {
                    continue;
                }
                host.hidden = hide;
                host.ui.set_suspended(hide);
                host.ui.set_motion(
                    !hide
                        && self
                            .settings
                            .performance
                            .effective_motion(self.settings.motion),
                );
                if !hide {
                    crate::placement::refresh_outline(&host.ui);
                    host.ui.window().request_redraw();
                }
            }
        }
    }

    fn refresh_capsules(&self) {
        for host in &self.hosts {
            if !host.hidden && !host.ui.get_expanded() {
                host.deck
                    .borrow_mut()
                    .refresh(&host.ui, &self.signals, &self.settings.sources);
            }
        }
    }

    fn tick(&mut self) {
        // Device enumeration is much costlier than checking visibility and launch requests.
        if self
            .last_inventory
            .is_none_or(|last| last.elapsed() >= self.settings.performance.monitor_scan_interval())
        {
            self.refresh(false);
        }
        self.update_visibility();
        if self.settings.sources.allows("local")
            && self
                .hosts
                .iter()
                .any(|host| !host.hidden && !host.ui.get_expanded())
        {
            let _ = self.sample.try_send(());
        }
        let time = crate::clock();
        let context = if self.settings.widgets.adaptive
            && !self.paused
            && self.hosts.iter().any(|host| !host.hidden)
        {
            crate::context::foreground(&self.settings.visibility, self.panel.pid())
        } else {
            None
        };
        for host in &self.hosts {
            if let Some(page) = context
                && page != host.ui.get_foreground()
            {
                host.ui.set_foreground(page);
            }
            if time != host.ui.get_clock() {
                host.ui.set_clock(time.clone());
                crate::agenda::refresh(&host.ui);
            }
        }
        self.refresh_capsules();
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Some(instance) = instance::acquire()? else {
        return Ok(());
    };
    let loaded = Settings::load();
    // On a read or parse error, never write fallback values over the original file at startup.
    let allow_migration = loaded.is_ok();
    let settings = loaded.unwrap_or_else(|error| {
        eprintln!("Cannot read settings: {error}");
        Settings::default()
    });
    let (commands, events) = async_channel::unbounded();
    // Share one bounded reader across all displays. A slow filesystem cannot block UI input.
    let (sample, requests) = std::sync::mpsc::sync_channel(1);
    let sender = commands.clone();
    std::thread::Builder::new()
        .name("capsule-sources".into())
        .spawn(move || {
            let mut last = Vec::new();
            while requests.recv().is_ok() {
                let next = crate::signals::read();
                if next != last {
                    last.clone_from(&next);
                    if sender.try_send(Command::Signals(next)).is_err() {
                        break;
                    }
                }
            }
        })?;
    if settings.sources.allows("local") {
        let _ = sample.try_send(());
    }
    let first = Host::new(&settings, commands.clone())?;
    let sender = commands.clone();
    let mut shortcuts = crate::hotkeys::Manager::new(move |key| {
        let _ = sender.try_send(Command::Shortcut(key));
    });
    let shortcut_error = shortcuts.apply(&settings.hotkeys, settings.arabic);
    let performance = settings.performance;
    let app = Rc::new(RefCell::new(Desktop {
        tray: None,
        signals: Vec::new(),
        sample,
        commands,
        panel: dashboard::Panel::default(),
        settings,
        allow_migration,
        screens: Vec::new(),
        last_inventory: None,
        mouse: Timer::default(),
        hosts: vec![first],
        visibility: Default::default(),
        paused: false,
        manually_hidden: false,
        shortcuts,
        shortcut_error,
    }));
    let weak = Rc::downgrade(&app);
    slint::spawn_local(async move {
        // macOS needs the main event loop running before installing its status item.
        if let Some(app) = weak.upgrade() {
            let mut desktop = app.borrow_mut();
            let sender = desktop.commands.clone();
            let mut tray = crate::tray::Tray::new(move |action| {
                let _ = sender.try_send(Command::Tray(action));
            });
            if let Some(icon) = &mut tray {
                icon.update(desktop.settings.arabic, false, false);
            }
            desktop.tray = tray;
        }
        while let Ok(message) = events.recv().await {
            let Some(app) = weak.upgrade() else { break };
            app.borrow_mut().process(message);
        }
    })?;
    let desktop = Rc::downgrade(&app);
    app.borrow().mouse.start(
        TimerMode::Repeated,
        performance.pointer_follow_interval(),
        move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.borrow_mut().follow_mouse();
            }
        },
    );
    app.borrow().mouse.stop();
    let timer = Timer::default();
    timer.start(
        TimerMode::Repeated,
        performance.maintenance_tick(),
        move || {
            let mut desktop = app.borrow_mut();
            if instance.take_dashboard_request() {
                desktop.process(Command::Dashboard);
            }
            desktop.tick();
        },
    );
    slint::run_event_loop_until_quit()?;
    Ok(())
}
