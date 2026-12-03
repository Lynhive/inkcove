//! 绘制文档正文、光标、覆盖层和滚动区域。
use super::*;
use crate::ui::interaction::ScrollState;

impl DocPane {
    /// 分片模式的大纲来自全文索引，不依赖尚未挂载片段的排版几何。
    pub fn headings(&self) -> &[document::Heading] {
        self.chunk_plan
            .as_ref()
            .map_or(&self.live.layout.headings, |p| &p.headings)
    }

    pub fn paint(&self, list: &mut DrawList, area: Rect, scroll: f32, p: &Palette) {
        if !self.is_slide_document() {
            if let Some(name) = self.code_document.file_stem() {
                crate::ui::file_title::paint(
                    list,
                    area,
                    scroll,
                    &name.to_string_lossy(),
                    self.title_hidden,
                    p,
                );
            }
            if !self.code_document.as_os_str().is_empty() {
                let raw_source = crate::ui::editor_preferences::current().live_line_source;
                let collapsed = self.props_collapsed.contains(&self.code_document);
                let snap = self
                    .props_editing
                    .as_ref()
                    .filter(|(path, _)| *path == self.code_document)
                    .map(|(_, s)| s);
                crate::ui::properties_header::paint(
                    list,
                    area,
                    scroll,
                    self.live.source(),
                    self.live.parsed.body_start,
                    raw_source,
                    crate::ui::properties_header::PaintState {
                        collapsed,
                        hover: self.props_hover.as_ref(),
                        editing: snap.map(|s| (&s.target, s.text.as_str())),
                        editing_cursor: snap.map_or(0, |s| s.cursor),
                        editing_selection: snap.and_then(|s| s.selection),
                    },
                    p,
                );
            }
        }
        document::paint_in_indexed(
            list,
            area,
            &self.live.layout,
            scroll,
            self.base_dir.as_deref(),
            p,
            &self.background_headers,
            self.progress_drag.as_ref().map(|drag| drag.preview()),
        );
        self.paint_embeds(list, area, scroll, p);
        if let Some(progress) = self.loading.as_ref().filter(|_| self.is_loading()) {
            let status = Rect::new(
                area.left + 12.0,
                area.bottom - 30.0,
                area.right - 12.0,
                area.bottom,
            );
            list.rect(status, p.area_main_default);
            let percent = progress.next_block * 100 / self.layout_blocks.len().max(1);
            list.text(
                status,
                if self.is_chunked() {
                    mochi_i18n::message(
                        "app.document.loading_current_chunk",
                        &[("percent", percent.to_string())],
                    )
                } else {
                    mochi_i18n::message(
                        "app.document.layout_remaining_content",
                        &[("percent", percent.to_string())],
                    )
                },
                TextStyle::Caption,
                p.muted,
            );
        }
    }

    /// 光标与选区叠层。只读场景（没有缓冲区）不调。
    #[allow(clippy::too_many_arguments)]
    pub fn paint_overlay(
        &self,
        list: &mut DrawList,
        area: Rect,
        buffer: &TextBuffer,
        scroll: f32,
        active: bool,
        caret: bool,
        p: &Palette,
    ) {
        live::paint_overlay(list, area, &self.live, buffer, scroll, active, caret, p);
    }

    pub fn max_scroll(&self, area: Rect) -> f32 {
        ScrollState::new(self.live.layout.height + self.tail_height, area.height()).max_offset()
    }

    pub fn caret_rect(&self, area: Rect, buffer: &TextBuffer, scroll: f32) -> Option<Rect> {
        live::caret_in_area(area, &self.live, buffer, scroll)
    }

    /// 包含 `offset` 的可视行的内容起点。续行占位行使用该值计算左边界，
    /// 从而在嵌套列表和引用块中保留实际缩进。
    pub fn line_left(&self, area: Rect, offset: usize) -> Option<f32> {
        let (line_index, _) = self.live.locate(offset)?;
        let line = self.live.layout.lines.get(line_index)?;
        Some(area.left + crate::ui::editor_preferences::current().padding_left + line.x)
    }
}
