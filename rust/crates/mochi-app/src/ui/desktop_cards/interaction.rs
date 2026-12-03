//! 桌面卡片管理器的精确命中几何与支持键盘焦点的延迟悬停提示。
use super::{Field, Hit, State};
use mochi_core::desktop_cards as model;
use std::time::{Duration, Instant};

const TOOLTIP_DELAY: Duration = Duration::from_millis(450);
const TOOLTIP_WARM: Duration = Duration::from_millis(700);

#[derive(Debug, Default)]
pub(super) struct TooltipState {
    since: Option<Instant>,
    warm_until: Option<Instant>,
    pub keyboard: bool,
    timer: Option<u32>,
}

impl TooltipState {
    fn visible(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|at| now.saturating_duration_since(at) >= TOOLTIP_DELAY)
    }

    pub(super) fn pointer(&mut self, old: Option<Hit>, new: Option<Hit>) {
        self.pointer_at(old, new, Instant::now());
    }

    fn pointer_at(&mut self, old: Option<Hit>, new: Option<Hit>, now: Instant) {
        if old.is_some() && self.visible(now) {
            self.warm_until = Some(now + TOOLTIP_WARM);
        }
        let warm = self.warm_until.is_some_and(|until| now <= until);
        self.since = new.map(|_| if warm { now - TOOLTIP_DELAY } else { now });
        self.timer = (new.is_some() && !warm).then_some(TOOLTIP_DELAY.as_millis() as u32);
    }

    pub(super) fn dismiss(&mut self) {
        self.since = None;
        self.warm_until = None;
        self.timer = None;
        self.keyboard = false;
    }
}

fn geometry_range(field: Field) -> Option<(&'static str, i32, i32)> {
    match field {
        Field::CardX => Some(("X", model::MIN_CARD_POSITION, model::MAX_CARD_POSITION)),
        Field::CardY => Some(("Y", model::MIN_CARD_POSITION, model::MAX_CARD_POSITION)),
        Field::CardWidth => Some((
            "W",
            model::MIN_CARD_WIDTH as i32,
            model::MAX_CARD_WIDTH as i32,
        )),
        Field::CardHeight => Some((
            "H",
            model::MIN_CARD_HEIGHT as i32,
            model::MAX_CARD_HEIGHT as i32,
        )),
        _ => None,
    }
}

fn geometry_value(field: Field, text: &str) -> Option<i32> {
    let (_, min, max) = geometry_range(field)?;
    text.trim()
        .parse::<i32>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}

fn geometry_error(field: Field) -> Option<String> {
    let (name, min, max) = geometry_range(field)?;
    Some(mochi_i18n::message(
        "ui.desktop_cards.geometry.invalid_value",
        &[
            ("field", name.to_owned()),
            ("min", min.to_string()),
            ("max", max.to_string()),
        ],
    ))
}

impl State {
    pub fn clear_pointer(&mut self) -> bool {
        let changed = self.hover.take().is_some()
            | self.hover_rect.take().is_some()
            | self.hovered_card.take().is_some()
            | self.scrollbar.hover.take().is_some()
            | !self.snap_guides.is_empty()
            | self.tooltip.keyboard;
        self.preview_drag = false;
        self.snap_guides.clear();
        self.tooltip.dismiss();
        changed
    }

    pub fn reveal_focused_control(&mut self, viewport: crate::ui::layout::Rect) {
        use super::ScrollTarget;
        let layout = self.layout(viewport);
        let Some(hit) = self
            .focus_field
            .map(|field| match field {
                Field::CardName => Hit::CardName,
                Field::PageName => Hit::PageName,
                field => Hit::EditPreference(field),
            })
            .or(self.focused)
        else {
            return;
        };
        let card = match hit {
            Hit::Card(i)
            | Hit::CardDuplicate(i)
            | Hit::CardDelete(i)
            | Hit::CardUp(i)
            | Hit::CardDown(i)
            | Hit::CardExport(i)
            | Hit::CardLocate(i) => Some(i),
            _ => None,
        };
        let (rect, mut area, target, offset) = if let Some(index) = card {
            let Some((rect, _)) = layout.card_rows.iter().find(|(_, i)| *i == index) else {
                return;
            };
            (
                *rect,
                layout.cards_body,
                ScrollTarget::Cards,
                self.cards_scroll,
            )
        } else if matches!(hit, Hit::Module(_)) && self.creating.is_some() {
            let Some((rect, _)) = layout
                .module_rows
                .iter()
                .find(|(_, module)| hit == Hit::Module(*module))
            else {
                return;
            };
            (
                *rect,
                layout.modules_body,
                ScrollTarget::Modules,
                self.modules_scroll,
            )
        } else {
            if matches!(
                hit,
                Hit::CardName
                    | Hit::PageName
                    | Hit::EditorTab(_)
                    | Hit::Page(_)
                    | Hit::Save
                    | Hit::SaveKeepOpen
                    | Hit::Cancel
                    | Hit::Close
                    | Hit::NewCard
                    | Hit::Import
                    | Hit::ExportAll
                    | Hit::CardVisible(_)
                    | Hit::CardLock(_)
                    | Hit::PreviewMap
                    | Hit::AddPage
                    | Hit::Source
                    | Hit::Route(_)
            ) {
                return;
            }
            let Some((rect, _)) = layout
                .controls
                .iter()
                .find(|(r, h)| {
                    *h == hit
                        && (self.editor_tab == 2
                            || layout.right_pane.contains(r.left + 1.0, r.top + 1.0))
                })
                .or_else(|| layout.controls.iter().find(|(_, h)| *h == hit))
            else {
                return;
            };
            if (!layout.preview_pane.is_empty() && rect.left >= layout.preview_pane.left)
                || rect.top <= layout.card_name.bottom
            {
                return;
            }
            // Studio's toolbar is fixed; only its inspector participates in scrolling.
            if self.editor_tab == 2
                && (rect.left < layout.studio_inspector.left
                    || rect.top < layout.studio_inspector.top)
            {
                return;
            }
            (
                *rect,
                layout.options_view,
                ScrollTarget::Options,
                self.options_scroll,
            )
        };
        if self.editor_tab == 2 && matches!(target, ScrollTarget::Options) {
            area.top = (area.top + 32.0).min(area.bottom);
        }
        let margin = 8.0;
        let delta = if rect.top < area.top + margin {
            rect.top - area.top - margin
        } else {
            (rect.bottom - area.bottom + margin).max(0.0)
        };
        self.set_scroll(target, offset + delta, &layout);
    }

    pub fn tooltip_hit(&self) -> Option<Hit> {
        if self.dragging() || self.confirm_cancel || self.confirm_delete.is_some() {
            return None;
        }
        if self.tooltip.keyboard {
            self.focused
                .or_else(|| self.focus_field.map(Hit::EditPreference))
        } else if self.tooltip.visible(Instant::now()) {
            self.hover
        } else {
            None
        }
    }

    pub fn take_tooltip_timer(&mut self) -> Option<u32> {
        self.tooltip.timer.take()
    }

    pub fn card_geometry_value(&self, field: Field) -> Option<String> {
        let card = self.selected_card_ref()?;
        Some(match field {
            Field::CardX => card.x.to_string(),
            Field::CardY => card.y.to_string(),
            Field::CardWidth => card.width.to_string(),
            Field::CardHeight => card.height.to_string(),
            _ => return None,
        })
    }

    pub(super) fn commit_card_geometry(&mut self, field: Field, text: &str) -> bool {
        let Some(value) = geometry_value(field, text) else {
            return false;
        };
        let Some(card) = self.selected_card_mut() else {
            return false;
        };
        let old = (card.x, card.y, card.width, card.height);
        match field {
            Field::CardX => card.x = value,
            Field::CardY => card.y = value,
            Field::CardWidth => card.width = value as u32,
            Field::CardHeight => card.height = value as u32,
            _ => return false,
        }
        let changed = old != (card.x, card.y, card.width, card.height);
        self.dirty |= changed;
        if self.error == geometry_error(field) {
            self.error = None;
        }
        changed
    }

    pub(super) fn reject_invalid_geometry(&mut self) -> bool {
        let Some(field) = self
            .focus_field
            .filter(|field| geometry_range(*field).is_some())
        else {
            return false;
        };
        if geometry_value(field, self.preference_text.text()).is_some() {
            return false;
        }
        self.error = geometry_error(field);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_delays_first_hover_and_opens_adjacent_controls_immediately() {
        let now = Instant::now();
        let mut state = TooltipState::default();
        state.pointer_at(None, Some(Hit::Import), now);
        assert!(!state.visible(now + Duration::from_millis(449)));
        assert!(state.visible(now + TOOLTIP_DELAY));
        state.pointer_at(Some(Hit::Import), Some(Hit::ExportAll), now + TOOLTIP_DELAY);
        assert!(state.visible(now + TOOLTIP_DELAY));
        assert!(state.timer.is_none());
        state.pointer_at(Some(Hit::ExportAll), None, now + TOOLTIP_DELAY);
        state.pointer_at(None, Some(Hit::Import), now + Duration::from_secs(2));
        assert!(!state.visible(now + Duration::from_secs(2)));
        state.dismiss();
        assert!(!state.visible(now + Duration::from_secs(3)));
    }

    #[test]
    fn geometry_supports_negative_monitors_and_rejects_incomplete_or_overflow_input() {
        assert_eq!(geometry_value(Field::CardX, "-1920"), Some(-1920));
        assert_eq!(geometry_value(Field::CardY, "-"), None);
        assert_eq!(geometry_value(Field::CardWidth, "159"), None);
        assert_eq!(geometry_value(Field::CardWidth, "2560"), Some(2560));
        assert_eq!(geometry_value(Field::CardHeight, "96"), Some(96));
        assert_eq!(geometry_value(Field::CardX, "2147483647"), None);
    }

    #[test]
    fn geometry_editing_preserves_valid_draft_and_blocks_invalid_save_or_blur() {
        let original = model::DesktopConfig {
            cards: vec![model::Card::new("test", model::Module::Clock)],
            ..Default::default()
        };
        let mut state = State::new(&original);
        state.editor_tab = 0;
        state.activate(Hit::EditPreference(Field::CardX));
        state.preference_text.set_text("-1920");
        assert!(state.commit_focused_field());
        state.activate(Hit::EditPreference(Field::CardWidth));
        state.preference_text.set_text("12");
        assert!(!state.commit_focused_field());
        assert!(state.activate(Hit::SaveKeepOpen).is_none());
        state.activate(Hit::EditorTab(1));
        assert_eq!(state.editor_tab, 0);
        assert_eq!(state.focus_field, Some(Field::CardWidth));
        assert_eq!(state.config.cards[0].width, original.cards[0].width);
        assert!(state.error.is_some());
        // A valid prefix must not make an invalid completed value silently saveable.
        state.preference_text.set_text("512");
        state.commit_focused_field();
        state.preference_text.set_text("51200");
        state.commit_focused_field();
        state.key(27, false, false);
        assert_eq!(state.focus_field, Some(Field::CardWidth));
        assert!(state.activate(Hit::SaveKeepOpen).is_none());
        state.activate(Hit::Cancel);
        assert!(state.confirm_cancel);
        state.activate(Hit::DismissCancel);
        assert_eq!(state.focus_field, Some(Field::CardWidth));
        assert_eq!(state.preference_text.text(), "51200");
        assert!(state.activate(Hit::SaveKeepOpen).is_none());
        state.preference_text.set_text("1280");
        state.commit_focused_field();
        assert!(state.error.is_none());
        let Some(super::super::Action::SaveKeepOpen(saved)) = state.activate(Hit::SaveKeepOpen)
        else {
            panic!("valid geometry must save");
        };
        assert_eq!((saved.cards[0].x, saved.cards[0].width), (-1920, 1280));
        assert_eq!(original.cards[0].x, 24);
        assert_eq!(original.cards[0].width, model::DEFAULT_CARD_WIDTH);
    }
}
