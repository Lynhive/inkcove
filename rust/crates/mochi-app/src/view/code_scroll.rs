//! 代码卡片的滚动、光标跟随和边缘拖选共用固定的正文视口。
use super::*;

impl DocPane {
    pub fn code_scrollbars(&self, area: Rect, scroll: f32) -> Vec<(usize, Rect, Rect, f32)> {
        self.background_headers
            .iter()
            .filter_map(|&index| {
                let header = &self.live.layout.lines[index];
                let document::Decoration::CodeHeader {
                    body_lines,
                    collapsed: false,
                } = header.decoration
                else {
                    return None;
                };
                let bottom = area.top + header.y - scroll + document::code_card_height(body_lines);
                (bottom - 4.0 > area.top && bottom - 11.0 < area.bottom).then_some(header.block)
            })
            .filter_map(|block| {
                let (track, thumb, max) =
                    document::code_scrollbar(&self.live.layout, block, area, scroll)?;
                (track.bottom > area.top && track.top < area.bottom).then_some((
                    self.live.parsed.blocks[block].start,
                    track,
                    thumb,
                    max,
                ))
            })
            .collect()
    }

    /// 只移动正文行，标题、行号和滚动轨道保持不动；不修改文档内容。
    pub fn set_code_scroll(&mut self, start: usize, offset: f32) {
        let Some(block) = self
            .live
            .parsed
            .blocks
            .iter()
            .position(|b| b.start == start)
        else {
            return;
        };
        let width = self.code_view_width;
        if width <= 0.0 {
            return;
        }
        let area = Rect::from_size(
            0.0,
            0.0,
            width
                + crate::ui::editor_preferences::current().padding_left
                + crate::ui::editor_preferences::current().padding_right,
            self.live.layout.height,
        );
        let Some(body) = document::code_body_rect(&self.live.layout, block, area, 0.0) else {
            return;
        };
        let normal_x = body.left - crate::ui::editor_preferences::current().padding_left;
        let Some(first) =
            self.live.layout.lines_for_block(block).iter().find(|line| {
                matches!(line.decoration, document::Decoration::CodeBackground { .. })
            })
        else {
            return;
        };
        let old = (normal_x - first.x).max(0.0);
        let max = document::code_horizontal_overflow(&self.live.layout, block, width);
        let offset = offset.clamp(0.0, max);
        self.code_offsets
            .entry(self.code_document.clone())
            .or_default()
            .insert(start, offset);
        let range = self.live.layout.block_line_range(block);
        for line in &mut self.live.layout.lines[range] {
            if matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
                line.x += old - offset;
            }
        }
    }

    pub(super) fn code_offset(&self, block: usize, area: Rect) -> f32 {
        let normal_x = document::code_body_rect(&self.live.layout, block, area, 0.0)
            .map(|body| {
                body.left - area.left - crate::ui::editor_preferences::current().padding_left
            })
            .unwrap_or(0.0);
        self.live
            .layout
            .lines_for_block(block)
            .iter()
            .find(|line| matches!(line.decoration, document::Decoration::CodeBackground { .. }))
            .map(|line| (normal_x - line.x).max(0.0))
            .unwrap_or(0.0)
    }

    pub fn reveal_code_caret(&mut self, area: Rect, cursor: usize) -> bool {
        if area.is_empty() || crate::ui::editor_preferences::current().code_wrap {
            return false;
        }
        if self.live.outer_caret(cursor).is_some() {
            return false;
        }
        let Some((index, x)) = self.live.locate(cursor) else {
            return false;
        };
        let line = &self.live.layout.lines[index];
        if !matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
            return false;
        }
        let block = line.block;
        let Some(body) = document::code_body_rect(&self.live.layout, block, area, 0.0) else {
            return false;
        };
        let caret_x =
            area.left + crate::ui::editor_preferences::current().padding_left + line.x + x;
        let delta = if caret_x < body.left {
            caret_x - body.left
        } else if caret_x > body.right - 2.0 {
            caret_x - body.right + 2.0
        } else {
            return false;
        };
        let old = self.code_offset(block, area);
        self.set_code_scroll(self.live.parsed.blocks[block].start, old + delta);
        (self.code_offset(block, area) - old).abs() > 0.01
    }

    pub fn drag_select(
        &mut self,
        area: Rect,
        buffer: &mut TextBuffer,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> bool {
        let tab = self
            .key
            .and_then(|(tab, _, _, _, _)| (tab != usize::MAX).then_some(tab));
        buffer.cancel_composition();
        self.ensure_buffer(area, tab, buffer, Some(buffer.cursor()));
        let (start, end) = buffer.selection();
        let anchor = if buffer.cursor() == start { end } else { start };
        let mut hit_x = x;
        let mut scrolled = false;
        if !crate::ui::editor_preferences::current().code_wrap {
            if let Some(index) = self.live.line_at(y - area.top + scroll) {
                let line = &self.live.layout.lines[index];
                let block = line.block;
                let from_body =
                    matches!(line.decoration, document::Decoration::CodeBackground { .. }) && {
                        let body = crate::ui::rich::code_body(
                            &self.live.parsed.blocks[block],
                            buffer.text(),
                        );
                        body.start <= anchor && anchor <= body.end
                    };
                if from_body {
                    if let Some(body) =
                        document::code_body_rect(&self.live.layout, block, area, scroll)
                    {
                        if y >= body.top && y < body.bottom {
                            let edge = 12.0_f32.min(body.width() / 4.0);
                            let delta = if x > body.right - edge {
                                (x - body.right + edge).clamp(2.0, 24.0)
                            } else if x < body.left + edge {
                                (x - body.left - edge).clamp(-24.0, -2.0)
                            } else {
                                0.0
                            };
                            let old = self.code_offset(block, area);
                            if delta != 0.0 {
                                self.set_code_scroll(
                                    self.live.parsed.blocks[block].start,
                                    old + delta,
                                );
                                scrolled = (self.code_offset(block, area) - old).abs() > 0.01;
                            }
                            hit_x = x.clamp(body.left, body.right);
                        }
                    }
                }
            }
        }
        let before = buffer.cursor();
        self.click(area, buffer, scroll, hit_x, y, true);
        scrolled || before != buffer.cursor()
    }

    /// 返回当前排版中每个代码块的 `(块序号, 块内行序号, 代码块主体矩形, 单行屏幕矩形)`，
    /// 供「一稿三态 · 禅意演示」的代码行聚光灯精确命中与遮罩高亮。
    pub fn code_line_rects(&self, area: Rect, scroll: f32) -> Vec<(usize, usize, Rect, Rect)> {
        let mut out = Vec::new();
        for (block_idx, rb) in self.live.parsed.blocks.iter().enumerate() {
            if !matches!(rb.block, document::Block::Code { .. }) {
                continue;
            }
            let Some(body_rect) =
                document::code_body_rect(&self.live.layout, block_idx, area, scroll)
            else {
                continue;
            };
            let mut line_idx = 0usize;
            for line in self.live.layout.lines_for_block(block_idx) {
                if !matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
                    continue;
                }
                let top = area.top + line.y - scroll;
                let bottom = top + line.height;
                let line_rect = Rect::new(body_rect.left, top, body_rect.right, bottom);
                out.push((block_idx, line_idx, body_rect, line_rect));
                line_idx += 1;
            }
        }
        out
    }
}
