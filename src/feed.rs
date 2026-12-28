use crate::{
    ActivityView, Island,
    activity::{Activities, Activity, Kind, State},
};
use slint::{ComponentHandle, Timer, TimerMode};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

const COUNTDOWN_ID: u64 = 0;

#[derive(Clone, Copy)]
struct Countdown {
    seconds: u64,
    accumulated: Duration,
    running_since: Option<Instant>,
}

impl Countdown {
    fn start(minutes: i32, now: Instant) -> Option<Self> {
        if !matches!(minutes, 5 | 25 | 50) {
            return None;
        }
        Some(Self {
            seconds: minutes as u64 * 60,
            accumulated: Duration::ZERO,
            running_since: Some(now),
        })
    }

    fn elapsed(self, now: Instant) -> Duration {
        self.accumulated
            + self
                .running_since
                .map_or(Duration::ZERO, |start| now.saturating_duration_since(start))
    }

    fn toggle_pause(&mut self, now: Instant) {
        self.accumulated = self.elapsed(now);
        self.running_since = self.running_since.is_none().then_some(now);
    }

    fn reading(self, now: Instant) -> (u64, u8, Duration) {
        let elapsed = self.elapsed(now);
        let left = self.seconds.saturating_sub(elapsed.as_secs());
        let percent = ((self.seconds - left) * 100 / self.seconds) as u8;
        // Wake at the next displayed second, even after a fractional pause or a late tick.
        let delay = Duration::from_millis(1000 - u64::from(elapsed.subsec_millis()));
        (left, percent, delay)
    }
}

#[derive(Default)]
pub struct Feed {
    queue: RefCell<Activities>,
    last_id: Cell<u64>,
    session: Cell<Option<Countdown>>,
    wakeup: Timer,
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
                events.reset_timer(&ui);
            }
            events.sync(&ui);
        });
        let weak = ui.as_weak();
        let events = feed.clone();
        ui.on_countdown(move |minutes| events.countdown(&weak.unwrap(), minutes));
        let weak = ui.as_weak();
        let events = feed.clone();
        ui.on_pause_timer(move || {
            if let Some(mut session) = events.session.get() {
                let now = Instant::now();
                session.toggle_pause(now);
                events.session.set(Some(session));
                events.tick(&weak.unwrap(), now);
            }
        });
        feed
    }

    fn reset_timer(&self, ui: &Island) {
        self.wakeup.stop();
        self.session.set(None);
        ui.set_timing(false);
        ui.set_timer_paused(false);
        ui.set_timer_percent(0);
        ui.set_timer_text("25:00".into());
    }

    fn countdown(self: &Rc<Self>, ui: &Island, minutes: i32) {
        let now = Instant::now();
        if minutes == 0 {
            self.reset_timer(ui);
            self.queue.borrow_mut().remove(COUNTDOWN_ID);
            self.sync(ui);
        } else if let Some(session) = Countdown::start(minutes, now) {
            self.session.set(Some(session));
            self.tick(ui, now);
        }
    }

    fn tick(self: &Rc<Self>, ui: &Island, now: Instant) {
        let Some(session) = self.session.get() else {
            return;
        };
        let (left, percent, delay) = session.reading(now);
        let item = if left == 0 {
            self.reset_timer(ui);
            crate::notifications::notify(ui, crate::notifications::Event::Timer);
            let label = if ui.get_arabic() {
                "انتهى الوقت"
            } else {
                "Time’s up"
            };
            Activity::new(COUNTDOWN_ID, Kind::Attention, label, "00:00")
        } else {
            let paused = session.running_since.is_none();
            if paused {
                self.wakeup.stop();
            } else {
                let owner = Rc::downgrade(self);
                let weak = ui.as_weak();
                self.wakeup.start(TimerMode::SingleShot, delay, move || {
                    if let (Some(events), Some(ui)) = (owner.upgrade(), weak.upgrade()) {
                        events.tick(&ui, Instant::now());
                    }
                });
            }
            let label_time = format!("{:02}:{:02}", left / 60, left % 60);
            ui.set_timer_text(label_time.as_str().into());
            ui.set_timing(true);
            ui.set_timer_paused(paused);
            ui.set_timer_percent(i32::from(percent));
            let label = match (ui.get_arabic(), paused) {
                (true, true) => "متوقف مؤقتًا",
                (false, true) => "Paused",
                (true, false) => "المؤقت",
                (false, false) => "Timer",
            };
            Activity::new(COUNTDOWN_ID, Kind::Progress(percent), label_time, label)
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
        crate::notifications::notify(ui, crate::notifications::Event::Drop);
        ui.set_page(2);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_focus_presets_start_a_session() {
        let now = Instant::now();
        for minutes in [5, 25, 50] {
            let timer = Countdown::start(minutes, now).unwrap();
            assert_eq!(
                timer.reading(now),
                (minutes as u64 * 60, 0, Duration::from_secs(1))
            );
        }
        for minutes in [-1, 0, 10, i32::MAX] {
            assert!(Countdown::start(minutes, now).is_none());
        }
    }

    #[test]
    fn pauses_preserve_fractional_seconds_without_counting_idle_time() {
        let now = Instant::now();
        let mut timer = Countdown::start(5, now).unwrap();
        timer.toggle_pause(now + Duration::from_millis(750));
        let resume = now + Duration::from_secs(600);
        assert_eq!(timer.reading(resume), (300, 0, Duration::from_millis(250)));
        timer.toggle_pause(resume);
        timer.toggle_pause(resume + Duration::from_millis(250));
        let later = resume + Duration::from_secs(60);
        assert_eq!(timer.reading(later).0, 299);
        timer.toggle_pause(later);
        assert_eq!(timer.reading(later + Duration::from_secs(299)).0, 0);
    }

    #[test]
    fn late_ticks_catch_up_and_expiry_wins_over_pause() {
        let now = Instant::now();
        let mut timer = Countdown::start(50, now).unwrap();
        assert_eq!(
            timer.reading(now + Duration::from_millis(1_500_800)),
            (1500, 50, Duration::from_millis(200))
        );
        assert_eq!(timer.reading(now + Duration::from_millis(2_999_999)).0, 1);
        timer.toggle_pause(now + Duration::from_secs(3010));
        let (left, percent, _) = timer.reading(now + Duration::from_secs(4000));
        assert_eq!((left, percent), (0, 100));
    }
}
