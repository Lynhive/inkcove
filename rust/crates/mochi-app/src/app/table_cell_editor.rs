//! 处理数据表单元格编辑的开始和提交。
use super::*;

impl App {
    pub(super) fn enter_after_table_cell(&mut self) -> bool {
        self.finish_table_cell(true)
    }

    pub(super) fn focus_table_cell_at_offset(&mut self, offset: usize) {
        let Some(text) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
        else {
            return;
        };
        let cell = self
            .doc
            .table_cells(self.editor_area, &text, self.shell.active_scroll())
            .into_iter()
            .find(|cell| cell.range.start <= offset && offset <= cell.range.end);
        if let Some(cell) = cell {
            let x = cell.rect.left + 12.0;
            self.begin_table_cell(cell, x);
            self.invalidate_main();
        } else {
            self.pending_table_cell = Some(offset);
            self.invalidate_main();
        }
    }

    pub(super) fn advance_table_cell_row_on_enter(&mut self) {
        let Some((old_start, prev_rect)) = self
            .table_editing
            .as_ref()
            .map(|e| (e.cell.range.start, e.cell.rect))
        else {
            return;
        };
        let pipe_pos = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| table_edit::grid_position(b.text(), old_start));
        let table_start = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
            crate::ui::document::parse_ranged(b.text())
                .blocks
                .into_iter()
                .find(|blk| {
                    matches!(blk.block, crate::ui::document::Block::Table { .. })
                        && blk.start <= old_start
                        && old_start <= blk.end
                })
                .map(|blk| blk.start)
        });

        if !self.commit_table_cell() {
            return;
        }

        if let Some(pos) = pipe_pos {
            let current_at = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                table_edit::cell_offset_at(b.text(), pos.table_start, pos.row, pos.col)
            });
            let Some(current_at) = current_at else {
                return;
            };
            if pos.row + 1 < pos.row_count {
                if let Some(next_offset) =
                    self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                        table_edit::cell_offset_at(b.text(), pos.table_start, pos.row + 1, pos.col)
                    })
                {
                    self.focus_table_cell_at_offset(next_offset);
                }
                return;
            }
            let trailing_empty = pos.row >= 2
                && self
                    .shell
                    .active()
                    .and_then(|t| t.buffer())
                    .and_then(|b| table_edit::grid_position(b.text(), current_at))
                    .is_some_and(|after| after.row_is_empty);
            if trailing_empty {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let _ = table_edit::apply(buffer, current_at, table_edit::Action::DeleteRow);
                    let _ = table_edit::apply(
                        buffer,
                        pos.table_start,
                        table_edit::Action::ParagraphAfter,
                    );
                }
                self.focus = Focus::Main;
                self.editor_engaged = true;
                self.after_doc_edit(true);
                return;
            }
            let new_offset = self
                .shell
                .active_buffer_mut()
                .and_then(|buffer| table_edit::insert_row(buffer, current_at, true));
            if let Some(next_offset) = new_offset {
                self.after_doc_edit(true);
                self.focus_table_cell_at_offset(next_offset);
            }
            return;
        }

        // HTML `<table>`：在同表内寻找当前格正下方的下一行同列单元格
        if let Some(t_start) = table_start {
            let next = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                let parsed = crate::ui::document::parse_ranged(b.text());
                let tbl = parsed.blocks.iter().find(|blk| blk.start == t_start)?;
                self.doc
                    .table_cells(self.editor_area, b.text(), self.shell.active_scroll())
                    .into_iter()
                    .filter(|c| tbl.start <= c.range.start && c.range.end <= tbl.end)
                    .filter(|c| {
                        c.rect.top >= prev_rect.bottom - 2.0
                            && c.rect.left < prev_rect.right
                            && c.rect.right > prev_rect.left
                    })
                    .min_by(|a, b| a.rect.top.total_cmp(&b.rect.top))
            });
            if let Some(cell) = next {
                let x = cell.rect.left + 12.0;
                self.begin_table_cell(cell, x);
            }
        }
    }

    pub(super) fn advance_table_cell_on_tab(&mut self, shift: bool) {
        let Some(old_start) = self.table_editing.as_ref().map(|e| e.cell.range.start) else {
            return;
        };
        let snapshot = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
            let text = b.text();
            let parsed = crate::ui::document::parse_ranged(text);
            let tbl = parsed.blocks.iter().find(|blk| {
                matches!(blk.block, crate::ui::document::Block::Table { .. })
                    && blk.start <= old_start
                    && old_start <= blk.end
            })?;
            let cells: Vec<_> = self
                .doc
                .table_cells(self.editor_area, text, self.shell.active_scroll())
                .into_iter()
                .filter(|c| tbl.start <= c.range.start && c.range.end <= tbl.end)
                .collect();
            let idx = cells.iter().position(|c| c.range.start == old_start)?;
            let pipe_pos = table_edit::grid_position(text, old_start);
            Some((tbl.start, idx, pipe_pos))
        });

        if !self.commit_table_cell() {
            return;
        }
        let Some((t_start, idx, pipe_pos)) = snapshot else {
            return;
        };
        let cells: Vec<_> = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| {
                let parsed = crate::ui::document::parse_ranged(b.text());
                let tbl = parsed.blocks.iter().find(|blk| blk.start == t_start)?;
                Some(
                    self.doc
                        .table_cells(self.editor_area, b.text(), self.shell.active_scroll())
                        .into_iter()
                        .filter(|c| tbl.start <= c.range.start && c.range.end <= tbl.end)
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();

        if shift {
            if let Some(cell) = cells.get(idx.saturating_sub(1)).cloned() {
                let x = cell.rect.left + 12.0;
                self.begin_table_cell(cell, x);
            }
            return;
        }

        if let Some(cell) = cells.get(idx + 1).cloned() {
            let x = cell.rect.left + 12.0;
            self.begin_table_cell(cell, x);
            return;
        }

        // 停在表格最后一格按 Tab：自动在表尾续建一行并落入新行第 1 列（对齐 Notion / Typora）
        if let Some(pos) = pipe_pos {
            let new_offset = self.shell.active_buffer_mut().and_then(|buffer| {
                let anchor =
                    table_edit::cell_offset_at(buffer.text(), pos.table_start, pos.row, pos.col)?;
                table_edit::append_row_first_cell(buffer, anchor)
            });
            if let Some(offset) = new_offset {
                self.after_doc_edit(true);
                self.focus_table_cell_at_offset(offset);
            }
        }
    }

    pub(super) fn drag_table_cell_selection(&mut self, x: f32, y: f32) -> bool {
        let Some((cell_start, cell_rect, had_multi)) = self
            .table_editing
            .as_ref()
            .map(|e| (e.cell.range.start, e.cell.rect, e.multi_range.is_some()))
        else {
            return false;
        };
        if let Some(edit) = self.table_editing.as_mut() {
            edit.click(x, y, true);
        }
        if cell_rect.contains(x, y) {
            if had_multi {
                if let Some(edit) = self.table_editing.as_mut() {
                    edit.multi_range = None;
                    edit.multi_rects.clear();
                }
            }
            return true;
        }
        let anchor_and_cells = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
            let pos = table_edit::grid_position(b.text(), cell_start)?;
            let (_, _, cells) = self.table_grid_cells(pos.table_start)?;
            Some(((pos.row, pos.col), cells))
        });
        let Some((anchor_rc, cells)) = anchor_and_cells else {
            return true;
        };
        let target_rc = cells
            .iter()
            .find(|(r, c, cell)| (*r, *c) != anchor_rc && cell.rect.contains(x, y))
            .map(|(r, c, _)| (*r, *c))
            .or_else(|| {
                if !had_multi {
                    return None;
                }
                cells
                    .iter()
                    .min_by(|(_, _, a), (_, _, b)| {
                        rect_dist_sq(a.rect, x, y).total_cmp(&rect_dist_sq(b.rect, x, y))
                    })
                    .map(|(r, c, _)| (*r, *c))
            });
        if let Some(target) = target_rc {
            if let Some(edit) = self.table_editing.as_mut() {
                if target == anchor_rc {
                    edit.multi_range = None;
                    edit.multi_rects.clear();
                } else {
                    edit.multi_range = Some((anchor_rc, target));
                }
            }
            self.refresh_table_multi_rects();
        }
        true
    }

    pub(super) fn begin_table_cell(&mut self, cell: table_edit::Cell, x: f32) {
        let y = cell.rect.top + 12.0;
        self.begin_table_cell_at_inner(cell, x, y, false);
    }

    pub(super) fn begin_table_cell_at(&mut self, cell: table_edit::Cell, x: f32, y: f32) {
        self.begin_table_cell_at_inner(cell, x, y, shift_down());
    }

    pub(super) fn shift_click_table_cell_at(&mut self, cell: table_edit::Cell, x: f32, y: f32) {
        self.begin_table_cell_at_inner(cell, x, y, true);
    }

    fn begin_table_cell_at_inner(&mut self, cell: table_edit::Cell, x: f32, y: f32, shift: bool) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let Some((value, table_dims, shift_multi)) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|buffer| {
                let text = buffer.text();
                let value = text.get(cell.range.clone())?.to_owned();
                let new_pos = table_edit::grid_position(text, cell.range.start);
                let dims = new_pos
                    .as_ref()
                    .map(|p| (p.row_count, p.col_count))
                    .unwrap_or((1, 1));
                let shift_multi = if shift {
                    let prev_at = self
                        .table_editing
                        .as_ref()
                        .map(|e| e.cell.range.start)
                        .unwrap_or_else(|| buffer.cursor());
                    let prev_pos = table_edit::grid_position(text, prev_at);
                    match (prev_pos, new_pos) {
                        (Some(p1), Some(p2))
                            if p1.table_start == p2.table_start
                                && (p1.row, p1.col) != (p2.row, p2.col) =>
                        {
                            Some(((p1.row, p1.col), (p2.row, p2.col)))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                Some((value, dims, shift_multi))
            })
        else {
            return;
        };
        let original = value.clone();
        let initial = match &cell.html_content {
            Some(content) => content.text.clone(),
            None => table_edit::decode(&value),
        };
        let mut field = TextField::new("");
        field.style = TextStyle::Table;
        field.set_text(&initial);
        let mut edit = table_edit::Editing {
            path,
            cell,
            original,
            initial,
            field,
            multi_range: None,
            multi_rects: Vec::new(),
            table_dims,
        };
        edit.click(x, y, false);
        self.table_editing = Some(edit);
        self.focus = Focus::TableCell;
        self.editor_engaged = false;
        if let Some(range) = shift_multi {
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_range = Some(range);
            }
            self.refresh_table_multi_rects();
        }
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn table_grid_cells(
        &self,
        table_start: usize,
    ) -> Option<(usize, usize, Vec<(usize, usize, table_edit::Cell)>)> {
        let buffer = self.shell.active()?.buffer()?;
        let text = buffer.text();
        let parsed = crate::ui::document::parse_ranged(text);
        let tbl = parsed.blocks.iter().find(|blk| {
            blk.start == table_start
                && matches!(blk.block, crate::ui::document::Block::Table { .. })
        })?;
        let (fallback_rows, fallback_cols) = match &tbl.block {
            crate::ui::document::Block::Table { rows, .. } => {
                (rows.len().max(1), rows.first().map_or(1, Vec::len).max(1))
            }
            _ => (1, 1),
        };
        let raw_cells: Vec<_> = self
            .doc
            .table_cells(self.editor_area, text, self.shell.active_scroll())
            .into_iter()
            .filter(|c| tbl.start <= c.range.start && c.range.end <= tbl.end)
            .collect();
        let mut row_count = fallback_rows;
        let mut col_count = fallback_cols;
        let mut mapped = Vec::with_capacity(raw_cells.len());
        for (idx, cell) in raw_cells.into_iter().enumerate() {
            if let Some(pos) = table_edit::grid_position(text, cell.range.start) {
                row_count = row_count.max(pos.row_count);
                col_count = col_count.max(pos.col_count);
                mapped.push((pos.row, pos.col, cell));
            } else {
                mapped.push((idx / fallback_cols, idx % fallback_cols, cell));
            }
        }
        Some((row_count, col_count, mapped))
    }

    pub(super) fn refresh_table_multi_rects(&mut self) {
        let Some((cell_start, range)) = self
            .table_editing
            .as_ref()
            .and_then(|e| Some((e.cell.range.start, e.normalized_multi_range()?)))
        else {
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_rects.clear();
            }
            return;
        };
        let info = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
            let pos = table_edit::grid_position(b.text(), cell_start)?;
            let (rows, cols, cells) = self.table_grid_cells(pos.table_start)?;
            let ((r1, c1), (r2, c2)) = range;
            let rects: Vec<Rect> = cells
                .into_iter()
                .filter(|(r, c, _)| r1 <= *r && *r <= r2 && c1 <= *c && *c <= c2)
                .map(|(_, _, cell)| cell.rect)
                .collect();
            Some(((rows, cols), rects))
        });
        if let (Some(((rows, cols), rects)), Some(edit)) = (info, self.table_editing.as_mut()) {
            edit.table_dims = (rows, cols);
            edit.multi_rects = rects;
        }
    }

    pub(super) fn copy_table_multi_range(&mut self, cut: bool) -> bool {
        // SAFETY: 只读查询系统前台或活动窗口句柄，无悬垂指针风险。
        let owner = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        self.copy_table_multi_range_with(cut, |plain, html| {
            platform::copy_payload(owner, plain, html)
        })
    }

    pub(super) fn copy_table_multi_range_with(
        &mut self,
        cut: bool,
        write: impl FnOnce(&str, Option<&str>) -> bool,
    ) -> bool {
        let Some((cell_start, range)) = self
            .table_editing
            .as_ref()
            .and_then(|e| Some((e.cell.range.start, e.normalized_multi_range()?)))
        else {
            return false;
        };
        let payload = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
            let pos = table_edit::grid_position(b.text(), cell_start)?;
            table_edit::subtable_copy_payload(b.text(), pos.table_start, range)
        });
        let Some((tsv, md)) = payload else {
            return false;
        };
        let options = pulldown_cmark::Options::ENABLE_TABLES
            | pulldown_cmark::Options::ENABLE_STRIKETHROUGH
            | pulldown_cmark::Options::ENABLE_TASKLISTS;
        let mut html = String::new();
        pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new_ext(&md, options));
        if !write(&tsv, Some(&html)) {
            return false;
        }
        if cut {
            let _ = self.clear_active_table_multi_range();
        }
        true
    }

    pub(super) fn clear_active_table_multi_range(&mut self) -> bool {
        let Some((cell_start, range)) = self
            .table_editing
            .as_ref()
            .and_then(|e| Some((e.cell.range.start, e.normalized_multi_range()?)))
        else {
            return false;
        };
        let table_start = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| table_edit::grid_position(b.text(), cell_start))
            .map(|p| p.table_start);
        let Some(table_start) = table_start else {
            return false;
        };
        if !self.commit_table_cell() {
            return false;
        }
        let next_offset = self
            .shell
            .active_buffer_mut()
            .and_then(|buffer| table_edit::clear_cell_range(buffer, table_start, range));
        self.after_doc_edit(true);
        if let Some(offset) = next_offset {
            self.focus_table_cell_at_offset(offset);
        }
        true
    }

    pub(super) fn undo_table_multi_range(&mut self, redo: bool) -> bool {
        let Some(has_multi) = self.table_editing.as_ref().map(|e| e.multi_range.is_some()) else {
            return false;
        };
        if !has_multi {
            if redo {
                return false;
            }
            let same_initial = self
                .table_editing
                .as_ref()
                .is_some_and(|e| e.field.text() == e.initial);
            if !same_initial {
                return false;
            }
            if let Some(edit) = self.table_editing.as_mut() {
                if edit.field.buffer.undo() {
                    self.after_field_edit();
                    return true;
                }
            }
        }
        self.table_editing = None;
        let changed = self.shell.active_buffer_mut().is_some_and(|buffer| {
            if redo {
                buffer.redo()
            } else {
                buffer.undo()
            }
        });
        self.focus = Focus::Main;
        self.editor_engaged = true;
        if changed {
            self.after_doc_edit(true);
        } else {
            self.invalidate_main();
        }
        true
    }

    pub(super) fn handle_table_multi_range_key(
        &mut self,
        key: u16,
        shift: bool,
        ctrl: bool,
    ) -> bool {
        if ctrl && !shift && key == 0x41 {
            let dims = self.table_editing.as_ref().and_then(|e| {
                let b = self.shell.active()?.buffer()?;
                let pos = table_edit::grid_position(b.text(), e.cell.range.start)?;
                Some((pos.row_count, pos.col_count))
            });
            if let Some(edit) = self.table_editing.as_mut() {
                if let Some(dims) = dims {
                    edit.table_dims = dims;
                }
                let _ = edit.key(0x41, false, true);
            }
            if self
                .table_editing
                .as_ref()
                .is_some_and(|e| e.multi_range.is_some())
            {
                self.refresh_table_multi_rects();
            }
            self.invalidate_main();
            return true;
        }

        let Some(((r1, c1), (r2, c2))) = self.table_editing.as_ref().and_then(|e| e.multi_range)
        else {
            if !shift && !ctrl && matches!(key, 0x26 | 0x28) {
                let up = key == 0x26;
                let can_move_in_cell = self
                    .table_editing
                    .as_ref()
                    .is_some_and(|e| e.can_move_vertical_in_cell(up));
                if !can_move_in_cell && self.move_table_cell_vertical(up) {
                    return true;
                }
            }
            return false;
        };
        if key == 0x1b {
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_range = None;
                edit.multi_rects.clear();
            }
            self.invalidate_main();
            return true;
        }
        if !ctrl && matches!(key, 8 | 0x2e) {
            return self.clear_active_table_multi_range();
        }
        if shift && !ctrl && matches!(key, 0x25..=0x28) {
            let (rows, cols) = self
                .table_editing
                .as_ref()
                .map(|e| (e.table_dims.0.max(1), e.table_dims.1.max(1)))
                .unwrap_or((1, 1));
            let nr2 = match key {
                0x26 => r2.saturating_sub(1),
                0x28 => (r2 + 1).min(rows - 1),
                _ => r2,
            };
            let nc2 = match key {
                0x25 => c2.saturating_sub(1),
                0x27 => (c2 + 1).min(cols - 1),
                _ => c2,
            };
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_range = Some(((r1, c1), (nr2, nc2)));
            }
            self.refresh_table_multi_rects();
            self.invalidate_main();
            return true;
        }
        false
    }

    pub(super) fn move_table_cell_vertical(&mut self, up: bool) -> bool {
        let Some(old_start) = self.table_editing.as_ref().map(|e| e.cell.range.start) else {
            return false;
        };
        let Some(pos) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| table_edit::grid_position(b.text(), old_start))
        else {
            return false;
        };

        if up {
            if pos.row > 0 {
                if !self.commit_table_cell() {
                    return false;
                }
                if let Some(next_offset) =
                    self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                        table_edit::cell_offset_at(b.text(), pos.table_start, pos.row - 1, pos.col)
                    })
                {
                    self.focus_table_cell_at_offset(next_offset);
                }
                return true;
            }
            // 第 0 行按 Up：提交单元格并跳到表格上方的上一块或 BOF 表格外侧起点 `rb.start`
            if !self.commit_table_cell() {
                return false;
            }
            if let Some(buffer) = self.shell.active_buffer_mut() {
                let parsed = crate::ui::document::parse_ranged(buffer.text());
                if let Some(bi) = parsed.blocks.iter().position(|b| {
                    matches!(b.block, crate::ui::document::Block::Table { .. })
                        && b.start == pos.table_start
                }) {
                    let rb = &parsed.blocks[bi];
                    if rb.start <= parsed.body_start || bi == 0 {
                        buffer.set_cursor(rb.start, false);
                    } else {
                        let prev = &parsed.blocks[bi - 1];
                        buffer.set_cursor(prev.end, false);
                    }
                }
            }
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.after_doc_selection_change(true);
            return true;
        }

        if pos.row + 1 < pos.row_count {
            if !self.commit_table_cell() {
                return false;
            }
            if let Some(next_offset) = self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                table_edit::cell_offset_at(b.text(), pos.table_start, pos.row + 1, pos.col)
            }) {
                self.focus_table_cell_at_offset(next_offset);
            }
            return true;
        }

        // 末行按 Down：提交单元格并落到表格下方的块或 EOF 表格外侧终点 `rb.end`
        if !self.commit_table_cell() {
            return false;
        }
        if let Some(buffer) = self.shell.active_buffer_mut() {
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            if let Some(bi) = parsed.blocks.iter().position(|b| {
                matches!(b.block, crate::ui::document::Block::Table { .. })
                    && b.start == pos.table_start
            }) {
                let rb = &parsed.blocks[bi];
                if let Some(next_blk) = parsed.blocks.get(bi + 1) {
                    buffer.set_cursor(next_blk.start, false);
                } else {
                    buffer.set_cursor(rb.end, false);
                }
            }
        }
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_selection_change(true);
        true
    }

    pub(super) fn commit_table_cell(&mut self) -> bool {
        self.finish_table_cell(false)
    }

    /// 表格单元格中粘贴剪贴板位图或本地图片文件：落盘到 `./assets/`、写入 `![](...)` 并提交即时渲染。
    pub(super) fn paste_table_cell_image_with(
        &mut self,
        read_image: impl FnOnce() -> anyhow::Result<Option<Vec<u8>>>,
        read_files: impl FnOnce() -> anyhow::Result<Option<Vec<PathBuf>>>,
    ) -> bool {
        if !self.table_cell_clipboard_active() {
            return false;
        }
        let image_payloads: anyhow::Result<Vec<Vec<u8>>> = match read_image() {
            Ok(Some(bytes)) => Ok(vec![bytes]),
            Ok(None) => match read_files() {
                Ok(Some(paths)) if !paths.is_empty() => {
                    let mut payloads = Vec::new();
                    let mut all_images = true;
                    for path in paths {
                        if !path.is_file() {
                            all_images = false;
                            break;
                        }
                        let Ok(bytes) = std::fs::read(&path) else {
                            all_images = false;
                            break;
                        };
                        if crate::ui::imginfo::dimensions_from_bytes(&bytes).is_none() {
                            all_images = false;
                            break;
                        }
                        payloads.push(bytes);
                    }
                    if all_images && !payloads.is_empty() {
                        Ok(payloads)
                    } else {
                        return false;
                    }
                }
                Ok(_) => return false,
                Err(_) => return false,
            },
            Err(error) => Err(error),
        };
        let result = image_payloads.and_then(|list| self.insert_table_cell_images_bytes(&list));
        if let Err(error) = result {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.editor_blocks.image.paste_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
        true
    }

    fn insert_table_cell_images_bytes(&mut self, images: &[Vec<u8>]) -> anyhow::Result<()> {
        let note = self.active_file_path().ok_or_else(|| {
            anyhow::anyhow!(mochi_i18n::text("app.editor_blocks.image.open_note_first"))
        })?;
        anyhow::ensure!(
            self.table_editing.is_some(),
            mochi_i18n::text("app.editor_blocks.image.open_editable_note_first")
        );
        let mut refs = Vec::with_capacity(images.len());
        for bytes in images {
            let reference = crate::ui::editor_images::store(&note, bytes)?;
            if let Some(parent) = note.parent() {
                self.enqueue_ocr_for_image(&parent.join(reference.trim_start_matches("./")));
            }
            refs.push(format!("![]({reference})"));
        }
        let snippet = refs.join("\n");
        if let Some(edit) = self.table_editing.as_mut() {
            edit.multi_range = None;
            edit.multi_rects.clear();
            edit.field.buffer.break_undo_group();
            edit.field.buffer.insert(&snippet);
            edit.field.buffer.break_undo_group();
        }
        // 提交单元格，使表格立即按图片真实尺寸重排并直接渲染出来，且保留单步可撤销。
        let _ = self.commit_table_cell();
        Ok(())
    }

    fn finish_table_cell(&mut self, after_table: bool) -> bool {
        let Some(edit) = self.table_editing.take() else {
            return true;
        };
        if self.active_file_path().as_deref() != Some(edit.path.as_path()) {
            self.table_editing = Some(edit);
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                "单元格所属文档已切换",
            );
            return false;
        }
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return false;
        };
        if buffer.text().get(edit.cell.range.clone()) != Some(edit.original.as_str()) {
            self.table_editing = Some(edit);
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                "单元格源码已变化，取消编辑后重试",
            );
            return false;
        }
        let mut draft = buffer.preview();
        let (a, b) = edit.field.buffer.selection();
        if let Some(html) = &edit.cell.html_content {
            let value = if edit.field.text() == edit.initial {
                edit.original.clone()
            } else {
                html.edit_source(&edit.initial, &edit.original, edit.field.text())
            };
            let mapped = crate::ui::document::html_cell_content(&value);
            let a = mapped.source_offset(a, value.len());
            let b = mapped.source_offset(b, value.len());
            if value != edit.original {
                draft.replace_range_select(edit.cell.range.clone(), &value, a..b);
            } else {
                draft.set_cursor(edit.cell.range.start + a, false);
                draft.set_cursor(edit.cell.range.start + b, true);
            }
        } else {
            let value = if edit.field.text() == edit.initial {
                edit.original.clone()
            } else {
                table_edit::encode(edit.field.text())
            };
            let a = table_edit::encode(&edit.field.text()[..a])
                .len()
                .min(value.len());
            let b = table_edit::encode(&edit.field.text()[..b])
                .len()
                .min(value.len());
            if value != edit.original {
                draft.replace_range_select(edit.cell.range.clone(), &value, a..b);
            } else {
                draft.set_cursor(edit.cell.range.start + a, false);
                draft.set_cursor(edit.cell.range.start + b, true);
            }
        }
        if after_table {
            // 提交可能改变单元格字节长度，必须从最新源码找整表末端。
            let parsed = crate::ui::document::parse_ranged(draft.text());
            let Some(table) = parsed.blocks.iter().find(|block| {
                matches!(block.block, crate::ui::document::Block::Table { .. })
                    && block.start <= edit.cell.range.start
                    && edit.cell.range.start <= block.end
            }) else {
                self.table_editing = Some(edit);
                return false;
            };
            crate::ui::rich::enter_after_table(&mut draft, table.end);
        }
        let (a, b) = draft.selection();
        if buffer.text() != draft.text() {
            let (start, before_end, after_end) =
                crate::ui::editor::changed_bounds(buffer.text(), draft.text());
            buffer.replace_range(start..before_end, &draft.text()[start..after_end]);
        }
        buffer.set_cursor(a, false);
        buffer.set_cursor(b, true);
        self.focus = Focus::Main;
        self.editor_engaged = after_table;
        self.after_doc_edit(after_table);
        true
    }
}

fn rect_dist_sq(rect: Rect, x: f32, y: f32) -> f32 {
    let dx = if x < rect.left {
        rect.left - x
    } else if x > rect.right {
        x - rect.right
    } else {
        0.0
    };
    let dy = if y < rect.top {
        rect.top - y
    } else if y > rect.bottom {
        y - rect.bottom
    } else {
        0.0
    };
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_multi_cell_drag_copy_clear_and_ctrl_a_work_end_to_end() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("多格选择.md");
            let source = "# 多格\n\n| A | B | C |\n| --- | --- | --- |\n| r1c1 | r1c2 | r1c3 |\n| r2c1 | r2c2 | r2c3 |\n";
            std::fs::write(&path, source).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let cells = app.doc.table_cells(
                app.editor_area,
                app.shell.active().unwrap().buffer().unwrap().text(),
                app.shell.active_scroll(),
            );
            assert_eq!(cells.len(), 9);
            let c11 = &cells[3]; // (1, 0) = r1c1
            let c22 = &cells[7]; // (2, 1) = r2c2

            app.on_click(
                (c11.rect.left + c11.rect.right) * 0.5,
                (c11.rect.top + c11.rect.bottom) * 0.5,
            );
            app.on_mouse_move(
                (c22.rect.left + c22.rect.right) * 0.5,
                (c22.rect.top + c22.rect.bottom) * 0.5,
            );
            app.end_drag_at(
                (c22.rect.left + c22.rect.right) * 0.5,
                (c22.rect.top + c22.rect.bottom) * 0.5,
            );

            let edit = app
                .table_editing
                .as_ref()
                .expect("multi-cell editing active");
            assert_eq!(edit.multi_range, Some(((1, 0), (2, 1))));
            assert_eq!(edit.multi_rects.len(), 4);

            let mut copied_tsv = String::new();
            let mut copied_html = String::new();
            assert!(app.copy_table_multi_range_with(false, |plain, html| {
                copied_tsv = plain.to_owned();
                copied_html = html.unwrap_or_default().to_owned();
                true
            }));
            assert_eq!(copied_tsv, "r1c1\tr1c2\nr2c1\tr2c2");
            assert!(copied_html.contains("<table>"));

            // Delete clears all 4 selected cells in a single undoable step while preserving structure
            assert!(app.on_key_down(HWND::default(), 0x2e, false, false, false));
            let cleared = app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .to_owned();
            assert!(cleared.contains("|  |  | r1c3 |"));
            assert!(cleared.contains("|  |  | r2c3 |"));

            // Ctrl+Z immediately undoes the multi-cell clear in one step
            assert!(app.on_key_down(HWND::default(), 0x5a, false, true, false));
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);

            // Re-enter cell and press Ctrl+A twice to expand to entire 3x3 table
            let cells = app.doc.table_cells(
                app.editor_area,
                app.shell.active().unwrap().buffer().unwrap().text(),
                app.shell.active_scroll(),
            );
            app.begin_table_cell(cells[4].clone(), cells[4].rect.left + 12.0);
            assert!(app.on_key_down(HWND::default(), 0x41, false, true, false));
            assert_eq!(app.table_editing.as_ref().unwrap().multi_range, None);
            assert!(app.on_key_down(HWND::default(), 0x41, false, true, false));
            assert_eq!(
                app.table_editing.as_ref().unwrap().multi_range,
                Some(((0, 0), (2, 2)))
            );
            assert_eq!(app.table_editing.as_ref().unwrap().multi_rects.len(), 9);
        }
    }

    #[test]
    fn table_quick_add_controls_rightmost_column_resize_and_picker_drag_work() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("表格控件.md");
            std::fs::write(&path, "# 表格\n\n| 列一 |\n| --- |\n| 数据 |\n").unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            // 1-column table must expose its rightmost column resize handle and resize freely
            let handles = app
                .doc
                .table_column_handles(app.editor_area, app.shell.active_scroll());
            assert_eq!(handles.len(), 1);
            let (_, _, handle_rect, before_widths) = &handles[0];
            assert!(app.begin_editor_control_drag(
                (handle_rect.left + handle_rect.right) * 0.5,
                (handle_rect.top + handle_rect.bottom) * 0.5,
            ));
            assert!(app.resize_editor_table_column(handle_rect.left - 120.0));
            app.end_drag_at(handle_rect.left - 120.0, handle_rect.top + 10.0);
            app.paint(HWND::default()).unwrap();
            let shrunk_handles = app
                .doc
                .table_column_handles(app.editor_area, app.shell.active_scroll());
            assert_eq!(shrunk_handles.len(), 1);
            assert!(shrunk_handles[0].3[0] < before_widths[0] - 90.0);

            let (_, _, shrunk_rect, shrunk_widths) = &shrunk_handles[0];
            assert!(app.begin_editor_control_drag(
                (shrunk_rect.left + shrunk_rect.right) * 0.5,
                (shrunk_rect.top + shrunk_rect.bottom) * 0.5,
            ));
            assert!(app.resize_editor_table_column(shrunk_rect.left + 70.0));
            app.end_drag_at(shrunk_rect.left + 70.0, shrunk_rect.top + 10.0);
            app.paint(HWND::default()).unwrap();
            let after_handles = app
                .doc
                .table_column_handles(app.editor_area, app.shell.active_scroll());
            assert!(after_handles[0].3[0] > shrunk_widths[0] + 50.0);

            // Hovering the table exposes on-canvas `+` Add Row and `+` Add Column controls
            let (_, frame, _) = app
                .doc
                .table_visual_frames(app.editor_area, app.shell.active_scroll())[0];
            app.on_mouse_move(frame.left + 20.0, frame.top + 20.0);
            let (_, add_row, _add_col) = app.table_quick_add_rects()[0];
            assert!(app.hover_table_quick_add(
                (add_row.left + add_row.right) * 0.5,
                (add_row.top + add_row.bottom) * 0.5,
            ));
            assert!(app.click_table_quick_add(
                (add_row.left + add_row.right) * 0.5,
                (add_row.top + add_row.bottom) * 0.5,
            ));
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.focus, Focus::TableCell);

            let (_, _, add_col) = app.table_quick_add_rects()[0];
            assert!(app.click_table_quick_add(
                (add_col.left + add_col.right) * 0.5,
                (add_col.top + add_col.bottom) * 0.5,
            ));
            app.paint(HWND::default()).unwrap();
            let parsed = crate::ui::document::parse_ranged(
                app.shell.active().unwrap().buffer().unwrap().text(),
            );
            let table = parsed
                .blocks
                .iter()
                .find_map(|b| match &b.block {
                    crate::ui::document::Block::Table { rows, .. } => Some(rows),
                    _ => None,
                })
                .unwrap();
            assert_eq!(table.len(), 3);
            assert!(table.iter().all(|r| r.len() == 2));

            // Table picker drag-to-select inserts exact dragged dimensions
            assert!(app.commit_table_cell());
            app.overlays.table_picker = Some(crate::ui::table_picker::Picker::open(
                200.0,
                200.0,
                app.renderer.viewport(),
            ));
            let c11 = app.overlays.table_picker.as_ref().unwrap().cell_rect(1, 1);
            let c45 = app.overlays.table_picker.as_ref().unwrap().cell_rect(4, 5);
            assert!(app.on_table_picker_down(c11.left + 4.0, c11.top + 4.0));
            assert!(app.on_table_picker_move(c45.left + 4.0, c45.top + 4.0));
            assert!(app.on_table_picker_up(c45.left + 4.0, c45.top + 4.0));
            assert!(app.overlays.table_picker.is_none());
            let parsed = crate::ui::document::parse_ranged(
                app.shell.active().unwrap().buffer().unwrap().text(),
            );
            assert!(parsed.blocks.iter().any(|b| matches!(
                &b.block,
                crate::ui::document::Block::Table { rows, .. }
                    if rows.len() == 4 && rows.iter().all(|r| r.len() == 5)
            )));
        }
    }

    #[test]
    fn multi_cell_typing_replaces_anchor_cell_and_bof_table_up_escapes_to_outer_start() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("bof_table.md");
            let source = "| A | B |\n| --- | --- |\n| old1 | old2 |\n";
            std::fs::write(&path, source).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            // 1. Multi-cell selection + typing clears multi_range and edits anchor cell
            let cells = app.doc.table_cells(
                app.editor_area,
                app.shell.active().unwrap().buffer().unwrap().text(),
                app.shell.active_scroll(),
            );
            app.begin_table_cell(cells[2].clone(), cells[2].rect.left + 12.0);
            assert!(app.on_key_down(HWND::default(), 0x41, false, true, false));
            assert!(app.on_key_down(HWND::default(), 0x41, false, true, false));
            assert!(app.table_editing.as_ref().unwrap().multi_range.is_some());
            assert!(app.on_char('新'));
            assert!(app.table_editing.as_ref().unwrap().multi_range.is_none());
            assert!(app.table_editing.as_ref().unwrap().multi_rects.is_empty());
            assert_eq!(app.table_editing.as_ref().unwrap().field.text(), "新");

            // 2. Up to row 0, then Up again in BOF table commits cell and places outer caret at 0
            assert!(app.on_key_down(HWND::default(), 0x26, false, false, false));
            assert_eq!(app.focus, Focus::TableCell);
            assert!(app.on_key_down(HWND::default(), 0x26, false, false, false));
            assert_eq!(app.focus, Focus::Main);
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().cursor(), 0);
        }
    }
}
