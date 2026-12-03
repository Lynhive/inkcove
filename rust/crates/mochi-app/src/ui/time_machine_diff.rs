//! 四合一时光机原生 Direct2D 双栏/行内彩色对比视图。

use crate::ui::interaction::{HitList, ScrollState};
use std::path::PathBuf;

use mochi_core::text_diff::{DiffLineKind, TextDiff};
use mochi_core::time_machine::{EntryLocator, TimelineSource};

use super::diff_view::{
    paint_hunk_row, paint_side_cell, paint_stat_pills, paint_unified_row, row_height,
};
use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::overlay_scrollbar::{self, Axis, Bar};
use super::text::{self, Emphasis};
use super::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffMode {
    #[default]
    SideBySide,
    Inline,
}

#[derive(Debug, Clone)]
pub struct State {
    pub entry_uid: String,
    pub entry_index: usize,
    pub target_path: PathBuf,
    pub locator: EntryLocator,
    pub source: TimelineSource,
    pub badge_label: String,
    pub title: String,
    pub subtitle: String,
    pub created_at: String,
    pub mode: DiffMode,
    pub mode_overridden: bool,
    pub full_file: bool,
    pub vs_previous: bool,
    pub has_previous: bool,
    pub left_label: String,
    pub right_label: String,
    pub left_text: String,
    pub right_text: String,
    pub diff: TextDiff,
    pub scroll: f32,
    pub hover: Option<Hit>,
    pub scrollbar: overlay_scrollbar::Interaction<Axis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    ModeSideBySide,
    ModeInline,
    ContextChanges,
    ContextFull,
    TargetCurrent,
    TargetPrevious,
    Restore,
    Close,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub area: Rect,
    pub body: Rect,
    pub rows_area: Rect,
    pub entries: Vec<(Rect, Hit)>,
    pub content_height: f32,
    pub effective_mode: DiffMode,
    pub scrollbar: Option<Bar>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).last_at(x, y).map(|(_, h)| *h)
    }

    pub fn rect_of(&self, h: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&h)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.rows_area.height()).max_offset()
    }
}

const TOP_BAR_H: f32 = 44.0;
const SUB_BAR_H: f32 = 36.0;
const COL_HEAD_H: f32 = 26.0;
const IDENTICAL_BANNER_H: f32 = 28.0;

/// 根据四类来源返回胶囊徽标的 `(填充色, 描边色, 文字色)`。
pub fn source_badge_colors(source: TimelineSource, p: &Palette) -> (u32, u32, u32) {
    let dark = theme::is_dark(p);
    let base = match source {
        TimelineSource::Recovery => 0x0EA5E9,
        TimelineSource::Git => 0x6366F1,
        TimelineSource::AiBackup => 0x8B5CF6,
        TimelineSource::ConflictTrash => 0xF97316,
    };
    let bg = theme::mix(base, p.surface, if dark { 0.22 } else { 0.12 });
    let border = theme::mix(base, p.border, if dark { 0.50 } else { 0.38 });
    let fg = if dark {
        theme::mix(0xFFFFFF, base, 0.35)
    } else {
        theme::mix(0x000000, base, 0.28)
    };
    (bg, border, fg)
}

pub fn effective_mode_for(s: &State, area: Rect) -> DiffMode {
    if !s.mode_overridden && area.width() < 560.0 {
        DiffMode::Inline
    } else {
        s.mode
    }
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout {
        area,
        effective_mode: effective_mode_for(s, area),
        ..Default::default()
    };
    if area.is_empty() {
        return out;
    }

    let pad = 14.0;
    let top_row_top = area.top + 8.0;
    let btn_h = 28.0;
    let close_rect = Rect::from_size(area.right - pad - 28.0, top_row_top, 28.0, btn_h);
    out.entries.push((close_rect, Hit::Close));

    let restore_label = mochi_i18n::text("ui.time_machine.restore_this");
    let restore_w = (text::measure(restore_label, TextStyle::Caption) + 28.0)
        .min((close_rect.left - area.left - 120.0).max(68.0));
    let restore_rect = Rect::from_size(
        close_rect.left - 8.0 - restore_w,
        top_row_top,
        restore_w,
        btn_h,
    );
    out.entries.push((restore_rect, Hit::Restore));

    let sub_top = area.top + TOP_BAR_H + 4.0;
    let seg_h = 26.0;
    let mut x = area.left + pad;
    let max_x = area.right - pad;

    x = push_segmented_pair(
        &mut out.entries,
        x,
        sub_top,
        seg_h,
        max_x,
        (
            mochi_i18n::text("ui.time_machine.mode_side_by_side"),
            Hit::ModeSideBySide,
        ),
        (
            mochi_i18n::text("ui.time_machine.mode_inline"),
            Hit::ModeInline,
        ),
    );
    x += 8.0;
    x = push_segmented_pair(
        &mut out.entries,
        x,
        sub_top,
        seg_h,
        max_x,
        (
            mochi_i18n::text("ui.time_machine.context_changes"),
            Hit::ContextChanges,
        ),
        (
            mochi_i18n::text("ui.time_machine.context_full"),
            Hit::ContextFull,
        ),
    );
    if s.has_previous {
        x += 8.0;
        let _ = push_segmented_pair(
            &mut out.entries,
            x,
            sub_top,
            seg_h,
            max_x,
            (
                mochi_i18n::text("ui.time_machine.target_current"),
                Hit::TargetCurrent,
            ),
            (
                mochi_i18n::text("ui.time_machine.target_previous"),
                Hit::TargetPrevious,
            ),
        );
    }

    let body_top = (area.top + TOP_BAR_H + SUB_BAR_H).min(area.bottom);
    let body = Rect::new(area.left, body_top, area.right, area.bottom);
    out.body = body;

    let col_header = if out.effective_mode == DiffMode::SideBySide {
        COL_HEAD_H
    } else {
        0.0
    };
    let identical_banner =
        if s.diff.identical && s.full_file && !rows_are_empty(s, out.effective_mode) {
            IDENTICAL_BANNER_H
        } else {
            0.0
        };
    let rows_top = (body.top + col_header + identical_banner).min(body.bottom);
    let rows_area = Rect::new(body.left, rows_top, body.right, body.bottom);
    out.rows_area = rows_area;

    let row_count = match out.effective_mode {
        DiffMode::SideBySide => s.diff.side_by_side.len(),
        DiffMode::Inline => s.diff.unified.len(),
    };
    out.content_height = if s.diff.identical && (!s.full_file || row_count == 0) {
        0.0
    } else {
        row_count as f32 * row_height() + 12.0
    };

    let max = out.max_scroll();
    out.scrollbar = Bar::new(
        rows_area,
        Axis::Vertical,
        max,
        ScrollState::from_max(max).clamp(s.scroll),
        false,
    );
    out
}

fn push_segmented_pair(
    entries: &mut Vec<(Rect, Hit)>,
    start_x: f32,
    top: f32,
    height: f32,
    max_x: f32,
    left_item: (&str, Hit),
    right_item: (&str, Hit),
) -> f32 {
    if start_x >= max_x {
        return start_x;
    }
    let w1 = (text::measure(left_item.0, TextStyle::Caption) + 18.0).max(48.0);
    let w2 = (text::measure(right_item.0, TextStyle::Caption) + 18.0).max(48.0);
    let r1 = Rect::new(start_x, top, (start_x + w1).min(max_x), top + height);
    if !r1.is_empty() {
        entries.push((r1, left_item.1));
    }
    let next = r1.right + 2.0;
    let r2 = Rect::new(next, top, (next + w2).min(max_x), top + height);
    if !r2.is_empty() {
        entries.push((r2, right_item.1));
    }
    r2.right
}

fn rows_are_empty(s: &State, mode: DiffMode) -> bool {
    match mode {
        DiffMode::SideBySide => s.diff.side_by_side.is_empty(),
        DiffMode::Inline => s.diff.unified.is_empty(),
    }
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rect(area, p.area_main_default);

    paint_header_bars(list, area, s, lay, p);

    let body = lay.body;
    if !body.is_empty() {
        list.push_clip(body);

        if lay.effective_mode == DiffMode::SideBySide {
            paint_column_headers(list, body, s, p);
        }
        if s.diff.identical && s.full_file && !rows_are_empty(s, lay.effective_mode) {
            let banner_top = body.top
                + if lay.effective_mode == DiffMode::SideBySide {
                    COL_HEAD_H
                } else {
                    0.0
                };
            let banner = Rect::new(
                body.left,
                banner_top,
                body.right,
                banner_top + IDENTICAL_BANNER_H,
            );
            list.rect(banner, p.surface_muted);
            list.border_bottom(banner, p.border);
            list.text_aligned(
                banner,
                mochi_i18n::text("ui.time_machine.identical"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }

        let rows_area = lay.rows_area;
        if !rows_area.is_empty() {
            list.push_clip(rows_area);
            if s.diff.identical && (!s.full_file || rows_are_empty(s, lay.effective_mode)) {
                let mid_y = (rows_area.top + rows_area.bottom) * 0.5 - 12.0;
                list.text_aligned(
                    Rect::new(
                        rows_area.left + 16.0,
                        mid_y,
                        rows_area.right - 16.0,
                        mid_y + 24.0,
                    ),
                    mochi_i18n::text("ui.time_machine.identical"),
                    TextStyle::Label,
                    p.muted,
                    Align::Center,
                );
            } else {
                match lay.effective_mode {
                    DiffMode::SideBySide => paint_side_by_side_rows(list, rows_area, s, lay, p),
                    DiffMode::Inline => paint_inline_rows(list, rows_area, s, lay, p),
                }
            }
            list.pop_clip();

            if let Some(bar) = lay.scrollbar {
                let bars = [(Axis::Vertical, bar)];
                s.scrollbar.paint(list, &bars, p);
            }
        }
        list.pop_clip();
    }

    list.pop_clip();
}

fn paint_header_bars(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, p: &Palette) {
    let header_rect = Rect::new(
        area.left,
        area.top,
        area.right,
        (area.top + TOP_BAR_H + SUB_BAR_H).min(area.bottom),
    );
    list.rect(header_rect, p.surface);
    list.border_bottom(header_rect, p.border);

    let pad = 14.0;
    let top_y = area.top + 8.0;
    let right_limit = lay
        .rect_of(Hit::Restore)
        .map_or(area.right - pad, |r| r.left - 10.0);

    // Source badge pill
    let (badge_bg, badge_border, badge_fg) = source_badge_colors(s.source, p);
    let badge_w = (text::measure(&s.badge_label, TextStyle::Caption) + 14.0).min(110.0);
    let badge_rect = Rect::from_size(area.left + pad, top_y + 3.0, badge_w, 22.0);
    list.rounded_rect(badge_rect, 4.0, badge_bg);
    list.rounded_border(badge_rect, 4.0, badge_border);
    list.text_aligned(
        badge_rect,
        text::ellipsize(&s.badge_label, TextStyle::Caption, badge_w - 8.0),
        TextStyle::Caption,
        badge_fg,
        Align::Center,
    );

    // Diff stat pills (+added / -removed) anchored before Restore button
    let stat_right = paint_stat_pills(
        list,
        right_limit,
        top_y + 3.0,
        s.diff.added_lines,
        s.diff.removed_lines,
        badge_rect.right + 80.0,
        p,
    );

    // Title + timestamp + relative path summary
    let title_left = badge_rect.right + 8.0;
    if stat_right > title_left + 20.0 {
        let meta = if s.subtitle.is_empty() {
            format!("{}  {}", s.title, s.created_at)
        } else {
            format!("{} · {} · {}", s.title, s.created_at, s.subtitle)
        };
        list.text_run(
            Rect::new(title_left, top_y + 4.0, stat_right, top_y + 24.0),
            text::ellipsize(&meta, TextStyle::Label, stat_right - title_left),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
    }

    // Restore & Close buttons
    if let Some(r) = lay.rect_of(Hit::Restore) {
        let hovered = s.hover == Some(Hit::Restore);
        list.glass_button(r, 5.0, p, hovered);
        list.icon_centered(
            Rect::new(r.left + 7.0, r.top, r.left + 20.0, r.bottom),
            Icon::ROTATE_CCW,
            12.0,
            p.button_foreground(),
        );
        list.text_aligned(
            Rect::new(r.left + 19.0, r.top, r.right - 6.0, r.bottom),
            text::ellipsize(
                mochi_i18n::text("ui.time_machine.restore_this"),
                TextStyle::Caption,
                (r.width() - 25.0).max(0.0),
            ),
            TextStyle::Caption,
            p.button_foreground(),
            Align::Center,
        );
    }
    if let Some(r) = lay.rect_of(Hit::Close) {
        let hovered = s.hover == Some(Hit::Close);
        if hovered {
            list.hover_fill(r, 5.0, p);
        }
        list.icon_centered(
            r,
            Icon::X,
            15.0,
            if hovered { p.foreground } else { p.muted },
        );
    }

    // Second toolbar strip: segmented toggles
    let pairs: &[(Hit, &str, bool)] = &[
        (
            Hit::ModeSideBySide,
            mochi_i18n::text("ui.time_machine.mode_side_by_side"),
            lay.effective_mode == DiffMode::SideBySide,
        ),
        (
            Hit::ModeInline,
            mochi_i18n::text("ui.time_machine.mode_inline"),
            lay.effective_mode == DiffMode::Inline,
        ),
        (
            Hit::ContextChanges,
            mochi_i18n::text("ui.time_machine.context_changes"),
            !s.full_file,
        ),
        (
            Hit::ContextFull,
            mochi_i18n::text("ui.time_machine.context_full"),
            s.full_file,
        ),
        (
            Hit::TargetCurrent,
            mochi_i18n::text("ui.time_machine.target_current"),
            !s.vs_previous,
        ),
        (
            Hit::TargetPrevious,
            mochi_i18n::text("ui.time_machine.target_previous"),
            s.vs_previous,
        ),
    ];
    for (hit, label, active) in pairs {
        let Some(r) = lay.rect_of(*hit) else {
            continue;
        };
        let hovered = s.hover == Some(*hit);
        if *active {
            list.rounded_rect(r, 4.0, p.selection_background());
            list.rounded_border(r, 4.0, p.selection_border());
            list.text_aligned(
                r,
                text::ellipsize(label, TextStyle::Caption, r.width() - 8.0),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        } else {
            list.rounded_rect(
                r,
                4.0,
                if hovered {
                    p.hover_background()
                } else {
                    p.background
                },
            );
            list.rounded_border(r, 4.0, p.border);
            list.text_aligned(
                r,
                text::ellipsize(label, TextStyle::Caption, r.width() - 8.0),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
    }
}

fn paint_column_headers(list: &mut DrawList, body: Rect, s: &State, p: &Palette) {
    let head = Rect::new(
        body.left,
        body.top,
        body.right,
        (body.top + COL_HEAD_H).min(body.bottom),
    );
    list.rect(head, p.surface_muted);
    list.border_bottom(head, p.border);
    let mid_x = ((body.left + body.right) * 0.5).floor();
    list.vline(mid_x, head.top, head.bottom, p.border);

    let left_rect = Rect::new(head.left + 12.0, head.top, mid_x - 8.0, head.bottom);
    let right_rect = Rect::new(mid_x + 12.0, head.top, head.right - 12.0, head.bottom);
    list.text(
        left_rect,
        text::ellipsize(&s.left_label, TextStyle::Caption, left_rect.width()),
        TextStyle::Caption,
        p.muted,
    );
    list.text(
        right_rect,
        text::ellipsize(&s.right_label, TextStyle::Caption, right_rect.width()),
        TextStyle::Caption,
        p.muted,
    );
}

fn paint_side_by_side_rows(
    list: &mut DrawList,
    rows_area: Rect,
    s: &State,
    lay: &Layout,
    p: &Palette,
) {
    let rh = row_height();
    let scroll = ScrollState::from_max(lay.max_scroll()).clamp(s.scroll);
    let mid_x = ((rows_area.left + rows_area.right) * 0.5).floor();
    let dark = theme::is_dark(p);

    list.vline(mid_x, rows_area.top, rows_area.bottom, p.border);

    let first_idx = ((scroll / rh).floor() as usize).min(s.diff.side_by_side.len());
    let mut y = rows_area.top + 4.0 - scroll + first_idx as f32 * rh;

    for row in &s.diff.side_by_side[first_idx..] {
        if y >= rows_area.bottom {
            break;
        }
        let r = Rect::new(rows_area.left, y, rows_area.right, y + rh);
        if r.bottom > rows_area.top {
            if let Some(header) = &row.hunk_header {
                paint_hunk_row(list, r, header, dark, p);
            } else {
                let left_col = Rect::new(r.left, r.top, mid_x, r.bottom);
                let right_col = Rect::new(mid_x + 1.0, r.top, r.right, r.bottom);
                paint_side_cell(list, left_col, row.left.as_ref(), dark, p);
                paint_side_cell(list, right_col, row.right.as_ref(), dark, p);
            }
        }
        y += rh;
    }
}

fn paint_inline_rows(list: &mut DrawList, rows_area: Rect, s: &State, lay: &Layout, p: &Palette) {
    let rh = row_height();
    let scroll = ScrollState::from_max(lay.max_scroll()).clamp(s.scroll);
    let dark = theme::is_dark(p);

    let first_idx = ((scroll / rh).floor() as usize).min(s.diff.unified.len());
    let mut y = rows_area.top + 4.0 - scroll + first_idx as f32 * rh;

    for row in &s.diff.unified[first_idx..] {
        if y >= rows_area.bottom {
            break;
        }
        let r = Rect::new(rows_area.left, y, rows_area.right, y + rh);
        if r.bottom > rows_area.top {
            if row.kind == DiffLineKind::HunkHeader {
                paint_hunk_row(list, r, &row.text, dark, p);
            } else {
                paint_unified_row(list, r, row, dark, p);
            }
        }
        y += rh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;
    use mochi_core::text_diff::compute_text_diff;

    fn sample_state(before: &str, after: &str) -> State {
        State {
            entry_uid: "rec:1".into(),
            entry_index: 0,
            target_path: PathBuf::from("notes/plan.md"),
            locator: EntryLocator::Recovery { id: 1 },
            source: TimelineSource::Recovery,
            badge_label: "保存后".into(),
            title: "plan.md".into(),
            subtitle: "notes/plan.md".into(),
            created_at: "09/15 14:20".into(),
            mode: DiffMode::SideBySide,
            mode_overridden: false,
            full_file: false,
            vs_previous: false,
            has_previous: true,
            left_label: "历史版本 · 09/15 14:20".into(),
            right_label: "当前内容".into(),
            left_text: before.into(),
            right_text: after.into(),
            diff: compute_text_diff(before, after, false),
            scroll: 0.0,
            hover: None,
            scrollbar: Default::default(),
        }
    }

    #[test]
    fn side_by_side_and_inline_layouts_hit_test_and_paint_intraline_highlights() {
        let mut s = sample_state(
            "# 标题\n预算：2,000 元\n保持不变\n",
            "# 标题\n预算：5,000 元\n保持不变\n新增一行\n",
        );
        let wide = Rect::new(0.0, 0.0, 920.0, 620.0);
        let lay = layout(&s, wide);
        assert_eq!(lay.effective_mode, DiffMode::SideBySide);
        for expected in [
            Hit::ModeSideBySide,
            Hit::ModeInline,
            Hit::ContextChanges,
            Hit::ContextFull,
            Hit::TargetCurrent,
            Hit::TargetPrevious,
            Hit::Restore,
            Hit::Close,
        ] {
            let r = lay.rect_of(expected).expect("button rect");
            assert_eq!(
                lay.hit((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5),
                Some(expected)
            );
        }

        for dark in [false, true] {
            let mut list = DrawList::new();
            paint(&mut list, wide, &s, &lay, theme::tokens().palette(dark));
            assert!(
                list.cmds()
                    .iter()
                    .any(|c| matches!(c, DrawCmd::RoundedRectAlpha { .. })),
                "intraline highlight rect must be emitted"
            );
            assert!(list.finish().is_ok());
        }

        // Narrow area automatically falls back to Inline unless explicitly overridden.
        let narrow = Rect::new(0.0, 0.0, 480.0, 500.0);
        let narrow_lay = layout(&s, narrow);
        assert_eq!(narrow_lay.effective_mode, DiffMode::Inline);
        let mut inline_list = DrawList::new();
        paint(
            &mut inline_list,
            narrow,
            &s,
            &narrow_lay,
            theme::tokens().palette(false),
        );
        assert!(inline_list.finish().is_ok());

        // Explicit user mode choice overrides narrow fallback.
        s.mode = DiffMode::SideBySide;
        s.mode_overridden = true;
        assert_eq!(layout(&s, narrow).effective_mode, DiffMode::SideBySide);
    }

    #[test]
    fn scroll_clamps_to_content_and_identical_diff_renders_empty_state() {
        let long_before = (1..=80)
            .map(|i| format!("第 {i} 行原始文本"))
            .collect::<Vec<_>>()
            .join("\n");
        let long_after = long_before.replace("第 40 行原始文本", "第 40 行更新文本");
        let mut s = sample_state(&long_before, &long_after);
        s.full_file = true;
        s.diff = compute_text_diff(&long_before, &long_after, true);

        let area = Rect::new(0.0, 0.0, 800.0, 360.0);
        let lay = layout(&s, area);
        assert!(lay.max_scroll() > 100.0);
        assert!(lay.scrollbar.is_some());
        s.scroll = 999_999.0;
        let clamped_lay = layout(&s, area);
        let mut list = DrawList::new();
        paint(
            &mut list,
            area,
            &s,
            &clamped_lay,
            theme::tokens().palette(true),
        );
        assert!(list.finish().is_ok());

        let identical = sample_state("完全一致\n第二行\n", "完全一致\n第二行\n");
        let id_lay = layout(&identical, area);
        assert_eq!(id_lay.max_scroll(), 0.0);
        let mut id_list = DrawList::new();
        paint(
            &mut id_list,
            area,
            &identical,
            &id_lay,
            theme::tokens().palette(false),
        );
        assert!(id_list.cmds().iter().any(|cmd| matches!(
            cmd,
            DrawCmd::Text { text, .. } if text == mochi_i18n::text("ui.time_machine.identical")
        )));
        assert!(id_list.finish().is_ok());
    }
}
