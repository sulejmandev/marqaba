use crate::{
    ActivityView, Island,
    activity::{Activities, Activity, Kind, State},
};
use slint::{ComponentHandle, Timer, TimerMode};
use std::time::{Duration, Instant};
const COUNTDOWN_ID: u64 = 0;
const COUNTDOWN: u64 = 300;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
pub struct Feed {
    queue: RefCell<Activities>,
    last_id: Cell<u64>,
    countdown: Timer,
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
        let events = feed.clone();
        let weak = ui.as_weak();
        ui.on_dismiss_activity(move || {
            let ui = weak.unwrap();
            if events
                .queue
                .borrow_mut()
                .dismiss()
                .is_some_and(|a| a.id == COUNTDOWN_ID)
            {
                events.countdown.stop();
                ui.set_timing(false);
            }
            events.sync(&ui);
        });
        let weak = ui.as_weak();
        let events = feed.clone();
        ui.on_countdown(move || events.countdown(&weak.unwrap()));
        feed
    }

    fn countdown(self: &Rc<Self>, ui: &Island) {
        if self.countdown.running() {
            self.countdown.stop();
            self.queue.borrow_mut().remove(COUNTDOWN_ID);
            ui.set_timing(false);
            self.sync(ui);
            return;
        }
        let started = Instant::now();
        let owner = Rc::downgrade(self);
        let weak = ui.as_weak();
        ui.set_timing(true);
        self.tick(ui, COUNTDOWN);
        self.countdown
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                if let (Some(events), Some(ui)) = (owner.upgrade(), weak.upgrade()) {
                    events.tick(&ui, COUNTDOWN.saturating_sub(started.elapsed().as_secs()));
                }
            });
    }

    fn tick(&self, ui: &Island, left: u64) {
        let item = if left == 0 {
            self.countdown.stop();
            ui.set_timing(false);
            let label = if ui.get_arabic() {
                "انتهى الوقت"
            } else {
                "Time’s up"
            };
            Activity::new(COUNTDOWN_ID, Kind::Attention, label, "00:00")
        } else {
            let percent = ((COUNTDOWN - left) * 100 / COUNTDOWN) as u8;
            let label = if ui.get_arabic() {
                "المؤقت"
            } else {
                "Timer"
            };
            Activity::new(
                COUNTDOWN_ID,
                Kind::Progress(percent),
                format!("{:02}:{:02}", left / 60, left % 60),
                label,
            )
        };
        self.queue.borrow_mut().publish(item);
        self.sync(ui);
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

    pub fn receive(&self, ui: &Island, event: crate::drop_input::Event) {
        use crate::drop_input::{Batch, Event};
        let ar = ui.get_arabic();
        match event {
            Event::Hover => return self.hover(ui, true),
            Event::Cancel => return self.hover(ui, false),
            Event::Dropped(Batch::Text(text)) => self.preview(if ar { "نص" } else { "Text" }, text),
            Event::Dropped(Batch::Url(url)) => self.preview(if ar { "رابط" } else { "Link" }, url),
            Event::Dropped(Batch::Image { width, height }) => self.preview(
                if ar { "صورة" } else { "Image" },
                format!("{width} × {height} px"),
            ),
            Event::Dropped(Batch::Files(paths)) => {
                let title = if ar { "ملف" } else { "File" };
                self.queue.borrow_mut().cancel_interaction();
                for name in paths.iter().filter_map(|path| path.file_name()).take(100) {
                    self.preview(title, name.to_string_lossy());
                }
            }
        }
        // Publish the entire drop before updating the shell. An intermediate
        // cancelled hover would briefly collapse it and restart the animation.
        self.sync(ui);
    }

    fn preview(&self, title: &str, detail: impl Into<String>) {
        let id = self.last_id.get() + 1;
        self.last_id.set(id);
        self.queue
            .borrow_mut()
            .finish_interaction(Activity::new(id, Kind::Status, title, detail));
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
