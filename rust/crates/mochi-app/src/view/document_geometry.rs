//! 计算文档行、表格列和标记区域的几何位置。
use super::*;

impl DocPane {
    pub(super) fn decorate_layout(
        &self,
        area: Rect,
        layout: &mut document::Layout,
        blocks: std::ops::Range<usize>,
    ) {
        if self.live.parsed.blocks[blocks.clone()]
            .iter()
            .any(|rb| matches!(rb.block, document::Block::Code { .. }))
        {
            // 代码卡片只根据当前输出的内容块进行协调。所有
            // 源码偏移仍是绝对位置，只有块索引改为局部编号。
            let parsed = document::Parsed {
                references: self.live.parsed.references.clone(),
                blocks: self.live.parsed.blocks[blocks.clone()].to_vec(),
                body_start: self.live.parsed.body_start,
            };
            for line in &mut layout.lines {
                line.block -= blocks.start;
            }
            self.code_state.apply(&parsed, layout);
            for line in &mut layout.lines {
                line.block += blocks.start;
            }
        }
        if let Some(widths) = self.table_widths.get(&self.code_document) {
            for bi in blocks.clone() {
                if let Some(table) = widths.get(&self.live.parsed.blocks[bi].start) {
                    layout.table_widths.insert(bi, table.clone());
                }
            }
        }
        let width = document::content_width(area);
        layout.reflow_tables_with_images(width, &self.image_sizes.sizer(self.base_dir.as_deref()));
        super::document_layout::apply_folded_headings(
            self.folded_headings.get(&self.code_document),
            &self.live.parsed,
            layout,
        );
        if let Some(offsets) = self.table_offsets.get(&self.code_document) {
            for line in &mut layout.lines {
                if let document::Decoration::TableRow { cols, .. } = line.decoration {
                    let start = self.live.parsed.blocks[line.block].start;
                    let full = layout
                        .table_widths
                        .get(&line.block)
                        .filter(|w| w.len() == cols)
                        .map(|w| w.iter().sum())
                        .unwrap_or(document::table_column_width(cols, width) * cols as f32);
                    line.x -= offsets
                        .get(&start)
                        .copied()
                        .unwrap_or(0.0)
                        .min((full - width).max(0.0));
                }
            }
        }
        if !crate::ui::editor_preferences::current().code_wrap {
            for bi in blocks {
                if !matches!(
                    self.live.parsed.blocks[bi].block,
                    document::Block::Code { .. }
                ) {
                    continue;
                }
                let start = self.live.parsed.blocks[bi].start;
                let offset = self
                    .code_offsets
                    .get(&self.code_document)
                    .and_then(|m| m.get(&start))
                    .copied()
                    .unwrap_or(0.0);
                if offset > 0.0 {
                    let offset = offset.min(document::code_horizontal_overflow(layout, bi, width));
                    let range = layout.block_line_range(bi);
                    for line in &mut layout.lines[range] {
                        if matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
                            line.x -= offset;
                        }
                    }
                }
            }
        }
    }

    pub(super) fn widths_for(&self, start: usize, cols: usize, available: f32) -> Vec<f32> {
        self.table_widths
            .get(&self.code_document)
            .and_then(|tables| tables.get(&start))
            .filter(|widths| widths.len() == cols)
            .cloned()
            .unwrap_or_else(|| vec![document::table_column_width(cols, available); cols])
    }

    pub fn table_column_handles(
        &self,
        area: Rect,
        scroll: f32,
    ) -> Vec<(usize, usize, Rect, Vec<f32>)> {
        let available = document::content_width(area);
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let mut handles = Vec::new();
        for bi in self.visible_block_range(area, scroll) {
            let block = &self.live.parsed.blocks[bi];
            if !matches!(block.block, document::Block::Table { .. }) {
                continue;
            }
            let rows = self
                .live
                .layout
                .lines_for_block(bi)
                .iter()
                .filter(|line| {
                    line.block == bi
                        && matches!(line.decoration, document::Decoration::TableRow { .. })
                })
                .collect::<Vec<_>>();
            let Some(first) = rows.first() else { continue };
            let Some(last) = rows.last() else { continue };
            let document::Decoration::TableRow { cols, .. } = first.decoration else {
                continue;
            };
            let widths = self.widths_for(block.start, cols, available);
            let content_left = origin;
            let content_right = origin + available;
            let mut x = origin + first.x;
            for col in 0..cols {
                x += widths[col];
                if x + 4.0 <= content_left || x - 4.0 >= content_right {
                    continue;
                }
                handles.push((
                    block.start,
                    col,
                    Rect::new(
                        (x - 4.0).max(content_left),
                        area.top + first.y - scroll,
                        (x + 4.0).min(content_right),
                        area.top + last.y + last.height - scroll,
                    ),
                    widths.clone(),
                ));
            }
        }
        handles
    }

    pub fn table_visual_frames(&self, area: Rect, scroll: f32) -> Vec<(usize, Rect, bool)> {
        let available = document::content_width(area);
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let content_left = origin;
        let content_right = origin + available;
        let mut frames = Vec::new();
        for bi in self.visible_block_range(area, scroll) {
            let block = &self.live.parsed.blocks[bi];
            if !matches!(block.block, document::Block::Table { .. }) {
                continue;
            }
            let rows = self
                .live
                .layout
                .lines_for_block(bi)
                .iter()
                .filter(|line| {
                    line.block == bi
                        && matches!(line.decoration, document::Decoration::TableRow { .. })
                })
                .collect::<Vec<_>>();
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
                continue;
            };
            let document::Decoration::TableRow { cols, .. } = first.decoration else {
                continue;
            };
            let full = self
                .widths_for(block.start, cols, available)
                .iter()
                .sum::<f32>();
            let left = (origin + first.x).max(content_left);
            let right = (origin + first.x + full).min(content_right);
            let top = area.top + first.y - scroll;
            let bottom = area.top + last.y + last.height - scroll;
            if right > left && bottom > top {
                frames.push((
                    block.start,
                    Rect::new(left, top, right, bottom),
                    full > available,
                ));
            }
        }
        frames
    }

    pub fn set_table_widths(&mut self, start: usize, widths: Vec<f32>) {
        self.table_widths
            .entry(self.code_document.clone())
            .or_default()
            .insert(start, widths);
        self.key = None;
    }

    /// 单元格输入尚未提交时也按当前文字撑高整行。解析结果和源码区间保持
    /// 原样；没有预览的格子恢复解析文本，因此 Escape 会立即恢复原行高。
    pub fn preview_table_cell(&mut self, preview: Option<(std::ops::Range<usize>, &str)>) {
        let target = preview.and_then(|(range, text)| {
            let block = self.live.parsed.block_at(range.start)?;
            let rb = &self.live.parsed.blocks[block];
            if !matches!(rb.block, document::Block::Table { .. }) {
                return None;
            }
            let source = self.live.source().get(rb.start..rb.end)?;
            if let Some((rows, _)) = document::parse_html_table_cells(source) {
                for (row, cells) in rows.iter().enumerate() {
                    if let Some(column) = cells.iter().position(|cell| {
                        let cell_range = rb.start + cell.range.start..rb.start + cell.range.end;
                        cell_range == range
                    }) {
                        return Some((block, row, column, text));
                    }
                }
                return None;
            }
            let mut offset = rb.start;
            let mut row = 0;
            for (physical, raw) in source.split_inclusive('\n').enumerate() {
                let start = offset;
                offset += raw.len();
                if physical == 1 {
                    continue;
                }
                if let Some(column) = crate::ui::table_edit::ranges(raw, start)
                    .iter()
                    .position(|cell| *cell == range)
                {
                    return Some((block, row, column, text));
                }
                row += 1;
            }
            None
        });
        let previous = self.table_preview_block.take();
        self.table_preview_block = target.map(|(block, _, _, _)| block);
        let mut changed = false;
        let targets = [previous, self.table_preview_block];
        for (index, block) in targets.into_iter().enumerate() {
            let Some(block) = block else {
                continue;
            };
            if index == 1 && previous == Some(block) {
                continue;
            }
            let Some(document::RangedBlock {
                block: document::Block::Table { rows, .. },
                ..
            }) = self.live.parsed.blocks.get(block)
            else {
                continue;
            };
            let range = self.live.layout.block_line_range(block);
            for (row, line) in self.live.layout.lines[range]
                .iter_mut()
                .filter(|line| matches!(line.decoration, document::Decoration::TableRow { .. }))
                .enumerate()
            {
                let Some(original) = rows.get(row) else {
                    continue;
                };
                for (column, cell) in line.runs.iter_mut().enumerate() {
                    let text = target
                        .filter(|(block, target_row, target_column, _)| {
                            *block == line.block && *target_row == row && *target_column == column
                        })
                        .map(|(_, _, _, text)| text)
                        .unwrap_or_else(|| original.get(column).map_or("", String::as_str));
                    if cell.text != text {
                        cell.text = text.to_owned();
                        line.table_cells.clear();
                        changed = true;
                    }
                }
            }
        }
        if changed {
            let old_height = self.live.layout.height;
            self.live.layout.reflow_tables_with_images(
                self.code_view_width,
                &self.image_sizes.sizer(self.base_dir.as_deref()),
            );
            if let Some(progress) = &mut self.loading {
                progress.shift_y(self.live.layout.height - old_height);
            }
        }
    }

    /// 使用已渲染编辑器持有的解析结果插入可见文本。
    /// 替换选区时仍只重新解析受影响的
    /// 源码，并调用 `rich::insert_parsed`；常见的折叠光标输入路径
    /// 不再需要每输入一个字符就解析整篇文档。
    pub fn insert(&self, buffer: &mut TextBuffer, value: &str) {
        crate::ui::rich::insert_parsed(buffer, value, &self.live.parsed);
    }

    pub fn mark_rects(
        &self,
        area: Rect,
        range: std::ops::Range<usize>,
        scroll: f32,
        palette: &Palette,
    ) -> Vec<Rect> {
        let mut list = DrawList::new();
        live::paint_selection(&mut list, area, &self.live, range, scroll, palette);
        list.cmds()
            .iter()
            .filter_map(|cmd| {
                if let crate::ui::draw::DrawCmd::RectAlpha { rect, .. } = cmd {
                    Some(*rect)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn parsed(&self) -> &document::Parsed {
        &self.live.parsed
    }

    pub fn layout_lines(&self) -> &[document::LaidOutLine] {
        &self.live.layout.lines
    }

    pub fn display_source(&self) -> &str {
        self.live.source()
    }

    pub fn image_rect(&self, area: Rect, scroll: f32, start: usize) -> Option<Rect> {
        let line = self.live.layout.lines.iter().find(|l| {
            l.decoration == document::Decoration::Image
                && self.live.parsed.blocks[l.block].start == start
        })?;
        Some(document::image_frame(line, area, scroll))
    }

    pub fn image_toolbar_clearance(&self, area: Rect, scroll: f32, start: usize) -> f32 {
        let lines = &self.live.layout.lines;
        let Some(index) = lines.iter().position(|line| {
            line.decoration == document::Decoration::Image
                && self.live.parsed.blocks[line.block].start == start
        }) else {
            return 0.0;
        };
        let frame = document::image_frame(&lines[index], area, scroll);
        let preceding = index
            .checked_sub(1)
            .and_then(|index| lines.get(index))
            .map(|line| area.top + line.y + line.height - scroll)
            .unwrap_or(area.top);
        frame.top - preceding.max(area.top)
    }

    /// Corner handles extend beyond the pixels of an unselected image.
    pub fn image_control_rect(
        &self,
        area: Rect,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<(usize, Rect)> {
        let lines = &self.live.layout.lines;
        let first = lines.partition_point(|line| line.y + line.height < scroll - 9.0);
        let end = lines.partition_point(|line| line.y <= scroll + area.height() + 9.0);
        lines[first.min(end)..end].iter().find_map(|line| {
            if line.decoration != document::Decoration::Image {
                return None;
            }
            let rect = document::image_frame(line, area, scroll);
            let expanded = Rect::new(
                rect.left - 9.0,
                rect.top - 9.0,
                rect.right + 9.0,
                rect.bottom + 9.0,
            );
            expanded
                .contains(x, y)
                .then_some((self.live.parsed.blocks[line.block].start, rect))
        })
    }

    /// 图片块拖放只能落在顶层块之间；折叠容器、表格与代码围栏保持完整。
    pub fn image_drop_target(&self, area: Rect, scroll: f32, y: f32) -> Option<(usize, Rect)> {
        let source = self.live.source();
        let blocks = &self.live.parsed.blocks;
        let containers = blocks
            .iter()
            .filter_map(|block| match &block.block {
                document::Block::Container(panel) => Some(panel.header.start..panel.footer.end),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut boundaries = Vec::new();
        let mut last = None;
        for (index, block) in blocks.iter().enumerate() {
            if containers
                .iter()
                .any(|outer| outer.start < block.start && block.start < outer.end)
            {
                continue;
            }
            let lines = self.live.layout.lines_for_block(index);
            let Some(first) = lines.first() else {
                continue;
            };
            let start = if matches!(block.block, document::Block::Code { .. }) {
                crate::ui::code_blocks::metadata(source, block.start)
                    .0
                    .start
            } else if matches!(block.block, document::Block::Table { .. }) {
                mochi_core::table_style::attached_metadata_range(source, block.start).start
            } else {
                block.start
            };
            let start = crate::ui::block_markers::standalone_marker_before(source, start)
                .map(|marker| marker.start)
                .unwrap_or(start);
            boundaries.push((start, area.top + first.y - scroll));
            let extent = if let document::Block::Container(panel) = &block.block {
                let end_block = blocks.partition_point(|child| child.start < panel.footer.end);
                let begin = self.live.layout.block_line_range(index).start;
                let end = self
                    .live
                    .layout
                    .lines
                    .partition_point(|line| line.block < end_block);
                &self.live.layout.lines[begin.min(end)..end]
            } else {
                lines
            };
            let bottom = extent
                .iter()
                .map(|line| line.y + line.height)
                .fold(first.y, f32::max);
            let end = match &block.block {
                document::Block::Container(panel) => panel.footer.end,
                _ => block.end,
            };
            let tail = source.get(end..).unwrap_or_default();
            let newline = if tail.starts_with("\r\n") {
                2
            } else if tail.starts_with(['\n', '\r']) {
                1
            } else {
                0
            };
            last = Some((end + newline, area.top + bottom - scroll));
        }
        boundaries.push(last?);
        let (at, top) = boundaries
            .into_iter()
            .min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs()))?;
        let left = area.left + crate::ui::editor_preferences::current().padding_left;
        Some((
            at,
            Rect::from_size(left, top - 1.0, document::content_width(area), 2.0),
        ))
    }

    /// 显示滚动轨道，让用户不用了解 Shift+滚轮也能发现溢出内容。
    pub fn table_scrollbars(&self, area: Rect, scroll: f32) -> Vec<(usize, Rect, Rect, f32)> {
        let available = document::content_width(area);
        let left = area.left + crate::ui::editor_preferences::current().padding_left;
        let lines = &self.live.layout.lines;
        let first = lines.partition_point(|line| line.y + line.height < scroll - 13.0);
        let end = lines.partition_point(|line| line.y <= scroll + area.height());
        self.live.layout.lines[first.min(end)..end]
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                let document::Decoration::TableRow { cols, .. } = line.decoration else {
                    return None;
                };
                if self
                    .live
                    .layout
                    .lines
                    .get(first + i + 1)
                    .is_some_and(|next| next.block == line.block)
                {
                    return None;
                }
                let start = self.live.parsed.blocks[line.block].start;
                let full = self.widths_for(start, cols, available).iter().sum::<f32>();
                if full <= available {
                    return None;
                }
                let offset = self
                    .table_offsets
                    .get(&self.code_document)
                    .and_then(|m| m.get(&start))
                    .copied()
                    .unwrap_or(0.0)
                    .min(full - available);
                let track = Rect::from_size(
                    left,
                    area.top + line.y + line.height - scroll + 3.0,
                    available,
                    10.0,
                );
                let width = (available * available / full).max(24.0).min(available);
                let thumb = Rect::from_size(
                    left + offset / (full - available) * (available - width),
                    track.top,
                    width,
                    10.0,
                );
                Some((start, track, thumb, full - available))
            })
            .collect()
    }

    pub fn set_table_scroll(&mut self, start: usize, offset: f32) {
        self.table_offsets
            .entry(self.code_document.clone())
            .or_default()
            .insert(start, offset);
        self.invalidate();
    }

    pub fn selected_text(&self, buffer: &TextBuffer) -> String {
        self.live.selected_text(buffer)
    }

    pub fn math_at(
        &self,
        area: Rect,
        source: &str,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<(std::ops::Range<usize>, String, bool)> {
        let local_x = x - area.left - crate::ui::editor_preferences::current().padding_left;
        let local_y = y - area.top + scroll;
        let i = self.live.line_at(local_y)?;
        let line = &self.live.layout.lines[i];
        if local_y < line.y || local_y >= line.y + line.height {
            return None;
        }
        let rb = &self.live.parsed.blocks[line.block];
        if let document::Block::Math(tex) = &rb.block {
            return Some((rb.start..rb.end, tex.clone(), true));
        }
        if line.source.is_some() || line.visible_start == usize::MAX {
            return None;
        }
        let mut left = line.x;
        let mut visible = line.visible_start;
        for run in &line.runs {
            let width = crate::ui::text::run_width(run, line.style);
            if local_x >= left
                && local_x < left + width
                && run.emphasis.base() == crate::ui::text::Emphasis::Math
            {
                let offset = self.live.mapping(line.block).source_at(visible);
                let body = crate::ui::rich::body_range(rb, source);
                let span = crate::ui::text::parse_inline_spans(&source[body.clone()])
                    .into_iter()
                    .find(|s| {
                        s.run.emphasis.base() == crate::ui::text::Emphasis::Math
                            && body.start + s.start == offset
                    })?;
                return Some((
                    body.start + span.start..body.start + span.end,
                    span.run.text,
                    false,
                ));
            }
            left += width;
            visible += crate::ui::text::visible_len(run);
        }
        None
    }

    /// The same source-backed math atom used by hit testing, in client coordinates.
    pub fn math_rect(
        &self,
        area: Rect,
        source: &str,
        scroll: f32,
        range: std::ops::Range<usize>,
    ) -> Option<Rect> {
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let block = self.live.parsed.block_at(range.start)?;
        let rb = &self.live.parsed.blocks[block];
        let lines = self.live.layout.block_line_range(block);
        for line in &self.live.layout.lines[lines] {
            if rb.start > range.start
                || rb.end < range.end
                || line.source.is_some()
                || line.visible_start == usize::MAX
            {
                continue;
            }
            if let document::Block::Math(tex) = &rb.block {
                if rb.start == range.start && rb.end == range.end {
                    let font_size = line.style.font_size() * crate::ui::text::MATH_SCALE;
                    let width = crate::ui::math_layout::size(tex, font_size)
                        .map(|(width, _)| width.min(document::content_width(area)))
                        .unwrap_or(document::content_width(area));
                    return Some(Rect::from_size(
                        origin_x + line.x,
                        area.top + line.y - scroll,
                        width,
                        line.height,
                    ));
                }
                continue;
            }
            let mut left = origin_x + line.x;
            let mut visible = line.visible_start;
            for run in &line.runs {
                let width = crate::ui::text::run_width(run, line.style);
                if run.emphasis.base() == crate::ui::text::Emphasis::Math
                    && self.live.mapping(line.block).source_at(visible) == range.start
                    && crate::ui::math_editor::formula(source, range.clone(), false).is_some()
                {
                    return Some(Rect::from_size(
                        left,
                        area.top + line.y - scroll,
                        width,
                        line.height,
                    ));
                }
                left += width;
                visible += crate::ui::text::visible_len(run);
            }
        }
        None
    }

    pub fn body_start(&self) -> usize {
        self.live.parsed.body_start
    }

    pub fn is_props_collapsed(&self, path: &Path) -> bool {
        self.props_collapsed.contains(path)
    }

    pub fn set_props_collapsed(&mut self, path: &Path, collapsed: bool) {
        if collapsed {
            self.props_collapsed.insert(path.to_path_buf());
        } else {
            self.props_collapsed.remove(path);
        }
        self.key = None;
    }

    pub(crate) const SLIDE_DOC_PREFIX: &'static str = "__mochi_slide__";

    pub fn is_slide_document(&self) -> bool {
        self.code_document
            .to_str()
            .is_some_and(|s| s.starts_with(Self::SLIDE_DOC_PREFIX))
    }

    pub fn migrate_document_path(&mut self, old_path: &Path, new_path: &Path) {
        if old_path == new_path {
            return;
        }
        if self.props_collapsed.remove(old_path) {
            self.props_collapsed.insert(new_path.to_path_buf());
        }
        if let Some(folded) = self.folded_headings.remove(old_path) {
            self.folded_headings.insert(new_path.to_path_buf(), folded);
        }
        if let Some(widths) = self.table_widths.remove(old_path) {
            self.table_widths.insert(new_path.to_path_buf(), widths);
        }
        if let Some(offsets) = self.table_offsets.remove(old_path) {
            self.table_offsets.insert(new_path.to_path_buf(), offsets);
        }
        if let Some(offsets) = self.code_offsets.remove(old_path) {
            self.code_offsets.insert(new_path.to_path_buf(), offsets);
        }
        if let Some(pos) = self.chunk_positions.remove(old_path) {
            self.chunk_positions.insert(new_path.to_path_buf(), pos);
        }
        if self.full_documents.remove(old_path) {
            self.full_documents.insert(new_path.to_path_buf());
        }
        if let Some((path, _)) = self.props_editing.as_mut() {
            if path == old_path {
                *path = new_path.to_path_buf();
            }
        }
        if self.code_document == old_path {
            self.code_document = new_path.to_path_buf();
        }
        self.key = None;
    }

    pub fn set_props_editing(
        &mut self,
        editing: Option<(PathBuf, crate::ui::properties_header::EditingSnapshot)>,
    ) {
        if self.props_editing != editing {
            self.props_editing = editing;
            self.key = None;
        }
    }

    pub fn set_props_hover(&mut self, hover: Option<crate::ui::properties_header::Hit>) -> bool {
        if self.props_hover != hover {
            self.props_hover = hover;
            true
        } else {
            false
        }
    }

    pub fn body_top_offset(&self, area: Rect) -> f32 {
        if self.code_document.as_os_str().is_empty() || self.is_slide_document() {
            return 0.0;
        }
        let raw_source = crate::ui::editor_preferences::current().live_line_source;
        let collapsed = self.props_collapsed.contains(&self.code_document);
        let editing = self
            .props_editing
            .as_ref()
            .filter(|(p, _)| *p == self.code_document)
            .map(|(_, snap)| (&snap.target, snap.text.as_str()));
        crate::ui::file_title::body_offset()
            + crate::ui::properties_header::extra_body_offset(
                area,
                self.live.source(),
                self.live.parsed.body_start,
                raw_source,
                collapsed,
                editing,
            )
    }

    pub fn folded_headings_for(&self, path: &Path) -> std::collections::HashSet<usize> {
        self.folded_headings.get(path).cloned().unwrap_or_default()
    }

    pub fn is_heading_folded(&self, path: &Path, start: usize) -> bool {
        self.folded_headings
            .get(path)
            .is_some_and(|set| set.contains(&start))
    }

    pub fn toggle_heading_fold(&mut self, path: &Path, start: usize) -> bool {
        let entry = self.folded_headings.entry(path.to_path_buf()).or_default();
        let now_folded = if entry.remove(&start) {
            false
        } else {
            entry.insert(start);
            true
        };
        self.key = None;
        now_folded
    }

    pub(super) fn container_screen_bottom(
        &self,
        area: Rect,
        scroll: f32,
        bi: usize,
        panel: &crate::ui::containers::Container,
    ) -> Option<f32> {
        let lines = self.live.layout.lines_for_block(bi);
        let first = lines.first()?;
        let last = lines.last()?;
        if !panel.open {
            return Some(area.top + last.y + last.height - scroll);
        }
        let end_block = match first.decoration {
            document::Decoration::Container { end, .. } => end,
            _ => self
                .live
                .parsed
                .blocks
                .partition_point(|b| b.start <= panel.footer.end),
        };
        let end_line = self
            .live
            .layout
            .lines
            .partition_point(|candidate| candidate.block < end_block);
        let bottom_local = self
            .live
            .layout
            .lines
            .get(end_line.saturating_sub(1))
            .filter(|candidate| candidate.block >= bi)
            .map(|candidate| (candidate.y + candidate.height).max(first.y + first.height) + 4.0)
            .unwrap_or(last.y + last.height);
        Some(area.top + bottom_local - scroll)
    }

    pub fn block_visual_rect(&self, area: Rect, scroll: f32, start: usize) -> Option<Rect> {
        let bi = self
            .live
            .parsed
            .blocks
            .iter()
            .position(|b| b.start == start)?;
        let lines = self.live.layout.lines_for_block(bi);
        let first = lines.first()?;
        let last = lines.last()?;
        let left = area.left + crate::ui::editor_preferences::current().padding_left;
        let width = document::content_width(area);
        let top = area.top + first.y - scroll;
        let bottom = match &self.live.parsed.blocks[bi].block {
            document::Block::Container(panel) => self
                .container_screen_bottom(area, scroll, bi, panel)
                .unwrap_or(area.top + last.y + last.height - scroll),
            _ => area.top + last.y + last.height - scroll,
        };
        Some(Rect::new(left, top, left + width, bottom.max(top + 20.0)))
    }

    pub fn blocks_intersecting_y(
        &self,
        area: Rect,
        scroll: f32,
        min_y: f32,
        max_y: f32,
    ) -> Vec<usize> {
        let mut out = Vec::new();
        for (bi, rb) in self.live.parsed.blocks.iter().enumerate() {
            if matches!(rb.block, document::Block::Blank) {
                continue;
            }
            let lines = self.live.layout.lines_for_block(bi);
            let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
                continue;
            };
            let top = area.top + first.y - scroll;
            let header_bottom = area.top + last.y + last.height - scroll;
            if let document::Block::Container(panel) = &rb.block {
                let full_bottom = self
                    .container_screen_bottom(area, scroll, bi, panel)
                    .unwrap_or(header_bottom);
                // 当框选碰到容器头部栏时直接选中容器；若仅在容器内部子块框选，由下方半交叠扩展决定是否升级为整块容器。
                let hits_header = header_bottom >= min_y && top <= max_y;
                let straddles_container =
                    full_bottom >= min_y && top <= max_y && (min_y < top || max_y > full_bottom);
                if hits_header || straddles_container {
                    out.push(rb.start);
                }
            } else if header_bottom >= min_y && top <= max_y {
                out.push(rb.start);
            }
        }

        // 若框选范围包含了容器头，或同时包含容器内外块（半交叠容器），扩展为整个容器内的全部块，防止移动半边 `:::`。
        loop {
            let mut changed = false;
            for rb in &self.live.parsed.blocks {
                let document::Block::Container(panel) = &rb.block else {
                    continue;
                };
                let header_selected = out.contains(&panel.header.start);
                let has_inside = out
                    .iter()
                    .any(|&s| s >= panel.body.start && s <= panel.body.end);
                let has_outside = out
                    .iter()
                    .any(|&s| s < panel.header.start || s > panel.footer.end);
                if header_selected || (has_inside && has_outside) {
                    if !header_selected {
                        out.push(panel.header.start);
                        changed = true;
                    }
                    for child in &self.live.parsed.blocks {
                        if !matches!(child.block, document::Block::Blank)
                            && child.start >= panel.header.start
                            && child.start <= panel.footer.end
                            && !out.contains(&child.start)
                        {
                            out.push(child.start);
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        out.sort_unstable();
        out
    }

    /// 根据指针纵坐标 `y` 计算块间拖拽排序的源码插入点与屏幕指示线纵坐标。
    pub fn block_drop_slot_at(&self, area: Rect, scroll: f32, y: f32) -> Option<(usize, f32)> {
        let source = self.live.source();
        let raw_block_start = |rb: &document::RangedBlock| -> usize {
            let s = if matches!(rb.block, document::Block::Code { .. }) {
                crate::ui::code_blocks::metadata(source, rb.start).0.start
            } else if matches!(rb.block, document::Block::Table { .. }) {
                mochi_core::table_style::attached_metadata_range(source, rb.start).start
            } else {
                rb.start
            };
            crate::ui::block_markers::standalone_marker_before(source, s)
                .map(|m| m.start)
                .unwrap_or(s)
        };
        let trailing_nl = |off: usize| -> usize {
            if source.get(off..).is_some_and(|s| s.starts_with("\r\n")) {
                2
            } else if source
                .get(off..)
                .is_some_and(|s| s.starts_with(['\n', '\r']))
            {
                1
            } else {
                0
            }
        };

        let mut slots: Vec<(usize, f32)> = Vec::new();
        for (bi, rb) in self.live.parsed.blocks.iter().enumerate() {
            let lines = self.live.layout.lines_for_block(bi);
            let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
                continue;
            };
            let top = area.top + first.y - scroll;
            let header_bottom = area.top + last.y + last.height - scroll;
            let start = raw_block_start(rb);
            if slots.is_empty() {
                slots.push((start, top - 2.0));
            }
            if let document::Block::Container(panel) = &rb.block {
                if slots.last().is_none_or(|&(off, _)| off != start) {
                    slots.push((start, top - 2.0));
                }
                if panel.open {
                    slots.push((panel.body.start, header_bottom + 2.0));
                }
                let full_bottom = self
                    .container_screen_bottom(area, scroll, bi, panel)
                    .unwrap_or(header_bottom);
                let nl = trailing_nl(panel.footer.end);
                slots.push((panel.footer.end + nl, full_bottom + 2.0));
                continue;
            }
            let nl = trailing_nl(rb.end);
            let mut slot_end = rb.end + nl;
            for cb in &self.live.parsed.blocks {
                if let document::Block::Container(panel) = &cb.block {
                    if rb.start >= panel.body.start && rb.end <= panel.body.end {
                        slot_end = slot_end.min(panel.body.end);
                    }
                }
            }
            slots.push((slot_end, header_bottom + 2.0));
        }
        slots
            .into_iter()
            .min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs()))
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn container_drop_slots_use_full_container_bottom_and_standalone_markers() {
        let src = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\nTop\n:::mochi-highlight color=\"blue\" title=\"Note\"\nChild 1\nChild 2\n:::\nBottom\n";
        let area = Rect::from_size(0.0, 0.0, 720.0, 600.0);
        let mut pane = DocPane::default();
        pane.ensure(area, Some(0), Some(src), None);

        // Slot 0 must step back before standalone block marker at offset 0
        let top_slot = pane.block_drop_slot_at(area, 0.0, 0.0).unwrap();
        assert_eq!(top_slot.0, 0);

        let panel = crate::ui::containers::scan(src).remove(0);
        let container_rect = pane
            .block_visual_rect(area, 0.0, panel.header.start)
            .unwrap();
        let child2_start = src.find("Child 2").unwrap();
        let child2_rect = pane.block_visual_rect(area, 0.0, child2_start).unwrap();
        assert!(
            container_rect.bottom > child2_rect.bottom,
            "container visual bottom ({}) must span past last child ({})",
            container_rect.bottom,
            child2_rect.bottom
        );

        // Dropping just below the container card must land AFTER `:::\n`, never inside `panel.body`
        let below_container = pane
            .block_drop_slot_at(area, 0.0, container_rect.bottom + 2.0)
            .unwrap();
        assert_eq!(below_container.0, panel.footer.end + 1);
    }

    #[test]
    fn migrate_document_path_transfers_all_path_keyed_maps() {
        let old_p = Path::new("notes/old.md");
        let new_p = Path::new("notes/new.md");
        let mut pane = DocPane::default();
        pane.set_props_collapsed(old_p, true);
        pane.toggle_heading_fold(old_p, 12);
        pane.set_code_document(old_p);
        pane.set_table_widths(40, vec![120.0, 180.0]);
        pane.table_offsets
            .entry(old_p.to_path_buf())
            .or_default()
            .insert(40, 32.0);
        pane.code_offsets
            .entry(old_p.to_path_buf())
            .or_default()
            .insert(80, 16.0);

        pane.migrate_document_path(old_p, new_p);

        assert!(!pane.is_props_collapsed(old_p));
        assert!(pane.is_props_collapsed(new_p));
        assert!(pane.is_heading_folded(new_p, 12));
        assert_eq!(pane.table_widths[new_p][&40], vec![120.0, 180.0]);
        assert_eq!(pane.table_offsets[new_p][&40], 32.0);
        assert_eq!(pane.code_offsets[new_p][&80], 16.0);
    }
}
