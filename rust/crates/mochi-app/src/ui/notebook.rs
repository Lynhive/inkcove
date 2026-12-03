//! 笔记本横线只是行底部的显示辅助，不参与文本样式、布局或导出。
use super::{
    draw::{DrawList, TextStyle},
    editor_preferences::NotebookLineStyle,
    layout::Rect,
    text::{self, Emphasis, Run},
    theme::Palette,
};

const UNDERLINE_GAP_PAD: f32 = 2.0;
const MIN_RULE_SEGMENT_WIDTH: f32 = 2.0;
const MIN_UNDERLINE_CLEARANCE: f32 = 3.5;

/// 使用实际视觉行的底边，软换行、字号和行距变化后仍与文字对齐。
/// 先画浅色辅助线，再画文字，让文字下划线和输入法标记保持各自的颜色与位置。
pub fn paint_rule(list: &mut DrawList, row: Rect, style: NotebookLineStyle, p: &Palette) {
    paint_rule_segment(list, row.left, row.right, row.bottom - 1.0, style, p);
}

/// 针对编辑器正文行的笔记本横线绘制：
/// 1. 标题自带分隔底线时直接避让，避免出现双横线；
/// 2. 行内存在下划线（`<u>`、富文本下划线或链接下划线）时，自动在文字下划线区间留出避让间隙，
///    并在紧凑行距导致基线与行底过近时微调横线纵向偏移，消除双横线重影。
pub fn paint_rule_for_line(
    list: &mut DrawList,
    row: Rect,
    text_left: f32,
    runs: &[Run],
    line_style: TextStyle,
    has_heading_underline: bool,
    style: NotebookLineStyle,
    p: &Palette,
) {
    if has_heading_underline || row.is_empty() || !row.width().is_finite() {
        return;
    }

    let spans = collect_underline_spans(text_left, row.left, row.right, runs, line_style);
    if spans.is_empty() {
        paint_rule(list, row, style, p);
        return;
    }

    let underline_y = row.top + (row.height() + line_style.font_size()) * 0.5 + 2.0;
    let base_y = row.bottom - 1.0;
    let adjusted_y = if (base_y - underline_y).abs() < MIN_UNDERLINE_CLEARANCE {
        (underline_y + MIN_UNDERLINE_CLEARANCE).min(row.bottom + 2.0)
    } else {
        base_y
    };

    let mut cursor = row.left;
    for (gap_left, gap_right) in spans {
        if gap_left - cursor >= MIN_RULE_SEGMENT_WIDTH {
            paint_rule_segment(list, cursor, gap_left, adjusted_y, style, p);
        }
        cursor = cursor.max(gap_right);
    }
    if row.right - cursor >= MIN_RULE_SEGMENT_WIDTH {
        paint_rule_segment(list, cursor, row.right, adjusted_y, style, p);
    }
}

fn collect_underline_spans(
    text_left: f32,
    min_x: f32,
    max_x: f32,
    runs: &[Run],
    line_style: TextStyle,
) -> Vec<(f32, f32)> {
    let mut raw: Vec<(f32, f32)> = Vec::new();
    let mut cx = text_left;
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let w = text::measure_runs(std::slice::from_ref(run), line_style);
        let has_underline = run.emphasis.is_link()
            || matches!(run.emphasis, Emphasis::Styled { flags, .. } if flags & 4 != 0);
        if has_underline && w > 0.0 {
            let l = (cx - UNDERLINE_GAP_PAD).clamp(min_x, max_x);
            let r = (cx + w + UNDERLINE_GAP_PAD).clamp(min_x, max_x);
            if r > l {
                raw.push((l, r));
            }
        }
        cx += w;
        if cx >= max_x {
            break;
        }
    }
    if raw.len() <= 1 {
        return raw;
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::with_capacity(raw.len());
    for (l, r) in raw {
        if let Some(last) = merged.last_mut() {
            if l <= last.1 + 1.0 {
                last.1 = last.1.max(r);
                continue;
            }
        }
        merged.push((l, r));
    }
    merged
}

fn paint_rule_segment(
    list: &mut DrawList,
    left: f32,
    right: f32,
    y: f32,
    style: NotebookLineStyle,
    p: &Palette,
) {
    let width = right - left;
    if width <= 0.0 || !width.is_finite() {
        return;
    }
    let (dash, gap) = match style {
        NotebookLineStyle::Solid => (width, 0.0),
        NotebookLineStyle::Dashed => (6.0, 4.0),
        NotebookLineStyle::Dotted => (1.0, 3.0),
    };
    list.patterned_line(Rect::new(left, y, right, y + 1.0), p.muted, 0.28, dash, gap);
}

#[cfg(test)]
mod tests;
