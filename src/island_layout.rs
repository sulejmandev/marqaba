use crate::IslandLayoutView;
use serde::{Deserialize, Serialize};
use slint::{Model, VecModel};

/// Each list contains only visible IDs, in display order. Missing lists use the
/// original layout, while an explicitly empty list hides all optional entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandLayout {
    pub tabs: Vec<i32>,
    pub cards: Vec<i32>,
    pub actions: Vec<i32>,
}

const HOME: i32 = 0;
const FIRST_TOOL: i32 = 9;
const SETTINGS: i32 = 11;
const PIN: i32 = 12;

impl Default for IslandLayout {
    fn default() -> Self {
        Self {
            tabs: (HOME..=PIN).collect(),
            cards: vec![0, 1],
            actions: vec![0, 1, 2],
        }
    }
}

fn visible(ids: &[i32], allowed: std::ops::RangeInclusive<i32>) -> Vec<i32> {
    let mut result = Vec::new();
    for &id in ids {
        if allowed.contains(&id) && !result.contains(&id) {
            result.push(id);
        }
    }
    result
}

impl IslandLayout {
    pub fn normalized(&self) -> Self {
        let mut tabs = visible(&self.tabs, HOME..=FIRST_TOOL - 1);
        let mut tools = visible(&self.tabs, FIRST_TOOL..=PIN);
        if !tabs.contains(&HOME) {
            tabs.insert(0, HOME);
        }
        if !tools.contains(&SETTINGS) {
            tools.push(SETTINGS);
        }
        tabs.extend(tools);
        Self {
            tabs,
            cards: visible(&self.cards, 0..=1),
            actions: visible(&self.actions, 0..=2),
        }
    }
}

impl From<&IslandLayout> for IslandLayoutView {
    fn from(value: &IslandLayout) -> Self {
        let layout = value.normalized();
        Self {
            tabs: VecModel::from_slice(&layout.tabs),
            cards: VecModel::from_slice(&layout.cards),
            actions: VecModel::from_slice(&layout.actions),
        }
    }
}

impl From<IslandLayoutView> for IslandLayout {
    fn from(view: IslandLayoutView) -> Self {
        Self {
            tabs: view.tabs.iter().collect(),
            cards: view.cards.iter().collect(),
            actions: view.actions.iter().collect(),
        }
        .normalized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_lists_default_but_empty_lists_stay_hidden() {
        let defaults = IslandLayout::default();
        assert_eq!(
            serde_json::from_str::<IslandLayout>("{}").unwrap(),
            defaults
        );
        let layout: IslandLayout = serde_json::from_str(r#"{"tabs":[],"actions":[]}"#).unwrap();
        let restored = IslandLayout::from(IslandLayoutView::from(&layout));
        assert_eq!(restored.tabs, [HOME, SETTINGS]);
        assert_eq!(restored.cards, defaults.cards);
        assert!(restored.actions.is_empty());
    }

    #[test]
    fn invalid_ids_and_duplicates_are_removed_without_crossing_groups() {
        let layout = IslandLayout::from(IslandLayoutView {
            tabs: [12, 8, 99, 8, 4, 10, -1, 12].into(),
            cards: [1, 1, 2, 0].into(),
            actions: [2, 3, 0, 0, -1].into(),
        });
        assert_eq!(layout.tabs, [HOME, 8, 4, 12, 10, SETTINGS]);
        assert_eq!(layout.cards, [1, 0]);
        assert_eq!(layout.actions, [2, 0]);
        assert_eq!(layout.normalized(), layout);
    }

    #[test]
    fn custom_order_including_required_tabs_survives_json_and_view() {
        let layout = IslandLayout {
            tabs: vec![3, HOME, 1, SETTINGS, 9],
            cards: vec![],
            actions: vec![1, 2, 0],
        };
        let json = serde_json::to_string(&layout).unwrap();
        let saved: IslandLayout = serde_json::from_str(&json).unwrap();
        assert_eq!(IslandLayout::from(IslandLayoutView::from(&saved)), layout);
    }
}
