//! 表格框线选择弹窗：提供常用预设、七条框线独立开关与实时示意预览。
use std::path::PathBuf;

use mochi_core::table_style::{TableBorderPreset, TableBorders};

use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text::Emphasis,
    theme::{self, Palette},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    Top,
    Bottom,
    Left,
    Right,
    Header,
    InnerH,
    InnerV,
}

impl EdgeKind {
    pub const ALL: [Self; 7] = [
        Self::Top,
        Self::Bottom,
        Self::Left,
        Self::Right,
        Self::Header,
        Self::InnerH,
        Self::InnerV,
    ];

    pub fn label(self) -> &'static str {
        mochi_i18n::text(match self {
            Self::Top => "ui.table_borders.edge.top",
            Self::Bottom => "ui.table_borders.edge.bottom",
            Self::Left => "ui.table_borders.edge.left",
            Self::Right => "ui.table_borders.edge.right",
            Self::Header => "ui.table_borders.edge.header",
            Self::InnerH => "ui.table_borders.edge.inner_h",
            Self::InnerV => "ui.table_borders.edge.inner_v",
        })
    }

    pub fn is_on(self, borders: TableBorders) -> bool {
        match self {
            Self::Top => borders.top,
            Self::Bottom => borders.bottom,
            Self::Left => borders.left,
            Self::Right => borders.right,
            Self::Header => borders.header,
            Self::InnerH => borders.inner_h,
            Self::InnerV => borders.inner_v,
        }
    }

    pub fn toggle(self, borders: &mut TableBorders) {
        match self {
            Self::Top => borders.top = !borders.top,
            Self::Bottom => borders.bottom = !borders.bottom,
            Self::Left => borders.left = !borders.left,
            Self::Right => borders.right = !borders.right,
            Self::Header => borders.header = !borders.header,
            Self::InnerH => borders.inner_h = !borders.inner_h,
            Self::InnerV => borders.inner_v = !borders.inner_v,
        }
    }
}

fn preset_label(preset: TableBorderPreset) -> &'static str {
    mochi_i18n::text(match preset {
        TableBorderPreset::All => "ui.table_borders.preset.all",
        TableBorderPreset::ThreeLine => "ui.table_borders.preset.three_line",
        TableBorderPreset::Horizontal => "ui.table_borders.preset.horizontal",
        TableBorderPreset::Vertical => "ui.table_borders.preset.vertical",
        TableBorderPreset::Outer => "ui.table_borders.preset.outer",
        TableBorderPreset::HeaderOnly => "ui.table_borders.preset.header_only",
        TableBorderPreset::None => "ui.table_borders.preset.none",
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Preset(TableBorderPreset),
    Edge(EdgeKind),
    Reset,
    Cancel,
    Apply,
    Inside,
    Outside,
}

#[derive(Clone, Debug)]
pub struct TableBordersPopup {
    pub path: PathBuf,
    pub table_start: usize,
    pub borders: TableBorders,
    pub hover: Option<Hit>,
}

impl TableBordersPopup {
    pub fn open(path: PathBuf, table_start: usize, borders: TableBorders) -> Self {
        Self {
            path,
            table_start,
            borders,
            hover: None,
        }
    }

    pub fn card_rect(&self, viewport: Rect) -> Rect {
        let width = 416.0_f32.min((viewport.width() - 24.0).max(280.0));
        let height = 424.0_f32.min((viewport.height() - 24.0).max(320.0));
        let left = (viewport.left + (viewport.width() - width) * 0.5).round();
        let top = (viewport.top + (viewport.height() - height) * 0.5).round();
        Rect::from_size(left, top, width, height)
    }

    pub fn close_rect(&self, viewport: Rect) -> Rect {
        let card = self.card_rect(viewport);
        Rect::from_size(card.right - 38.0, card.top + 12.0, 26.0, 26.0)
    }

    fn preview_box_rect(&self, viewport: Rect) -> Rect {
        let card = self.card_rect(viewport);
        Rect::from_size(card.left + 20.0, card.top + 52.0, card.width() - 40.0, 96.0)
    }

    pub fn preset_rects(&self, viewport: Rect) -> Vec<(TableBorderPreset, Rect)> {
        let card = self.card_rect(viewport);
        let inner_w = card.width() - 40.0;
        let top = card.top + 178.0;
        let gap = 8.0;
        let btn_h = 28.0;
        let mut out = Vec::with_capacity(7);

        let row1 = &TableBorderPreset::ALL[..4];
        let w1 = (inner_w - gap * 3.0) / 4.0;
        for (i, &preset) in row1.iter().enumerate() {
            out.push((
                preset,
                Rect::from_size(card.left + 20.0 + i as f32 * (w1 + gap), top, w1, btn_h),
            ));
        }

        let row2 = &TableBorderPreset::ALL[4..];
        let w2 = (inner_w - gap * 2.0) / 3.0;
        for (i, &preset) in row2.iter().enumerate() {
            out.push((
                preset,
                Rect::from_size(
                    card.left + 20.0 + i as f32 * (w2 + gap),
                    top + btn_h + gap,
                    w2,
                    btn_h,
                ),
            ));
        }
        out
    }

    pub fn edge_rects(&self, viewport: Rect) -> Vec<(EdgeKind, Rect)> {
        let card = self.card_rect(viewport);
        let inner_w = card.width() - 40.0;
        let top = card.top + 276.0;
        let gap = 8.0;
        let btn_h = 30.0;
        let mut out = Vec::with_capacity(7);

        let row1 = &EdgeKind::ALL[..4];
        let w1 = (inner_w - gap * 3.0) / 4.0;
        for (i, &edge) in row1.iter().enumerate() {
            out.push((
                edge,
                Rect::from_size(card.left + 20.0 + i as f32 * (w1 + gap), top, w1, btn_h),
            ));
        }

        let row2 = &EdgeKind::ALL[4..];
        let w2 = (inner_w - gap * 2.0) / 3.0;
        for (i, &edge) in row2.iter().enumerate() {
            out.push((
                edge,
                Rect::from_size(
                    card.left + 20.0 + i as f32 * (w2 + gap),
                    top + btn_h + gap,
                    w2,
                    btn_h,
                ),
            ));
        }
        out
    }

    pub fn footer_rects(&self, viewport: Rect) -> (Rect, Rect, Rect) {
        let card = self.card_rect(viewport);
        let y = card.bottom - 48.0;
        let h = 32.0;
        let reset = Rect::from_size(card.left + 20.0, y, 88.0, h);
        let apply = Rect::from_size(card.right - 20.0 - 80.0, y, 80.0, h);
        let cancel = Rect::from_size(apply.left - 8.0 - 76.0, y, 76.0, h);
        (reset, cancel, apply)
    }

    pub fn hit(&self, viewport: Rect, x: f32, y: f32) -> Hit {
        let card = self.card_rect(viewport);
        if !card.contains(x, y) {
            return Hit::Outside;
        }
        if self.close_rect(viewport).contains(x, y) {
            return Hit::Close;
        }
        for (preset, rect) in self.preset_rects(viewport) {
            if rect.contains(x, y) {
                return Hit::Preset(preset);
            }
        }
        for (edge, rect) in self.edge_rects(viewport) {
            if rect.contains(x, y) {
                return Hit::Edge(edge);
            }
        }
        let (reset, cancel, apply) = self.footer_rects(viewport);
        if reset.contains(x, y) {
            return Hit::Reset;
        }
        if cancel.contains(x, y) {
            return Hit::Cancel;
        }
        if apply.contains(x, y) {
            return Hit::Apply;
        }
        Hit::Inside
    }

    pub fn set_hover(&mut self, viewport: Rect, x: f32, y: f32) -> bool {
        let next = match self.hit(viewport, x, y) {
            Hit::Inside | Hit::Outside => None,
            other => Some(other),
        };
        let changed = self.hover != next;
        self.hover = next;
        changed
    }

    pub fn paint(&self, list: &mut DrawList, viewport: Rect, p: &Palette) {
        list.rect_alpha(viewport, 0x000000, 0.28);
        let card = self.card_rect(viewport);
        list.rounded_rect(card, 12.0, p.surface);
        list.rounded_border(card, 12.0, p.border);

        // 标题栏
        list.icon_centered(
            Rect::from_size(card.left + 18.0, card.top + 14.0, 20.0, 22.0),
            Icon::LAYOUT_GRID,
            16.0,
            p.accent,
        );
        list.text_run(
            Rect::new(
                card.left + 44.0,
                card.top + 12.0,
                card.right - 46.0,
                card.top + 38.0,
            ),
            mochi_i18n::text("ui.table_borders.title").to_owned(),
            TextStyle::Title,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        let close = self.close_rect(viewport);
        if self.hover == Some(Hit::Close) {
            list.rounded_rect(close, 6.0, p.surface_muted);
        }
        list.icon_centered(close, Icon::X, 14.0, p.muted);

        // 实时 3x3 表格框线预览区
        let preview_box = self.preview_box_rect(viewport);
        list.rounded_rect(preview_box, 8.0, p.background);
        list.rounded_border(preview_box, 8.0, p.border);
        self.paint_mini_table_preview(list, preview_box, p);

        // 常用预设
        list.text(
            Rect::new(
                card.left + 20.0,
                card.top + 156.0,
                card.right - 20.0,
                card.top + 174.0,
            ),
            mochi_i18n::text("ui.table_borders.presets").to_owned(),
            TextStyle::Caption,
            p.muted,
        );
        let active_preset = self.borders.matching_preset();
        for (preset, rect) in self.preset_rects(viewport) {
            let active = active_preset == Some(preset);
            let hovered = self.hover == Some(Hit::Preset(preset));
            let bg = if active {
                theme::mix(p.accent, p.surface, 0.16)
            } else if hovered {
                p.surface_muted
            } else {
                p.background
            };
            let border = if active { p.accent } else { p.border };
            let fg = if active { p.accent } else { p.foreground };
            list.rounded_rect(rect, 6.0, bg);
            list.rounded_border(rect, 6.0, border);
            list.text_run(
                rect,
                preset_label(preset).to_owned(),
                TextStyle::Caption,
                fg,
                Align::Center,
                if active {
                    Emphasis::Bold
                } else {
                    Emphasis::None
                },
            );
        }

        // 独立框线开关
        list.text(
            Rect::new(
                card.left + 20.0,
                card.top + 254.0,
                card.right - 20.0,
                card.top + 272.0,
            ),
            mochi_i18n::text("ui.table_borders.custom").to_owned(),
            TextStyle::Caption,
            p.muted,
        );
        for (edge, rect) in self.edge_rects(viewport) {
            let checked = edge.is_on(self.borders);
            let hovered = self.hover == Some(Hit::Edge(edge));
            let bg = if checked {
                theme::mix(p.accent, p.surface, 0.10)
            } else if hovered {
                p.surface_muted
            } else {
                p.background
            };
            let border = if checked {
                theme::mix(p.accent, p.border, 0.65)
            } else {
                p.border
            };
            list.rounded_rect(rect, 6.0, bg);
            list.rounded_border(rect, 6.0, border);
            let cb = Rect::from_size(
                rect.left + 8.0,
                rect.top + (rect.height() - 14.0) * 0.5,
                14.0,
                14.0,
            );
            list.checkbox(cb, checked, p);
            list.text_run(
                Rect::new(cb.right + 6.0, rect.top, rect.right - 4.0, rect.bottom),
                edge.label().to_owned(),
                TextStyle::Caption,
                p.foreground,
                Align::Leading,
                Emphasis::None,
            );
        }

        // 底部操作栏
        list.hline(
            card.left + 16.0,
            card.right - 16.0,
            card.bottom - 58.0,
            p.border,
        );
        let (reset, cancel, apply) = self.footer_rects(viewport);
        if self.hover == Some(Hit::Reset) {
            list.rounded_rect(reset, 6.0, p.surface_muted);
        }
        list.text_run(
            reset,
            mochi_i18n::text("ui.table_borders.reset").to_owned(),
            TextStyle::Label,
            p.muted,
            Align::Center,
            Emphasis::None,
        );

        list.rounded_rect(
            cancel,
            6.0,
            if self.hover == Some(Hit::Cancel) {
                p.surface_muted
            } else {
                p.background
            },
        );
        list.rounded_border(cancel, 6.0, p.border);
        list.text_run(
            cancel,
            mochi_i18n::text("ui.table_borders.cancel").to_owned(),
            TextStyle::Label,
            p.foreground,
            Align::Center,
            Emphasis::None,
        );

        let apply_bg = if self.hover == Some(Hit::Apply) {
            theme::mix(p.accent, 0x000000, 0.12)
        } else {
            p.accent
        };
        list.rounded_rect(apply, 6.0, apply_bg);
        list.text_run(
            apply,
            mochi_i18n::text("ui.table_borders.apply").to_owned(),
            TextStyle::Label,
            0xFFFFFF,
            Align::Center,
            Emphasis::Bold,
        );
    }

    fn paint_mini_table_preview(&self, list: &mut DrawList, container: Rect, p: &Palette) {
        let tw = (container.width() - 48.0).min(240.0);
        let th = 66.0;
        let left = container.left + (container.width() - tw) * 0.5;
        let top = container.top + (container.height() - th) * 0.5;
        let row_h = th / 3.0;
        let col_w = tw / 3.0;

        // 表头淡底色
        list.rect(Rect::from_size(left, top, tw, row_h), p.surface_muted);

        // 单元格内容示意短条
        for r in 0..3 {
            for c in 0..3 {
                let cx = left + c as f32 * col_w;
                let cy = top + r as f32 * row_h;
                let bar_w = if r == 0 { col_w * 0.52 } else { col_w * 0.42 };
                let bar_h = if r == 0 { 4.0 } else { 3.0 };
                let color = if r == 0 {
                    theme::mix(p.foreground, p.surface, 0.55)
                } else {
                    theme::mix(p.muted, p.surface, 0.45)
                };
                list.rounded_rect(
                    Rect::from_size(cx + 10.0, cy + (row_h - bar_h) * 0.5, bar_w, bar_h),
                    1.5,
                    color,
                );
            }
        }

        let b = self.borders;
        let line_w = 1.6;
        let line_color = p.accent;
        let right = left + tw;
        let bottom = top + th;

        if b.top {
            list.rect(Rect::new(left, top, right, top + line_w), line_color);
        }
        if b.bottom {
            list.rect(Rect::new(left, bottom - line_w, right, bottom), line_color);
        }
        if b.left {
            list.rect(Rect::new(left, top, left + line_w, bottom), line_color);
        }
        if b.right {
            list.rect(Rect::new(right - line_w, top, right, bottom), line_color);
        }
        if b.header {
            let y = top + row_h;
            list.rect(
                Rect::new(left, y - line_w * 0.5, right, y + line_w * 0.5),
                line_color,
            );
        }
        if b.inner_h {
            let y = top + row_h * 2.0;
            list.rect(
                Rect::new(left, y - line_w * 0.5, right, y + line_w * 0.5),
                line_color,
            );
        }
        if b.inner_v {
            for c in 1..3 {
                let x = left + c as f32 * col_w;
                list.rect(
                    Rect::new(x - line_w * 0.5, top, x + line_w * 0.5, bottom),
                    line_color,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_and_edge_hit_targets_toggle_and_match_presets() {
        let viewport = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let mut popup = TableBordersPopup::open(PathBuf::from("a.mc"), 0, TableBorders::all());

        for (preset, rect) in popup.preset_rects(viewport) {
            let cx = (rect.left + rect.right) * 0.5;
            let cy = (rect.top + rect.bottom) * 0.5;
            assert_eq!(popup.hit(viewport, cx, cy), Hit::Preset(preset));
        }

        // 切到三线表后单独开启左边框，应进入自定义态
        popup.borders = TableBorderPreset::ThreeLine.borders();
        assert_eq!(
            popup.borders.matching_preset(),
            Some(TableBorderPreset::ThreeLine)
        );
        let left_rect = popup
            .edge_rects(viewport)
            .into_iter()
            .find(|(e, _)| *e == EdgeKind::Left)
            .unwrap()
            .1;
        assert_eq!(
            popup.hit(
                viewport,
                (left_rect.left + left_rect.right) * 0.5,
                (left_rect.top + left_rect.bottom) * 0.5
            ),
            Hit::Edge(EdgeKind::Left)
        );
        EdgeKind::Left.toggle(&mut popup.borders);
        assert!(popup.borders.left);
        assert_eq!(popup.borders.matching_preset(), None);

        let (reset, cancel, apply) = popup.footer_rects(viewport);
        assert_eq!(
            popup.hit(viewport, reset.left + 8.0, reset.top + 8.0),
            Hit::Reset
        );
        assert_eq!(
            popup.hit(viewport, cancel.left + 8.0, cancel.top + 8.0),
            Hit::Cancel
        );
        assert_eq!(
            popup.hit(viewport, apply.left + 8.0, apply.top + 8.0),
            Hit::Apply
        );
        assert_eq!(popup.hit(viewport, 2.0, 2.0), Hit::Outside);
    }
}
