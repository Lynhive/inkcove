//! 编辑器光标、选区与输入法组合串的绘制。

use super::*;

/// 画光标与选区，叠在 `document::paint` 之上。坐标系与 `document::paint` 一致
/// （内容区左缘 = area.left + 左留白）。`active` 为假什么都不画；`caret` 决定画不画光标
/// （查找条拿着焦点时要显示当前匹配的选区，但光标在查找框里）。
#[allow(clippy::too_many_arguments)]
pub fn paint_overlay(
    list: &mut DrawList,
    area: Rect,
    live: &LiveLayout,
    buffer: &TextBuffer,
    scroll: f32,
    active: bool,
    caret: bool,
    p: &Palette,
) {
    if area.is_empty() || !active {
        return;
    }
    list.push_clip(area);
    let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
    let top = area.top - scroll;
    let first = live
        .layout
        .lines
        .partition_point(|line| line.y + line.height < scroll);
    let end = live
        .layout
        .lines
        .partition_point(|line| line.y <= scroll + area.height());
    let visible_lines = &live.layout.lines[first.min(end)..end];

    // 选区几何也被评论锚点复用，不必每帧再构造一个全文档 TextBuffer。
    let (sel_a, sel_b) = buffer.selection();
    if sel_b > sel_a && buffer.composition().is_none() {
        paint_selection(list, area, live, sel_a..sel_b, scroll, p);
    }

    // 组合串下划线（IME）
    if let Some(comp) = buffer.composition() {
        let start = comp.start;
        let end = start + comp.text.len();
        for line in visible_lines {
            let (x1, x2) = if let Some((a, b)) = line.source {
                if end <= a || start >= b {
                    continue;
                }
                let full = line
                    .runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>();
                (
                    text::caret_x(&full, start.max(a) - a, line.style),
                    text::caret_x(&full, end.min(b) - a, line.style),
                )
            } else {
                if line.visible_start == usize::MAX {
                    continue;
                }
                let rb = &live.parsed.blocks[line.block];
                if end <= rb.start || start >= rb.end {
                    continue;
                }
                let map = live.mapping(line.block);
                (
                    run_caret(
                        line,
                        map.visible_at(start).saturating_sub(line.visible_start),
                    ),
                    run_caret(line, map.visible_at(end).saturating_sub(line.visible_start)),
                )
            };
            if x2 <= x1 {
                continue;
            }
            let y = top + line.y;
            let code_clip =
                if matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
                    let Some(clip) =
                        document::code_body_rect(&live.layout, line.block, area, scroll)
                    else {
                        continue;
                    };
                    list.push_clip(clip);
                    true
                } else {
                    false
                };
            list.rect_alpha(
                Rect::new(
                    origin_x + line.x + x1,
                    y,
                    origin_x + line.x + x2,
                    y + line.height,
                ),
                p.accent,
                0.14,
            );
            list.rect(
                Rect::new(
                    origin_x + line.x + x1,
                    y + line.height - 2.0,
                    origin_x + line.x + x2,
                    y + line.height - 1.0,
                ),
                p.accent,
            );
            if code_clip {
                list.pop_clip();
            }
        }
    }

    if caret {
        if let Some((line_index, _)) = live.locate(buffer.display_cursor()) {
            let line = &live.layout.lines[line_index];
            let outer_caret = live.outer_caret(buffer.display_cursor()).is_some();
            let code_clip = if !outer_caret
                && matches!(line.decoration, document::Decoration::CodeBackground { .. })
            {
                match document::code_body_rect(&live.layout, line.block, area, scroll) {
                    Some(clip) => {
                        // 行尾光标的左边缘可以恰好落在正文视口右边缘；
                        // 留出光标自身宽度，允许它绘入卡片的尾部内边距。
                        list.push_clip(Rect::new(
                            clip.left,
                            clip.top,
                            clip.right + CARET_WIDTH,
                            clip.bottom,
                        ));
                        true
                    }
                    None => false,
                }
            } else {
                false
            };
            if outer_caret
                || !matches!(line.decoration, document::Decoration::CodeBackground { .. })
                || code_clip
            {
                if let Some(c) = live.caret(buffer.display_cursor()) {
                    let r = Rect::new(
                        origin_x + c.left,
                        top + c.top,
                        origin_x + c.right,
                        top + c.bottom,
                    );
                    if r.bottom >= area.top && r.top <= area.bottom {
                        list.caret(r, p.foreground);
                    }
                }
            }
            if code_clip {
                list.pop_clip();
            }
        }
    }
    list.pop_clip();
}

/// 只用可见行绘制任意源码区间。评论与编辑器共用精确映射，
/// 但不必持有或复制它的文本。
pub fn paint_selection(
    list: &mut DrawList,
    area: Rect,
    live: &LiveLayout,
    selection: std::ops::Range<usize>,
    scroll: f32,
    p: &Palette,
) {
    if area.is_empty() || selection.is_empty() {
        return;
    }
    let (sel_a, sel_b) = (selection.start, selection.end);
    let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
    let top = area.top - scroll;
    let first = live
        .layout
        .lines
        .partition_point(|line| line.y + line.height < scroll);
    let end = live
        .layout
        .lines
        .partition_point(|line| line.y <= scroll + area.height());
    for line in &live.layout.lines[first.min(end)..end] {
        let y = top + line.y;
        if y + line.height < area.top || y > area.bottom {
            continue;
        }
        let (ls, le) = match line.source {
            Some(r) => r,
            None => {
                let rb = &live.parsed.blocks[line.block];
                (rb.start, rb.end)
            }
        };
        let a = sel_a.max(ls);
        let b = sel_b.min(le);
        let spans_past_end = sel_a <= le && sel_b > le;
        if a >= b && !spans_past_end {
            continue;
        }
        if line.source.is_none() {
            match line.decoration {
                document::Decoration::Interactive | document::Decoration::LinkedBase => {
                    let card = Rect::from_size(
                        origin_x + line.x,
                        y,
                        (document::content_width(area) - line.x * 2.0).max(40.0),
                        line.height,
                    );
                    if line.decoration == document::Decoration::LinkedBase {
                        list.rounded_rect_alpha(card, 8.0, p.accent, 0.10);
                    }
                    list.rounded_border(card, 8.0, p.accent);
                    continue;
                }
                document::Decoration::AiLocator => {
                    let card = Rect::from_size(
                        origin_x + line.x,
                        y,
                        document::content_width(area),
                        line.height,
                    );
                    list.rounded_rect_alpha(card, 8.0, p.accent, 0.10);
                    list.rounded_border(card, 8.0, p.accent);
                    continue;
                }
                document::Decoration::ObjectReference { text_style } => {
                    let width = if text_style {
                        (text::measure(
                            line.runs.first().map(|r| r.text.as_str()).unwrap_or(""),
                            crate::ui::draw::TextStyle::Document,
                        ) + 48.0)
                            .min(document::content_width(area))
                    } else {
                        document::content_width(area)
                    };
                    let radius = if text_style { 5.0 } else { 9.0 };
                    let card = Rect::from_size(origin_x + line.x, y, width, line.height);
                    list.rounded_rect_alpha(card, radius, p.accent, 0.10);
                    list.rounded_border(card, radius, p.accent);
                    continue;
                }
                document::Decoration::Container { .. } => {
                    let right = origin_x + document::content_width(area) - line.x;
                    let card = Rect::new(origin_x + line.x, y, right, y + line.height);
                    list.rounded_rect_alpha(card, 7.0, p.accent, 0.10);
                    list.rounded_border(card, 7.0, p.accent);
                    continue;
                }
                document::Decoration::Image => {
                    list.rounded_border(document::image_frame(line, area, scroll), 3.0, p.accent);
                    continue;
                }
                document::Decoration::Divider => {
                    let width = document::content_width(area);
                    list.rect_alpha(
                        Rect::from_size(origin_x, y - 4.0, width, 9.0),
                        p.accent,
                        0.14,
                    );
                    list.hline(origin_x, origin_x + width, y, p.accent);
                    continue;
                }
                _ => {}
            }
        }
        let full: String = line.runs.iter().map(|r| r.text.as_str()).collect();
        let (x1, x2) = match line.source {
            Some((s, _)) => {
                let x1 = text::caret_x(&full, a.saturating_sub(s), line.style);
                let x2 = if sel_b > le {
                    text::measure(&full, line.style) + line.style.font_size() * 0.4
                } else {
                    text::caret_x(&full, b.saturating_sub(s), line.style)
                };
                (x1, x2)
            }
            None => {
                if line.visible_start == usize::MAX {
                    continue;
                }
                let map = live.mapping(line.block);
                let expanded = map.expand_atomic_range(a..b);
                let a = map
                    .visible_at(expanded.start)
                    .saturating_sub(line.visible_start);
                let b = map
                    .visible_at(expanded.end)
                    .saturating_sub(line.visible_start);
                let line_end =
                    line.visible_start + line.runs.iter().map(text::visible_len).sum::<usize>();
                let selected_break = map
                    .line_break_source(line_end)
                    .is_some_and(|range| range.start < sel_b && range.end > sel_a);
                let x2 = if selected_break {
                    text::measure_runs(&line.runs, line.style) + line.style.font_size() * 0.4
                } else {
                    run_caret(line, b)
                };
                (run_caret(line, a), x2)
            }
        };
        if x2 > x1 {
            let code_clip =
                if matches!(line.decoration, document::Decoration::CodeBackground { .. }) {
                    let Some(clip) =
                        document::code_body_rect(&live.layout, line.block, area, scroll)
                    else {
                        continue;
                    };
                    list.push_clip(clip);
                    true
                } else {
                    false
                };
            list.rect_alpha(
                Rect::new(
                    origin_x + line.x + x1,
                    y,
                    origin_x + line.x + x2,
                    y + line.height,
                ),
                p.accent,
                0.22,
            );
            if code_clip {
                list.pop_clip();
            }
        }
    }
}

/// 光标在客户区里的矩形（IME 候选窗定位）。
pub fn caret_in_area(
    area: Rect,
    live: &LiveLayout,
    buffer: &TextBuffer,
    scroll: f32,
) -> Option<Rect> {
    let c = live.caret(buffer.display_cursor())?;
    let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
    let top = area.top - scroll;
    Some(Rect::new(
        origin_x + c.left,
        top + c.top,
        origin_x + c.right,
        top + c.bottom,
    ))
}
