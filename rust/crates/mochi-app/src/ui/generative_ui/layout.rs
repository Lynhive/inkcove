//! 声明式交互组件的自适应几何排版与命中测试。
//!
//! 全屏 AI 页面和右侧伴随栏共用卡片的高度计算与绘制几何。

use crate::ui::{
    draw::TextStyle,
    layout::Rect,
    text::{self, Run},
};

use super::schema::{ChartKind, ChartSpec, ControlKind, ControlSpec, Variant, WidgetSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Reset,
    Legend(usize),
    Preset(usize),
    Slider(usize),
    Toggle(usize),
    SegmentOption(usize, usize),
    Plot,
}

impl Hit {
    pub fn uses_hand_cursor(self) -> bool {
        !matches!(self, Self::Plot)
    }
}

#[derive(Debug, Clone)]
pub struct ChartGeometry {
    pub y_title_rect: Option<Rect>,
    pub y_gutter_left: f32,
    pub plot: Rect,
    pub x_ticks_top: f32,
    pub x_title_rect: Option<Rect>,
    pub legend_items: Vec<(usize, Rect)>,
}

#[derive(Debug, Clone)]
pub enum ControlGeometry {
    Slider {
        index: usize,
        label_rect: Rect,
        track_hit: Rect,
        track_bar: Rect,
        readout_rect: Rect,
    },
    Toggle {
        index: usize,
        row_rect: Rect,
        switch_rect: Rect,
        label_rect: Rect,
    },
    Segment {
        index: usize,
        label_rect: Rect,
        track_rect: Rect,
        options: Vec<(usize, Rect)>,
    },
}

#[derive(Debug, Clone)]
pub struct WidgetLayout {
    pub card: Rect,
    pub title_rect: Option<Rect>,
    pub subtitle_rect: Option<Rect>,
    pub reset_rect: Option<Rect>,
    pub metric_cells: Vec<Rect>,
    pub metric_dividers: Vec<(f32, f32, f32)>,
    pub chart: Option<ChartGeometry>,
    pub controls_header_rect: Option<Rect>,
    pub preset_chips: Vec<(usize, Rect)>,
    pub controls: Vec<ControlGeometry>,
    pub footnote_rect: Option<Rect>,
    pub total_height: f32,
    pub hits: Vec<(Rect, Hit)>,
}

pub fn compute_layout(spec: &WidgetSpec, area: Rect, modified: bool) -> WidgetLayout {
    let is_card = spec.variant == Variant::Card;
    let pad_x = if is_card { 22.0 } else { 4.0 };
    let pad_top = if is_card { 18.0 } else { 8.0 };
    let pad_bottom = if is_card { 18.0 } else { 8.0 };

    let left = area.left + pad_x;
    let right = (area.right - pad_x).max(left + 120.0);
    let inner_w = (right - left).max(120.0);
    let mut y = area.top + pad_top;
    let mut hits = Vec::new();

    let reset_rect = if modified && (!spec.controls.is_empty() || spec.chart.is_some()) {
        let label = mochi_i18n::text("surfaces.gen_ui.reset");
        let w = text::measure(label, TextStyle::Caption) + 28.0;
        let r = Rect::new((right - w).max(left), y, right, y + 24.0);
        hits.push((r, Hit::Reset));
        Some(r)
    } else {
        None
    };

    let title_right = reset_rect.map_or(right, |r| (r.left - 10.0).max(left + 60.0));
    let title_rect = if !spec.title.is_empty() {
        let title_w = (title_right - left).max(60.0);
        let rows = text::wrap_runs(&[Run::plain(&spec.title)], TextStyle::Heading4, title_w);
        let h = (rows.len().max(1) as f32 * 24.0).max(24.0);
        let r = Rect::new(left, y, title_right, y + h);
        y += h;
        Some(r)
    } else {
        if reset_rect.is_some() {
            y += 24.0;
        }
        None
    };

    let subtitle_rect = if !spec.subtitle.is_empty() {
        y += 4.0;
        let rows = text::wrap_runs(&[Run::plain(&spec.subtitle)], TextStyle::Caption, inner_w);
        let h = (rows.len().max(1) as f32 * 18.0).max(18.0);
        let r = Rect::new(left, y, right, y + h);
        y += h;
        Some(r)
    } else {
        None
    };

    if title_rect.is_some() || subtitle_rect.is_some() {
        y += 14.0;
    }

    // 1. KPI 指标条（自适应 1..4 列 + 竖向细分割线）
    let mut metric_cells = Vec::new();
    let mut metric_dividers = Vec::new();
    if !spec.metrics.is_empty() {
        let n = spec.metrics.len();
        let cols = if inner_w >= 520.0 {
            n.min(4)
        } else if inner_w >= 350.0 {
            n.min(if n == 3 { 3 } else { 2 })
        } else {
            1
        }
        .max(1);
        let rows = n.div_ceil(cols);
        let cell_h = 58.0;
        for row in 0..rows {
            let row_start = row * cols;
            let row_count = (n - row_start).min(cols);
            let col_w = inner_w / row_count as f32;
            let row_top = y + row as f32 * (cell_h + 8.0);
            for c in 0..row_count {
                let cl = left + c as f32 * col_w;
                let cr = cl + col_w;
                metric_cells.push(Rect::new(cl, row_top, cr, row_top + cell_h));
                if c > 0 {
                    metric_dividers.push((cl, row_top + 10.0, row_top + cell_h - 10.0));
                }
            }
        }
        y += rows as f32 * cell_h + rows.saturating_sub(1) as f32 * 8.0 + 16.0;
    }

    // 2. 图表主绘图区与可点击图例
    let chart = spec
        .chart
        .as_ref()
        .map(|c| layout_chart(c, left, right, &mut y, &mut hits));

    // 3. 参数调节区（情景预设胶囊 + 1/2 列自适应滑块/开关/分段选择）
    let has_controls_section = !spec.controls.is_empty() || !spec.presets.is_empty();
    let controls_header_rect = if has_controls_section {
        y += 10.0;
        let heading = if !spec.controls_title.is_empty() {
            Some(spec.controls_title.as_str())
        } else if !spec.controls.is_empty() {
            Some(mochi_i18n::text("surfaces.gen_ui.controls_title"))
        } else {
            None
        };
        if let Some(_text) = heading {
            let r = Rect::new(left, y, right, y + 24.0);
            y += 30.0;
            Some(r)
        } else {
            None
        }
    } else {
        None
    };

    let mut preset_chips = Vec::new();
    if !spec.presets.is_empty() {
        let mut cx = left;
        let chip_h = 26.0;
        for (idx, preset) in spec.presets.iter().enumerate() {
            let w = (text::measure(&preset.label, TextStyle::Caption) + 22.0).min(inner_w);
            if cx > left && cx + w > right {
                cx = left;
                y += chip_h + 6.0;
            }
            let r = Rect::new(cx, y, cx + w, y + chip_h);
            preset_chips.push((idx, r));
            hits.push((r, Hit::Preset(idx)));
            cx += w + 8.0;
        }
        y += chip_h + 12.0;
    }

    let controls = layout_controls(&spec.controls, left, right, &mut y, &mut hits);

    // 4. 底部说明文字
    let footnote_rect = if !spec.footnote.is_empty() {
        y += 10.0;
        let rows = text::wrap_runs(&[Run::plain(&spec.footnote)], TextStyle::Caption, inner_w);
        let h = (rows.len().max(1) as f32 * 18.0).max(18.0);
        let r = Rect::new(left, y, right, y + h);
        y += h;
        Some(r)
    } else {
        None
    };

    y += pad_bottom;
    let total_height = (y - area.top).max(120.0);
    let card = Rect::new(area.left, area.top, area.right, area.top + total_height);

    WidgetLayout {
        card,
        title_rect,
        subtitle_rect,
        reset_rect,
        metric_cells,
        metric_dividers,
        chart,
        controls_header_rect,
        preset_chips,
        controls,
        footnote_rect,
        total_height,
        hits,
    }
}

fn layout_chart(
    c: &ChartSpec,
    left: f32,
    right: f32,
    y: &mut f32,
    hits: &mut Vec<(Rect, Hit)>,
) -> ChartGeometry {
    let inner_w = (right - left).max(120.0);
    let is_radial = matches!(c.kind, ChartKind::Pie | ChartKind::Donut);
    let y_title_rect = if !c.y_label.is_empty() && !is_radial {
        let r = Rect::new(left, *y, right, *y + 20.0);
        *y += 24.0;
        Some(r)
    } else {
        None
    };

    let gutter_w = match c.kind {
        ChartKind::Pie | ChartKind::Donut => 0.0,
        ChartKind::HorizontalBar => (inner_w * 0.24).clamp(64.0, 112.0),
        _ => {
            let sample = format!("{}999K{}", c.format.prefix, c.format.suffix);
            (text::measure(&sample, TextStyle::Caption) + 14.0).clamp(48.0, 76.0)
        }
    };
    let plot_left = left + gutter_w;
    let plot_right = (right - 6.0).max(plot_left + 60.0);
    let plot = Rect::new(plot_left, *y, plot_right, *y + c.plot_height);
    hits.push((plot, Hit::Plot));
    *y = plot.bottom;

    let x_ticks_top = *y + 5.0;
    if !is_radial {
        *y += 24.0;
    } else {
        *y += 8.0;
    }

    let x_title_rect = if !c.x_label.is_empty() && !is_radial {
        let r = Rect::new(plot.left, *y, plot.right, *y + 20.0);
        *y += 22.0;
        Some(r)
    } else {
        None
    };

    let show_legend = c.show_legend.unwrap_or(is_radial || c.series.len() > 1);
    let mut legend_items = Vec::new();
    if show_legend {
        *y += 6.0;
        let labels: Vec<String> = if is_radial {
            match &c.x_axis {
                super::schema::XAxisSource::Labels(ls) => ls.clone(),
                _ => Vec::new(),
            }
        } else {
            c.series.iter().map(|s| s.name.clone()).collect()
        };
        if !labels.is_empty() {
            let item_h = 22.0;
            let gap_x = 16.0;
            let mut rows: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
            let mut row_w = 0.0_f32;
            for (idx, name) in labels.iter().enumerate() {
                let w = (18.0 + text::measure(name, TextStyle::Caption) + 8.0).min(inner_w);
                if !rows.last().unwrap().is_empty() && row_w + gap_x + w > inner_w {
                    rows.push(Vec::new());
                    row_w = 0.0;
                }
                if !rows.last().unwrap().is_empty() {
                    row_w += gap_x;
                }
                rows.last_mut().unwrap().push((idx, w));
                row_w += w;
            }
            for row in rows {
                let total_row_w: f32 = row.iter().map(|(_, w)| *w).sum::<f32>()
                    + gap_x * row.len().saturating_sub(1) as f32;
                let mut cx = left + ((inner_w - total_row_w) * 0.5).max(0.0);
                for (idx, w) in row {
                    let r = Rect::new(cx, *y, cx + w, *y + item_h);
                    legend_items.push((idx, r));
                    hits.push((r, Hit::Legend(idx)));
                    cx += w + gap_x;
                }
                *y += item_h + 4.0;
            }
        }
    }

    ChartGeometry {
        y_title_rect,
        y_gutter_left: left,
        plot,
        x_ticks_top,
        x_title_rect,
        legend_items,
    }
}

fn layout_controls(
    specs: &[ControlSpec],
    left: f32,
    right: f32,
    y: &mut f32,
    hits: &mut Vec<(Rect, Hit)>,
) -> Vec<ControlGeometry> {
    if specs.is_empty() {
        return Vec::new();
    }
    let inner_w = (right - left).max(120.0);
    let cols = if inner_w >= 460.0 && specs.len() >= 2 {
        2
    } else {
        1
    };
    let col_gap = 24.0;
    let col_w = if cols == 2 {
        (inner_w - col_gap) * 0.5
    } else {
        inner_w
    };
    let cell_h = 54.0;
    let row_gap = 12.0;
    let mut out = Vec::with_capacity(specs.len());

    let mut col = 0_usize;
    for (idx, ctrl) in specs.iter().enumerate() {
        let is_wide_segment =
            matches!(&ctrl.kind, ControlKind::Segment { options, .. } if options.len() >= 3);
        if is_wide_segment && cols == 2 && col == 1 {
            *y += cell_h + row_gap;
            col = 0;
        }
        let span_full = is_wide_segment && cols == 2;
        let cl = left
            + if span_full || col == 0 {
                0.0
            } else {
                col_w + col_gap
            };
        let cw = if span_full { inner_w } else { col_w };
        let cr = cl + cw;
        let top = *y;

        match &ctrl.kind {
            ControlKind::Slider { .. } => {
                let label_rect = Rect::new(cl, top, cr, top + 18.0);
                let row_top = top + 22.0;
                let readout_w = (cw * 0.28).clamp(68.0, 92.0);
                let readout_rect = Rect::new(cr - readout_w, row_top, cr, row_top + 28.0);
                let track_right = (readout_rect.left - 14.0).max(cl + 40.0);
                let track_cy = row_top + 14.0;
                let track_bar =
                    Rect::new(cl + 6.0, track_cy - 2.0, track_right - 6.0, track_cy + 2.0);
                let track_hit = Rect::new(cl, row_top - 2.0, track_right + 4.0, row_top + 30.0);
                hits.push((track_hit, Hit::Slider(idx)));
                out.push(ControlGeometry::Slider {
                    index: idx,
                    label_rect,
                    track_hit,
                    track_bar,
                    readout_rect,
                });
            }
            ControlKind::Toggle { .. } => {
                let row_rect = Rect::new(cl, top + 12.0, cr, top + 44.0);
                let switch_rect = Rect::new(cr - 40.0, top + 18.0, cr - 4.0, top + 38.0);
                let label_rect = Rect::new(cl, top + 14.0, switch_rect.left - 10.0, top + 42.0);
                hits.push((row_rect, Hit::Toggle(idx)));
                out.push(ControlGeometry::Toggle {
                    index: idx,
                    row_rect,
                    switch_rect,
                    label_rect,
                });
            }
            ControlKind::Segment { options, .. } => {
                let label_rect = Rect::new(cl, top, cr, top + 18.0);
                let track_rect = Rect::new(cl, top + 22.0, cr, top + 50.0);
                let n = options.len().max(1);
                let item_w = (track_rect.width() - 6.0) / n as f32;
                let mut opt_rects = Vec::with_capacity(n);
                for oi in 0..n {
                    let ol = track_rect.left + 3.0 + oi as f32 * item_w;
                    let r = Rect::new(
                        ol,
                        track_rect.top + 3.0,
                        ol + item_w,
                        track_rect.bottom - 3.0,
                    );
                    hits.push((r, Hit::SegmentOption(idx, oi)));
                    opt_rects.push((oi, r));
                }
                out.push(ControlGeometry::Segment {
                    index: idx,
                    label_rect,
                    track_rect,
                    options: opt_rects,
                });
            }
        }

        if span_full || cols == 1 || col == 1 {
            *y += cell_h + row_gap;
            col = 0;
        } else {
            col = 1;
        }
    }
    if col == 1 {
        *y += cell_h;
    } else {
        *y = (*y - row_gap).max(0.0);
    }
    out
}
