use super::{Batch, Event};
use slint::{Timer, TimerMode, winit_030::winit::event::WindowEvent};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

/// Winit sends one event per file and no batch terminator. Group a burst
/// until it goes quiet, flushing immediately if the next drag starts.
pub struct FileDrops {
    emit: Rc<dyn Fn(Event)>,
    hovering: Cell<bool>,
    pending: Rc<RefCell<Vec<PathBuf>>>,
    timer: Timer,
}

impl FileDrops {
    pub fn new(emit: impl Fn(Event) + 'static) -> Self {
        Self {
            emit: Rc::new(emit),
            hovering: Cell::default(),
            pending: Rc::default(),
            timer: Timer::default(),
        }
    }

    pub fn handle(&self, event: &WindowEvent) {
        match event {
            WindowEvent::HoveredFile(_) if !self.hovering.replace(true) => {
                self.timer.stop();
                flush(&self.pending, &*self.emit);
                (self.emit)(Event::Hover);
            }
            WindowEvent::HoveredFileCancelled if self.hovering.replace(false) => {
                (self.emit)(Event::Cancel);
            }
            WindowEvent::DroppedFile(path) => {
                self.hovering.set(false);
                self.pending.borrow_mut().push(path.clone());
                let pending = self.pending.clone();
                let emit = self.emit.clone();
                self.timer.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(20),
                    move || {
                        flush(&pending, &*emit);
                    },
                );
            }
            _ => {}
        }
    }
}

fn flush(pending: &RefCell<Vec<PathBuf>>, emit: &dyn Fn(Event)) {
    let paths = pending.take();
    if !paths.is_empty() {
        emit(Event::Dropped(Batch::Files(paths)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_is_one_drop_and_a_new_hover_starts_a_fresh_drag() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        let drops = FileDrops::new(move |event| log.borrow_mut().push(event));
        let hover = WindowEvent::HoveredFile("a".into());
        drops.handle(&hover);
        drops.handle(&hover);
        drops.handle(&WindowEvent::DroppedFile("a".into()));
        drops.handle(&WindowEvent::DroppedFile("b".into()));
        drops.handle(&hover);
        drops.handle(&WindowEvent::HoveredFileCancelled);
        assert_eq!(
            events.take(),
            [
                Event::Hover,
                Event::Dropped(Batch::Files(vec!["a".into(), "b".into()])),
                Event::Hover,
                Event::Cancel,
            ]
        );
    }
}
