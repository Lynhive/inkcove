//! 判断段落和引用块的连续关系，并确定后续可见内容。
use super::*;

mod api;
mod line_layout;

pub(crate) use api::layout_editor_chunk_with_priority;
#[cfg(test)]
pub use api::{layout_editor, layout_editor_cached, layout_editor_chunk, layout_live};
pub use api::{
    layout_editor_cached_with_references, layout_editor_with_references,
    layout_live_with_references, LayoutProgress,
};
pub(super) use api::{AlignEvent, PanelEvent};
use line_layout::{
    code_tokens_in_range, inline_source_origin, push_raw, push_wrapped_cached,
    stabilize_single_line_source_block,
};

/// 判断两块之间的源码间隔是否恰好是一个物理换行。
///
/// `parse_lines` 刻意按物理 Markdown 行各存一个带范围的块，保证源码偏移
/// 无损。但渲染出来的编辑器里，普通段落或引用仍可能跨这些行：Electron
/// 的 Markdown 渲染器会把这样的行放进同一个 `<p>`/`<blockquote>`，行间
/// 不插块间距。查看原始间隔就能让布局保留这一区分，而不必改动解析器的
/// 源码映射。
fn is_single_line_break(source: &str, start: usize, end: usize) -> bool {
    matches!(source.get(start..end), Some("\n" | "\r\n"))
}

fn paragraph_continues_before(blocks: &[RangedBlock], source: &str, bi: usize) -> bool {
    bi > 0
        && matches!(&blocks[bi - 1].block, Block::Paragraph(_))
        && is_single_line_break(source, blocks[bi - 1].end, blocks[bi].start)
}

fn paragraph_continues_after(blocks: &[RangedBlock], source: &str, bi: usize) -> bool {
    bi + 1 < blocks.len()
        && matches!(&blocks[bi + 1].block, Block::Paragraph(_))
        && is_single_line_break(source, blocks[bi].end, blocks[bi + 1].start)
}

fn quote_continues_before(blocks: &[RangedBlock], source: &str, bi: usize) -> bool {
    bi > 0
        && matches!(
            &blocks[bi - 1].block,
            Block::Quote { .. } | Block::Callout { .. }
        )
        && is_single_line_break(source, blocks[bi - 1].end, blocks[bi].start)
}

fn quote_continues_after(blocks: &[RangedBlock], source: &str, bi: usize) -> bool {
    bi + 1 < blocks.len()
        && matches!(
            &blocks[bi + 1].block,
            Block::Quote { .. } | Block::Callout { .. }
        )
        && is_single_line_break(source, blocks[bi].end, blocks[bi + 1].start)
}

fn callout_continues_after(blocks: &[RangedBlock], source: &str, bi: usize, depth: usize) -> bool {
    blocks.get(bi + 1).is_some_and(|next| {
        is_single_line_break(source, blocks[bi].end, next.start)
            && matches!(&next.block, Block::Callout { depth: next_depth, header, .. }
                if *next_depth > depth || (*next_depth == depth && !header))
    })
}

/// Markdown 空行是分隔符。判断列表是否延续时忽略它们，让 `- a\n\n- b`
/// 仍是一个视觉列表，与 Electron/Tiptap 的 HTML 输出一致。这里也会跳过
/// 单独成行的持久化块标记，因为它们本来就不会成为 `blocks` 的条目。
fn next_visible_block(blocks: &[RangedBlock], from: usize) -> Option<usize> {
    (from..blocks.len()).find(|&index| !matches!(&blocks[index].block, Block::Blank))
}

/// 任意两个可见块之间的第一道 Markdown 空行只分隔内容；额外的空行仍是用户留出的行。
/// 保留它的源码行和命中范围，但让它复用块间距，而不是再叠一整行正文与双倍边距。
fn block_separator_end(blocks: &[RangedBlock], bi: usize) -> Option<usize> {
    if bi == 0 || matches!(blocks[bi - 1].block, Block::Blank) {
        return None;
    }
    next_visible_block(blocks, bi + 1)
}

fn list_continues_after(blocks: &[RangedBlock], bi: usize) -> bool {
    next_visible_block(blocks, bi + 1)
        .is_some_and(|next| matches!(&blocks[next].block, Block::ListItem { .. }))
}

fn layout_document(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    editable: bool,
) -> Layout {
    let references = text::ReferenceContext::new(source);
    layout_document_with_cache(
        blocks,
        source,
        active,
        width,
        images,
        editable,
        None,
        &references,
    )
}

fn layout_document_with_cache(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    editable: bool,
    mut cache: Option<&mut LayoutCache>,
    references: &text::ReferenceContext,
) -> Layout {
    let mut progress = LayoutProgress::default();
    let mut layout = layout_document_chunk_with_cache(
        blocks,
        source,
        active,
        width,
        images,
        editable,
        cache.as_deref_mut(),
        &mut progress,
        None,
        references,
        None,
    );
    if let Some(active) = active.filter(|&index| {
        crate::ui::editor_preferences::current().live_line_source
            && !matches!(blocks[index].block, Block::Blank)
    }) {
        let stable = layout_document_with_cache(
            blocks, source, None, width, images, editable, cache, references,
        );
        stabilize_single_line_source_block(&mut layout, &stable, active);
    }
    layout
}

fn layout_document_chunk_with_cache(
    blocks: &[RangedBlock],
    source: &str,
    active: Option<usize>,
    width: f32,
    images: ImageSizer,
    editable: bool,
    mut cache: Option<&mut LayoutCache>,
    progress: &mut LayoutProgress,
    deadline: Option<Instant>,
    references: &text::ReferenceContext,
    priority_through: Option<usize>,
) -> Layout {
    let stable_ids = progress
        .stable_ids
        .get_or_insert_with(|| crate::ui::block_markers::StableIdIndex::new(source));
    let table_references = references.clone();
    let text_width = width.min(max_line_width()).max(40.0);
    let mut lines = Vec::new();
    let mut headings = Vec::new();
    let mut table_alignments = HashMap::new();
    let mut y = progress.y;
    let mut previous_bottom = progress.previous_bottom;
    let mut has_rendered_block = progress.has_rendered_block;
    if !progress.prepared {
        progress.has_content = blocks.iter().any(|b| !matches!(b.block, Block::Blank));
        progress.panel_events.clear();
        for block in blocks {
            let Block::Container(panel) = &block.block else {
                continue;
            };
            if panel.body.start >= panel.body.end {
                continue;
            }
            progress.panel_events.push(PanelEvent {
                offset: panel.body.start,
                starts: true,
                closed: !panel.open,
            });
            progress.panel_events.push(PanelEvent {
                offset: panel.body.end,
                starts: false,
                closed: !panel.open,
            });
        }
        // 正文区间是左闭右开的。相邻边界处，前一个面板必须先退出，
        // 后一个才进入；这也让空正文完全落在激活区间之外。
        progress.panel_events.sort_unstable_by(|a, b| {
            a.offset
                .cmp(&b.offset)
                .then_with(|| a.starts.cmp(&b.starts))
        });
        progress.align_events.clear();
        for region in crate::ui::containers::scan_aligned(source) {
            if region.body.start >= region.body.end {
                continue;
            }
            progress.align_events.push(AlignEvent {
                offset: region.body.start,
                starts: true,
                align: region.align,
            });
            progress.align_events.push(AlignEvent {
                offset: region.body.end,
                starts: false,
                align: region.align,
            });
        }
        progress.align_events.sort_unstable_by(|a, b| {
            a.offset
                .cmp(&b.offset)
                .then_with(|| a.starts.cmp(&b.starts))
        });
        progress.prepared = true;
    }
    let has_content = progress.has_content;
    // 可编辑布局为每个源码空行保留稳定的命中行。任意两块之间的第一道分隔行
    // 合并进块间距，额外空行仍占完整行高；两者都不依赖焦点。
    // 阅读/导出布局仍会折叠 Markdown 分隔。
    let preserve_all_blank_rows = editable;
    let start_block = progress.next_block.min(blocks.len());
    progress.next_block = start_block;
    for (bi, rb) in blocks.iter().enumerate().skip(start_block) {
        if bi > start_block
            && deadline.is_some_and(|deadline| Instant::now() >= deadline)
            && priority_through.is_none_or(|through| bi > through)
        {
            break;
        }
        while progress.panel_event_cursor < progress.panel_events.len()
            && progress.panel_events[progress.panel_event_cursor].offset <= rb.start
        {
            let (starts, closed) = {
                let event = &progress.panel_events[progress.panel_event_cursor];
                (event.starts, event.closed)
            };
            if starts {
                progress.panel_depth += 1;
                if closed {
                    progress.closed_panels += 1;
                }
            } else {
                progress.panel_depth = progress.panel_depth.saturating_sub(1);
                if closed {
                    progress.closed_panels = progress.closed_panels.saturating_sub(1);
                }
            }
            progress.panel_event_cursor += 1;
        }
        while progress.align_event_cursor < progress.align_events.len()
            && progress.align_events[progress.align_event_cursor].offset <= rb.start
        {
            let (starts, align) = {
                let event = &progress.align_events[progress.align_event_cursor];
                (event.starts, event.align)
            };
            if starts {
                progress.align_stack.push(align);
            } else {
                progress.align_stack.pop();
            }
            progress.align_event_cursor += 1;
        }
        if editable && progress.closed_panels > 0 {
            progress.next_block = bi + 1;
            continue;
        }
        let indent = progress.panel_depth as f32 * crate::ui::containers::INDENT;
        let text_width = (text_width - indent * 2.0).max(40.0);
        let first_line = lines.len();
        let block = &rb.block;
        if editable && active.is_none() {
            let hidden = match block {
                Block::Callout {
                    depth,
                    header: true,
                    fold,
                    ..
                } => {
                    progress.collapsed_callouts.retain(|closed| closed < depth);
                    let hidden = !progress.collapsed_callouts.is_empty();
                    if *fold == Some(false) {
                        progress.collapsed_callouts.push(*depth);
                    }
                    hidden
                }
                Block::Callout { quote_depth, .. } => {
                    progress
                        .collapsed_callouts
                        .retain(|closed| closed <= quote_depth);
                    !progress.collapsed_callouts.is_empty()
                }
                _ => {
                    progress.collapsed_callouts.clear();
                    false
                }
            };
            if hidden {
                progress.next_block = bi + 1;
                continue;
            }
        }
        if editable && matches!(block, Block::Blank) {
            let first_separator = if has_rendered_block {
                block_separator_end(blocks, bi)
            } else {
                None
            };
            if let Some(end) = first_separator {
                progress.heading_separator_end = end;
            }
            if bi < progress.heading_separator_end {
                if first_separator.is_some() {
                    // 前块的下边距已经计入 y。这条空行复用那段空间；留出
                    // 至少一个正文字高给插入光标，零间距设置也仍可命中。
                    y -= previous_bottom;
                    y = push_raw(&mut lines, rb, bi, source, text_width, y);
                    let minimum = TextStyle::Document
                        .font_size()
                        .min(TextStyle::Document.line_height())
                        .max(1.0);
                    let height = previous_bottom.max(minimum);
                    let delta = height - lines[first_line].height;
                    lines[first_line].height = height;
                    for line in &mut lines[first_line + 1..] {
                        line.y += delta;
                    }
                    y += delta;
                    previous_bottom = height;
                } else {
                    // 第二道及之后的空行完整保留；不清零已支付的块边距，
                    // 否则后续标题/段落会再补一次相同的上边距。
                    y = push_raw(&mut lines, rb, bi, source, text_width, y);
                }
                for line in &mut lines[first_line..] {
                    line.x += indent;
                }
                progress.next_block = bi + 1;
                continue;
            }
        }
        if active == Some(bi) || (preserve_all_blank_rows && matches!(block, Block::Blank)) {
            let trailing = match block {
                Block::Heading { level, .. } => {
                    let prefs = crate::ui::editor_preferences::current();
                    let index = level.saturating_sub(1).min(5) as usize;
                    if has_rendered_block {
                        y += (prefs.heading_top[index] - previous_bottom).max(0.0);
                    }
                    prefs.heading_bottom[index]
                }
                Block::Paragraph(_) | Block::Math(_) => {
                    let gap = crate::ui::editor_preferences::current().paragraph_spacing;
                    if has_rendered_block {
                        y += (gap - previous_bottom).max(0.0);
                    }
                    gap
                }
                Block::Code { .. } => code_margin(),
                Block::Table { .. } => table_margin(),
                Block::Image { .. } => block_gap(),
                _ => 0.0,
            };
            y = push_raw(&mut lines, rb, bi, source, text_width, y);
            if let Block::Heading { level, text } = block {
                headings.push(Heading {
                    level: *level,
                    text: crate::ui::text::plain_heading_with_references(text, references),
                    y,
                    id: stable_ids.id_before(source, rb.start),
                    color: None,
                });
            }
            y += trailing;
            previous_bottom = trailing;
            has_rendered_block = true;
            for line in &mut lines[first_line..] {
                line.x += indent;
            }
            progress.next_block = bi + 1;
            continue;
        }
        // Markdown 分隔线属于结构性空白。只有被显式保留的源码行
        //（活动块或上方源码编辑布局）才会进入渲染器；
        // 普通富文本布局在这里折叠它们。
        if matches!(block, Block::Blank) && has_content {
            progress.next_block = bi + 1;
            continue;
        }
        match block {
            Block::Container(panel) => {
                y += block_gap();
                let (background, border) = panel.colors();
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(&panel.title)],
                    style: TextStyle::Title,
                    x: 0.0,
                    y,
                    height: crate::ui::containers::HEADER_HEIGHT,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                    decoration: Decoration::Container {
                        end: blocks.partition_point(|b| b.start < panel.body.end),
                        details: panel.kind == crate::ui::containers::Kind::Details,
                        collapsed: editable && !panel.open,
                        background,
                        border,
                    },
                });
                y += crate::ui::containers::HEADER_HEIGHT;
            }
            Block::AiLocator(locator) => {
                y += (12.0 - previous_bottom).max(0.0);
                let factor = crate::ui::editor_preferences::current().line_height;
                let height = 22.0
                    + 13.0 * factor
                    + if locator.snippet.is_empty() {
                        0.0
                    } else {
                        2.0 + 12.0 * factor
                    };
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(&locator.title), Run::plain(&locator.snippet)],
                    style: TextStyle::Title,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::AiLocator,
                    block: bi,
                    source: None,
                    visible_start: 0,
                    tokens: Vec::new(),
                });
                y += height + 12.0;
            }
            Block::ObjectReference(reference) => {
                y += (8.0 - previous_bottom).max(0.0);
                let height = TextStyle::Document.line_height()
                    + if reference.text_style {
                        8.0
                    } else {
                        TextStyle::Small.line_height() + 22.0
                    };
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![
                        Run::plain(&reference.label),
                        Run::plain(&reference.kind),
                        Run::plain(&reference.detail),
                    ],
                    style: TextStyle::Document,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::ObjectReference {
                        text_style: reference.text_style,
                    },
                    block: bi,
                    source: None,
                    visible_start: 0,
                    tokens: Vec::new(),
                });
                y += height + 8.0;
            }
            Block::Blank => {
                y += TextStyle::Document.line_height() * 0.5;
            }
            Block::Divider => {
                y += block_gap();
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: Vec::new(),
                    style: TextStyle::Document,
                    x: 0.0,
                    y,
                    height: 1.0,
                    decoration: Decoration::Divider,
                    block: bi,
                    source: None,
                    visible_start: 0,
                    tokens: Vec::new(),
                });
                y += block_gap() + 1.0;
            }
            Block::Heading { level, text } => {
                let style = match level {
                    1 => TextStyle::Heading1,
                    2 => TextStyle::Heading2,
                    3 => TextStyle::Heading3,
                    4 => TextStyle::Heading4,
                    5 => TextStyle::Heading5,
                    _ => TextStyle::Heading6,
                };
                // 标题上方留白比下方大，与 CSS 的 `margin-top` 惯例一致
                let prefs = crate::ui::editor_preferences::current();
                let hi = level.saturating_sub(1).min(5) as usize;
                let x = prefs.heading_left[hi];
                if has_rendered_block {
                    y += (prefs.heading_top[hi] - previous_bottom).max(0.0);
                }
                headings.push(Heading {
                    level: *level,
                    text: crate::ui::text::plain_heading_with_references(text, references),
                    y,
                    id: stable_ids.id_before(source, rb.start),
                    color: None,
                });
                y = push_wrapped_cached(
                    &mut lines,
                    text,
                    style,
                    x,
                    (text_width - x).max(40.0),
                    y,
                    Decoration::None,
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, text),
                );
                if crate::ui::editor_preferences::current().heading_underline
                    [level.saturating_sub(1).min(5) as usize]
                {
                    if let Some(line) = lines.last_mut() {
                        line.decoration = Decoration::HeadingUnderline;
                        line.height += 9.0;
                        y += 9.0;
                    }
                }
                y += prefs.heading_bottom[hi];
            }
            Block::Paragraph(t) => {
                let prefs = crate::ui::editor_preferences::current();
                let continuation_before = paragraph_continues_before(blocks, source, bi);
                if has_rendered_block && !continuation_before {
                    y += (prefs.paragraph_spacing - previous_bottom).max(0.0);
                }
                y = push_wrapped_cached(
                    &mut lines,
                    t,
                    TextStyle::Document,
                    0.0,
                    text_width,
                    y,
                    Decoration::None,
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, t),
                );
                if !paragraph_continues_after(blocks, source, bi) {
                    y += prefs.paragraph_spacing;
                }
            }
            Block::FootnoteDefinition { label, text } => {
                let style = TextStyle::Caption;
                if has_rendered_block {
                    y += (block_gap() - previous_bottom).max(0.0);
                }
                let marker_width = text::measure(label, style);
                let text_x = marker_width + style.font_size() * 0.65;
                let label_source =
                    text::footnotes::definition_label_range(&source[rb.start..rb.end])
                        .map(|range| (rb.start + range.start, rb.start + range.end));
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(label)],
                    style,
                    x: 0.0,
                    y,
                    height: style.line_height(),
                    decoration: Decoration::FootnoteDefinition,
                    block: bi,
                    source: label_source,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                y = push_wrapped_cached(
                    &mut lines,
                    text,
                    style,
                    text_x,
                    (text_width - text_x).max(40.0),
                    y,
                    Decoration::FootnoteDefinition,
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, text),
                );
                y += block_gap() * 0.5;
            }
            Block::Aligned { align, level, text } => {
                let style = match level {
                    1 => TextStyle::Heading1,
                    2 => TextStyle::Heading2,
                    3 => TextStyle::Heading3,
                    4 => TextStyle::Heading4,
                    5 => TextStyle::Heading5,
                    6 => TextStyle::Heading6,
                    _ => TextStyle::Document,
                };
                if *level > 0 {
                    y += block_gap() * 1.6;
                    headings.push(Heading {
                        level: *level,
                        text: crate::ui::text::plain_heading_with_references(text, references),
                        y,
                        id: stable_ids.id_before(source, rb.start),
                        color: None,
                    });
                }
                let start = lines.len();
                y = push_wrapped_cached(
                    &mut lines,
                    text,
                    style,
                    0.0,
                    text_width,
                    y,
                    Decoration::None,
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, text),
                );
                for line in &mut lines[start..] {
                    let w = crate::ui::text::measure_runs(&line.runs, style);
                    line.x = match align {
                        crate::ui::draw::Align::Center => ((text_width - w) / 2.0).max(0.0),
                        crate::ui::draw::Align::Trailing => (text_width - w).max(0.0),
                        _ => 0.0,
                    };
                }
                if *level > 0 {
                    y += block_gap() * 0.4;
                }
            }
            Block::Math(tex) => {
                let gap = crate::ui::editor_preferences::current().paragraph_spacing;
                if has_rendered_block {
                    y += (gap - previous_bottom).max(0.0);
                }
                let font_size = TextStyle::Document.font_size() * text::MATH_SCALE;
                let height = crate::ui::math_layout::size(tex, font_size)
                    .map(|(w, h)| h * (text_width / w.max(1.0)).min(1.0) + 4.0)
                    .unwrap_or(TextStyle::Document.line_height())
                    .max(TextStyle::Document.line_height());
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(tex)],
                    style: TextStyle::Document,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::Math,
                    block: bi,
                    source: None,
                    visible_start: 0,
                    tokens: Vec::new(),
                });
                y += height;
                y += gap;
            }
            Block::Quote { depth, text: t } => {
                let continuation_before = quote_continues_before(blocks, source, bi);
                if has_rendered_block && !continuation_before {
                    y += (block_gap() - previous_bottom).max(0.0);
                }
                let x = *depth as f32 * (quote_bar() + quote_indent());
                y = push_wrapped_cached(
                    &mut lines,
                    t,
                    TextStyle::Document,
                    x,
                    text_width - x,
                    y,
                    Decoration::QuoteBar { depth: *depth },
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, t),
                );
                if !quote_continues_after(blocks, source, bi) {
                    y += block_gap();
                }
            }
            Block::Callout {
                kind,
                text: t,
                depth,
                quote_depth,
                header,
                fold,
                label,
            } => {
                if has_rendered_block && !quote_continues_before(blocks, source, bi) {
                    y += (block_gap() - previous_bottom).max(0.0);
                }
                if *header {
                    y += 8.0;
                }
                let collapsed = editable && active.is_none() && *fold == Some(false);
                let end = collapsed || !callout_continues_after(blocks, source, bi, *depth);
                let x = *quote_depth as f32 * (quote_bar() + quote_indent())
                    + if *header && fold.is_some() { 18.0 } else { 0.0 };
                let decoration = Decoration::Callout {
                    kind: *kind,
                    depth: *depth,
                    quote_depth: *quote_depth,
                    header: *header,
                    fold: if editable { *fold } else { fold.map(|_| true) },
                    start: false,
                    end: false,
                };
                if *header {
                    let title = if t.is_empty() {
                        label.as_str()
                    } else {
                        t.as_str()
                    };
                    let wrapped = wrap_inline_images(
                        title,
                        TextStyle::Document,
                        (text_width - x - 12.0).max(1.0),
                        images,
                        references,
                        inline_source_origin(source, rb, title),
                        true,
                        false,
                    );
                    for wrapped_line in wrapped {
                        let height = wrapped_line.height;
                        lines.push(LaidOutLine {
                            table_cells: Vec::new(),
                            inline_images: wrapped_line.inline_images,
                            runs: wrapped_line.runs,
                            style: TextStyle::Document,
                            x,
                            y,
                            height,
                            decoration,
                            block: bi,
                            source: None,
                            visible_start: wrapped_line.visible_start,
                            tokens: Vec::new(),
                        });
                        y += height;
                    }
                } else {
                    y = push_wrapped_cached(
                        &mut lines,
                        t,
                        TextStyle::Document,
                        x,
                        (text_width - x - 12.0).max(1.0),
                        y,
                        decoration,
                        bi,
                        &mut cache,
                        references,
                        images,
                        inline_source_origin(source, rb, t),
                    );
                }
                let last_line = lines.len().saturating_sub(1);
                for (index, line) in lines.iter_mut().enumerate().skip(first_line) {
                    if let Decoration::Callout {
                        start: first,
                        end: last,
                        ..
                    } = &mut line.decoration
                    {
                        *first = *header && index == first_line;
                        *last = end && index == last_line;
                    }
                }
                if end {
                    y += 8.0;
                }
                if !quote_continues_after(blocks, source, bi) || collapsed {
                    y += block_gap();
                }
            }
            Block::ListItem {
                marker,
                text,
                depth,
            } => {
                let indent = *depth as f32 * list_indent();
                let style = TextStyle::Document;
                // 项目符号与首行共用同一基线；后续续行左对齐到正文起点
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run {
                        text: marker.clone(),
                        emphasis: Emphasis::None,
                    }],
                    style,
                    x: indent,
                    y,
                    height: style.line_height(),
                    decoration: Decoration::None,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                // 多位数编号可能超出配置的列表缩进。
                // 按实测宽度加上间隙预留，大字号下也一样。
                let marker_width = if matches!(marker.as_str(), "☐" | "☑") {
                    CHECKBOX_SIZE
                } else {
                    text::measure(marker, style)
                };
                let marker_gap = style.font_size() * 0.35;
                let text_x = indent + list_indent().max(marker_width + marker_gap);
                y = push_wrapped_cached(
                    &mut lines,
                    text,
                    style,
                    text_x,
                    text_width - text_x,
                    y,
                    Decoration::None,
                    bi,
                    &mut cache,
                    references,
                    images,
                    inline_source_origin(source, rb, text),
                );
                let prefs = crate::ui::editor_preferences::current();
                let item_spacing = prefs.list_spacing;
                y += item_spacing;
                if !list_continues_after(blocks, bi) {
                    // 列表容器的下边距与最后一条的边距会折叠。
                    // 只补差的那部分，两个圆点之间的空分隔
                    // 才不会多出一行视觉行。
                    y += (prefs.paragraph_spacing - item_spacing).max(0.0);
                }
            }
            Block::Interactive(html) => {
                y += block_gap();
                let card_w = text_width.max(240.0);
                let inner_h = crate::ui::generative_ui::measure_height(html, card_w)
                    .unwrap_or_else(|| crate::ui::interactive::measure_embed_height(html, card_w));
                let height = inner_h + 36.0;
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(mochi_i18n::text("app.document.html_demo"))],
                    style: TextStyle::Caption,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::Interactive,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                y += height + block_gap();
            }
            Block::LinkedBase { source, view_id } => {
                y += block_gap();
                let height = 320.0;
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![
                        Run::plain(source.clone()),
                        Run::plain(view_id.clone().unwrap_or_default()),
                    ],
                    style: TextStyle::Caption,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::LinkedBase,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                y += height + block_gap();
            }
            Block::Code { lang, lines: body } => {
                let style = TextStyle::DocumentMono;
                if has_rendered_block {
                    y += (code_margin() - previous_bottom).max(0.0);
                } else {
                    y += code_margin();
                }
                // 卡片头部：语言名（没有就留空）；它同时负责画整张卡片的底色与边框
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![
                        Run::plain(lang.clone()),
                        Run::plain(crate::ui::code_blocks::metadata(source, rb.start).1.title),
                    ],
                    style: TextStyle::Caption,
                    x: 0.0,
                    y,
                    height: code_header_height(),
                    decoration: Decoration::CodeHeader {
                        body_lines: body.len(),
                        collapsed: false,
                    },
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                let header_index = lines.len() - 1;
                y += code_header_height() + code_pad_y();
                // 代码行保留原始字节范围；默认软换行，必要时仍可切换为横向滚动。
                let mut src = rb.start
                    + source
                        .get(rb.start..rb.end)
                        .and_then(|s| s.find('\n'))
                        .map(|i| i + 1)
                        .unwrap_or(0);
                let colored = highlight::highlight(lang, body);
                let line_number_width = code_line_number_width(body.len());
                let show_line_numbers =
                    crate::ui::editor_preferences::current().code_show_line_numbers;
                let code_width = (text_width - code_pad_x() * 2.0 - line_number_width).max(1.0);
                let mut visual_lines = 0usize;
                for (li, raw) in body.iter().enumerate() {
                    let wrapped = if crate::ui::editor_preferences::current().code_wrap {
                        text::wrap_source(raw, style, code_width)
                    } else {
                        vec![vec![Run::plain(raw)]]
                    };
                    let mut local = 0usize;
                    for (visual, runs) in wrapped.into_iter().enumerate() {
                        let len: usize = runs.iter().map(|run| run.text.len()).sum();
                        let exact = (source.get(src + local..src + local + len)
                            == raw.get(local..local + len))
                        .then_some((src + local, src + local + len));
                        lines.push(LaidOutLine {
                            table_cells: Vec::new(),
                            inline_images: Vec::new(),
                            runs,
                            style,
                            x: code_pad_x() + line_number_width,
                            y,
                            height: style.line_height(),
                            decoration: Decoration::CodeBackground {
                                line_number: (visual == 0 && show_line_numbers).then_some(li + 1),
                            },
                            block: bi,
                            source: exact,
                            visible_start: 0,
                            tokens: code_tokens_in_range(
                                colored.get(li).map(Vec::as_slice).unwrap_or_default(),
                                local,
                                local + len,
                            ),
                        });
                        local += len;
                        y += style.line_height();
                        visual_lines += 1;
                    }
                    src += raw.len()
                        + if source
                            .get(src + raw.len()..)
                            .is_some_and(|s| s.starts_with("\r\n"))
                        {
                            2
                        } else {
                            1
                        };
                }
                if body.is_empty() {
                    lines.push(LaidOutLine {
                        table_cells: Vec::new(),
                        inline_images: Vec::new(),
                        runs: vec![Run::plain("")],
                        style,
                        x: code_pad_x() + line_number_width,
                        y,
                        height: style.line_height(),
                        decoration: Decoration::CodeBackground {
                            line_number: show_line_numbers.then_some(1),
                        },
                        block: bi,
                        source: Some((src, src)),
                        visible_start: 0,
                        tokens: Vec::new(),
                    });
                    y += style.line_height();
                    visual_lines = 1;
                }
                lines[header_index].decoration = Decoration::CodeHeader {
                    body_lines: visual_lines,
                    collapsed: false,
                };
                y += code_pad_y() + code_scrollbar_height() + 1.0;
                if crate::ui::mermaid::is_mermaid(lang) {
                    let mmd_src = body.join("\n");
                    let mmd_h = crate::ui::mermaid::diagram_height(&mmd_src, text_width);
                    y += 8.0;
                    lines.push(LaidOutLine {
                        table_cells: Vec::new(),
                        inline_images: Vec::new(),
                        runs: vec![Run::plain(mmd_src)],
                        style: TextStyle::Caption,
                        x: 0.0,
                        y,
                        height: mmd_h,
                        decoration: Decoration::Mermaid,
                        block: bi,
                        source: None,
                        visible_start: usize::MAX,
                        tokens: Vec::new(),
                    });
                    y += mmd_h;
                }
                y += code_margin();
            }
            Block::Table {
                rows,
                header,
                alignments,
            } => {
                let cols = rows.first().map(Vec::len).unwrap_or(0);
                let row_count = rows.len();
                table_alignments.insert(bi, alignments.clone());
                let borders = mochi_core::table_style::metadata_before(source, rb.start)
                    .1
                    .borders;
                if has_rendered_block {
                    y += (table_margin() - previous_bottom).max(0.0);
                } else {
                    y += table_margin();
                }
                for (ri, row) in rows.iter().enumerate() {
                    let row_header = *header && ri == 0;
                    let first_row = ri == 0;
                    let last_row = ri + 1 == row_count;
                    let column_width = table_column_width(cols, width);
                    let table_cells = row
                        .iter()
                        .enumerate()
                        .map(|(column, cell)| {
                            layout_table_cell_with_references(
                                cell,
                                column_width,
                                row_header,
                                images,
                                &table_references,
                                alignments
                                    .get(column)
                                    .copied()
                                    .unwrap_or(crate::ui::draw::Align::Leading),
                            )
                        })
                        .collect::<Vec<_>>();
                    let height = table_cells_height(&table_cells);
                    lines.push(LaidOutLine {
                        table_cells,
                        inline_images: Vec::new(),
                        runs: row.iter().map(|c| Run::plain(c.clone())).collect(),
                        style: TextStyle::Table,
                        x: 0.0,
                        y,
                        height,
                        decoration: Decoration::TableRow {
                            cols,
                            header: row_header,
                            first_row,
                            last_row,
                            borders,
                        },
                        block: bi,
                        source: None,
                        visible_start: usize::MAX,
                        tokens: Vec::new(),
                    });
                    y += height;
                }
                y += table_margin();
            }
            Block::Image { alt, src, width } => {
                let requested_width = width
                    .as_ref()
                    .and_then(|w| crate::ui::editor_images::parse_width(w, text_width))
                    .unwrap_or(text_width);
                // `max-width: 100%`，高度随图；1 像素 = 1 DIP。读不到尺寸就用占位高
                // 这里的 shown_width 必须同时供绘制、命中与拖拽手柄使用。此前无
                // width 属性时高度用了原图宽度，绘制却用了整行宽度，造成拉伸和手柄
                // 偏离视觉右下角。
                let (shown_width, height) = match images(src) {
                    Some((w, h)) if w > 0 && h > 0 => {
                        let shown_w = if width.is_some() {
                            requested_width
                        } else {
                            (w as f32).min(requested_width)
                        };
                        (shown_w, (h as f32 * shown_w / w as f32).round().max(1.0))
                    }
                    _ => (requested_width, IMAGE_PLACEHOLDER_HEIGHT),
                };
                if has_rendered_block {
                    y += (block_gap() - previous_bottom).max(0.0);
                } else {
                    y += block_gap();
                }
                lines.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![
                        Run::plain(alt.clone()),
                        Run::plain(src.clone()),
                        Run::plain(shown_width.to_string()),
                    ],
                    style: TextStyle::Caption,
                    x: 0.0,
                    y,
                    height,
                    decoration: Decoration::Image,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                y += height + block_gap();
            }
        }
        previous_bottom = match block {
            Block::AiLocator(_) => 12.0,
            Block::ObjectReference(_) => 8.0,
            Block::FootnoteDefinition { .. } => block_gap() * 0.5,
            Block::Heading { level, .. } => {
                crate::ui::editor_preferences::current().heading_bottom
                    [level.saturating_sub(1).min(5) as usize]
            }
            Block::Paragraph(_) if paragraph_continues_after(blocks, source, bi) => 0.0,
            Block::Paragraph(_) | Block::Math(_) => {
                crate::ui::editor_preferences::current().paragraph_spacing
            }
            Block::Code { .. } => code_margin(),
            Block::Table { .. } => table_margin(),
            Block::Image { .. } => block_gap(),
            Block::Callout {
                header: true,
                fold: Some(false),
                ..
            } if editable && active.is_none() => block_gap(),
            Block::Quote { .. } | Block::Callout { .. }
                if quote_continues_after(blocks, source, bi) =>
            {
                0.0
            }
            Block::Quote { .. } | Block::Callout { .. } => block_gap(),
            Block::ListItem { .. } if list_continues_after(blocks, bi) => {
                crate::ui::editor_preferences::current().list_spacing
            }
            Block::ListItem { .. } => crate::ui::editor_preferences::current().paragraph_spacing,
            _ => 0.0,
        };
        if let Some(align) = progress
            .align_stack
            .last()
            .copied()
            .filter(|a| *a != crate::ui::draw::Align::Leading)
        {
            match block {
                Block::Paragraph(_) | Block::Heading { .. } => {
                    for line in &mut lines[first_line..] {
                        let w = crate::ui::text::measure_runs(&line.runs, line.style);
                        line.x = match align {
                            crate::ui::draw::Align::Center => ((text_width - w) / 2.0).max(0.0),
                            crate::ui::draw::Align::Trailing => (text_width - w).max(0.0),
                            _ => 0.0,
                        };
                    }
                }
                Block::Image { .. } => {
                    for line in &mut lines[first_line..] {
                        if let Some(w) = line
                            .runs
                            .get(2)
                            .and_then(|run| run.text.parse::<f32>().ok())
                            .filter(|w| w.is_finite() && *w > 0.0)
                        {
                            line.x = match align {
                                crate::ui::draw::Align::Center => ((text_width - w) / 2.0).max(0.0),
                                crate::ui::draw::Align::Trailing => (text_width - w).max(0.0),
                                _ => 0.0,
                            };
                        }
                    }
                }
                _ => {}
            }
        }
        for line in &mut lines[first_line..] {
            line.x += indent;
        }
        has_rendered_block = true;
        progress.next_block = bi + 1;
    }

    progress.y = y;
    progress.previous_bottom = previous_bottom;
    progress.has_rendered_block = has_rendered_block;

    Layout {
        lines,
        height: y + padding_bottom(),
        headings,
        table_widths: HashMap::new(),
        table_alignments,
        table_references,
    }
}
