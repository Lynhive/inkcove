//! 编辑器微交互状态机（Editor Craft）：
//! - 左侧 `⋮⋮` 块手柄上下拖拽排序（含折叠标题子树与框选多块同时移动）
//! - 边距拖拽多块框选（直角选框 + 多块高亮）
//! - 格式刷（单击刷一次、双击锁定连刷、`Esc` 退出）
//! - 代码块复制状态反馈与纯 Markdown 文件中的扩展格式提示

use super::*;
use crate::ui::document::{Block, Parsed};
use crate::ui::editor::TextBuffer;
use mochi_core::markdown_lite::atx_heading_prefix;
use std::ops::Range;
use std::time::{Duration, Instant};

const DRAG_THRESHOLD: f32 = 5.0;
const DOUBLE_CLICK_MS: u64 = 400;
const COPIED_BADGE_MS: u64 = 1500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FormatSpec {
    pub heading_level: u8,
    pub block_kind: Option<Format>,
    pub align: Align,
    /// bit 0: Bold, 1: Italic, 2: Underline, 3: Strike, 4: Code
    pub inline_flags: u8,
    pub fg_color: Option<u32>,
    pub bg_color: Option<u32>,
}

impl FormatSpec {
    pub fn capture(source: &str, selection: (usize, usize)) -> Self {
        let probe = selection.0.min(source.len());
        let state = toolbar::State::at(source, probe);
        let block_kind = [
            Format::BulletList,
            Format::OrderedList,
            Format::TaskList,
            Format::Quote,
        ]
        .into_iter()
        .find(|f| state.active.contains(f));

        let mut inline_flags = 0u8;
        for (bit, fmt) in [
            (1u8, Format::Bold),
            (2, Format::Italic),
            (4, Format::Underline),
            (8, Format::Strike),
            (16, Format::Code),
        ] {
            if state.active.contains(&fmt) {
                inline_flags |= bit;
            }
        }

        let (line_start, line_end) = format::line_range(source, probe);
        let line = &source[line_start..line_end];
        let mut fg_color = None;
        let mut bg_color = None;
        for span in crate::ui::text::parse_inline_spans(line) {
            let abs_s = line_start + span.start;
            let abs_e = line_start + span.end;
            let overlaps = if selection.0 < selection.1 {
                abs_s < selection.1 && abs_e > selection.0
            } else {
                abs_s <= probe && probe <= abs_e
            };
            if overlaps {
                match span.run.emphasis {
                    crate::ui::text::Emphasis::Bold => inline_flags |= 1,
                    crate::ui::text::Emphasis::Italic => inline_flags |= 2,
                    crate::ui::text::Emphasis::BoldItalic => inline_flags |= 3,
                    crate::ui::text::Emphasis::Code => inline_flags |= 16,
                    crate::ui::text::Emphasis::Styled { flags, fg, bg } => {
                        inline_flags |= flags & 31;
                        if fg.is_some() {
                            fg_color = fg;
                        }
                        if bg.is_some() {
                            bg_color = bg;
                        }
                    }
                    _ => {}
                }
            }
        }

        Self {
            heading_level: state.heading_level,
            block_kind,
            align: state.align,
            inline_flags,
            fg_color,
            bg_color,
        }
    }

    /// 按受影响的行替换段落格式和行内样式，合并为一次可撤销的编辑。
    pub fn apply(&self, buffer: &mut TextBuffer, rich: bool) -> bool {
        if buffer.text().is_empty() {
            return false;
        }
        let (sel_a, sel_b) = buffer.selection();
        let (span_start, span_end, local_a, local_b) = {
            let text = buffer.text();
            let (ls, _) = format::line_range(text, sel_a);
            let effective_b = if sel_b > sel_a && text[..sel_b].ends_with('\n') {
                sel_b - 1
            } else {
                sel_b
            };
            let (_, le) = format::line_range(text, effective_b);
            let (la, lb) = if sel_a == sel_b {
                (0, le - ls)
            } else {
                (sel_a - ls, sel_b.min(le) - ls)
            };
            (ls, le, la, lb)
        };

        let mut scratch = TextBuffer::new(&buffer.text()[span_start..span_end]);
        scratch.set_cursor(local_a, false);
        scratch.set_cursor(local_b, true);

        // 1. 先清除目标行内残留旧样式
        if rich {
            crate::ui::rich::apply_format(&mut scratch, Format::ClearFormat);
        } else {
            format::apply(&mut scratch, Format::ClearFormat);
        }

        // 2. 应用段落级标题 / 列表 / 引用
        let cur_heading = format::heading_level_at(scratch.text(), scratch.selection().0);
        if self.heading_level > 0 {
            if cur_heading != self.heading_level {
                format::apply(&mut scratch, Format::Heading(self.heading_level));
            }
        } else if cur_heading > 0 {
            format::apply(&mut scratch, Format::Heading(0));
        }

        for list_fmt in [
            Format::BulletList,
            Format::OrderedList,
            Format::TaskList,
            Format::Quote,
        ] {
            let has = format::line_has(scratch.text(), scratch.selection().0, list_fmt);
            let want = self.block_kind == Some(list_fmt);
            if has != want {
                format::apply(&mut scratch, list_fmt);
            }
        }

        // 3. 选中纯正文内容（跳过行首 `# ` / `- ` 等前缀），应用行内强调与颜色
        let (sa, sb) = scratch.selection();
        let inline_range = if sel_a < sel_b && sa < sb {
            content_subrange_on_line(scratch.text(), sa..sb)
        } else {
            let (ls, le) = format::line_range(scratch.text(), sa);
            content_subrange_on_line(scratch.text(), ls..le)
        };
        if inline_range.start < inline_range.end {
            scratch.set_cursor(inline_range.start, false);
            scratch.set_cursor(inline_range.end, true);
            for (bit, fmt) in [
                (1u8, Format::Bold),
                (2, Format::Italic),
                (4, Format::Underline),
                (8, Format::Strike),
                (16, Format::Code),
            ] {
                if self.inline_flags & bit != 0 {
                    if rich {
                        crate::ui::rich::apply_format(&mut scratch, fmt);
                    } else {
                        format::apply(&mut scratch, fmt);
                    }
                }
            }
            if let Some(fg) = self.fg_color {
                let parsed = rich.then(|| crate::ui::document::parse_ranged(scratch.text()));
                wrap_color_tag(&mut scratch, false, fg, parsed.as_ref());
            }
            if let Some(bg) = self.bg_color {
                let parsed = rich.then(|| crate::ui::document::parse_ranged(scratch.text()));
                wrap_color_tag(&mut scratch, true, bg, parsed.as_ref());
            }
        }

        // 4. 应用对齐属性
        let (fa, fb) = scratch.selection();
        let (ls, _) = format::line_range(scratch.text(), fa);
        let (_, le) = format::line_range(scratch.text(), fb);
        if self.align != Align::Leading
            || crate::ui::styles::aligned(&scratch.text()[ls..le]).is_some()
        {
            let aligned = scratch.text()[ls..le]
                .split('\n')
                .map(|l| crate::ui::styles::align_line(l, self.align))
                .collect::<Vec<_>>()
                .join("\n");
            scratch.replace_range(ls..le, &aligned);
        }

        if scratch.text() == &buffer.text()[span_start..span_end] {
            return false;
        }
        let next_slice = scratch.text().to_owned();
        let next_sel = scratch.selection();
        buffer.replace_range_select(span_start..span_end, &next_slice, next_sel.0..next_sel.1);
        true
    }
}

fn content_subrange_on_line(text: &str, range: Range<usize>) -> Range<usize> {
    let slice = &text[range.clone()];
    if slice.contains('\n') {
        return range;
    }
    let trimmed = slice.trim_start_matches([' ', '\t']);
    let lead_ws = slice.len() - trimmed.len();
    let prefix_len = if let Some(rest) = trimmed
        .strip_prefix("- [ ] ")
        .or_else(|| trimmed.strip_prefix("- [x] "))
        .or_else(|| trimmed.strip_prefix("- [X] "))
    {
        trimmed.len() - rest.len()
    } else if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .or_else(|| trimmed.strip_prefix("> "))
    {
        trimmed.len() - rest.len()
    } else if let Some(heading) = atx_heading_prefix(trimmed) {
        if heading.after_hashes.starts_with(' ') {
            heading.level + 1
        } else {
            0
        }
    } else {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            digits + 2
        } else {
            0
        }
    };
    let start = (range.start + lead_ws + prefix_len).min(range.end);
    let end = text[start..range.end].trim_end_matches(['\r', '\n']).len() + start;
    start..end
}

pub(super) fn wrap_color_tag(
    buffer: &mut TextBuffer,
    highlight: bool,
    color: u32,
    parsed: Option<&Parsed>,
) {
    let (a, b) = buffer.selection();
    let tag = if highlight { "mark" } else { "span" };
    let css = if highlight {
        "background-color"
    } else {
        "color"
    };
    let open = format!("<{tag} style=\"{css}: #{color:06X}\">");
    let close = format!("</{tag}>");
    if parsed.is_some_and(|parsed| crate::ui::rich::wrap_selection(buffer, parsed, &open, &close)) {
        return;
    }
    let (wrapped, selection) = format::wrap_inline_segments(buffer.selected_text(), &open, &close);
    buffer.replace_range_select(a..b, &wrapped, selection);
}

pub(super) struct PainterState {
    pub spec: FormatSpec,
    pub locked: bool,
    pub armed_at: Instant,
}

pub(super) struct BlockMoveDrag {
    pub path: PathBuf,
    pub block_start: usize,
    pub empty: bool,
    pub handle_rect: Rect,
    pub origin: (f32, f32),
    pub activated: bool,
    pub drop_target: Option<(usize, f32)>,
}

pub(super) struct MarqueeDrag {
    pub origin: (f32, f32),
    pub current: (f32, f32),
    pub activated: bool,
}

#[derive(Default)]
pub(super) struct State {
    pub painter: Option<PainterState>,
    pub block_drag: Option<BlockMoveDrag>,
    pub marquee: Option<MarqueeDrag>,
    pub marquee_blocks: Vec<usize>,
    pub copied_code: Option<(usize, Instant)>,
    pub props_edit: Option<super::properties_editor::PropsInlineEdit>,
}

impl State {
    pub fn props_field_mut(&mut self) -> Option<&mut TextField> {
        self.props_edit.as_mut().map(|ed| &mut ed.field)
    }

    pub fn record_code_copied(&mut self, start: usize) {
        self.copied_code = Some((start, Instant::now()));
    }

    pub fn active_copied_code(&self) -> Option<usize> {
        self.copied_code.and_then(|(start, at)| {
            (at.elapsed() < Duration::from_millis(COPIED_BADGE_MS)).then_some(start)
        })
    }
}

/// 计算拖拽块在源码中的完整移动字节范围（包含行尾换行、代码卡片元数据注释，
/// 以及折叠标题下的完整子树或多块框选范围）。
pub(super) fn compute_block_move_range(
    source: &str,
    parsed: &Parsed,
    block_start: usize,
    folded_headings: &HashSet<usize>,
    marquee_starts: &[usize],
) -> Option<Range<usize>> {
    let idx = parsed.blocks.iter().position(|b| b.start == block_start)?;
    let (first_idx, last_idx) =
        if marquee_starts.len() >= 2 && marquee_starts.contains(&block_start) {
            let min_s = *marquee_starts.iter().min()?;
            let max_s = *marquee_starts.iter().max()?;
            let fi = parsed.blocks.iter().position(|b| b.start == min_s)?;
            let li = parsed.blocks.iter().rposition(|b| b.start <= max_s)?;
            (fi, subtree_end_index(parsed, li, folded_headings))
        } else {
            (idx, subtree_end_index(parsed, idx, folded_headings))
        };

    let mut span_start = parsed.blocks[first_idx].start;
    let mut span_end = parsed.blocks[first_idx..=last_idx]
        .iter()
        .map(|b| match &b.block {
            Block::Container(panel) => panel.footer.end,
            _ => b.end,
        })
        .max()?;

    // 任何与容器边界半交叠的拖拽/框选范围（例如包含 `:::mochi-highlight` 头却未含 `:::` 尾，
    // 或从容器内子块跨到容器外）自动扩展到完整 `header.start..footer.end`，绝不撕裂半边分隔符。
    loop {
        let mut changed = false;
        for cb in &parsed.blocks {
            let Block::Container(panel) = &cb.block else {
                continue;
            };
            let strictly_inside_body = span_start >= panel.body.start && span_end <= panel.body.end;
            if !strictly_inside_body
                && span_start < panel.footer.end
                && span_end > panel.header.start
                && (span_start > panel.header.start || span_end < panel.footer.end)
            {
                span_start = span_start.min(panel.header.start);
                span_end = span_end.max(panel.footer.end);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let first_at_span = parsed.blocks.iter().find(|b| b.start == span_start);
    let raw_start = if first_at_span.is_some_and(|b| matches!(b.block, Block::Code { .. })) {
        crate::ui::code_blocks::metadata(source, span_start).0.start
    } else if first_at_span.is_some_and(|b| matches!(b.block, Block::Table { .. })) {
        mochi_core::table_style::attached_metadata_range(source, span_start).start
    } else {
        span_start
    };
    let raw_start = crate::ui::block_markers::standalone_marker_before(source, raw_start)
        .map(|m| m.start)
        .unwrap_or(raw_start);

    let nl = if source[span_end..].starts_with("\r\n") {
        2
    } else if source[span_end..].starts_with(['\n', '\r']) {
        1
    } else {
        0
    };
    let mut raw_end = span_end + nl;
    for cb in &parsed.blocks {
        if let Block::Container(panel) = &cb.block {
            if span_start >= panel.body.start && span_end <= panel.body.end {
                raw_end = raw_end.min(panel.footer.start);
            }
        }
    }
    Some(raw_start..raw_end)
}

fn subtree_end_index(parsed: &Parsed, idx: usize, folded_headings: &HashSet<usize>) -> usize {
    let rb = &parsed.blocks[idx];
    if let Block::Heading { level, .. } = rb.block {
        if folded_headings.contains(&rb.start) {
            let mut end = idx;
            for (i, next) in parsed.blocks.iter().enumerate().skip(idx + 1) {
                if let Block::Heading {
                    level: next_lvl, ..
                } = next.block
                {
                    if next_lvl <= level {
                        break;
                    }
                }
                end = i;
            }
            return end;
        }
    }
    if let Block::Container(panel) = &rb.block {
        let mut end = idx;
        for (i, next) in parsed.blocks.iter().enumerate().skip(idx + 1) {
            if next.start <= panel.footer.end {
                end = i;
            } else {
                break;
            }
        }
        return end;
    }
    idx
}

/// 将 `src_range` 移动到 `target_offset`（单步撤销，自动补齐末尾无换行文档的分隔换行）。
pub(super) fn move_source_range_in_buffer(
    buffer: &mut TextBuffer,
    src_range: Range<usize>,
    target_offset: usize,
) -> bool {
    let text = buffer.text();
    if src_range.is_empty()
        || src_range.end > text.len()
        || target_offset > text.len()
        || (target_offset >= src_range.start && target_offset <= src_range.end)
    {
        return false;
    }
    for panel in crate::ui::containers::scan(text) {
        let inside_header = target_offset > panel.header.start && target_offset < panel.body.start;
        let inside_footer = target_offset > panel.footer.start && target_offset < panel.footer.end;
        if inside_header || inside_footer {
            return false;
        }
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut moved = text[src_range.clone()].to_owned();
    if !moved.ends_with('\n') && !moved.ends_with('\r') {
        moved.push_str(newline);
    }

    let (next_text, new_start) = if target_offset < src_range.start {
        let mut prefix = text[..target_offset].to_owned();
        if !prefix.is_empty() && !prefix.ends_with('\n') && !prefix.ends_with('\r') {
            prefix.push_str(newline);
        }
        let new_s = prefix.len();
        let middle = &text[target_offset..src_range.start];
        let mut suffix = text[src_range.end..].to_owned();
        let mut combined = format!("{prefix}{moved}{middle}");
        if suffix.is_empty() && combined.ends_with(newline) && !text.ends_with(newline) {
            combined.truncate(combined.len() - newline.len());
        } else {
            combined.push_str(&suffix);
            suffix.clear();
        }
        (combined, new_s)
    } else {
        let prefix = &text[..src_range.start];
        let mut middle = text[src_range.end..target_offset].to_owned();
        if !middle.is_empty() && !middle.ends_with('\n') && !middle.ends_with('\r') {
            middle.push_str(newline);
        }
        let suffix = &text[target_offset..];
        let new_s = prefix.len() + middle.len();
        let mut combined = format!("{prefix}{middle}{moved}");
        if suffix.is_empty() && combined.ends_with(newline) && !text.ends_with(newline) {
            combined.truncate(combined.len() - newline.len());
        } else {
            combined.push_str(suffix);
        }
        (combined, new_s)
    };

    if next_text == text {
        return false;
    }
    let sel_end = (new_start + moved.trim_end_matches(['\r', '\n']).len()).min(next_text.len());
    buffer.replace_range_select(0..text.len(), &next_text, new_start..sel_end);
    true
}

impl App {
    pub(super) fn toggle_or_arm_format_painter(&mut self) {
        if let Some(painter) = self.craft.painter.as_mut() {
            if !painter.locked
                && painter.armed_at.elapsed() < Duration::from_millis(DOUBLE_CLICK_MS)
            {
                painter.locked = true;
            } else {
                self.craft.painter = None;
            }
            self.invalidate_main();
            return;
        }
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return;
        };
        let spec = FormatSpec::capture(buffer.text(), buffer.selection());
        self.craft.painter = Some(PainterState {
            spec,
            locked: false,
            armed_at: Instant::now(),
        });
        self.invalidate_main();
    }

    pub(super) fn lock_format_painter(&mut self) {
        if let Some(painter) = self.craft.painter.as_mut() {
            painter.locked = true;
            self.invalidate_main();
            return;
        }
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return;
        };
        let spec = FormatSpec::capture(buffer.text(), buffer.selection());
        self.craft.painter = Some(PainterState {
            spec,
            locked: true,
            armed_at: Instant::now(),
        });
        self.invalidate_main();
    }

    pub(super) fn apply_active_format_painter_if_armed(&mut self) -> bool {
        let Some((spec, locked)) = self
            .craft
            .painter
            .as_ref()
            .map(|p| (p.spec.clone(), p.locked))
        else {
            return false;
        };
        if self.content() != MainContent::Document {
            return false;
        }
        let rich = !crate::ui::editor_preferences::current().live_line_source;
        let changed = self
            .shell
            .active_buffer_mut()
            .is_some_and(|buffer| spec.apply(buffer, rich));
        if !locked {
            self.craft.painter = None;
        }
        if changed {
            if spec.fg_color.is_some() || spec.bg_color.is_some() {
                self.notify_extended_markdown_once();
            }
            self.after_doc_edit(true);
        } else {
            self.invalidate_main();
        }
        true
    }

    pub(super) fn notify_extended_markdown_once(&mut self) {
        let is_plain_md = self
            .active_file_path()
            .and_then(|p| p.extension().map(|e| e.eq_ignore_ascii_case("md")))
            .unwrap_or(false);
        if !is_plain_md || !crate::ui::settings_values::boolean("editor.simpleDocumentMode", true) {
            return;
        }
        if self
            .settings
            .get("mochi:extended-format-notified")
            .as_deref()
            == Some("true")
        {
            return;
        }
        self.settings.set("mochi:extended-format-notified", "true");
        self.set_local_status(mochi_i18n::text("ui.editor.extended_format_notice"));
    }

    pub(super) fn cancel_editor_craft_mode(&mut self) -> bool {
        let mut cancelled = false;
        if self.craft.painter.take().is_some() {
            cancelled = true;
        }
        if self.craft.block_drag.take().is_some() {
            self.drag = None;
            cancelled = true;
        }
        if self.craft.marquee.take().is_some() || !self.craft.marquee_blocks.is_empty() {
            self.craft.marquee_blocks.clear();
            cancelled = true;
        }
        if cancelled {
            self.invalidate_main();
        }
        cancelled
    }

    pub(super) fn begin_block_handle_press(
        &mut self,
        start: usize,
        empty: bool,
        rect: Rect,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(path) = self.active_file_path() else {
            return false;
        };
        self.craft.block_drag = Some(BlockMoveDrag {
            path,
            block_start: start,
            empty,
            handle_rect: rect,
            origin: (x, y),
            activated: false,
            drop_target: None,
        });
        self.drag = Some(Drag {
            target: DragTarget::EditorBlockMove,
            grab_offset: 0.0,
        });
        true
    }

    pub(super) fn update_block_handle_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.craft.block_drag.as_mut() else {
            return false;
        };
        if drag.empty {
            return false;
        }
        let dist = (x - drag.origin.0).hypot(y - drag.origin.1);
        if !drag.activated && dist < DRAG_THRESHOLD {
            return false;
        }
        drag.activated = true;
        let scroll = self.shell.active_scroll();
        drag.drop_target = self.doc.block_drop_slot_at(self.editor_area, scroll, y);
        true
    }

    pub(super) fn finish_block_handle_drag(&mut self, x: f32, y: f32) {
        let _ = self.update_block_handle_drag(x, y);
        let Some(drag) = self.craft.block_drag.take() else {
            return;
        };
        if !drag.activated {
            self.open_block_menu(
                drag.block_start,
                drag.empty,
                drag.handle_rect.left,
                drag.handle_rect.bottom,
            );
            return;
        }
        let Some((target_offset, _)) = drag.drop_target else {
            return;
        };
        if self.active_file_path().as_ref() != Some(&drag.path) {
            return;
        }
        let folded = self.doc.folded_headings_for(&drag.path);
        let marquee_starts = self.craft.marquee_blocks.clone();
        let moved = self.shell.active_buffer_mut().is_some_and(|buffer| {
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            let Some(src_range) = compute_block_move_range(
                buffer.text(),
                &parsed,
                drag.block_start,
                &folded,
                &marquee_starts,
            ) else {
                return false;
            };
            move_source_range_in_buffer(buffer, src_range, target_offset)
        });
        if moved {
            self.craft.marquee_blocks.clear();
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.after_doc_edit(true);
        }
    }

    pub(super) fn is_margin_marquee_zone(&self, x: f32, y: f32) -> bool {
        if !self.editor_area.contains(x, y) || self.craft.painter.is_some() {
            return false;
        }
        let prefs = crate::ui::editor_preferences::current();
        let content_left = self.editor_area.left + prefs.padding_left;
        let content_right = content_left + crate::ui::document::content_width(self.editor_area);
        x < content_left - 6.0 || x > content_right + 10.0
    }

    pub(super) fn begin_block_marquee(&mut self, x: f32, y: f32) {
        self.craft.marquee = Some(MarqueeDrag {
            origin: (x, y),
            current: (x, y),
            activated: false,
        });
        self.craft.marquee_blocks.clear();
        self.drag = Some(Drag {
            target: DragTarget::EditorBlockMarquee,
            grab_offset: 0.0,
        });
    }

    pub(super) fn update_block_marquee(&mut self, x: f32, y: f32) -> bool {
        let Some(m) = self.craft.marquee.as_mut() else {
            return false;
        };
        m.current = (x, y);
        if !m.activated && (x - m.origin.0).hypot(y - m.origin.1) < DRAG_THRESHOLD {
            return false;
        }
        m.activated = true;
        let top = m.origin.1.min(y);
        let bottom = m.origin.1.max(y);
        let scroll = self.shell.active_scroll();
        let selected = self
            .doc
            .blocks_intersecting_y(self.editor_area, scroll, top, bottom);
        if let (Some(&first_s), Some(&last_s)) = (selected.first(), selected.last()) {
            if let Some(buffer) = self.shell.active_buffer_mut() {
                let parsed = crate::ui::document::parse_ranged(buffer.text());
                if let Some(last_b) = parsed.blocks.iter().find(|b| b.start == last_s) {
                    let end = match &last_b.block {
                        Block::Container(p) => p.footer.end,
                        _ => last_b.end,
                    };
                    buffer.set_cursor(first_s, false);
                    buffer.set_cursor(end, true);
                }
            }
        }
        self.craft.marquee_blocks = selected;
        true
    }

    pub(super) fn finish_block_marquee(&mut self, x: f32, y: f32) {
        let _ = self.update_block_marquee(x, y);
        self.craft.marquee = None;
    }

    pub(super) fn paint_editor_craft_overlays(&mut self, palette: &Palette) {
        if self.content() != MainContent::Document {
            return;
        }
        let area = self.editor_area;
        let scroll = self.shell.active_scroll();
        self.list.push_clip(area);

        // 1. 多块框选高亮块左边条与直角蒙版
        if !self.craft.marquee_blocks.is_empty() {
            for &start in &self.craft.marquee_blocks {
                if let Some(r) = self.doc.block_visual_rect(area, scroll, start) {
                    self.list.rect_alpha(r, palette.accent, 0.08);
                    self.list.rect(
                        Rect::new(r.left - 4.0, r.top, r.left - 1.5, r.bottom),
                        palette.accent,
                    );
                }
            }
        }
        if let Some(m) = self.craft.marquee.as_ref().filter(|m| m.activated) {
            let box_rect = Rect::new(
                m.origin.0.min(m.current.0),
                m.origin.1.min(m.current.1),
                m.origin.0.max(m.current.0),
                m.origin.1.max(m.current.1),
            );
            self.list.rect_alpha(box_rect, palette.accent, 0.12);
            self.list.rounded_border(box_rect, 0.0, palette.accent);
        }

        // 2. 块手柄拖拽排序水平落点指示线（全直角）
        if let Some(drag) = self.craft.block_drag.as_ref().filter(|d| d.activated) {
            self.list.rect(drag.handle_rect, palette.surface_muted);
            self.list
                .rounded_border(drag.handle_rect, 0.0, palette.accent);
            self.list.icon_centered(
                drag.handle_rect,
                Icon::GRIP_VERTICAL,
                16.0_f32.min(drag.handle_rect.width()),
                palette.accent_text(),
            );
            if let Some((_, line_y)) = drag.drop_target {
                let left = area.left + crate::ui::editor_preferences::current().padding_left;
                let width = crate::ui::document::content_width(area);
                self.list.rect(
                    Rect::new(left, line_y - 1.0, left + width, line_y + 1.0),
                    palette.accent,
                );
                self.list.rect(
                    Rect::from_size(left - 3.0, line_y - 3.0, 6.0, 6.0),
                    palette.accent,
                );
            }
        }

        // 3. 代码块右上角一键复制成功直角反馈徽章
        if let Some(copied_start) = self.craft.active_copied_code() {
            if let Some(header) = self.doc.code_header_rect(area, scroll, copied_start) {
                let copy_r = code_blocks::copy_rect(header);
                let label = mochi_i18n::text("ui.code.copied");
                let badge_w = crate::ui::text::measure(label, TextStyle::Tiny) + 28.0;
                let badge = Rect::new(
                    copy_r.right - badge_w,
                    copy_r.top - 1.0,
                    copy_r.right + 2.0,
                    copy_r.bottom + 1.0,
                );
                self.list.rect(badge, palette.surface);
                self.list.rounded_border(badge, 0.0, palette.accent);
                self.list.icon_centered(
                    Rect::from_size(badge.left + 4.0, badge.top, 16.0, badge.height()),
                    Icon::CHECK,
                    12.0,
                    palette.accent_text(),
                );
                self.list.text(
                    Rect::new(
                        badge.left + 21.0,
                        badge.top + 3.0,
                        badge.right - 4.0,
                        badge.bottom,
                    ),
                    label,
                    TextStyle::Tiny,
                    palette.accent_text(),
                );
            }
        }

        self.list.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_app_with_note(name: &str, content: &str) -> (tempfile::TempDir, PathBuf, App, PathBuf) {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("知识库")).unwrap();
        let path = root.join("知识库").join(name);
        std::fs::write(&path, content).unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.editor_engaged = true;
        (root_dir, root, app, path)
    }

    #[test]
    fn slash_menu_triggers_only_at_start_or_space_and_filters_pinyin_live() {
        let (_temp_dir, _root, mut app, _) = test_app_with_note("slash.md", "");

        // 1. 输入网址 https:// 与日期 2026/11/14 绝不误触弹窗抢焦点
        for ch in "https://mochi.dev 2026/11/14".chars() {
            assert!(app.on_char(ch));
            assert!(
                app.overlays.menu.is_none(),
                "输入网址或日期中的 '{ch}' 时不应误触斜杠菜单"
            );
        }
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "https://mochi.dev 2026/11/14"
        );

        // 2. 空格后输入 / 触发菜单，继续输入 /bg 过滤表格、输入不匹配字符静默回退
        assert!(app.on_char(' '));
        assert!(app.on_char('/'));
        assert!(app.overlays.menu.is_some(), "空格后输入 / 应打开斜杠菜单");
        assert!(app.on_char('b'));
        assert!(app.on_char('g'));
        let labels: Vec<String> = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|i| i.label.clone())
            .collect();
        assert!(
            labels.iter().any(|l| l.contains("表格")),
            "/bg 应过滤出表格: {labels:?}"
        );

        // 继续输入不匹配后缀 -> 静默关闭弹窗并完整保留已输入普通文本
        for ch in "xyz".chars() {
            assert!(app.on_char(ch));
        }
        assert!(app.overlays.menu.is_none(), "无匹配项时应静默关闭斜杠菜单");
        assert!(app.overlays.slash_trigger.is_none());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "https://mochi.dev 2026/11/14 /bgxyz"
        );

        // 3. 验证 /gs -> 数学公式, /ai -> AI 续写/总结/脑暴
        let gs_items = App::slash_filtered_items("gs");
        assert!(gs_items.iter().any(|i| i.label.contains("公式")));
        let ai_items = App::slash_filtered_items("ai");
        assert!(ai_items.len() >= 3 && ai_items.iter().any(|i| i.label.contains("AI")));

        drop(app);
    }

    #[test]
    fn block_move_preserves_folded_heading_subtree_and_single_step_undo() {
        let initial = "# 第一节\n第一段\n## 子节\n子节内容\n# 第二节\n第二段\n";
        let mut buffer = TextBuffer::new(initial);
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let first_h1 = parsed.blocks[0].start;
        let second_h1_end = buffer.text().len();

        let mut folded = HashSet::new();
        folded.insert(first_h1);
        let src_range =
            compute_block_move_range(buffer.text(), &parsed, first_h1, &folded, &[]).unwrap();
        assert_eq!(
            &buffer.text()[src_range.clone()],
            "# 第一节\n第一段\n## 子节\n子节内容\n"
        );
        assert!(move_source_range_in_buffer(
            &mut buffer,
            src_range,
            second_h1_end
        ));
        assert_eq!(
            buffer.text(),
            "# 第二节\n第二段\n# 第一节\n第一段\n## 子节\n子节内容\n"
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), initial);
    }

    #[test]
    fn format_painter_supports_single_apply_double_click_lock_and_escape_exit() {
        let (_temp_dir, _root, mut app, _) =
            test_app_with_note("painter.md", "**加粗样本**\n第一处目标\n第二处目标");
        {
            let b = app.shell.active_buffer_mut().unwrap();
            let end = "**加粗样本**".len();
            b.set_cursor(0, false);
            b.set_cursor(end, true);
        }
        // 单击：刷一次自动退出
        app.toggle_or_arm_format_painter();
        assert!(app.craft.painter.is_some());
        assert!(!app.craft.painter.as_ref().unwrap().locked);
        {
            let b = app.shell.active_buffer_mut().unwrap();
            let start = b.text().find("第一处目标").unwrap();
            let end = start + "第一处目标".len();
            b.set_cursor(start, false);
            b.set_cursor(end, true);
        }
        assert!(app.apply_active_format_painter_if_armed());
        assert!(
            app.craft.painter.is_none(),
            "单击格式刷使用一次后应自动退出"
        );
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("**第一处目标**"));

        // 双击锁定：连刷不退出，按 Esc 退出
        {
            let b = app.shell.active_buffer_mut().unwrap();
            let end = "**加粗样本**".len();
            b.set_cursor(0, false);
            b.set_cursor(end, true);
        }
        app.lock_format_painter();
        assert!(app.craft.painter.as_ref().is_some_and(|p| p.locked));
        {
            let b = app.shell.active_buffer_mut().unwrap();
            let start = b.text().find("第二处目标").unwrap();
            let end = start + "第二处目标".len();
            b.set_cursor(start, false);
            b.set_cursor(end, true);
        }
        assert!(app.apply_active_format_painter_if_armed());
        assert!(
            app.craft.painter.as_ref().is_some_and(|p| p.locked),
            "锁定格式刷刷完一次后仍应保持激活"
        );
        assert!(app.on_edit_key(0x1b, false, false));
        assert!(app.craft.painter.is_none(), "Esc 应退出锁定格式刷");

        drop(app);
    }

    #[test]
    fn simple_markdown_mode_gracefully_inserts_html_comment_highlight_and_notifies_once() {
        let (_temp_dir, _root, mut app, _) = test_app_with_note("graceful.md", "普通段落");
        {
            let b = app.shell.active_buffer_mut().unwrap();
            b.select_all();
        }
        app.apply_format(Format::HighlightBlock);
        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            text.contains("<!-- mochi-highlight") && text.contains("<!-- /mochi-highlight -->"),
            "默认 .md 模式应使用标准 HTML 注释优雅降级高亮块: {text}"
        );
        assert_eq!(
            app.settings
                .get("mochi:extended-format-notified")
                .as_deref(),
            Some("true")
        );

        drop(app);
    }

    #[test]
    fn properties_header_inline_edit_mutates_frontmatter_and_triggers_structured_search() {
        let (_temp_dir, _root, mut app, _) = test_app_with_note(
            "props.md",
            "---\ntags: [rust]\n状态: 草稿\n---\n# 标题\n正文\n",
        );
        app.apply_property_preset_action("状态", Some("待复习"));
        let updated = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            updated.contains("状态: 待复习"),
            "状态胶囊更新失败: {updated}"
        );

        let query = crate::ui::properties_header::structured_query_for(
            crate::ui::properties_header::PropKind::Status,
            "状态",
            "待复习",
        );
        assert_eq!(query, "[状态:待复习]");
        app.open_search_with_query(&query);
        assert_eq!(
            app.overlays.search.as_ref().unwrap().query.text(),
            "[状态:待复习]"
        );

        drop(app);
    }

    #[test]
    fn block_move_range_expands_non_empty_and_partially_marqueed_containers() {
        let src = "Before\n:::mochi-highlight color=\"blue\" title=\"Note\"\nInner A\nInner B\n:::\nAfter\n";
        let parsed = crate::ui::document::parse_ranged(src);
        let container_start = src.find(":::mochi-highlight").unwrap();
        let inner_a = src.find("Inner A").unwrap();
        let after_start = src.find("After").unwrap();

        // 1. 单独拖拽非空容器：必须包含闭合 `:::\n`
        let full =
            compute_block_move_range(src, &parsed, container_start, &HashSet::new(), &[]).unwrap();
        assert_eq!(
            &src[full.clone()],
            ":::mochi-highlight color=\"blue\" title=\"Note\"\nInner A\nInner B\n:::\n"
        );

        // 2. 边距框选半跨容器（内部子块 + 外部段落）：自动扩展包含完整容器头尾
        let expanded = compute_block_move_range(
            src,
            &parsed,
            inner_a,
            &HashSet::new(),
            &[inner_a, after_start],
        )
        .unwrap();
        assert_eq!(
            &src[expanded],
            ":::mochi-highlight color=\"blue\" title=\"Note\"\nInner A\nInner B\n:::\nAfter\n"
        );

        // 3. 单独拖拽容器内部子块：仅移动子块，不带走闭合 `:::`
        let child_only =
            compute_block_move_range(src, &parsed, inner_a, &HashSet::new(), &[]).unwrap();
        assert_eq!(&src[child_only], "Inner A\n");
    }

    #[test]
    fn format_painter_replaces_only_target_line_and_undoes_in_single_step() {
        let src = "## **模板标题**\n前缀段落保持不变\n待刷目标行\n后缀段落保持不变\n";
        let spec = FormatSpec::capture(src, (4, 8));
        assert_eq!(spec.heading_level, 2);
        assert_ne!(spec.inline_flags & 1, 0);

        let mut buf = TextBuffer::new(src);
        let target_pos = src.find("待刷目标行").unwrap() + 3;
        buf.set_cursor(target_pos, false);
        assert!(spec.apply(&mut buf, false));
        assert_eq!(
            buf.text(),
            "## **模板标题**\n前缀段落保持不变\n## **待刷目标行**\n后缀段落保持不变\n"
        );
        // 选区/光标必须落在第 3 行被格式化的正文范围内，绝不能二次叠加 span_start 越界漂移
        let line_start = buf.text().find("## **待刷目标行**").unwrap();
        let line_end = line_start + "## **待刷目标行**".len();
        let (sel_a, sel_b) = buf.selection();
        assert!(
            sel_a >= line_start && sel_b <= line_end && sel_a <= sel_b,
            "Format Painter selection ({sel_a}..{sel_b}) drifted outside target line ({line_start}..{line_end})"
        );
        assert_eq!(buf.selected_text(), "待刷目标行");
        assert!(buf.undo());
        assert_eq!(buf.text(), src);
    }
}
