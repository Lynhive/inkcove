//! 公式源码在独立输入框内就地编辑，绕开富文本原子映射。
use super::*;
use crate::ui::math_editor::{self as math, Formula};

pub(super) struct Editing {
    tab: u64,
    buffer: u64,
    revision: u64,
    formula: Formula,
    original: String,
    initial: String,
    pub field: TextField,
}

impl App {
    pub(super) fn math_multiline_focused(&self) -> bool {
        self.focus == Focus::Math
            && self
                .math_editing
                .as_ref()
                .is_some_and(|edit| edit.formula.display)
    }

    pub(super) fn begin_math_edit(
        &mut self,
        range: std::ops::Range<usize>,
        _tex: &str,
        display: bool,
    ) {
        if !self.commit_math() {
            return;
        }
        let Some(tab) = self.shell.active() else {
            return;
        };
        let Some(buffer) = tab.buffer() else { return };
        let Some(formula) = math::formula(buffer.text(), range, display) else {
            return;
        };
        let initial = buffer.text()[formula.body.clone()].replace("\r\n", "\n");
        let mut field = TextField::new("").with_text(&initial);
        field.style = TextStyle::DocumentMono;
        self.math_editing = Some(Editing {
            tab: tab.id,
            buffer: buffer.identity(),
            revision: buffer.revision(),
            original: buffer.text()[formula.range.clone()].to_owned(),
            initial,
            formula,
            field,
        });
        let end = self.math_editing.as_ref().unwrap().formula.range.end;
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.set_cursor(end, false);
        }
        self.focus = Focus::Math;
        self.editor_engaged = false;
        self.editor_ai.invalidate();
    }

    pub(super) fn commit_math(&mut self) -> bool {
        let Some(mut edit) = self.math_editing.take() else {
            return true;
        };
        edit.field.buffer.cancel_composition();
        let value = edit.field.text();
        let mut changed = false;
        if value != edit.initial {
            let Some(buffer) = self
                .shell
                .tabs_mut()
                .iter_mut()
                .find(|tab| tab.id == edit.tab)
                .and_then(|tab| tab.buffer_mut())
                .filter(|buffer| {
                    buffer.identity() == edit.buffer
                        && buffer.revision() == edit.revision
                        && buffer.text().get(edit.formula.range.clone())
                            == Some(edit.original.as_str())
                })
            else {
                if self.focus == Focus::Math {
                    self.focus = Focus::Main;
                    self.editor_engaged = false;
                }
                if self
                    .drag
                    .is_some_and(|drag| drag.target == DragTarget::MathSelect)
                {
                    self.drag = None;
                }
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.formula.source_changed"),
                );
                return true;
            };
            changed = math::replace(buffer, &edit.formula, value);
        }
        if self.focus == Focus::Math {
            self.focus = Focus::Main;
            self.editor_engaged = self.shell.active_tab_id() == Some(edit.tab)
                && self.content() == MainContent::Document;
        }
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::MathSelect)
        {
            self.drag = None;
        }
        if changed {
            self.doc.invalidate();
            self.source.invalidate();
            self.invalidate_workspace_panes();
            self.status_bar.invalidate_word_count();
            self.schedule_autosave();
            if self.shell.active_tab_id() == Some(edit.tab)
                && self.content() == MainContent::Document
            {
                self.after_doc_edit(false);
            }
        }
        true
    }

    pub(super) fn cancel_math_edit(&mut self) {
        self.math_editing = None;
        self.drag = None;
        self.focus = Focus::Main;
        self.editor_engaged = true;
    }

    fn math_edit_anchor(&self) -> Option<Rect> {
        let edit = self.math_editing.as_ref()?;
        let tab = self.shell.active().filter(|tab| tab.id == edit.tab)?;
        let buffer = tab.buffer().filter(|buffer| {
            buffer.identity() == edit.buffer && buffer.revision() == edit.revision
        })?;
        self.doc.math_rect(
            self.editor_area,
            buffer.text(),
            tab.scroll,
            edit.formula.range.clone(),
        )
    }

    pub(super) fn math_edit_rect(&self) -> Option<Rect> {
        let edit = self.math_editing.as_ref()?;
        let anchor = self.math_edit_anchor()?;
        let area = self.editor_area;
        let column_left = area.left + crate::ui::editor_preferences::current().padding_left;
        let column_right = (column_left + crate::ui::document::content_width(area)).min(area.right);
        let available = (column_right - column_left).max(1.0);
        let width = if edit.formula.display {
            available
        } else {
            (crate::ui::text::measure(&edit.field.buffer.display_text().0, edit.field.style) + 24.0)
                .max(96.0)
                .max(anchor.width())
                .min(available)
        };
        let left = anchor.left.min(column_right - width).max(column_left);
        let height = if edit.formula.display {
            edit.field
                .multiline_height(width)
                .max(anchor.height())
                .clamp(40.0, 220.0)
        } else {
            anchor.height().max(edit.field.style.line_height() + 4.0)
        }
        .min(area.height().max(1.0));
        let top = anchor
            .top
            .max(area.top)
            .min((area.bottom - height).max(area.top));
        Some(Rect::from_size(left, top, width, height))
    }

    pub(super) fn math_preview_rect(&self, field_rect: Rect) -> Option<Rect> {
        let edit = self.math_editing.as_ref()?;
        let area = self.editor_area;
        if area.is_empty() {
            return None;
        }
        let column_left = area.left + crate::ui::editor_preferences::current().padding_left;
        let column_right = (column_left + crate::ui::document::content_width(area)).min(area.right);
        let available = (column_right - column_left).max(1.0);
        let card_width = if edit.formula.display {
            field_rect.width()
        } else {
            field_rect.width().max(260.0).min(available)
        };
        let left = field_rect
            .left
            .min(column_right - card_width)
            .max(column_left);
        let tex = edit.field.buffer.display_text().0;
        let card_height = math::preview_card_height(&tex, card_width, edit.formula.display)
            .min((area.height() * 0.48).max(56.0));
        let gap = 6.0;
        let below_top = field_rect.bottom + gap;
        let top = if below_top + card_height <= area.bottom - 4.0
            || field_rect.top - gap - card_height < area.top + 4.0
        {
            below_top.min((area.bottom - card_height).max(area.top))
        } else {
            field_rect.top - gap - card_height
        };
        Some(Rect::from_size(left, top, card_width, card_height))
    }

    pub(super) fn paint_math_edit(&mut self, _area: Rect, p: &Palette) {
        self.reconcile_math_editing();
        let Some(rect) = self.math_edit_rect() else {
            return;
        };
        let Some(anchor) = self.math_edit_anchor() else {
            return;
        };
        let preview_rect = self.math_preview_rect(rect);
        let Some(edit) = self.math_editing.as_mut() else {
            return;
        };
        self.list.push_clip(self.editor_area);
        self.list.rect(anchor, p.area_main_default);
        if edit.formula.display {
            edit.field.paint_multiline_with_look(
                &mut self.list,
                rect,
                self.focus == Focus::Math,
                p,
                FieldLook::inline(p),
            );
        } else {
            edit.field.paint(
                &mut self.list,
                rect,
                self.focus == Focus::Math,
                p,
                FieldLook::inline(p),
            );
        }
        if let Some(preview_rect) = preview_rect {
            let shown = edit.field.buffer.display_text().0.into_owned();
            math::paint_live_preview_card(
                &mut self.list,
                preview_rect,
                &shown,
                edit.formula.display,
                p,
            );
        }
        self.list.pop_clip();
    }

    pub(super) fn reconcile_math_editing(&mut self) {
        let stale = self.math_editing.as_ref().is_some_and(|edit| {
            self.shell.active_tab_id() != Some(edit.tab)
                || self.content() != MainContent::Document
                || self.focus != Focus::Math
                || self
                    .shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .is_none_or(|buffer| {
                        buffer.identity() != edit.buffer || buffer.revision() != edit.revision
                    })
        });
        if stale {
            self.commit_math();
        }
    }

    pub(super) fn math_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let rect = self.math_edit_rect();
        let Some(edit) = self.math_editing.as_mut() else {
            return false;
        };
        if key == 13 && edit.field.buffer.composition().is_some() {
            return true;
        }
        if edit.formula.display && key == 9 && !ctrl {
            edit.field.buffer.indent_lines(None, shift);
            if let Some(rect) = rect {
                edit.field.sync_multiline_scroll(rect);
            }
            return true;
        }
        let should_submit = if edit.formula.display {
            key == 13 && ctrl
        } else {
            key == 9 || key == 13
        };
        let result = if should_submit {
            FieldKey::Submit
        } else if edit.formula.display && key != 27 {
            let res = match rect {
                Some(rect) => edit.field.multiline_key(rect, key, shift, ctrl),
                None if key == 13 && !ctrl => {
                    edit.field.buffer.insert("\n");
                    FieldKey::Edited
                }
                None => edit.field.key(key, shift, ctrl),
            };
            if res == FieldKey::Edited {
                if let Some(rect) = rect {
                    edit.field.sync_multiline_scroll(rect);
                }
            }
            res
        } else {
            edit.field.key(key, shift, ctrl)
        };
        match result {
            FieldKey::Submit => {
                self.commit_math();
            }
            FieldKey::Cancel => self.cancel_math_edit(),
            FieldKey::Edited => {}
            FieldKey::Ignored => return false,
        }
        true
    }

    pub(super) fn math_pointer(&mut self, x: f32, y: f32, extend: bool) -> bool {
        let Some(rect) = self.math_edit_rect() else {
            return false;
        };
        let preview_rect = self.math_preview_rect(rect);
        if extend || rect.contains(x, y) {
            let edit = self.math_editing.as_mut().unwrap();
            if edit.formula.display {
                edit.field.multiline_select(rect, x, y, extend);
            } else {
                edit.field.click(
                    x - rect.left
                        - FieldLook::inline(&theme::configured_palette(self.state.dark))
                            .padding_left,
                    extend,
                );
            }
            self.focus = Focus::Math;
            self.drag = Some(Drag {
                target: DragTarget::MathSelect,
                grab_offset: 0.0,
            });
            true
        } else if preview_rect.is_some_and(|pr| pr.contains(x, y)) {
            self.focus = Focus::Math;
            true
        } else {
            !self.commit_math()
        }
    }
}
