use super::*;

impl App {
    pub(in crate::app) fn table_quick_add_rects(&self) -> Vec<(usize, Rect, Rect)> {
        if self.content() != MainContent::Document
            || self.doc_lens_mindmap_active()
            || self.doc_lens_presentation_active()
        {
            return Vec::new();
        }
        let pointer = self.window_motion.pointer_pos.or(self.block_pointer);
        let editing_table = self.table_editing.as_ref().and_then(|edit| {
            self.doc
                .parsed()
                .blocks
                .iter()
                .find(|blk| {
                    matches!(blk.block, crate::ui::document::Block::Table { .. })
                        && blk.start <= edit.cell.range.start
                        && edit.cell.range.start <= blk.end
                })
                .map(|blk| blk.start)
        });
        let scroll = self.shell.active_scroll();
        let mut out = Vec::new();
        for (start, rect, has_hscroll) in self.doc.table_visual_frames(self.editor_area, scroll) {
            let header_h = self
                .doc
                .layout_lines()
                .iter()
                .find(|line| {
                    matches!(
                        line.decoration,
                        crate::ui::document::Decoration::TableRow { .. }
                    ) && self
                        .doc
                        .parsed()
                        .blocks
                        .get(line.block)
                        .is_some_and(|b| b.start == start)
                })
                .map(|line| line.height)
                .unwrap_or(36.0)
                .min(rect.height());
            let row_top = rect.bottom + if has_hscroll { 15.0 } else { 2.0 };
            let add_row = Rect::from_size(rect.left, row_top, rect.width(), 20.0);
            let col_left = (rect.right + 3.0).min((self.editor_area.right - 21.0).max(rect.left));
            let add_col = Rect::from_size(col_left, rect.top, 20.0, header_h);
            let hovered = pointer.is_some_and(|(mx, my)| {
                let in_table_or_bottom = mx >= rect.left - 8.0
                    && mx <= rect.right + 4.0
                    && my >= rect.top - 4.0
                    && my <= add_row.bottom + 6.0;
                let in_add_col = mx >= rect.right - 2.0
                    && mx <= add_col.right + 4.0
                    && my >= add_col.top - 4.0
                    && my <= add_col.bottom + 4.0;
                in_table_or_bottom || in_add_col
            });
            if editing_table == Some(start) || hovered {
                out.push((start, add_row, add_col));
            }
        }
        out
    }

    pub(in crate::app) fn hover_table_quick_add(&self, x: f32, y: f32) -> bool {
        self.editor_area.contains(x, y)
            && self
                .table_quick_add_rects()
                .into_iter()
                .any(|(_, r, c)| r.contains(x, y) || c.contains(x, y))
    }

    pub(in crate::app) fn click_table_quick_add(&mut self, x: f32, y: f32) -> bool {
        if !self.editor_area.contains(x, y) {
            return false;
        }
        let hit = self
            .table_quick_add_rects()
            .into_iter()
            .find_map(|(start, add_row, add_col)| {
                if add_row.contains(x, y) {
                    Some((start, false))
                } else if add_col.contains(x, y) {
                    Some((start, true))
                } else {
                    None
                }
            });
        let Some((table_start, is_col)) = hit else {
            return false;
        };
        if !self.commit_table_cell() {
            return true;
        }
        let next_offset = self.shell.active_buffer_mut().and_then(|buffer| {
            if is_col {
                table_edit::append_column_at_table(buffer, table_start)
            } else {
                table_edit::append_row_at_table(buffer, table_start)
            }
        });
        if let Some(offset) = next_offset {
            self.after_doc_edit(true);
            self.focus_table_cell_at_offset(offset);
            if is_col {
                if let Some(edit) = self.table_editing.as_mut() {
                    edit.field.select_all();
                }
            }
        }
        true
    }

    pub(in crate::app) fn on_table_picker_down(&mut self, x: f32, y: f32) -> bool {
        let Some(picker) = self.overlays.table_picker.as_mut() else {
            return false;
        };
        if let Some((rows, cols)) = picker.grid_hit(x, y) {
            picker.rows = rows;
            picker.cols = cols;
            picker.dragging = true;
            self.drag = Some(Drag {
                target: DragTarget::TablePickerSelect,
                grab_offset: 0.0,
            });
            self.invalidate_main();
            return true;
        }
        let quick = picker.quick_rect().contains(x, y);
        self.overlays.table_picker = None;
        if quick {
            self.insert_editor_table(3, 3);
        } else {
            self.invalidate_main();
        }
        true
    }

    pub(in crate::app) fn on_table_picker_move(&mut self, x: f32, y: f32) -> bool {
        let Some(picker) = self.overlays.table_picker.as_mut() else {
            return false;
        };
        picker.hover(x, y)
    }

    pub(in crate::app) fn on_table_picker_up(&mut self, x: f32, y: f32) -> bool {
        if self
            .overlays
            .table_picker
            .as_ref()
            .is_none_or(|p| !p.dragging)
        {
            return false;
        }
        let Some(mut picker) = self.overlays.table_picker.take() else {
            return false;
        };
        let _ = picker.drag_to(x, y);
        picker.dragging = false;
        self.insert_editor_table(picker.rows, picker.cols);
        true
    }
}
