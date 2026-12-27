use crate::{
    ActivityView, Island,
    activity::{Activities, Activity, Kind, State},
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
pub struct Feed {
    queue: RefCell<Activities>,
    last_id: Cell<u64>,
}

impl Feed {
    pub fn bind(ui: &Island) -> Rc<Self> {
        let feed = Rc::new(Self::default());
        let handler = |action: fn(&mut Activities)| {
            let weak = ui.as_weak();
            let events = feed.clone();
            move || {
                action(&mut events.queue.borrow_mut());
                events.sync(&weak.unwrap());
            }
        };
        ui.on_previous_activity(handler(Activities::previous));
        ui.on_next_activity(handler(Activities::next));
        ui.on_dismiss_activity(handler(|queue| {
            queue.dismiss();
        }));
        feed
    }

    pub fn toggle(&self, ui: &Island) {
        self.queue.borrow_mut().toggle();
        self.sync(ui);
    }

    pub fn hover(&self, ui: &Island, active: bool) {
        if active {
            self.queue.borrow_mut().begin_interaction();
        } else {
            self.queue.borrow_mut().cancel_interaction();
        }
        self.sync(ui);
    }

    pub fn preview(&self, ui: &Island, title: &str, detail: impl Into<String>) {
        let id = self.last_id.get() + 1;
        self.last_id.set(id);
        self.queue
            .borrow_mut()
            .finish_interaction(Activity::new(id, Kind::Status, title, detail));
        self.sync(ui);
    }

    fn sync(&self, ui: &Island) {
        let queue = self.queue.borrow();
        ui.set_hovering_file(queue.state() == State::Interactive);
        ui.set_activity(
            queue
                .current()
                .map_or_else(ActivityView::default, |a| ActivityView {
                    title: a.title.as_str().into(),
                    detail: a.detail.as_str().into(),
                    percent: match a.kind {
                        Kind::Progress(p) => i32::from(p),
                        _ => -1,
                    },
                    attention: a.kind == Kind::Attention,
                    position: queue.position() as i32,
                    count: queue.len() as i32,
                }),
        );
        let expanded = queue.expanded();
        drop(queue);
        if ui.get_expanded() != expanded {
            ui.invoke_animate(expanded);
        }
    }
}
