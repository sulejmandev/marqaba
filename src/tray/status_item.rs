//! Native macOS status item and Linux StatusNotifierItem (no GTK loop).
use super::{Action, State};
use std::sync::Arc;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

pub struct Tray {
    icon: TrayIcon,
    state: State,
}

const ENTRIES: [(&str, Action); 5] = [
    ("marqaba.open", Action::Dashboard),
    ("marqaba.visibility", Action::Toggle),
    ("marqaba.pause", Action::Pause),
    ("marqaba.resume", Action::Resume),
    ("marqaba.quit", Action::Quit),
];

fn menu(state: State) -> Option<Menu> {
    let menu = Menu::new();
    for (action, label) in state.items() {
        let (id, _) = ENTRIES.iter().find(|(_, a)| *a == action)?;
        menu.append(&MenuItem::with_id(*id, label, true, None))
            .ok()?;
    }
    Some(menu)
}

impl Tray {
    pub fn new(handler: impl Fn(Action) + Send + Sync + 'static) -> Option<Self> {
        let image = image::load_from_memory(include_bytes!("../../assets/marqaba.png"))
            .ok()?
            .into_rgba8();
        let (w, h) = image.dimensions();
        let state = State::default();
        let icon = TrayIconBuilder::new()
            .with_id("marqaba")
            .with_tooltip("Marqaba")
            .with_icon(Icon::from_rgba(image.into_raw(), w, h).ok()?)
            .with_menu(Box::new(menu(state)?))
            .build()
            .ok()?;
        let handler = Arc::new(handler);
        #[cfg(target_os = "linux")]
        {
            use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
            let activate = handler.clone();
            TrayIconEvent::set_event_handler(Some(move |event| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    activate(Action::Dashboard);
                }
            }));
        }
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            if let Some((_, action)) = ENTRIES.iter().find(|(id, _)| *id == event.id().as_ref()) {
                handler(*action);
            }
        })));
        Some(Self { icon, state })
    }

    pub fn update(&mut self, arabic: bool, hidden: bool, paused: bool) {
        let next = State {
            arabic,
            hidden,
            paused,
        };
        if next == self.state {
            return;
        }
        if let Some(items) = menu(next) {
            self.icon.set_menu(Some(Box::new(items)));
            let _ = self
                .icon
                .set_tooltip(Some(if arabic { "مرقبة" } else { "Marqaba" }));
            self.state = next;
        }
    }
}
