use crate::WidgetOptions;
use serde::{Deserialize, Serialize};
use slint::{Model, VecModel};

/// Only visible IDs are stored, in display order. The first primary is the default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widgets {
    pub primary: Vec<i32>,
    pub cards: Vec<i32>,
    pub shortcuts: Vec<i32>,
    pub adaptive: bool,
}

const PRIMARY: &[i32] = &[7, 1, 14, 16, 2];
const CARDS: &[i32] = &[10, 9, 15, 2];
const SHORTCUTS: &[i32] = &[3, 4, 17, 10, 2, 6, 7, 9, 5, 16, 14, 1];
const CARD_LIMIT: usize = 2;
const SHORTCUT_LIMIT: usize = 4;

impl Default for Widgets {
    fn default() -> Self {
        Self {
            primary: PRIMARY.to_vec(),
            cards: CARDS[..CARD_LIMIT].to_vec(),
            shortcuts: SHORTCUTS[..SHORTCUT_LIMIT].to_vec(),
            adaptive: true,
        }
    }
}

fn visible(ids: &[i32], allowed: &[i32], limit: usize) -> Vec<i32> {
    let mut result = Vec::with_capacity(limit);
    for &id in ids {
        if allowed.contains(&id) && !result.contains(&id) {
            result.push(id);
            if result.len() == limit {
                break;
            }
        }
    }
    result
}

impl Widgets {
    /// Keep favorites reachable without a permanently visible bottom toolbar.
    pub fn more_tools(&self, layout: &crate::island_layout::IslandLayout) -> Vec<i32> {
        let mut items = self.normalized().shortcuts;
        for id in layout.normalized().tabs.into_iter().chain([15, 16, 17]) {
            if !items.contains(&id) {
                items.push(id);
            }
        }
        items
    }

    pub fn normalized(&self) -> Self {
        let mut primary = visible(&self.primary, PRIMARY, PRIMARY.len());
        if primary.is_empty() {
            primary.push(PRIMARY[0]);
        }
        Self {
            primary,
            cards: visible(&self.cards, CARDS, CARD_LIMIT),
            shortcuts: visible(&self.shortcuts, SHORTCUTS, SHORTCUT_LIMIT),
            adaptive: self.adaptive,
        }
    }
}

impl From<&Widgets> for WidgetOptions {
    fn from(value: &Widgets) -> Self {
        let widgets = value.normalized();
        Self {
            primary: VecModel::from_slice(&widgets.primary),
            cards: VecModel::from_slice(&widgets.cards),
            shortcuts: VecModel::from_slice(&widgets.shortcuts),
            adaptive: widgets.adaptive,
        }
    }
}

impl From<WidgetOptions> for Widgets {
    fn from(view: WidgetOptions) -> Self {
        Self {
            primary: view.primary.iter().collect(),
            cards: view.cards.iter().collect(),
            shortcuts: view.shortcuts.iter().collect(),
            adaptive: view.adaptive,
        }
        .normalized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_leads_with_favorites_without_duplicating_tools() {
        let items = Widgets::default().more_tools(&Default::default());
        assert_eq!(&items[..4], &[3, 4, 17, 10]);
        assert_eq!(items.len(), 16);
        for id in (0..=12).chain([15, 16, 17]) {
            assert_eq!(items.iter().filter(|&&entry| entry == id).count(), 1);
        }
    }

    #[test]
    fn missing_fields_restore_defaults_but_optional_groups_can_be_hidden() {
        let defaults: Widgets = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.primary, [7, 1, 14, 16, 2]);
        assert_eq!(defaults.cards, [10, 9]);
        assert_eq!(defaults.shortcuts, [3, 4, 17, 10]);
        assert!(defaults.adaptive);

        let empty: Widgets =
            serde_json::from_str(r#"{"primary":[],"cards":[],"shortcuts":[]}"#).unwrap();
        let view = WidgetOptions::from(&empty);
        assert_eq!(view.primary.iter().collect::<Vec<_>>(), [7]);
        assert_eq!(view.cards.row_count(), 0);
        assert_eq!(view.shortcuts.row_count(), 0);
        assert!(view.adaptive);
    }

    #[test]
    fn quotas_apply_after_filtering_invalid_and_repeated_ids_per_group() {
        let widgets = Widgets::from(WidgetOptions {
            primary: [10, 2, 2, 9, 14, 7, -1].into(),
            cards: [7, 15, 15, 17, 2, 10, 9].into(),
            shortcuts: [15, 2, 2, 14, 16, 99, 1, 3].into(),
            adaptive: false,
        });
        assert_eq!(widgets.primary, [2, 14, 7]);
        assert_eq!(widgets.cards, [15, 2]);
        assert_eq!(widgets.shortcuts, [2, 14, 16, 1]);
        assert!(!widgets.adaptive);
        assert_eq!(widgets.normalized(), widgets);
    }

    #[test]
    fn custom_order_and_manual_mode_survive_json_and_view() {
        let widgets = Widgets {
            primary: vec![16, 14, 1],
            cards: vec![9],
            shortcuts: vec![5, 6, 7, 9],
            adaptive: false,
        };
        let json = serde_json::to_string(&widgets).unwrap();
        let saved: Widgets = serde_json::from_str(&json).unwrap();
        assert_eq!(Widgets::from(WidgetOptions::from(&saved)), widgets);
    }
}
