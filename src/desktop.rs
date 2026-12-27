use crate::{Host, dashboard, displays, instance, settings::Settings};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, time::Duration};

pub enum Command {
    Ready,
    Dashboard,
    Configure(Box<Settings>),
}

// Keep a single command receiver and settings process even when the active display changes.
struct Desktop {
    commands: async_channel::Sender<Command>,
    panel: dashboard::Panel,
    settings: Settings,
    screens: Vec<displays::Display>,
    hosts: Vec<Host>,
}

impl Desktop {
    fn process(&mut self, command: Command) {
        match command {
            Command::Ready => self.refresh(false),
            Command::Dashboard => {
                if let Err(error) = self.panel.open(self.commands.clone(), &self.settings) {
                    self.hosts[0].ui.set_filename(error.to_string().into());
                }
            }
            Command::Configure(next) => {
                self.settings = *next;
                self.refresh(true);
            }
        }
    }

    fn refresh(&mut self, force: bool) {
        let screens = displays::inventory(self.hosts[0].ui.window());
        if screens.is_empty() {
            return;
        }
        let changed = screens != self.screens;
        if !changed && !force {
            return;
        }
        self.screens = screens;
        if self
            .settings
            .displays
            .remember_legacy(&self.screens, self.settings.monitor)
            && let Err(e) = self.settings.save()
        {
            eprintln!("Display preference migration: {e}");
        }
        let targets = displays::plan(&self.settings, &self.screens, None);
        self.layout(&targets);
    }

    fn layout(&mut self, targets: &[displays::Target]) {
        if let Some(target) = targets.first() {
            let mut settings = self.settings.clone();
            target.apply(&mut settings);
            crate::apply(&self.hosts[0].ui, &settings);
        }
    }

    fn tick(&mut self) {
        self.refresh(false);
        let time = crate::clock();
        for host in &self.hosts {
            if time != host.ui.get_clock() {
                host.ui.set_clock(time.clone());
            }
        }
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Some(instance) = instance::acquire()? else {
        return Ok(());
    };
    let settings = Settings::load();
    let (commands, events) = async_channel::unbounded();
    let first = Host::new(&settings, commands.clone())?;
    let app = Rc::new(RefCell::new(Desktop {
        commands,
        panel: dashboard::Panel::default(),
        settings,
        screens: Vec::new(),
        hosts: vec![first],
    }));
    let weak = Rc::downgrade(&app);
    slint::spawn_local(async move {
        while let Ok(message) = events.recv().await {
            let Some(app) = weak.upgrade() else { break };
            app.borrow_mut().process(message);
        }
    })?;
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(750), move || {
        let mut desktop = app.borrow_mut();
        if instance.take_dashboard_request() {
            desktop.process(Command::Dashboard);
        }
        desktop.tick();
    });
    slint::run_event_loop_until_quit()?;
    Ok(())
}
