use super::*;
use crate::ui::interaction::{HitList, ScrollState};

impl State {
    pub fn double_click(&mut self, layout: &Layout, x: f32, y: f32) {
        if self.confirm_cancel || self.confirm_delete.is_some() || self.creating.is_some() {
            return;
        }
        if let Some(Hit::Page(i)) = layout.hit(x, y) {
            self.select_page(i);
            self.focus_field = Some(Field::PageName);
            self.page_name.buffer.select_all();
        } else if let Some(f) = self.focused_field_mut() {
            f.buffer.select_word();
        }
    }

    pub fn click(&mut self, layout: &Layout, x: f32, y: f32) -> Option<Action> {
        if self.confirm_cancel || self.confirm_delete.is_some() {
            if let Some(hit) = layout.hit(x, y) {
                return self.activate(hit);
            }
            let (dialog, _, _) = geometry::confirmation_rects(layout.frame);
            if !dialog.contains(x, y) {
                if self.confirm_delete.is_some() {
                    return self.activate(Hit::CancelDelete);
                }
                if self.confirm_cancel {
                    return self.activate(Hit::DismissCancel);
                }
            }
            return None;
        }
        let bars = self.bars(layout);
        if self.scrollbar.dragging() {
            if let Some((target, offset)) = self.scrollbar.drag_to(&bars, x, y) {
                self.set_scroll(target, offset, layout);
            }
            self.scrollbar.end();
            return None;
        }
        if let Some((target, offset)) = self.scrollbar.begin(&bars, x, y) {
            self.set_scroll(target, offset, layout);
            return None;
        }
        let hit = layout.hit(x, y)?;
        self.focused = Some(match hit {
            Hit::OpacityTrack(_) | Hit::Opacity(_) => Hit::OpacityTrack(0.0),
            Hit::FontSizeTrack(_) | Hit::FontSize(_) => Hit::FontSizeTrack(0.0),
            Hit::CornerRadiusTrack(_) | Hit::CornerRadius(_) => Hit::CornerRadiusTrack(0.0),
            Hit::CardDelete(i)
            | Hit::CardUp(i)
            | Hit::CardDown(i)
            | Hit::CardExport(i)
            | Hit::CardLocate(i)
            | Hit::CardDuplicate(i) => Hit::Card(i),
            _ => hit,
        });
        match hit {
            Hit::CardName => {
                self.activate(hit);
                self.card_name
                    .click(x - layout.card_name.left - 10.0, false);
                return None;
            }
            Hit::PageName => {
                self.activate(hit);
                self.page_name
                    .click(x - layout.page_name.left - 10.0, false);
                return None;
            }
            _ => {}
        }
        let selection = (self.selected_card, self.selected_page, self.creating);
        let action = self.activate(hit);
        if selection != (self.selected_card, self.selected_page, self.creating) {
            self.reveal_selected_page(layout.viewport);
        }
        action
    }

    pub fn pointer(&mut self, layout: &Layout, x: f32, y: f32) -> bool {
        let keyboard_changed = std::mem::take(&mut self.tooltip.keyboard);
        if studio::drag(self, layout, x, y) {
            return true;
        }
        if self.preview_drag {
            self.apply_preview_drag(layout, x, y);
            return true;
        }
        if let Some(row) = self.slider_drag {
            let value = appearance::track_hit_value_for(self, layout.appearance_body, row, x);
            self.activate(match row {
                0 => Hit::OpacityTrack(value),
                1 => Hit::FontSizeTrack(value),
                _ => Hit::CornerRadiusTrack(value),
            });
            return true;
        }
        if self.field_dragging {
            match self.focus_field {
                Some(Field::CardName) => {
                    self.card_name.click(x - layout.card_name.left - 10.0, true);
                    return true;
                }
                Some(Field::PageName) => {
                    self.page_name.click(x - layout.page_name.left - 10.0, true);
                    return true;
                }
                Some(field) => {
                    if let Some((r, _)) = layout
                        .controls
                        .iter()
                        .find(|(_, h)| *h == Hit::EditPreference(field))
                    {
                        let r = geometry::preference_text_rect(*r, field);
                        self.preference_text
                            .click(x - r.left - geometry::preference_text_padding(field), true);
                        return true;
                    }
                }
                None => {}
            }
        }
        let bars = self.bars(layout);
        if self.scrollbar.dragging() {
            if let Some((target, offset)) = self.scrollbar.drag_to(&bars, x, y) {
                self.set_scroll(target, offset, layout);
                return true;
            }
        }
        let bar_changed = self.scrollbar.pointer(&bars, x, y);
        let hovered_card = HitList::new(&layout.card_rows)
            .first_at_where(x, y, |_| layout.cards_body.contains(x, y))
            .map(|(_, index)| *index);
        let card_changed = self.hovered_card != hovered_card;
        self.hovered_card = hovered_card;
        let next_rect = HitList::new(&layout.controls)
            .last_at_where(x, y, |hit| layout.control_visible(*hit, x, y))
            .map(|(r, _)| *r);
        let rect_changed = self.hover_rect != next_rect;
        self.hover_rect = next_rect;
        let next = layout.hit(x, y).map(|hit| match hit {
            Hit::OpacityTrack(_) => Hit::OpacityTrack(0.0),
            Hit::FontSizeTrack(_) => Hit::FontSizeTrack(0.0),
            Hit::CornerRadiusTrack(_) => Hit::CornerRadiusTrack(0.0),
            _ => hit,
        });
        if next == self.hover {
            return bar_changed || card_changed || keyboard_changed || rect_changed;
        }
        self.tooltip.pointer(self.hover, next);
        self.hover = next;
        true
    }

    /// 宿主的鼠标处理可在按下时调用这里，让滑块拖动在第一次指针移动
    /// 落在原滑块之外时也能正常工作。
    pub fn pointer_down(&mut self, layout: &Layout, x: f32, y: f32) -> bool {
        self.tooltip.dismiss();
        if self.confirm_cancel || self.confirm_delete.is_some() {
            return false;
        }
        if studio::begin(self, layout, x, y) {
            return true;
        }
        if layout.hit(x, y) == Some(Hit::PreviewMap) {
            self.commit_focused_field();
            if matches!(self.focus_field, Some(Field::CardX | Field::CardY)) {
                self.focus_field = None;
            }
            self.preview_drag = true;
            self.focused = Some(Hit::PreviewMap);
            self.apply_preview_drag(layout, x, y);
            return true;
        }
        if let Some(
            hit @ (Hit::OpacityTrack(_) | Hit::FontSizeTrack(_) | Hit::CornerRadiusTrack(_)),
        ) = layout.hit(x, y)
        {
            self.slider_drag = Some(match hit {
                Hit::OpacityTrack(_) => 0,
                Hit::FontSizeTrack(_) => 1,
                _ => 2,
            });
            self.activate(hit);
            return true;
        }
        if let Some(Hit::EditPreference(field)) = layout.hit(x, y) {
            if self.focus_field != Some(field) {
                self.activate(Hit::EditPreference(field));
            }
            if let Some((r, _)) = layout
                .controls
                .iter()
                .find(|(_, h)| *h == Hit::EditPreference(field))
            {
                if self.focus_field != Some(field) {
                    return true;
                }
                let r = geometry::preference_text_rect(*r, field);
                self.preference_text
                    .click(x - r.left - geometry::preference_text_padding(field), false);
                self.field_dragging = true;
                return true;
            }
        }
        if self.selected_card.is_some() && layout.card_name.contains(x, y) {
            self.activate(Hit::CardName);
            self.card_name
                .click(x - layout.card_name.left - 10.0, false);
            self.field_dragging = true;
            return true;
        }
        if self.focus_field == Some(Field::PageName) && layout.page_name.contains(x, y) {
            self.activate(Hit::PageName);
            self.page_name
                .click(x - layout.page_name.left - 10.0, false);
            self.field_dragging = true;
            return true;
        }
        let bars = self.bars(layout);
        let Some((target, offset)) = self.scrollbar.begin(&bars, x, y) else {
            return false;
        };
        self.set_scroll(target, offset, layout);
        true
    }

    pub fn pointer_up(&mut self) -> bool {
        if self.studio_editor.drag.take().is_some() {
            return true;
        }
        let changed = self.scrollbar.end();
        let preview_was_dragging = std::mem::replace(&mut self.preview_drag, false);
        let had_guides = !self.snap_guides.is_empty();
        self.snap_guides.clear();
        self.field_dragging = false;
        self.slider_drag = None;
        changed || preview_was_dragging || had_guides
    }

    pub fn dragging(&self) -> bool {
        self.studio_editor.drag.is_some()
            || self.slider_drag.is_some()
            || self.preview_drag
            || self.field_dragging
            || self.scrollbar.dragging()
    }

    pub fn wheel(&mut self, layout: &Layout, x: f32, y: f32, pixels: f32) -> bool {
        // Scrolling changes which control is under the pointer; wait for a fresh hover.
        self.clear_pointer();
        if self.editor_tab == 2 && studio::scroll_picker(self, layout.right_body, pixels) {
            return true;
        }
        if self.confirm_cancel || self.confirm_delete.is_some() {
            return false;
        }
        if let Some(hit) = layout.hit(x, y) {
            let delta = if pixels > 0.0 { 1 } else { -1 };
            match hit {
                Hit::Preference(
                    setting @ (preferences::Setting::TabsRatio
                    | preferences::Setting::Padding
                    | preferences::Setting::HeadingSize
                    | preferences::Setting::Columns
                    | preferences::Setting::Rows
                    | preferences::Setting::GridHeight),
                    _,
                ) => {
                    preferences::change(self, setting, delta);
                    return true;
                }
                Hit::OpacityTrack(_) => {
                    self.activate(Hit::Opacity(delta));
                    return true;
                }
                Hit::FontSizeTrack(_) => {
                    self.activate(Hit::FontSize(delta));
                    return true;
                }
                Hit::CornerRadiusTrack(_) => {
                    self.activate(Hit::CornerRadius(delta));
                    return true;
                }
                _ => {}
            }
        }
        let amount = if pixels.abs() > 1.0 {
            pixels
        } else {
            pixels * 36.0
        };
        if layout.cards_body.contains(x, y) {
            self.cards_scroll =
                ScrollState::from_max(layout.cards_max_scroll).clamp(self.cards_scroll - amount);
            return true;
        }
        if layout.modules_body.contains(x, y) {
            self.modules_scroll = ScrollState::from_max(layout.modules_max_scroll)
                .clamp(self.modules_scroll - amount);
            return true;
        }
        if layout.options_body.contains(x, y) {
            self.options_scroll = ScrollState::from_max(layout.options_max_scroll)
                .clamp(self.options_scroll - amount);
            return true;
        }
        if layout.page_tabs.contains(x, y) {
            self.page_scroll =
                ScrollState::from_max(layout.pages_max_scroll).clamp(self.page_scroll - amount);
            return true;
        }
        false
    }

    pub(super) fn set_scroll(&mut self, target: ScrollTarget, offset: f32, layout: &Layout) {
        match target {
            ScrollTarget::Cards => {
                self.cards_scroll = ScrollState::from_max(layout.cards_max_scroll).clamp(offset)
            }
            ScrollTarget::Modules => {
                self.modules_scroll = ScrollState::from_max(layout.modules_max_scroll).clamp(offset)
            }
            ScrollTarget::Options => {
                self.options_scroll = ScrollState::from_max(layout.options_max_scroll).clamp(offset)
            }
            ScrollTarget::Pages => {
                self.page_scroll = ScrollState::from_max(layout.pages_max_scroll).clamp(offset)
            }
        }
    }

    pub fn key(&mut self, key: u16, shift: bool, ctrl: bool) -> Option<Action> {
        if self.studio_editor.picker.is_some() {
            studio::picker_key(self, key, shift);
            return None;
        }
        if self.confirm_delete.is_some() {
            return match key {
                27 => self.activate(Hit::CancelDelete),
                9 => {
                    self.move_focus(shift);
                    None
                }
                13 | 32 => self.activate(
                    self.focused
                        .filter(|h| matches!(h, Hit::CancelDelete | Hit::ConfirmDelete))
                        .unwrap_or(Hit::CancelDelete),
                ),
                _ => None,
            };
        }
        if self.confirm_cancel {
            return match key {
                0x1b => self.activate(Hit::DismissCancel),
                0x09 => {
                    self.move_focus(shift);
                    None
                }
                0x0d | 0x20 => self.activate(
                    self.focused
                        .filter(|h| matches!(h, Hit::DismissCancel | Hit::ConfirmCancel))
                        .unwrap_or(Hit::DismissCancel),
                ),
                _ => None,
            };
        }
        self.commit_focused_field();
        if self.editor_tab == 2 && self.focus_field.is_none() {
            let c = match (key, ctrl, shift) {
                (90, true, false) => Some(studio::Command::Undo),
                (90, true, true) | (89, true, _) => Some(studio::Command::Redo),
                (68, true, _) => Some(studio::Command::Duplicate),
                (46, false, _) => Some(studio::Command::Delete),
                _ => None,
            };
            if let Some(c) = c {
                studio::command(self, c);
                return None;
            }
        }
        if self.focus_field.is_none() && !self.confirm_cancel && self.confirm_delete.is_none() {
            let delta = match key {
                0x25 | 0x28 => Some(-1),
                0x26 | 0x27 => Some(1),
                _ => None,
            };
            if let Some(delta) = delta {
                match self.focused {
                    Some(Hit::OpacityTrack(_)) => return self.activate(Hit::Opacity(delta)),
                    Some(Hit::FontSizeTrack(_)) => return self.activate(Hit::FontSize(delta)),
                    Some(Hit::CornerRadiusTrack(_)) => {
                        return self.activate(Hit::CornerRadius(delta))
                    }
                    _ => {}
                }
            }
        }
        match key {
            0x1b => {
                if self.reject_invalid_geometry() {
                    return None;
                }
                if self.creating.take().is_some() {
                    return None;
                }
                if self.confirm_delete.is_some() {
                    self.confirm_delete = None;
                    return None;
                }
                if self.focus_field.is_some() {
                    self.focus_field = None;
                    return None;
                }
                if self.confirm_cancel {
                    self.confirm_cancel = false;
                    self.focused = Some(Hit::Cancel);
                    return None;
                }
                if self.module_switcher_open {
                    self.module_switcher_open = false;
                    return None;
                }
                if self.embedded {
                    return None;
                }
                if self.dirty {
                    self.confirm_cancel = true;
                    self.focused = Some(Hit::DismissCancel);
                    return None;
                }
                return Some(Action::Cancel);
            }
            0x09 => {
                self.move_focus(shift);
                return None;
            }
            0x0d => {
                if self.reject_invalid_geometry() {
                    return None;
                }
                if self.focus_field.is_some() {
                    let _ = self
                        .focused_field_mut()
                        .map(|field| field.key(key, shift, ctrl));
                    self.commit_focused_field();
                    self.focus_field = None;
                    return None;
                }
                if let Some(target) = self.focused {
                    if matches!(
                        target,
                        Hit::OpacityTrack(_) | Hit::FontSizeTrack(_) | Hit::CornerRadiusTrack(_)
                    ) {
                        return None;
                    }
                    return self.activate(target);
                }
                return None;
            }
            0x2e => {
                if self.focus_field.is_some() {
                    let _ = self
                        .focused_field_mut()
                        .map(|field| field.key(key, shift, ctrl));
                    self.commit_focused_field();
                    return None;
                }
                if let Some(Hit::Card(i)) = self.focused {
                    self.confirm_delete = Some(DeleteTarget::Card(i));
                    self.focused = Some(Hit::CancelDelete);
                } else if let Some(Hit::Page(i)) = self.focused {
                    self.confirm_delete = Some(DeleteTarget::Page(i));
                    self.focused = Some(Hit::CancelDelete);
                }
                return None;
            }
            _ => {}
        }
        if ctrl && key == b'S' as u16 {
            return self.activate(Hit::SaveKeepOpen);
        }
        if self.focus_field.is_some() {
            let result = self
                .focused_field_mut()
                .map(|f| f.key(key, shift, ctrl))
                .unwrap_or(FieldKey::Ignored);
            if matches!(result, FieldKey::Cancel) {
                self.focus_field = None;
            }
            self.commit_focused_field();
            return None;
        }
        match key {
            0x71 if self.selected_page.is_some() => {
                self.focus_field = Some(Field::PageName);
                self.page_name.buffer.select_all();
            }
            0x25 => self.move_focus(true),
            0x27 => self.move_focus(false),
            0x26 => self.move_focus(true),
            0x28 => self.move_focus(false),
            k if ctrl && k == b'D' as u16 => match self.focused {
                Some(Hit::Card(index)) => self.duplicate_card(index),
                Some(Hit::Page(index)) => self.duplicate_page(index),
                _ => {}
            },
            k if ctrl && k == b'S' as u16 => return self.activate(Hit::SaveKeepOpen),
            _ => {}
        }
        None
    }

    pub fn char(&mut self, character: char) -> bool {
        let changed = self
            .focused_field_mut()
            .map(|f| f.char(character))
            .unwrap_or(false);
        if changed {
            self.commit_focused_field();
        }
        changed
    }
}
