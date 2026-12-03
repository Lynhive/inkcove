//! 计算文档标题、图片和表格等内容的装饰与交互位置。
use super::*;

impl DocPane {
    pub fn hide_title(&mut self, hidden: bool) {
        self.title_hidden = hidden;
    }

    pub fn style_at(&self, offset: usize) -> TextStyle {
        self.live
            .locate(offset)
            .and_then(|(i, _)| self.live.layout.lines.get(i))
            .map(|l| l.style)
            .unwrap_or(TextStyle::Document)
    }

    pub fn title_rect(&self, area: Rect, scroll: f32) -> Rect {
        if self.code_document.as_os_str().is_empty() || self.is_slide_document() {
            Rect::ZERO
        } else {
            crate::ui::file_title::rect(area, scroll)
        }
    }

    pub fn set_image_size(&mut self, url: &str, size: (u32, u32)) -> bool {
        let changed = self.image_sizes.update_remote(url, size);
        if changed {
            self.key = None;
        }
        changed
    }

    pub fn table_cells(
        &self,
        area: Rect,
        source: &str,
        scroll: f32,
    ) -> Vec<crate::ui::table_edit::Cell> {
        let mut cells = Vec::new();
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let available = document::content_width(area);
        let content_left = origin;
        let content_right = origin + available;
        for (bi, block) in self.live.parsed.blocks.iter().enumerate() {
            if !matches!(block.block, document::Block::Table { .. }) {
                continue;
            }
            let raw_table = source.get(block.start..block.end).unwrap_or("");
            let html_rows =
                crate::ui::document::parse_html_table_cells(raw_table).map(|(rows, _)| rows);
            let mut offset = block.start;
            let source_rows = html_rows.is_none().then(|| {
                raw_table
                    .split_inclusive('\n')
                    .enumerate()
                    .filter_map(|(i, line)| {
                        let start = offset;
                        offset += line.len();
                        (i != 1).then_some((line, start))
                    })
                    .collect::<Vec<_>>()
            });
            for (ri, line) in self
                .live
                .layout
                .lines_for_block(bi)
                .iter()
                .filter(|l| {
                    l.block == bi && matches!(l.decoration, document::Decoration::TableRow { .. })
                })
                .enumerate()
            {
                let document::Decoration::TableRow { cols, header, .. } = line.decoration else {
                    continue;
                };
                let widths = self.widths_for(block.start, cols, available);
                let mut left = origin + line.x;
                if let Some(html_rows) = &html_rows {
                    let Some(row) = html_rows.get(ri) else {
                        continue;
                    };
                    for (col, html_cell) in row.iter().enumerate() {
                        let width = widths
                            .get(col)
                            .copied()
                            .unwrap_or(document::TABLE_CELL_MIN_WIDTH);
                        let align = line
                            .table_cells
                            .get(col)
                            .map_or(crate::ui::draw::Align::Leading, |cell| cell.align);
                        let top = area.top + line.y - scroll;
                        let unclipped = Rect::new(left, top, left + width, top + line.height);
                        let cl = left.clamp(content_left, content_right);
                        let cr = (left + width).clamp(content_left, content_right);
                        cells.push(crate::ui::table_edit::Cell {
                            range: block.start + html_cell.range.start
                                ..block.start + html_cell.range.end,
                            header,
                            rect: Rect::new(cl, top, cr, top + line.height),
                            unclipped_rect: unclipped,
                            clip_bounds: Some((content_left, content_right)),
                            references: self.live.references.clone(),
                            align,
                            html_content: Some(html_cell.content.clone()),
                        });
                        left += width;
                    }
                } else {
                    let Some((raw, start)) = source_rows.as_ref().and_then(|r| r.get(ri)) else {
                        continue;
                    };
                    for (col, range) in crate::ui::table_edit::ranges(raw, *start)
                        .into_iter()
                        .enumerate()
                    {
                        let width = widths
                            .get(col)
                            .copied()
                            .unwrap_or(document::TABLE_CELL_MIN_WIDTH);
                        let align = line
                            .table_cells
                            .get(col)
                            .map_or(crate::ui::draw::Align::Leading, |cell| cell.align);
                        let top = area.top + line.y - scroll;
                        let unclipped = Rect::new(left, top, left + width, top + line.height);
                        let cl = left.clamp(content_left, content_right);
                        let cr = (left + width).clamp(content_left, content_right);
                        cells.push(crate::ui::table_edit::Cell {
                            range,
                            header,
                            rect: Rect::new(cl, top, cr, top + line.height),
                            unclipped_rect: unclipped,
                            clip_bounds: Some((content_left, content_right)),
                            references: self.live.references.clone(),
                            align,
                            html_content: None,
                        });
                        left += width;
                    }
                }
            }
        }
        cells
    }

    pub fn scroll_table(&mut self, area: Rect, scroll: f32, x: f32, y: f32, delta: f32) -> bool {
        if !area.contains(x, y) {
            return false;
        }
        let y = y - area.top + scroll;
        let Some(line) = self.live.layout.lines.iter().find(|l| {
            l.y <= y
                && y < l.y + l.height
                && matches!(l.decoration, document::Decoration::TableRow { .. })
        }) else {
            return false;
        };
        let document::Decoration::TableRow { cols, .. } = line.decoration else {
            return false;
        };
        let width = document::content_width(area);
        let start = self.live.parsed.blocks[line.block].start;
        let max = (self.widths_for(start, cols, width).iter().sum::<f32>() - width).max(0.0);
        let value = self
            .table_offsets
            .entry(self.code_document.clone())
            .or_default()
            .entry(start)
            .or_default();
        *value = (*value - delta).clamp(0.0, max);
        self.invalidate();
        true
    }

    /// Shift+滚轮在未换行的长代码块上横向浏览。
    pub fn scroll_code(&mut self, area: Rect, scroll: f32, x: f32, y: f32, delta: f32) -> bool {
        if crate::ui::editor_preferences::current().code_wrap || !area.contains(x, y) {
            return false;
        }
        let y = y - area.top + scroll;
        let Some(line) = self.live.layout.lines.iter().find(|line| {
            line.y <= y
                && y < line.y + line.height
                && matches!(line.decoration, document::Decoration::CodeBackground { .. })
        }) else {
            return false;
        };
        let max = document::code_horizontal_overflow(
            &self.live.layout,
            line.block,
            document::content_width(area),
        );
        if max <= 0.0 {
            return false;
        }
        let start = self.live.parsed.blocks[line.block].start;
        let offset = self.code_offset(line.block, area);
        self.set_code_scroll(start, (offset - delta).clamp(0.0, max));
        true
    }

    pub fn content_height(&self) -> f32 {
        self.live.layout.height
    }

    pub fn block_handle(
        &self,
        area: Rect,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<(Rect, usize, bool)> {
        if !area.contains(x, y) {
            return None;
        }
        let local_y = y - area.top + scroll;
        // 分隔线只绘制为 1 像素高；菜单仍需要有足够大的点击区域，
        // 应使用两侧留白，但不能改变文档布局。
        let first_candidate = self
            .live
            .layout
            .lines
            .partition_point(|line| line.y + line.height + 7.0 <= local_y);
        let line = self.live.layout.lines[first_candidate..]
            .iter()
            .take_while(|line| line.y - 7.0 <= local_y)
            .find(|l| {
                let padding = if matches!(l.decoration, document::Decoration::Divider) {
                    7.0
                } else {
                    0.0
                };
                l.y - padding <= local_y && local_y < l.y + l.height + padding
            })?;
        let block_lines = self.live.layout.lines_for_block(line.block);
        let first = block_lines.first()?;
        let last = block_lines.last()?;
        let block = &self.live.parsed.blocks[line.block];
        let text_left =
            area.left + crate::ui::editor_preferences::current().padding_left + first.x.max(0.0);
        let left = (text_left - 23.0).max(area.left + 4.0);
        // 窄左留白仍须给正文让出命中区域；保留空矩形供右键菜单定位块。
        let right = (left + 21.0).min(text_left - 2.0);
        let left = left.min(right);
        let block_top = area.top + first.y - scroll;
        let block_bottom = match &block.block {
            document::Block::Container(panel) => self
                .container_screen_bottom(area, scroll, line.block, panel)
                .unwrap_or(area.top + last.y + last.height - scroll),
            _ => area.top + last.y + last.height - scroll,
        };
        let top = match &block.block {
            document::Block::Table { .. }
            | document::Block::Interactive { .. }
            | document::Block::LinkedBase { .. }
            | document::Block::Code { .. }
            | document::Block::Container(_)
            | document::Block::Image { .. } => {
                (y - 12.0).clamp(block_top, (block_bottom - 24.0).max(block_top))
            }
            _ => block_top + 3.0,
        };
        Some((
            Rect::new(left, top, right, top + 24.0),
            block.start,
            matches!(block.block, document::Block::Blank),
        ))
    }

    /// 点在表格、代码块或图片右侧的空白处时返回该块起点；用于在块下方插入新行。
    /// 只认块已绘制区域右侧且在编辑区内的空白，不覆盖块自身、左侧把手或下方空白，
    /// 因而不影响选择、拖动、缩放等现有交互。
    pub fn trailing_block_at(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<usize> {
        if !area.contains(x, y) {
            return None;
        }
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_y = y - area.top + scroll;
        let line = self
            .live
            .layout
            .lines
            .iter()
            .find(|l| l.y <= local_y && local_y < l.y + l.height)?;
        let block = self.live.parsed.blocks.get(line.block)?;
        let right = match &block.block {
            document::Block::Table { .. } => {
                origin + line.x + line.table_cells.iter().map(|cell| cell.width).sum::<f32>()
            }
            document::Block::Code { .. } => origin + document::content_width(area),
            document::Block::Image { .. } if line.decoration == document::Decoration::Image => {
                document::image_frame(line, area, scroll).right
            }
            _ => return None,
        };
        (x > right + 6.0).then_some(block.start)
    }

    pub fn image_at(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<usize> {
        let line = self.live.layout.lines.iter().find(|l| {
            l.decoration == document::Decoration::Image
                && document::image_frame(l, area, scroll).contains(x, y)
        })?;
        Some(self.live.parsed.blocks[line.block].start)
    }

    pub fn container_at(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<(usize, bool)> {
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_y = y - area.top + scroll;
        let line = self.live.layout.lines.iter().find(|l| {
            matches!(l.decoration, document::Decoration::Container { .. })
                && l.y <= local_y
                && local_y < l.y + l.height
                && x >= origin + l.x
                && x <= origin + document::content_width(area) - l.x
        })?;
        let toggle = matches!(
            line.decoration,
            document::Decoration::Container { details: true, .. }
        ) && x < origin + document::content_width(area) - line.x - 34.0;
        Some((self.live.parsed.blocks[line.block].start, toggle))
    }

    pub fn set_tail_height(&mut self, height: f32) {
        self.tail_height = height;
    }

    pub fn set_code_document(&mut self, path: &Path) {
        if self.code_document != path {
            self.remember_chunk();
            self.code_document = path.to_path_buf();
            self.code_state = Default::default();
            self.layout_cache.clear();
            self.mapping_cache.clear();
            self.live = Default::default();
            self.complete = false;
            self.chunk_plan = None;
            self.chunk_index = 0;
            self.layout_blocks = 0..0;
            self.background_headers.clear();
            self.invalidate();
        }
    }

    /// 后台标签页保留可复用的布局，但标签页关闭后，
    /// 应释放最后一个文档，不要在查看其他内容时继续占用。
    pub fn retain_open_documents(&mut self, paths: &[&Path]) {
        self.chunk_positions
            .retain(|path, _| paths.contains(&path.as_path()));
        self.full_documents
            .retain(|path| paths.contains(&path.as_path()));
        self.table_offsets
            .retain(|path, _| paths.contains(&path.as_path()));
        self.table_widths
            .retain(|path, _| paths.contains(&path.as_path()));
        self.code_offsets
            .retain(|path, _| paths.contains(&path.as_path()));
        if !self.code_document.as_os_str().is_empty()
            && !paths.contains(&self.code_document.as_path())
        {
            self.code_document = PathBuf::new();
            self.code_state = Default::default();
            self.live = Default::default();
            self.complete = false;
            self.chunk_plan = None;
            self.layout_blocks = 0..0;
            self.background_headers.clear();
            self.loading = None;
            self.loading_caret = None;
            self.layout_cache.clear();
            self.mapping_cache.clear();
            self.image_sizes.clear();
            self.base_dir = None;
            self.key = None;
            self.desired_x = 0.0;
        }
    }

    pub fn toggle_code(&mut self, buffer: &mut TextBuffer, start: usize) {
        let mut attrs = crate::ui::code_blocks::metadata(buffer.text(), start).1;
        attrs.collapsed = !attrs.collapsed;
        crate::ui::code_blocks::update(buffer, start, attrs);
        self.invalidate();
    }

    pub fn set_code_title(&mut self, buffer: &mut TextBuffer, start: usize, title: String) {
        let mut attrs = crate::ui::code_blocks::metadata(buffer.text(), start).1;
        attrs.title = title;
        crate::ui::code_blocks::update(buffer, start, attrs);
        self.invalidate();
    }

    pub fn code_title(&self, start: usize) -> String {
        self.code_state
            .blocks
            .get(&start)
            .map(|s| s.title.clone())
            .unwrap_or_default()
    }

    pub fn code_header_at(
        &self,
        area: Rect,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<crate::ui::code_blocks::Hit> {
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_y = y - area.top + scroll;
        let line = if document::code_show_title() {
            self.live.layout.lines.get(self.live.line_at(local_y)?)?
        } else {
            let pad = document::code_pad_y().max(24.0);
            let upper = self
                .live
                .layout
                .lines
                .partition_point(|line| line.y <= local_y);
            self.live.layout.lines[..upper]
                .iter()
                .rev()
                .take_while(|line| local_y < line.y + pad)
                .find(|line| matches!(line.decoration, document::Decoration::CodeHeader { .. }))?
        };
        let height = if document::code_show_title() {
            line.height
        } else {
            document::code_pad_y().max(24.0)
        };
        if !matches!(line.decoration, document::Decoration::CodeHeader { .. })
            || local_y < line.y
            || local_y >= line.y + height
        {
            return None;
        }
        let header = Rect::new(
            origin_x,
            area.top + line.y - scroll,
            origin_x + document::card_width(area),
            area.top + line.y - scroll + height,
        );
        crate::ui::code_blocks::hit(header, self.live.parsed.blocks[line.block].start, x, y)
    }

    pub fn code_header_rect(&self, area: Rect, scroll: f32, start: usize) -> Option<Rect> {
        let line = self.live.layout.lines.iter().find(|line| {
            matches!(line.decoration, document::Decoration::CodeHeader { .. })
                && self
                    .live
                    .parsed
                    .blocks
                    .get(line.block)
                    .is_some_and(|block| block.start == start)
        })?;
        let left = area.left + crate::ui::editor_preferences::current().padding_left;
        let height = if document::code_show_title() {
            line.height
        } else {
            document::code_pad_y().max(24.0)
        };
        Some(Rect::new(
            left,
            area.top + line.y - scroll,
            left + document::card_width(area),
            area.top + line.y - scroll + height,
        ))
    }

    /// 让排版失效。换标签、改宽度、切模式、等长替换之后都要调。
    pub fn invalidate(&mut self) {
        self.key = None;
        self.loading = None;
        self.loading_caret = None;
    }

    /// 文档所在目录。换标签时调；图片尺寸缓存一并清掉（同名相对路径在别的目录指向别的文件）。
    pub fn set_base_dir(&mut self, dir: Option<&Path>) {
        if self.base_dir.as_deref() != dir {
            self.base_dir = dir.map(Path::to_path_buf);
            self.image_sizes.clear();
            self.key = None;
        }
    }
}
