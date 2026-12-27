//! UI-thread activity queue. Producers own their IDs and lifetimes. A tick
//! replaces the same ID, and completing or cancelling a producer removes it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Live,
    Expanded,
    Interactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Status,
    Progress(u8),
    Attention,
}

impl Kind {
    fn priority(self) -> u8 {
        match self {
            Self::Status => 0,
            Self::Progress(_) => 1,
            Self::Attention => 2,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Activity {
    pub id: u64,
    pub kind: Kind,
    pub title: String,
    pub detail: String,
}

impl Activity {
    pub fn new(id: u64, kind: Kind, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id,
            kind,
            title: title.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Default)]
pub struct Activities {
    // Highest priority first, FIFO within each priority. The cursor permits
    // browsing without mutating that order or duplicating activity payloads.
    items: Vec<Activity>,
    cursor: usize,
    open: bool,
    // A temporary overlay leaves the underlying open/closed state intact.
    interacting: bool,
}

impl Activities {
    pub fn state(&self) -> State {
        if self.interacting {
            State::Interactive
        } else if self.open {
            State::Expanded
        } else if self.is_empty() {
            State::Idle
        } else {
            State::Live
        }
    }

    pub fn expanded(&self) -> bool {
        self.open || self.interacting
    }

    pub fn current(&self) -> Option<&Activity> {
        self.items.get(self.cursor)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// One-based for display, or zero when idle.
    pub fn position(&self) -> usize {
        if self.is_empty() { 0 } else { self.cursor + 1 }
    }

    /// New higher-priority events interrupt normal browsing. Refreshes at the
    /// same priority never steal focus, even if the user selected a lower item.
    pub fn publish(&mut self, mut activity: Activity) {
        if let Kind::Progress(percent) = &mut activity.kind {
            *percent = (*percent).min(100);
        }

        // File and text previews live only in memory. Bound retained history even
        // if a user drops many items without dismissing earlier ones.
        const LIMIT: usize = 100;
        if self.items.len() == LIMIT && self.index(activity.id).is_none() {
            let lowest = self.items.last().unwrap().kind.priority();
            let first = self.items.partition_point(|a| a.kind.priority() > lowest);
            self.remove(self.items[first].id);
        }
        let priority = activity.kind.priority();
        let selected = self.current().map(|a| a.id);
        let promoted = if let Some(index) = self.index(activity.id) {
            if self.items[index].kind.priority() == priority {
                self.items[index] = activity;
                return;
            }
            self.items.remove(index).kind.priority() < priority
        } else {
            true
        };

        let index = self
            .items
            .partition_point(|a| a.kind.priority() >= priority);
        let id = activity.id;
        self.items.insert(index, activity);
        self.cursor = match selected.and_then(|previous| self.index(previous)) {
            None => 0,
            Some(i) if self.interacting => i,
            Some(i)
                if selected == Some(id)
                    || (promoted && priority > self.items[i].kind.priority()) =>
            {
                0
            }
            Some(i) => i,
        };
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.items.iter().position(|a| a.id == id)
    }

    /// Removing the selected item reveals the highest-priority pending event.
    /// The expanded shell can stay open for its dashboard and drop actions.
    pub fn remove(&mut self, id: u64) -> Option<Activity> {
        let index = self.index(id)?;
        let removed = self.items.remove(index);
        if index == self.cursor {
            self.cursor = 0;
        } else if index < self.cursor {
            self.cursor -= 1;
        }
        Some(removed)
    }

    pub fn dismiss(&mut self) -> Option<Activity> {
        if self.interacting {
            return None;
        }
        self.remove(self.current()?.id)
    }

    pub fn next(&mut self) {
        if !self.interacting && !self.is_empty() {
            self.cursor = (self.cursor + 1) % self.items.len();
        }
    }

    pub fn previous(&mut self) {
        if !self.interacting && !self.is_empty() {
            self.cursor = self.cursor.checked_sub(1).unwrap_or(self.items.len() - 1);
        }
    }

    pub fn toggle(&mut self) {
        if self.interacting {
            self.cancel_interaction();
        } else {
            self.open = !self.open;
        }
    }

    /// Idempotent because winit may report multiple hovered files per drag.
    pub fn begin_interaction(&mut self) {
        self.interacting = true;
    }

    pub fn cancel_interaction(&mut self) {
        self.interacting = false;
    }

    /// Also works for direct drops with no preceding hover notification.
    pub fn finish_interaction(&mut self, activity: Activity) {
        let id = activity.id;
        self.publish(activity);
        self.cursor = self.index(id).expect("just published");
        self.interacting = false;
        self.open = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64, kind: Kind) -> Activity {
        Activity::new(id, kind, "Title", "Detail")
    }

    fn selected(queue: &Activities) -> u64 {
        queue.current().unwrap().id
    }

    #[test]
    fn empty_shell_can_expand_and_collapse() {
        let mut queue = Activities::default();
        queue.next();
        queue.previous();
        assert_eq!(queue.dismiss(), None);
        assert_eq!(queue.position(), 0);
        assert_eq!(queue.state(), State::Idle);
        queue.toggle();
        assert_eq!(queue.state(), State::Expanded);
        assert!(queue.expanded());
        queue.publish(event(1, Kind::Status));
        queue.toggle();
        assert_eq!(queue.state(), State::Live);
        assert!(!queue.expanded());
        queue.dismiss();
        assert_eq!(queue.state(), State::Idle);
    }

    #[test]
    fn priority_interrupts_then_fifo_resumes() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Status));
        queue.publish(event(2, Kind::Progress(10)));
        queue.publish(event(3, Kind::Progress(87)));
        assert_eq!(selected(&queue), 2);
        queue.publish(event(4, Kind::Attention));
        queue.publish(event(5, Kind::Attention));
        for id in [4, 5, 2, 3, 1] {
            assert_eq!(queue.dismiss().unwrap().id, id);
        }
        assert_eq!(queue.state(), State::Idle);
    }

    #[test]
    fn navigation_wraps_and_timer_refresh_does_not_reset_selection() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Progress(1)));
        queue.publish(event(2, Kind::Status));
        queue.previous();
        assert_eq!(queue.position(), 2);
        queue.publish(Activity::new(1, Kind::Progress(200), "Timer", "Done"));
        assert_eq!(queue.len(), 2);
        assert_eq!(selected(&queue), 2);
        queue.next();
        assert_eq!(queue.position(), 1);
        assert_eq!(queue.current().unwrap().kind, Kind::Progress(100));
        assert_eq!(queue.current().unwrap().detail, "Done");
    }

    #[test]
    fn changing_priority_reorders_without_duplication() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Progress(10)));
        queue.publish(event(2, Kind::Status));
        queue.publish(event(2, Kind::Attention));
        assert_eq!(selected(&queue), 2);
        queue.publish(event(2, Kind::Status));
        assert_eq!(selected(&queue), 1);
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn a_background_demotion_does_not_interrupt_browsing() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Status));
        queue.publish(event(2, Kind::Attention));
        queue.next();
        queue.publish(event(2, Kind::Progress(1)));
        assert_eq!(selected(&queue), 1);
        queue.publish(event(2, Kind::Attention));
        assert_eq!(selected(&queue), 2);
    }

    #[test]
    fn cancel_restores_idle_live_and_expanded() {
        let mut queue = Activities::default();
        for prior in [State::Idle, State::Live, State::Expanded] {
            match prior {
                State::Live => queue.publish(event(1, Kind::Status)),
                State::Expanded => queue.toggle(),
                _ => {}
            }
            queue.begin_interaction();
            queue.begin_interaction();
            assert_eq!(queue.state(), State::Interactive);
            assert!(queue.expanded());
            queue.cancel_interaction();
            queue.cancel_interaction();
            assert_eq!(queue.state(), prior);
        }
    }

    #[test]
    fn overlay_protects_selection_and_keeps_real_updates() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Status));
        queue.publish(event(2, Kind::Status));
        queue.next();
        queue.begin_interaction();
        queue.publish(event(3, Kind::Attention));
        queue.publish(event(2, Kind::Progress(35)));
        queue.next();
        queue.previous();
        assert_eq!(queue.dismiss(), None);
        queue.toggle();
        assert_eq!(queue.state(), State::Live);
        assert_eq!(selected(&queue), 2);
        assert_eq!(queue.current().unwrap().kind, Kind::Progress(35));
        assert_eq!(queue.dismiss().unwrap().id, 2);
        assert_eq!(selected(&queue), 3);
    }

    #[test]
    fn expiry_during_hover_never_restores_a_removed_event() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Status));
        queue.publish(event(2, Kind::Attention));
        queue.next();
        queue.begin_interaction();
        queue.remove(2);
        assert_eq!(selected(&queue), 1);
        assert_eq!(queue.remove(2), None);
        queue.remove(1);
        queue.cancel_interaction();
        assert_eq!(queue.state(), State::Idle);
        assert_eq!(queue.position(), 0);
    }

    #[test]
    fn sustained_drops_bound_history_and_preserve_the_running_timer() {
        let mut queue = Activities::default();
        queue.publish(event(0, Kind::Progress(0)));
        for id in 1..=100_000 {
            queue.begin_interaction();
            queue.finish_interaction(event(id, Kind::Status));
            queue.publish(event(0, Kind::Progress((id % 100) as u8)));
            assert_eq!(selected(&queue), id);
            assert!(queue.len() <= 100);
        }
        assert_eq!(queue.len(), 100);
        queue.next();
        assert_eq!(selected(&queue), 0);
        queue.next();
        assert_eq!(selected(&queue), 99_902);
        for _ in 0..100 {
            queue.dismiss().unwrap();
        }
        queue.toggle();
        assert_eq!(queue.state(), State::Idle);
    }

    #[test]
    fn direct_and_hovered_drops_select_the_result_and_keep_pending_events() {
        let mut queue = Activities::default();
        queue.publish(event(1, Kind::Attention));
        for hover in [false, true] {
            if hover {
                queue.begin_interaction();
            }
            queue.finish_interaction(event(2, Kind::Status));
            assert_eq!(queue.state(), State::Expanded);
            assert_eq!(selected(&queue), 2);
            assert_eq!(queue.len(), 2);
            queue.dismiss();
            assert_eq!(selected(&queue), 1);
        }
        queue.dismiss();
        assert_eq!(queue.state(), State::Expanded);
        queue.toggle();
        assert_eq!(queue.state(), State::Idle);
    }
}
