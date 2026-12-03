//! Source editor painting and viewport geometry.
use super::{text, CaretAffinity, EditorLayout, TextBuffer, TextStyle, VisualLine};
use crate::ui::interaction::ScrollState;

/// 画编辑面。`scroll` 是已滚过的像素。
///
/// 组合串以带下划线的高亮样式绘制，明确区分未提交的输入法候选文本与已提交正文。
#[allow(clippy::too_many_arguments)]
pub fn paint(
    list: &mut crate::ui::draw::DrawList,
    area: crate::ui::layout::Rect,
    buffer: &TextBuffer,
    lay: &EditorLayout,
    style: TextStyle,
    scroll: f32,
    focused: bool,
    p: &crate::ui::theme::Palette,
) {
    paint_with_affinity(
        list,
        area,
        buffer,
        lay,
        style,
        scroll,
        focused,
        p,
        CaretAffinity::Upstream,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn paint_with_affinity(
    list: &mut crate::ui::draw::DrawList,
    area: crate::ui::layout::Rect,
    buffer: &TextBuffer,
    lay: &EditorLayout,
    style: TextStyle,
    scroll: f32,
    focused: bool,
    p: &crate::ui::theme::Palette,
    affinity: CaretAffinity,
) {
    use crate::ui::draw::TextStyle as _TS;
    use crate::ui::layout::Rect;
    let _ = _TS::Body;

    if area.is_empty() {
        return;
    }
    list.push_clip(area);

    let origin_x = area.left + EDITOR_PADDING;
    let top = area.top + EDITOR_PADDING - scroll;
    let (_, comp_range) = buffer.display_text();
    let (sel_start, sel_end) = buffer.selection();

    let line_height = style.line_height();
    let first = lay
        .lines
        .partition_point(|line| top + line.y + line_height < area.top);
    let end = lay
        .lines
        .partition_point(|line| top + line.y <= area.bottom);
    for line in &lay.lines[first.min(end)..end] {
        let y = top + line.y;

        // 逐行绘制选区底色，使跨行选区按行分段覆盖。
        if sel_end > sel_start && buffer.composition().is_none() {
            let a = sel_start.max(line.start);
            let b = sel_end.min(line.end);
            if a < b || (sel_start <= line.end && sel_end > line.end) {
                let x1 = origin_x + offset_x(lay, line, a.max(line.start), style);
                // 选区跨过行尾时，高亮延伸半个字宽示意换行也被选中
                let x2 = if sel_end > line.end {
                    origin_x + text::measure_runs(&line.runs, style) + style.font_size() * 0.4
                } else {
                    origin_x + offset_x(lay, line, b, style)
                };
                if x2 > x1 {
                    list.rect(
                        Rect::new(x1, y, x2, y + style.line_height()),
                        crate::ui::theme::mix(p.accent, p.area_main_default, 0.22),
                    );
                }
            }
        }

        // 组合串底色 + 下划线
        if let Some((cs, ce)) = comp_range {
            let a = cs.max(line.start);
            let b = ce.min(line.end);
            if a < b {
                let x1 = origin_x + offset_x(lay, line, a, style);
                let x2 = origin_x + offset_x(lay, line, b, style);
                let bottom = y + style.line_height();
                list.rect(
                    Rect::new(x1, y, x2, bottom),
                    crate::ui::theme::mix(p.accent, p.area_main_default, 0.14),
                );
                list.rect(Rect::new(x1, bottom - 2.0, x2, bottom - 1.0), p.accent);
            }
        }

        let mut x = origin_x;
        for run in &line.runs {
            if run.text.is_empty() {
                continue;
            }
            let w = text::measure_runs(std::slice::from_ref(run), style);
            list.text(
                Rect::new(x, y, (x + w).min(area.right), y + style.line_height()),
                run.text.clone(),
                style,
                p.foreground,
            );
            x += w;
        }
    }

    // 仅在编辑区获得焦点时绘制光标，防止多面板同时显示闪烁光标造成输入指向混淆。
    if focused {
        let (line, cx) = lay.locate_with_affinity(buffer.display_cursor(), affinity, style);
        if let Some(l) = lay.lines.get(line) {
            let y = top + l.y;
            if y + style.line_height() >= area.top && y <= area.bottom {
                list.caret(
                    Rect::new(
                        origin_x + cx,
                        y,
                        origin_x + cx + CARET_WIDTH,
                        y + style.line_height(),
                    ),
                    p.foreground,
                );
            }
        }
    }

    list.pop_clip();
}

/// 光标/选区在行内的横向偏移。
fn offset_x(_lay: &EditorLayout, line: &VisualLine, offset: usize, style: TextStyle) -> f32 {
    let full: String = line.runs.iter().map(|r| r.text.as_str()).collect();
    let local = offset.saturating_sub(line.start).min(full.len());
    text::caret_x(&full, full.floor_char_boundary_compat(local), style)
}

/// `str::floor_char_boundary` 还没稳定，自己来。
trait FloorBoundary {
    fn floor_char_boundary_compat(&self, index: usize) -> usize;
}

impl FloorBoundary for String {
    fn floor_char_boundary_compat(&self, index: usize) -> usize {
        let mut i = index.min(self.len());
        while i > 0 && !self.is_char_boundary(i) {
            i -= 1;
        }
        i
    }
}

/// 编辑面的内边距。与只读文档视图同口径。
pub const EDITOR_PADDING: f32 = 24.0;
/// 光标宽度。1px 在高 DPI 下太细看不见，2px 是各家编辑器的常见取值。
pub const CARET_WIDTH: f32 = 2.0;

/// 内容区可用宽度。
pub fn content_width(area: crate::ui::layout::Rect) -> f32 {
    (area.width() - EDITOR_PADDING * 2.0).max(40.0)
}

/// 滚动上界。
pub fn max_scroll(lay: &EditorLayout, area: crate::ui::layout::Rect) -> f32 {
    ScrollState::new(lay.height + EDITOR_PADDING * 2.0, area.height()).max_offset()
}

/// 计算光标在屏幕上的矩形，供系统紧贴当前输入位置定位输入法候选窗。
pub fn caret_rect(
    area: crate::ui::layout::Rect,
    lay: &EditorLayout,
    buffer: &TextBuffer,
    style: TextStyle,
    scroll: f32,
) -> crate::ui::layout::Rect {
    caret_rect_with_affinity(area, lay, buffer, style, scroll, CaretAffinity::Upstream)
}

pub fn caret_rect_with_affinity(
    area: crate::ui::layout::Rect,
    lay: &EditorLayout,
    buffer: &TextBuffer,
    style: TextStyle,
    scroll: f32,
    affinity: CaretAffinity,
) -> crate::ui::layout::Rect {
    let (line, cx) = lay.locate_with_affinity(buffer.display_cursor(), affinity, style);
    let y = area.top + EDITOR_PADDING - scroll + lay.lines.get(line).map(|l| l.y).unwrap_or(0.0);
    crate::ui::layout::Rect::new(
        area.left + EDITOR_PADDING + cx,
        y,
        area.left + EDITOR_PADDING + cx + CARET_WIDTH,
        y + style.line_height(),
    )
}
