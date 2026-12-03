//! 管理文档布局缓存，并按需构建或更新排版结果。
use super::*;

/// A pane's sources share one base directory. Probe each local file or data URI only
/// when layout asks for it. Remote dimensions arrive separately from the worker.
#[derive(Default)]
pub(super) struct ImageSizes(std::cell::RefCell<HashMap<String, Option<(u32, u32)>>>);

impl ImageSizes {
    pub(super) fn sizer<'a>(
        &'a self,
        base: Option<&'a Path>,
    ) -> impl Fn(&str) -> Option<(u32, u32)> + 'a {
        move |src| {
            let mut sizes = self.0.borrow_mut();
            if let Some(size) = sizes.get(src) {
                return *size;
            }
            let resolved = document::resolve_image_src(src, base);
            let size = crate::ui::imginfo::source_dimensions(&resolved);
            sizes.insert(src.to_owned(), size);
            size
        }
    }

    pub(super) fn update_remote(&mut self, url: &str, size: (u32, u32)) -> bool {
        let Some(entry) = self.0.get_mut().get_mut(url) else {
            return false;
        };
        entry.replace(size) != Some(size)
    }

    pub(super) fn clear(&mut self) {
        self.0.get_mut().clear();
    }
}

impl DocPane {
    pub fn set_inline_zones(&mut self, zones: Vec<(std::ops::Range<usize>, f32)>) {
        if self.inline_zones != zones {
            self.inline_zones = zones;
            self.inline_zone_anchors.clear();
            self.key = None;
            self.loading = None;
            self.loading_caret = None;
        }
    }

    pub fn inline_zone_anchors(&self) -> &[f32] {
        &self.inline_zone_anchors
    }

    /// 若当前缓存的解析树与 `source` 一致，直接借用返回，避免按键/剪贴板路径重复做 O(N) 全量解析。
    pub fn cached_parsed(&self, source: &str) -> Option<&document::Parsed> {
        (self.live.source() == source).then_some(&self.live.parsed)
    }

    /// 将宽度取整后纳入缓存 key，防止拖拽窗口时浮点宽度连续微调导致每帧重排。
    /// 未聚焦时按 Markdown 渲染语义折叠分隔空行。
    pub fn ensure(
        &mut self,
        area: Rect,
        tab: Option<usize>,
        text: Option<&str>,
        cursor: Option<usize>,
    ) {
        let text = text.unwrap_or("");
        self.ensure_generation(area, tab, text, cursor, (false, content_hash(text)));
    }

    /// 正式编辑器路径中，缓冲区准确知道内容何时变化，
    /// 因此检查缓存时不能重新扫描整篇文档。
    pub fn ensure_buffer(
        &mut self,
        area: Rect,
        tab: Option<usize>,
        buffer: &TextBuffer,
        cursor: Option<usize>,
    ) {
        self.ensure_generation(area, tab, buffer.text(), cursor, (true, buffer.revision()));
    }

    pub(super) fn ensure_generation(
        &mut self,
        area: Rect,
        tab: Option<usize>,
        text: &str,
        cursor: Option<usize>,
        generation: (bool, u64),
    ) {
        #[cfg(debug_assertions)]
        let profile_start = std::time::Instant::now();
        let width = document::content_width(area);
        self.code_view_width = width;
        let tab = tab.unwrap_or(usize::MAX);
        let width_key = width.round() as u32;
        let live_line_source = crate::ui::editor_preferences::current().live_line_source;
        let old_height = self.live.layout.height;
        if !live_line_source
            && self.inline_zones.is_empty()
            && (self.chunk_plan.is_some() || text.len() < crate::ui::large_document::SIZE_BYTES)
            && self.key.is_some_and(|(t, w, _, old_generation, active)| {
                t == tab && w == width_key && active.is_none() && old_generation != generation
            })
            && self.live.update_inline(text, width)
        {
            if let Some(plan) = &mut self.chunk_plan {
                plan.rebase(text, &self.live.parsed);
            }
            self.code_state.reconcile_parsed(text, &self.live.parsed);
            if let Some(progress) = &mut self.loading {
                progress.shift_y(self.live.layout.height - old_height);
            }
            self.rebuild_background_index();
            self.key = Some((tab, width_key, text.len(), generation, None));
            return;
        }
        // 上一次的键仍有效，表示已解析的块范围仍对应
        // 当前缓冲区。宽度变化不会影响解析，因此调整窗口大小后
        // 也可以继续使用同一份 Parsed。内容指纹可避免
        // 内容长度相同但实际内容不同的文档误用旧几何信息。
        let reusable_parsed = self.key.is_some_and(|(t, _, len, hash, _)| {
            t == tab && len == text.len() && hash == generation
        });
        let mut parsed = None;
        // 空段落已经有准确的源码行范围，因此移动光标
        // 不会让已渲染的几何信息失效。只有用户主动启用源码行模式时，
        // 布局键才需要记录当前块。
        let active = cursor.filter(|_| live_line_source).and_then(|c| {
            if reusable_parsed {
                let active = self.live.parsed.block_at(c);
                if live_line_source
                    || active.is_some_and(|bi| {
                        matches!(self.live.parsed.blocks[bi].block, document::Block::Blank)
                    })
                {
                    active
                } else {
                    None
                }
            } else {
                let next = document::parse_ranged(text);
                let active = next.block_at(c);
                let keep = live_line_source
                    || active
                        .is_some_and(|bi| matches!(next.blocks[bi].block, document::Block::Blank));
                parsed = Some(next);
                if keep {
                    active
                } else {
                    None
                }
            }
        });
        let key = (tab, width_key, text.len(), generation, active);
        if self.key == Some(key) {
            if let Some(cursor) = cursor {
                self.reveal_chunk(area, cursor);
            }
            if let Some(cursor) = cursor {
                if self.is_loading() && self.live.locate(cursor).is_none() {
                    self.loading_caret = Some(cursor);
                }
            }
            return;
        }
        let parsed = parsed.unwrap_or_else(|| {
            if reusable_parsed {
                // ensure 替换旧几何信息时，没有调用方会读取它；
                // 直接移动已解析的值，就不必为了调整文档宽度
                // 而复制整篇长文档。
                std::mem::take(&mut self.live.parsed)
            } else {
                document::parse_ranged(text)
            }
        });
        let chunk_anchor = cursor
            .or_else(|| {
                self.chunk_plan
                    .as_ref()
                    .and_then(|plan| plan.chunks.get(self.chunk_index))
                    .map(|c| c.source.start)
            })
            .or_else(|| self.chunk_positions.get(&self.code_document).copied())
            .unwrap_or(0);
        self.chunk_plan = crate::ui::large_document::Plan::build(text, &parsed);
        self.chunk_index = self
            .chunk_plan
            .as_ref()
            .map_or(0, |p| p.chunk_at(chunk_anchor));
        self.layout_blocks = if self.is_chunked() {
            self.chunk_plan.as_ref().unwrap().chunks[self.chunk_index]
                .blocks
                .clone()
        } else {
            0..parsed.blocks.len()
        };
        #[cfg(debug_assertions)]
        let parse_elapsed = profile_start.elapsed();
        if self.is_chunked()
            || (self.progressive
                && self.inline_zones.is_empty()
                && !live_line_source
                && !self.complete)
        {
            self.code_state.reconcile_parsed(text, &parsed);
            self.live = live::LiveLayout::pending(text, parsed, &self.mapping_cache, width);
            self.background_headers.clear();
            self.loading = Some(document::LayoutProgress::default());
            self.key = Some(key);
            if live_line_source && self.is_chunked() {
                self.layout_current_source_line(area, cursor);
                self.apply_inline_zones(area);
            } else if !self.inline_zones.is_empty() {
                while self.is_loading() {
                    self.advance_loading(area);
                }
            } else {
                self.advance_loading(area);
            }
            if let Some(cursor) = cursor {
                self.advance_loading_to_cursor(area, cursor);
            }
            self.loading_caret = cursor.filter(|&cursor| self.live.locate(cursor).is_none());
            return;
        }
        self.loading = None;
        self.loading_caret = None;
        self.complete = true;
        self.live = live::layout_cached(
            text,
            parsed,
            cursor,
            width,
            &self.image_sizes.sizer(self.base_dir.as_deref()),
            &mut self.layout_cache,
            &mut self.mapping_cache,
        );
        #[cfg(debug_assertions)]
        let layout_elapsed = profile_start.elapsed();
        let state = &mut self.code_state;
        state.reconcile_parsed(text, &self.live.parsed);
        state.apply(&self.live.parsed, &mut self.live.layout);
        if let Some(widths) = self.table_widths.get(&self.code_document) {
            for (bi, rb) in self.live.parsed.blocks.iter().enumerate() {
                if let Some(table) = widths.get(&rb.start) {
                    self.live.layout.table_widths.insert(bi, table.clone());
                }
            }
        }
        self.live
            .layout
            .reflow_tables_with_images(width, &self.image_sizes.sizer(self.base_dir.as_deref()));
        apply_folded_headings(
            self.folded_headings.get(&self.code_document),
            &self.live.parsed,
            &mut self.live.layout,
        );
        if let Some(offsets) = self.table_offsets.get(&self.code_document) {
            for line in &mut self.live.layout.lines {
                if let document::Decoration::TableRow { cols, .. } = line.decoration {
                    let start = self.live.parsed.blocks[line.block].start;
                    let full = self
                        .live
                        .layout
                        .table_widths
                        .get(&line.block)
                        .filter(|w| w.len() == cols)
                        .map(|w| w.iter().sum())
                        .unwrap_or(document::table_column_width(cols, width) * cols as f32);
                    let max = (full - width).max(0.0);
                    line.x -= offsets.get(&start).copied().unwrap_or(0.0).min(max);
                }
            }
        }
        if !crate::ui::editor_preferences::current().code_wrap {
            let width = document::content_width(area);
            for bi in 0..self.live.parsed.blocks.len() {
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
                    .and_then(|offsets| offsets.get(&start))
                    .copied()
                    .unwrap_or(0.0);
                if offset > 0.0 {
                    let offset = offset.min(document::code_horizontal_overflow(
                        &self.live.layout,
                        bi,
                        width,
                    ));
                    let range = self.live.layout.block_line_range(bi);
                    for line in &mut self.live.layout.lines[range] {
                        if line.block == bi
                            && matches!(
                                line.decoration,
                                document::Decoration::CodeBackground { .. }
                            )
                        {
                            line.x -= offset;
                        }
                    }
                }
            }
        }
        if !self.code_document.as_os_str().is_empty() {
            let offset = self.body_top_offset(area);
            for line in &mut self.live.layout.lines {
                line.y += offset;
            }
            for heading in &mut self.live.layout.headings {
                heading.y += offset;
            }
            self.live.layout.height += offset;
        }
        self.apply_inline_zones(area);
        self.rebuild_background_index();
        self.key = Some(key);
        #[cfg(debug_assertions)]
        if std::env::var_os("MOCHI_PROFILE_LAYOUT").is_some() {
            eprintln!(
                "layout bytes={} blocks={} lines={} parse={:?} layout={:?} post={:?}",
                text.len(),
                self.live.parsed.blocks.len(),
                self.live.layout.lines.len(),
                parse_elapsed,
                layout_elapsed - parse_elapsed,
                profile_start.elapsed() - layout_elapsed
            );
        }
    }

    pub(super) fn apply_inline_zones(&mut self, area: Rect) {
        self.inline_zone_anchors.clear();
        if self.inline_zones.is_empty() {
            return;
        }
        let zones = self.inline_zones.clone();
        if self.live.layout.lines.is_empty() {
            let mut cursor_y = if !self.code_document.as_os_str().is_empty() {
                self.body_top_offset(area)
            } else {
                0.0
            };
            for (_, gap) in zones {
                let gap = gap.max(0.0);
                self.inline_zone_anchors.push(cursor_y);
                cursor_y += gap;
                self.live.layout.height += gap;
            }
            return;
        }

        let mut last_anchor_idx: Option<usize> = None;
        let mut stacked_bottom_y: f32 = 0.0;
        for (range, raw_gap) in zones {
            let gap = raw_gap.max(0.0);
            let anchor_idx = self.locate_inline_zone_line(&range);
            let anchor_bottom = if last_anchor_idx == Some(anchor_idx) {
                stacked_bottom_y
            } else {
                self.live.layout.lines[anchor_idx].y + self.live.layout.lines[anchor_idx].height
            };
            self.inline_zone_anchors.push(anchor_bottom);
            last_anchor_idx = Some(anchor_idx);
            stacked_bottom_y = anchor_bottom + gap;

            let shift_threshold_y = self.live.layout.lines[anchor_idx].y;
            for line in &mut self.live.layout.lines[anchor_idx + 1..] {
                line.y += gap;
            }
            for heading in &mut self.live.layout.headings {
                if heading.y > shift_threshold_y + 0.5 {
                    heading.y += gap;
                }
            }
            self.live.layout.height += gap;
        }
    }

    fn locate_inline_zone_line(&self, range: &std::ops::Range<usize>) -> usize {
        let source = self.live.source();
        let start = floor_char_boundary_in(source, range.start.min(source.len()));
        let mut end = floor_char_boundary_in(source, range.end.min(source.len()));
        while end > start && matches!(source.as_bytes().get(end - 1), Some(b'\n' | b'\r')) {
            end -= 1;
        }
        let probe = if end > start {
            floor_char_boundary_in(source, end - 1)
        } else {
            start
        };

        let mut idx = self
            .live
            .locate(probe)
            .map(|(line_idx, _)| line_idx)
            .or_else(|| {
                self.live.layout.lines.iter().rposition(|line| {
                    self.live
                        .parsed
                        .blocks
                        .get(line.block)
                        .is_some_and(|b| b.start <= probe)
                })
            })
            .unwrap_or(0)
            .min(self.live.layout.lines.len() - 1);

        let block_idx = self.live.layout.lines[idx].block;
        if let Some(rb) = self.live.parsed.blocks.get(block_idx) {
            if matches!(
                rb.block,
                document::Block::Code { .. }
                    | document::Block::Table { .. }
                    | document::Block::Math(_)
                    | document::Block::Interactive(_)
                    | document::Block::LinkedBase { .. }
                    | document::Block::Image { .. }
            ) {
                let block_range = self.live.layout.block_line_range(block_idx);
                if !block_range.is_empty() {
                    idx = idx.max(block_range.end - 1);
                }
            }
        }

        let target_y = self.live.layout.lines[idx].y;
        while idx + 1 < self.live.layout.lines.len()
            && self.live.layout.lines[idx + 1].y <= target_y + 0.5
        {
            idx += 1;
        }
        idx
    }
}

fn floor_char_boundary_in(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub(super) fn apply_folded_headings(
    folded: Option<&std::collections::HashSet<usize>>,
    parsed: &document::Parsed,
    layout: &mut document::Layout,
) {
    let Some(folded) = folded else {
        return;
    };
    if folded.is_empty() {
        return;
    }
    let mut hidden_blocks = std::collections::HashSet::new();
    for (bi, rb) in parsed.blocks.iter().enumerate() {
        if let document::Block::Heading { level, .. } = rb.block {
            if folded.contains(&rb.start) {
                for (bj, next) in parsed.blocks.iter().enumerate().skip(bi + 1) {
                    if let document::Block::Heading { level: l2, .. } = next.block {
                        if l2 <= level {
                            break;
                        }
                    }
                    hidden_blocks.insert(bj);
                }
            }
        }
    }
    if hidden_blocks.is_empty() || layout.lines.is_empty() {
        return;
    }
    let mut kept = Vec::with_capacity(layout.lines.len());
    let mut removed_height = 0.0_f32;
    let mut idx = 0;
    while idx < layout.lines.len() {
        if hidden_blocks.contains(&layout.lines[idx].block) {
            let top = layout.lines[idx].y;
            let mut bottom = top + layout.lines[idx].height;
            let mut end = idx + 1;
            while end < layout.lines.len() && hidden_blocks.contains(&layout.lines[end].block) {
                bottom = bottom.max(layout.lines[end].y + layout.lines[end].height);
                end += 1;
            }
            let next_top = layout.lines.get(end).map(|l| l.y).unwrap_or(layout.height);
            removed_height += (next_top - top).max(bottom - top).max(0.0);
            idx = end;
        } else {
            let mut line = layout.lines[idx].clone();
            line.y = (line.y - removed_height).max(0.0);
            kept.push(line);
            idx += 1;
        }
    }
    layout.lines = kept;
    layout.height = (layout.height - removed_height).max(0.0);
}
