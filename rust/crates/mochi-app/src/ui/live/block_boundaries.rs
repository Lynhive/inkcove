//! 块外光标与块内正文各有自己的几何和源码停靠点。
use super::*;

impl LiveLayout {
    fn outer_frame(&self, block: usize) -> Option<(usize, usize, Rect)> {
        let ranged = self.parsed.blocks.get(block)?;
        if super::super::editor_preferences::current().live_line_source {
            return None;
        }
        ranged.block.outer_bounds(ranged)?;
        let range = self.layout.block_line_range(block);
        let first = self.layout.lines.get(range.start)?;
        // 源码行模式、尚未加载的块均不能借用渲染块的边界。
        if first.source.is_some() {
            return None;
        }
        if let Block::Container(panel) = &ranged.block {
            let width = (self.content_width - first.x * 2.0).max(1.0);
            if !panel.open {
                let last_idx = range.end.checked_sub(1)?;
                let last = &self.layout.lines[last_idx];
                return Some((
                    range.start,
                    last_idx,
                    Rect::new(first.x, first.y, first.x + width, last.y + last.height),
                ));
            }
            let end_block = match first.decoration {
                document::Decoration::Container { end, .. } => end,
                _ => self
                    .parsed
                    .blocks
                    .partition_point(|b| b.start <= panel.footer.end),
            };
            let end_line = self
                .layout
                .lines
                .partition_point(|candidate| candidate.block < end_block);
            let last_idx = end_line
                .checked_sub(1)
                .filter(|&idx| self.layout.lines[idx].block >= block)
                .unwrap_or(range.start);
            let last_line = &self.layout.lines[last_idx];
            let bottom = (last_line.y + last_line.height).max(first.y + first.height) + 4.0;
            return Some((
                range.start,
                last_idx,
                Rect::new(first.x, first.y, first.x + width, bottom),
            ));
        }
        let last_index = range.end.checked_sub(1)?;
        let last = &self.layout.lines[last_index];
        if first.decoration == document::Decoration::Image {
            return Some((
                range.start,
                last_index,
                document::image_local_frame(first, self.content_width),
            ));
        }
        let width = match first.decoration {
            document::Decoration::TableRow { .. } => self.layout.lines[range.clone()]
                .iter()
                .map(|line| line.table_cells.iter().map(|cell| cell.width).sum::<f32>())
                .fold(0.0, f32::max),
            _ => (self.content_width - first.x * 2.0).max(1.0),
        };
        let bottom = match first.decoration {
            document::Decoration::CodeHeader {
                collapsed: true, ..
            } => first.y + first.height,
            document::Decoration::CodeHeader { body_lines, .. } => {
                first.y + document::code_card_height(body_lines)
            }
            _ => last.y + last.height,
        };
        Some((
            range.start,
            last_index,
            Rect::new(first.x, first.y, first.x + width, bottom),
        ))
    }

    pub(crate) fn outer_caret(&self, offset: usize) -> Option<(usize, Rect)> {
        let block = self.parsed.block_at(offset)?;
        let ranged = &self.parsed.blocks[block];
        let (start_edge, end_edge) = ranged.block.outer_bounds(ranged)?;
        let after = offset == end_edge;
        if !after && offset != start_edge {
            return None;
        }
        let (first, last, frame) = self.outer_frame(block)?;
        let height = super::super::draw::TextStyle::Document.line_height();
        let (line, x, y) = if after {
            (
                last,
                frame.right + CARET_WIDTH,
                (frame.bottom - height).max(frame.top),
            )
        } else {
            (first, frame.left - CARET_WIDTH * 2.0, frame.top)
        };
        Some((line, Rect::from_size(x, y, CARET_WIDTH, height)))
    }

    pub(super) fn outer_hit(&self, line: usize, x: f32, y: Option<f32>) -> Option<usize> {
        let block = self.layout.lines.get(line)?.block;
        let ranged = &self.parsed.blocks[block];

        // 点击在容器卡片顶部上方或底部下方（包括打开态 EOF 容器最后一个子块下方留白）时，
        // 放置容器外侧光标到 `panel.header.start` / `panel.footer.end`。
        if let Some(yv) = y {
            for (ci, cb) in self.parsed.blocks.iter().enumerate() {
                let Block::Container(panel) = &cb.block else {
                    continue;
                };
                if ranged.start >= panel.header.start && ranged.start <= panel.footer.end {
                    if let Some((_, _, c_frame)) = self.outer_frame(ci) {
                        if yv < c_frame.top {
                            return Some(panel.header.start);
                        }
                        if yv >= c_frame.bottom {
                            return Some(panel.footer.end);
                        }
                    }
                }
            }
        }

        let (start_edge, end_edge) = ranged.block.outer_bounds(ranged)?;
        let (_, _, frame) = self.outer_frame(block)?;
        if y.is_some_and(|yv| yv < frame.top) {
            Some(start_edge)
        } else if x >= frame.right || y.is_some_and(|yv| yv >= frame.bottom) {
            Some(end_edge)
        } else if x < frame.left {
            Some(start_edge)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_gutter_and_tail_hit_the_source_end_of_rendered_blocks() {
        for source in [
            "```rust\nlet a = 1;\n```",
            "![图](photo.png)",
            "| a | b |\n| --- | --- |\n| 1 | 2 |",
            "$$\nx+y\n$$",
            "---",
        ] {
            let live = layout(source, None, 600.0, &|_| Some((120, 80)));
            let block = live
                .parsed
                .blocks
                .iter()
                .position(|b| b.block.has_outer_caret())
                .unwrap();
            let ranged = &live.parsed.blocks[block];
            let (_, _, frame) = live.outer_frame(block).unwrap();
            assert_eq!(
                live.hit(source, frame.right + 8.0, frame.top + 2.0),
                Some(ranged.end),
                "{source}"
            );
            assert_eq!(
                live.hit(source, frame.left + 2.0, frame.bottom + 24.0),
                Some(ranged.end),
                "{source}"
            );
            let caret = live.caret(ranged.end).unwrap();
            assert!(caret.left > frame.right, "{source}");
            assert!(
                (caret.height() - crate::ui::draw::TextStyle::Document.line_height()).abs() < 0.001,
                "{source}"
            );
            assert!(
                caret.bottom <= frame.bottom.max(frame.top + caret.height()),
                "{source}"
            );
        }
    }

    #[test]
    fn code_body_end_and_outer_end_are_separate_horizontal_stops() {
        let source = "```rs\n中文\n```";
        let live = layout(source, None, 600.0, &|_| None);
        let block = &live.parsed.blocks[0];
        let body = crate::ui::rich::code_body(block, source);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(body.end, false);
        live.move_horizontal(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), block.end);
        live.move_horizontal(&mut buffer, false, false);
        assert_eq!(buffer.cursor(), body.end);
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn code_outer_caret_is_painted_outside_the_code_text_clip() {
        let source = "```rs\nlet value = 1;\n```";
        let live = layout(source, None, 600.0, &|_| None);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(source.len(), false);
        let preferences = crate::ui::editor_preferences::current();
        let area = Rect::from_size(
            0.0,
            0.0,
            600.0 + preferences.padding_left + preferences.padding_right,
            500.0,
        );
        let mut list = DrawList::new();
        paint_overlay(
            &mut list,
            area,
            &live,
            &buffer,
            0.0,
            true,
            true,
            theme::tokens().palette(false),
        );
        let caret = list
            .caret_rect()
            .expect("the outer caret must survive the code text clip");
        assert!(caret.left > crate::ui::editor_preferences::current().padding_left + 600.0);
    }

    #[test]
    fn clicking_top_padding_above_bof_atomic_blocks_and_containers_hits_start_and_eof_hits_end() {
        for source in [
            "| a | b |\n| --- | --- |\n| 1 | 2 |",
            "![图](photo.png)",
            "$$\nx+y\n$$",
            ":::mochi-highlight color=\"blue\" title=\"Note\"\n正文内容\n:::",
        ] {
            let live = layout(source, None, 600.0, &|_| Some((120, 80)));
            let (_, _, frame) = live.outer_frame(0).unwrap();
            // Clicking above frame.top (even to the right of narrow table) must place caret at 0
            assert_eq!(
                live.hit(source, frame.right + 20.0, frame.top - 4.0),
                Some(0),
                "{source}"
            );
            assert_eq!(
                live.hit(source, frame.left + 10.0, frame.top - 4.0),
                Some(0),
                "{source}"
            );
            // Clicking below frame.bottom at EOF must place caret at source.len()
            assert_eq!(
                live.hit(source, frame.left + 10.0, frame.bottom + 24.0),
                Some(source.len()),
                "{source}"
            );
            assert!(live.caret(0).is_some(), "outer start caret for {source}");
            assert!(
                live.caret(source.len()).is_some(),
                "outer end caret for {source}"
            );
        }
    }
}
