//! Single visible card per island. The order is stable until a source arrives or expires.
use crate::{Island, signals::Signal};
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};

use crate::sources::Sources;

#[derive(Default, Debug, PartialEq, Eq)]
struct Card {
    key: String,
    title: String,
    detail: String,
    state: i32,
}

fn card(id: &str, title: impl Into<String>, detail: impl Into<String>, state: i32) -> Card {
    Card {
        key: id.to_owned(),
        title: title.into(),
        detail: detail.into(),
        state,
    }
}

fn from_signal(s: &Signal, ar: bool) -> Card {
    let (state, en, arabic) = match s.state.as_str() {
        "thinking" => (1, "Thinking", "يفكّر"),
        "working" => (2, "Working", "قيد التنفيذ"),
        "approval" => (3, "Needs approval", "بانتظار الموافقة"),
        "completed" => (4, "Completed", "اكتمل"),
        "music" => (5, "Playing", "قيد التشغيل"),
        "error" => (6, "Failed", "تعذّر التنفيذ"),
        "custom" => (0, "", ""),
        _ => (0, "Ready", "جاهز"),
    };
    let label = if ar { arabic } else { en };
    let detail = match (label.is_empty(), s.detail.is_empty()) {
        (true, _) => s.detail.clone(),
        (_, true) => label.to_owned(),
        _ => format!("{label} · {}", s.detail),
    };
    card(&format!("local/{}", s.id), &s.name, detail, state)
}

fn collect(ui: &Island, signals: &[Signal], sources: &Sources) -> Vec<Card> {
    let ar = ui.get_arabic();
    let mut cards = Vec::new();
    let brand = if ar { "مرقبة" } else { "Marqaba" };
    for source in sources.0.iter().filter(|s| s.enabled) {
        let id = source.id.as_str();
        if source.custom() {
            cards.push(card(id, &source.title, &source.detail, 0));
            continue;
        }
        match id {
            "local" => {
                let offset = cards.len();
                cards.extend(signals.iter().map(|s| from_signal(s, ar)));
                cards[offset..].sort_by_key(|s| match s.state {
                    3 => 0,
                    6 => 1,
                    1 | 2 => 2,
                    4 => 3,
                    _ => 4,
                });
            }
            "meeting" if ui.get_meeting_soon() => cards.push(card(
                id,
                ui.get_meeting_title().as_str(),
                format!("{} · {}", ui.get_meeting_time(), ui.get_meeting_detail()),
                0,
            )),
            "music" if ui.get_media_playing() => {
                let title = ui.get_media_title();
                let artist = ui.get_media_artist();
                let name = if !title.is_empty() {
                    title.as_str()
                } else if ar {
                    "الموسيقى"
                } else {
                    "Music"
                };
                let details = if !artist.is_empty() {
                    artist.as_str()
                } else if ar {
                    "قيد التشغيل"
                } else {
                    "Playing"
                };
                cards.push(card(id, name, details, 5));
            }
            "tasks" if ui.get_task_count() > 0 => {
                let n = ui.get_task_count();
                cards.push(card(
                    id,
                    if ar {
                        "مهام اليوم"
                    } else {
                        "Today's tasks"
                    },
                    if ar {
                        format!("المتبقي · {n}")
                    } else {
                        format!("{n} remaining")
                    },
                    0,
                ));
            }
            "inbox" => {
                let current = ui.get_activity();
                let n = current.count - i32::from(ui.get_timing());
                if n > 0 && current.percent < 0 && !current.attention {
                    cards.push(card(
                        id,
                        if ar { "الوارد" } else { "Inbox" },
                        format!("{} · {n}", current.title),
                        0,
                    ));
                }
            }
            "clock" => cards.push(card(
                id,
                brand,
                format!("{} · {}", ui.get_date_label(), ui.get_clock()),
                0,
            )),
            _ => {}
        }
    }
    if cards.is_empty() {
        cards.push(card("ready", brand, if ar { "جاهز" } else { "Ready" }, 0));
    }
    cards
}

#[derive(Default)]
pub struct Deck {
    cards: Vec<Card>,
    selected: usize,
}
impl Deck {
    pub fn bind(ui: &Island, sources: &Sources) -> Rc<RefCell<Self>> {
        let deck = Rc::new(RefCell::new(Self::default()));
        let weak = ui.as_weak();
        let view = deck.clone();
        ui.on_cycle_capsule(move |direction| {
            let mut view = view.borrow_mut();
            if !view.cards.is_empty() {
                view.cycle(direction);
                view.paint(&weak.unwrap());
            }
        });
        deck.borrow_mut().refresh(ui, &[], sources);
        deck
    }
    fn cycle(&mut self, direction: i32) {
        let len = self.cards.len();
        if len > 0 {
            self.selected = (self.selected + if direction < 0 { len - 1 } else { 1 }) % len;
        }
    }
    fn paint(&self, ui: &Island) {
        let item = &self.cards[self.selected];
        ui.set_capsule_title(item.title.as_str().into());
        ui.set_capsule_detail(item.detail.as_str().into());
        ui.set_capsule_state(item.state);
    }
    fn replace(&mut self, next: Vec<Card>) {
        let old = self.cards.first();
        let first = &next[0];
        let new_source =
            old.is_none_or(|old| first.key != old.key || (first.state == 3 && old.state != 3));
        self.selected = if new_source {
            0
        } else {
            self.cards
                .get(self.selected)
                .and_then(|current| next.iter().position(|item| item.key == current.key))
                .unwrap_or(0)
        };
        self.cards = next;
    }
    pub fn refresh(&mut self, ui: &Island, signals: &[Signal], sources: &Sources) {
        let next = collect(ui, signals, sources);
        if self.cards != next {
            self.replace(next);
            self.paint(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycling_wraps_both_ways_without_expanding() {
        let mut deck = Deck::default();
        deck.cycle(-1);
        deck.replace(vec![
            card("a", "A", "", 0),
            card("b", "B", "", 0),
            card("c", "C", "", 0),
        ]);
        deck.cycle(-1);
        assert_eq!(deck.selected, 2);
        deck.cycle(1);
        assert_eq!(deck.selected, 0);
        deck.cycle(1);
        assert_eq!(deck.selected, 1);
    }
    #[test]
    fn background_refresh_preserves_selection_except_for_new_priority() {
        let list = |s| {
            vec![
                card("agent", "A", "", s),
                card("music", "track", "artist", 5),
            ]
        };
        let mut deck = Deck::default();
        deck.replace(list(1));
        deck.selected = 1;
        deck.replace(list(2));
        assert_eq!(deck.selected, 1);
        deck.replace(list(3));
        assert_eq!(deck.selected, 0);
        deck.replace(vec![card("clock", "Mon", "12:00", 0)]);
        assert_eq!(deck.cards[deck.selected].key, "clock");
    }
    #[test]
    fn status_translation_preserves_custom_labels() {
        let mut s = Signal {
            id: "myservice".into(),
            name: "Deploy".into(),
            state: "custom".into(),
            detail: "نجح".into(),
        };
        assert_eq!(from_signal(&s, false).detail, "نجح");
        s.state = "approval".into();
        assert_eq!(from_signal(&s, true).state, 3);
        s.state = "completed".into();
        assert_eq!(from_signal(&s, false).state, 4);
    }
}
