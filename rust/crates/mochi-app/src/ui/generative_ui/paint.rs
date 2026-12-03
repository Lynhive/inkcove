//! 声明式交互图表与参数推演卡片的矢量渲染（Direct2D `Scene` + `ui::surfaces`）。

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    interactive::{Cap, Join, LinearGradient, Op, Paint, Scene},
    layout::Rect,
    settings_values, surfaces,
    text::{self, Emphasis, Run},
    theme::{self, Palette},
};

use super::{
    expr::nice_ticks,
    layout::{ChartGeometry, ControlGeometry, Hit, WidgetLayout},
    schema::{
        ChartKind, ChartSpec, ControlKind, MetricSpec, MetricTone, MetricValue, SeriesSource,
        Variant, WidgetSpec, XAxisSource,
    },
};

const SERIES_DARK: [u32; 6] = [0x7dd3fc, 0xfacc15, 0xf48fb1, 0x34d399, 0xa78bfa, 0x22d3ee];
const SERIES_LIGHT: [u32; 6] = [0x2563eb, 0xd97706, 0xec4899, 0x059669, 0x7c3aed, 0x0891b2];

pub struct EvaluatedChart {
    pub x_labels: Vec<String>,
    pub series_values: Vec<Vec<f64>>,
}

pub fn series_color(explicit: Option<u32>, index: usize, dark: bool) -> u32 {
    explicit.unwrap_or_else(|| {
        if dark {
            SERIES_DARK[index % SERIES_DARK.len()]
        } else {
            SERIES_LIGHT[index % SERIES_LIGHT.len()]
        }
    })
}

pub fn evaluate_metric(m: &MetricSpec, vars: &HashMap<String, f64>) -> String {
    match &m.value {
        MetricValue::Static(s) => s.clone(),
        MetricValue::Number(n) => m.format.format(*n),
        MetricValue::Formula(expr) => m.format.format(expr.eval(vars)),
    }
}

pub fn evaluate_chart(c: &ChartSpec, vars: &HashMap<String, f64>) -> EvaluatedChart {
    let (x_labels, x_nums) = match &c.x_axis {
        XAxisSource::Labels(labels) => {
            let nums: Vec<f64> = labels
                .iter()
                .enumerate()
                .map(|(i, s)| s.trim().parse::<f64>().unwrap_or(i as f64))
                .collect();
            (labels.clone(), nums)
        }
        XAxisSource::Range {
            from,
            to,
            step,
            points,
            format,
        } => {
            let lo = from.eval(vars);
            let mut hi = to.eval(vars);
            if !hi.is_finite() || hi <= lo {
                hi = lo + 1.0;
            }
            let mut labels = Vec::new();
            let mut nums = Vec::new();
            if let Some(count) = points {
                let n = (*count).clamp(2, 120);
                for i in 0..n {
                    let v = lo + (hi - lo) * (i as f64 / (n - 1) as f64);
                    labels.push(format.format(v));
                    nums.push(v);
                }
            } else {
                let raw_step = step.unwrap_or(1.0).max(1e-6);
                let est = ((hi - lo) / raw_step).ceil() as usize;
                let actual_step = if est > 120 {
                    (hi - lo) / 100.0
                } else {
                    raw_step
                };
                let mut cur = lo;
                while cur < hi - actual_step * 1e-4 && nums.len() < 121 {
                    labels.push(format.format(cur));
                    nums.push(cur);
                    cur += actual_step;
                }
                labels.push(format.format(hi));
                nums.push(hi);
            }
            (labels, nums)
        }
    };

    let count = x_labels.len().max(1);
    let mut series_values = Vec::with_capacity(c.series.len());
    let mut local_vars = vars.clone();
    for s in &c.series {
        let vals = match &s.source {
            SeriesSource::Static(v) => {
                let mut out = v.clone();
                out.resize(count, *v.last().unwrap_or(&0.0));
                out
            }
            SeriesSource::Formulas(exprs) => exprs
                .iter()
                .take(count)
                .map(|e| e.eval(vars))
                .collect::<Vec<_>>(),
            SeriesSource::Formula(expr) => x_nums
                .iter()
                .enumerate()
                .map(|(idx, &xv)| {
                    local_vars.insert("x".into(), xv);
                    local_vars.insert("t".into(), xv);
                    local_vars.insert("n".into(), xv);
                    local_vars.insert("i".into(), idx as f64);
                    expr.eval(&local_vars)
                })
                .collect(),
        };
        series_values.push(vals);
    }

    EvaluatedChart {
        x_labels,
        series_values,
    }
}

pub fn snap_hover_index(
    chart: &ChartSpec,
    geom: &ChartGeometry,
    eval: &EvaluatedChart,
    hidden: &HashSet<usize>,
    px: f32,
    py: f32,
) -> Option<usize> {
    if !geom.plot.contains(px, py) {
        return None;
    }
    let n = eval.x_labels.len();
    if n == 0 {
        return None;
    }
    match chart.kind {
        ChartKind::Pie | ChartKind::Donut => {
            let vals = eval.series_values.first()?;
            let total: f64 = vals
                .iter()
                .enumerate()
                .filter(|(i, v)| !hidden.contains(i) && **v > 0.0)
                .map(|(_, v)| *v)
                .sum();
            if total <= 0.0 {
                return None;
            }
            let cx = (geom.plot.left + geom.plot.right) * 0.5;
            let cy = (geom.plot.top + geom.plot.bottom) * 0.5;
            let r_out = geom.plot.width().min(geom.plot.height()) * 0.44;
            let r_in = if chart.kind == ChartKind::Donut {
                r_out * 0.58
            } else {
                0.0
            };
            let dx = px - cx;
            let dy = py - cy;
            let dist = dx.hypot(dy);
            if dist < r_in || dist > r_out + 8.0 {
                return None;
            }
            let mut angle = dy.atan2(dx) + FRAC_PI_2;
            if angle < 0.0 {
                angle += TAU;
            }
            let mut acc = 0.0_f32;
            for (i, &v) in vals.iter().enumerate() {
                if hidden.contains(&i) || v <= 0.0 {
                    continue;
                }
                let sweep = (v / total) as f32 * TAU;
                if angle >= acc && angle <= acc + sweep + 1e-4 {
                    return Some(i);
                }
                acc += sweep;
            }
            None
        }
        ChartKind::HorizontalBar => {
            let rel = ((py - geom.plot.top) / geom.plot.height().max(1.0)).clamp(0.0, 0.9999);
            Some((rel * n as f32).floor() as usize)
        }
        ChartKind::Bar => {
            let rel = ((px - geom.plot.left) / geom.plot.width().max(1.0)).clamp(0.0, 0.9999);
            Some((rel * n as f32).floor() as usize)
        }
        ChartKind::Line | ChartKind::Area => {
            if n == 1 {
                return Some(0);
            }
            let rel = ((px - geom.plot.left) / geom.plot.width().max(1.0)).clamp(0.0, 1.0);
            Some((rel * (n - 1) as f32).round() as usize)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_widget(
    list: &mut DrawList,
    spec: &WidgetSpec,
    lay: &WidgetLayout,
    vars: &HashMap<String, f64>,
    hidden: &HashSet<usize>,
    hover_hit: Option<Hit>,
    pressed_slider: Option<usize>,
    hover_point: Option<usize>,
    base_palette: &Palette,
) {
    let mp = surfaces::material_palette(base_palette);
    let dark = theme::is_dark(&mp);
    let area = lay.card;

    // 1. 底板：Card 模式用防壁纸穿透磨砂卡片；Minimal 模式仅在开启壁纸时铺一层极轻柔雾底确保可读。
    if spec.variant == Variant::Card {
        surfaces::card_box(list, area, 12.0, false, false, &mp);
    } else if settings_values::boolean("background.enabled", false) {
        list.rounded_rect_alpha(
            area,
            10.0,
            if dark { mp.surface_elevated } else { 0xffffff },
            if dark { 0.62 } else { 0.76 },
        );
    }

    let mut scene = Scene::default();
    let ox = area.left;
    let oy = area.top;

    // KPI 竖向细分割线
    let divider_rgb = theme::mix(mp.foreground, mp.border, if dark { 0.08 } else { 0.04 });
    for &(sx, top, bottom) in &lay.metric_dividers {
        push_stroke(
            &mut scene,
            vec![(sx - ox, top - oy), (sx - ox, bottom - oy)],
            Paint {
                rgb: divider_rgb,
                alpha: if dark { 0.55 } else { 0.70 },
            },
            1.0,
            Vec::new(),
        );
    }

    // 预计算图表数据与延迟覆盖层（圆点、轴文字、悬浮提示）
    let eval_chart = spec.chart.as_ref().map(|c| evaluate_chart(c, vars));
    let mut overlay_dots: Vec<(f32, f32, f32, u32)> = Vec::new();
    let mut axis_labels: Vec<(Rect, String, Align, bool)> = Vec::new();
    let mut center_donut_labels: Option<(Rect, String, String)> = None;

    if let (Some(c), Some(cg), Some(ev)) = (&spec.chart, &lay.chart, &eval_chart) {
        build_chart_scene(
            &mut scene,
            ox,
            oy,
            c,
            cg,
            ev,
            spec.variant,
            hidden,
            hover_point,
            dark,
            &mp,
            &mut overlay_dots,
            &mut axis_labels,
            &mut center_donut_labels,
        );
        // 图例圆角小色块
        for &(idx, rect) in &cg.legend_items {
            let is_hidden = hidden.contains(&idx);
            let explicit = if matches!(c.kind, ChartKind::Pie | ChartKind::Donut) {
                None
            } else {
                c.series.get(idx).and_then(|s| s.color)
            };
            let rgb = series_color(explicit, idx, dark);
            let sy = (rect.top + rect.bottom) * 0.5 - 5.0;
            push_fill(
                &mut scene,
                rounded_rect_path(rect.left - ox, sy - oy, 10.0, 10.0, 3.0),
                Paint {
                    rgb,
                    alpha: if is_hidden { 0.28 } else { 1.0 },
                },
                None,
            );
        }
    }

    // Gemini 风格滑块轨道、胶囊滑块拇指与右侧圆角数值槽
    for ctrl_geom in &lay.controls {
        if let ControlGeometry::Slider {
            index,
            track_bar,
            readout_rect,
            ..
        } = ctrl_geom
        {
            let Some(ctrl) = spec.controls.get(*index) else {
                continue;
            };
            let ControlKind::Slider { min, max, .. } = &ctrl.kind else {
                continue;
            };
            let val = vars
                .get(&ctrl.id)
                .copied()
                .unwrap_or(*min)
                .clamp(*min, *max);
            let frac = ((val - *min) / (*max - *min).max(1e-9)).clamp(0.0, 1.0) as f32;
            let tx = track_bar.left + track_bar.width() * frac;
            let cy = (track_bar.top + track_bar.bottom) * 0.5;
            let active = hover_hit == Some(Hit::Slider(*index)) || pressed_slider == Some(*index);

            // 背景轨道（胶囊圆角）
            push_fill(
                &mut scene,
                rounded_rect_path(
                    track_bar.left - ox,
                    cy - 2.0 - oy,
                    track_bar.width(),
                    4.0,
                    2.0,
                ),
                Paint {
                    rgb: mp.foreground,
                    alpha: if dark { 0.18 } else { 0.14 },
                },
                None,
            );
            // 已激活左段轨道（高对比亮色或强调色）
            let active_w = (tx - track_bar.left).max(2.0);
            let active_rgb = if active {
                mp.accent
            } else if dark {
                0xf8fafc
            } else {
                mp.accent
            };
            push_fill(
                &mut scene,
                rounded_rect_path(track_bar.left - ox, cy - 2.0 - oy, active_w, 4.0, 2.0),
                Paint {
                    rgb: active_rgb,
                    alpha: 0.95,
                },
                None,
            );
            // 滑块使用竖向跑道形的空心滑柄。
            let (tw, th) = if active { (11.0, 21.0) } else { (10.0, 19.0) };
            push_fill(
                &mut scene,
                rounded_rect_path(tx - tw * 0.5 - ox, cy - th * 0.5 - oy, tw, th, tw * 0.5),
                Paint {
                    rgb: if dark { 0xffffff } else { mp.accent },
                    alpha: 1.0,
                },
                None,
            );
            let (iw, ih) = (tw - 4.4, th - 6.0);
            push_fill(
                &mut scene,
                rounded_rect_path(tx - iw * 0.5 - ox, cy - ih * 0.5 - oy, iw, ih, iw * 0.5),
                Paint {
                    rgb: if dark { 0x181b22 } else { 0xffffff },
                    alpha: 1.0,
                },
                None,
            );
            // 右侧数值读数凹槽（圆角 6px）
            push_fill(
                &mut scene,
                rounded_rect_path(
                    readout_rect.left - ox,
                    readout_rect.top - oy,
                    readout_rect.width(),
                    readout_rect.height(),
                    6.0,
                ),
                Paint {
                    rgb: if dark { 0x090c12 } else { mp.foreground },
                    alpha: if dark { 0.52 } else { 0.065 },
                },
                None,
            );
            push_stroke(
                &mut scene,
                rounded_rect_path(
                    readout_rect.left - ox,
                    readout_rect.top - oy,
                    readout_rect.width(),
                    readout_rect.height(),
                    6.0,
                ),
                Paint {
                    rgb: if active { mp.accent } else { mp.foreground },
                    alpha: if active {
                        0.75
                    } else if dark {
                        0.12
                    } else {
                        0.10
                    },
                },
                1.0,
                Vec::new(),
            );
        }
    }

    // 预设胶囊圆角底色
    for &(idx, rect) in &lay.preset_chips {
        let hovered = hover_hit == Some(Hit::Preset(idx));
        let preset_active = spec.presets.get(idx).is_some_and(|pr| {
            pr.values
                .iter()
                .all(|(k, v)| vars.get(k).is_some_and(|cur| (*cur - *v).abs() < 1e-6))
        });
        push_fill(
            &mut scene,
            rounded_rect_path(
                rect.left - ox,
                rect.top - oy,
                rect.width(),
                rect.height(),
                13.0,
            ),
            Paint {
                rgb: if preset_active || hovered {
                    mp.accent
                } else {
                    mp.foreground
                },
                alpha: if preset_active {
                    0.20
                } else if hovered {
                    0.12
                } else {
                    0.06
                },
            },
            None,
        );
        push_stroke(
            &mut scene,
            rounded_rect_path(
                rect.left - ox,
                rect.top - oy,
                rect.width(),
                rect.height(),
                13.0,
            ),
            Paint {
                rgb: if preset_active {
                    mp.accent
                } else {
                    mp.foreground
                },
                alpha: if preset_active { 0.65 } else { 0.14 },
            },
            1.0,
            Vec::new(),
        );
    }

    // 提交整张组件的矢量画布指令
    list.canvas(
        area,
        (area.width().max(1.0), area.height().max(1.0)),
        Arc::new(scene),
        None,
        mp.background,
    );

    // 2. 用两层同心圆绘制数据点光晕。
    let halo_bg = if dark {
        theme::mix(mp.surface_elevated, 0x0f131a, 0.5)
    } else {
        0xffffff
    };
    for (cx, cy, r, color) in overlay_dots {
        list.circle(cx, cy, r + 1.8, halo_bg);
        list.circle(cx, cy, r, color);
    }

    // 3. 标题、副标题与右上角重置按钮
    if let Some(r) = lay.title_rect {
        paint_wrapped_text(
            list,
            r,
            &spec.title,
            TextStyle::Heading4,
            mp.foreground,
            true,
        );
    }
    if let Some(r) = lay.subtitle_rect {
        paint_wrapped_text(list, r, &spec.subtitle, TextStyle::Caption, mp.muted, false);
    }
    if let Some(r) = lay.reset_rect {
        let hovered = hover_hit == Some(Hit::Reset);
        list.rounded_rect_alpha(
            r,
            6.0,
            if hovered { mp.accent } else { mp.foreground },
            if hovered { 0.16 } else { 0.07 },
        );
        list.rounded_border(
            r,
            6.0,
            if hovered {
                mp.accent
            } else {
                surfaces::control_border_color(&mp, false)
            },
        );
        let icon_box = Rect::new(r.left + 6.0, r.top, r.left + 20.0, r.bottom);
        list.icon_centered(
            icon_box,
            Icon::ROTATE_CCW,
            11.0,
            if hovered { mp.accent_text() } else { mp.muted },
        );
        list.text(
            Rect::new(r.left + 21.0, r.top, r.right - 6.0, r.bottom),
            mochi_i18n::text("surfaces.gen_ui.reset"),
            TextStyle::Caption,
            if hovered {
                mp.accent_text()
            } else {
                mp.foreground
            },
        );
    }

    // 4. KPI 大号数值与标签
    for (idx, cell) in lay.metric_cells.iter().enumerate() {
        let Some(m) = spec.metrics.get(idx) else {
            continue;
        };
        let val_str = evaluate_metric(m, vars);
        let val_color = match m.tone {
            MetricTone::Positive => {
                if dark {
                    0x22c55e
                } else {
                    0x16a34a
                }
            }
            MetricTone::Warning => {
                if dark {
                    0xfacc15
                } else {
                    0xd97706
                }
            }
            MetricTone::Danger => {
                if dark {
                    0xf87171
                } else {
                    0xdc2626
                }
            }
            MetricTone::Accent => mp.accent_text(),
            MetricTone::Default => mp.foreground,
        };
        let pad = 8.0;
        let avail_w = (cell.width() - pad * 2.0).max(20.0);
        let metric_style = if text::measure(&val_str, TextStyle::Metric) <= avail_w {
            TextStyle::Metric
        } else {
            TextStyle::Heading3
        };
        list.text_aligned(
            Rect::new(
                cell.left + pad,
                cell.top + 2.0,
                cell.right - pad,
                cell.top + 34.0,
            ),
            text::ellipsize(&val_str, metric_style, avail_w),
            metric_style,
            val_color,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                cell.left + pad,
                cell.top + 35.0,
                cell.right - pad,
                cell.bottom,
            ),
            text::ellipsize(&m.label, TextStyle::Caption, avail_w),
            TextStyle::Caption,
            mp.muted,
            Align::Center,
        );
    }

    // 5. 图表轴标题、刻度、环形中心摘要与图例文字
    if let (Some(c), Some(cg)) = (&spec.chart, &lay.chart) {
        if let Some(r) = cg.y_title_rect {
            list.text_run(
                r,
                text::ellipsize(&c.y_label, TextStyle::Caption, r.width()),
                TextStyle::Caption,
                mp.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
        }
        for (r, label, align, bold) in axis_labels {
            list.text_run(
                r,
                label,
                TextStyle::Caption,
                if bold { mp.foreground } else { mp.muted },
                align,
                if bold { Emphasis::Bold } else { Emphasis::None },
            );
        }
        if let Some((center_r, total_val, caption)) = center_donut_labels {
            list.text_aligned(
                Rect::new(
                    center_r.left,
                    center_r.top,
                    center_r.right,
                    center_r.top + 26.0,
                ),
                total_val,
                TextStyle::Heading4,
                mp.foreground,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(
                    center_r.left,
                    center_r.top + 24.0,
                    center_r.right,
                    center_r.bottom,
                ),
                caption,
                TextStyle::Small,
                mp.muted,
                Align::Center,
            );
        }
        if let Some(r) = cg.x_title_rect {
            list.text_run(
                r,
                text::ellipsize(&c.x_label, TextStyle::Caption, r.width()),
                TextStyle::Caption,
                mp.foreground,
                Align::Center,
                Emphasis::Bold,
            );
        }
        let is_radial = matches!(c.kind, ChartKind::Pie | ChartKind::Donut);
        for &(idx, rect) in &cg.legend_items {
            let name = if is_radial {
                eval_chart
                    .as_ref()
                    .and_then(|ev| ev.x_labels.get(idx))
                    .map(String::as_str)
                    .unwrap_or("")
            } else {
                c.series.get(idx).map(|s| s.name.as_str()).unwrap_or("")
            };
            let is_hidden = hidden.contains(&idx);
            let hovered = hover_hit == Some(Hit::Legend(idx));
            let text_r = Rect::new(rect.left + 15.0, rect.top, rect.right, rect.bottom);
            list.text(
                text_r,
                text::ellipsize(name, TextStyle::Caption, text_r.width().max(10.0)),
                TextStyle::Caption,
                if is_hidden {
                    theme::mix(mp.muted, mp.background, 0.45)
                } else if hovered {
                    mp.foreground
                } else {
                    theme::mix(mp.foreground, mp.muted, 0.72)
                },
            );
        }
    }

    // 6. 参数调节区标题、预设胶囊文字与控件文字
    if let Some(r) = lay.controls_header_rect {
        let heading = if !spec.controls_title.is_empty() {
            spec.controls_title.as_str()
        } else {
            mochi_i18n::text("surfaces.gen_ui.controls_title")
        };
        list.text_run(
            r,
            text::ellipsize(heading, TextStyle::Label, r.width()),
            TextStyle::Label,
            mp.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
    }

    for &(idx, rect) in &lay.preset_chips {
        if let Some(pr) = spec.presets.get(idx) {
            let preset_active = pr
                .values
                .iter()
                .all(|(k, v)| vars.get(k).is_some_and(|cur| (*cur - *v).abs() < 1e-6));
            list.text_aligned(
                rect,
                &pr.label,
                TextStyle::Caption,
                if preset_active {
                    mp.accent_text()
                } else {
                    mp.foreground
                },
                Align::Center,
            );
        }
    }

    for ctrl_geom in &lay.controls {
        match ctrl_geom {
            ControlGeometry::Slider {
                index,
                label_rect,
                readout_rect,
                ..
            } => {
                let Some(ctrl) = spec.controls.get(*index) else {
                    continue;
                };
                let ControlKind::Slider {
                    min, max, format, ..
                } = &ctrl.kind
                else {
                    continue;
                };
                let val = vars
                    .get(&ctrl.id)
                    .copied()
                    .unwrap_or(*min)
                    .clamp(*min, *max);
                list.text(
                    *label_rect,
                    text::ellipsize(&ctrl.label, TextStyle::Caption, label_rect.width()),
                    TextStyle::Caption,
                    mp.muted,
                );
                let formatted = format.format(val);
                list.text_run(
                    Rect::new(
                        readout_rect.left + 8.0,
                        readout_rect.top,
                        readout_rect.right - 10.0,
                        readout_rect.bottom,
                    ),
                    text::ellipsize(&formatted, TextStyle::Caption, readout_rect.width() - 16.0),
                    TextStyle::Caption,
                    mp.foreground,
                    Align::Trailing,
                    Emphasis::Bold,
                );
            }
            ControlGeometry::Toggle {
                index,
                switch_rect,
                label_rect,
                ..
            } => {
                let Some(ctrl) = spec.controls.get(*index) else {
                    continue;
                };
                let on = vars.get(&ctrl.id).copied().unwrap_or(0.0) > 0.5;
                list.text(
                    *label_rect,
                    text::ellipsize(&ctrl.label, TextStyle::Caption, label_rect.width()),
                    TextStyle::Caption,
                    mp.foreground,
                );
                list.toggle_switch(*switch_rect, on, &mp);
            }
            ControlGeometry::Segment {
                index,
                label_rect,
                track_rect,
                options,
            } => {
                let Some(ctrl) = spec.controls.get(*index) else {
                    continue;
                };
                let ControlKind::Segment {
                    options: spec_opts, ..
                } = &ctrl.kind
                else {
                    continue;
                };
                let cur = vars.get(&ctrl.id).copied().unwrap_or(0.0);
                list.text(
                    *label_rect,
                    text::ellipsize(&ctrl.label, TextStyle::Caption, label_rect.width()),
                    TextStyle::Caption,
                    mp.muted,
                );
                surfaces::segmented_track(list, *track_rect, &mp);
                for &(oi, orect) in options {
                    if let Some((opt_label, opt_val)) = spec_opts.get(oi) {
                        let selected = (cur - *opt_val).abs() < 1e-6;
                        let hovered = hover_hit == Some(Hit::SegmentOption(*index, oi));
                        surfaces::segmented_item(
                            list,
                            orect,
                            None,
                            opt_label,
                            selected,
                            hovered,
                            false,
                            TextStyle::Caption,
                            &mp,
                        );
                    }
                }
            }
        }
    }

    // 7. 底部说明文字
    if let Some(r) = lay.footnote_rect {
        paint_wrapped_text(list, r, &spec.footnote, TextStyle::Caption, mp.muted, false);
    }

    // 8. 图表悬停浮窗（画在最顶层，遮蔽后方线条）
    if let (Some(pt_idx), Some(c), Some(cg), Some(ev)) =
        (hover_point, &spec.chart, &lay.chart, &eval_chart)
    {
        paint_hover_tooltip(list, area, c, cg, ev, hidden, pt_idx, dark, &mp);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_chart_scene(
    scene: &mut Scene,
    ox: f32,
    oy: f32,
    c: &ChartSpec,
    cg: &ChartGeometry,
    ev: &EvaluatedChart,
    variant: Variant,
    hidden: &HashSet<usize>,
    hover_point: Option<usize>,
    dark: bool,
    mp: &Palette,
    overlay_dots: &mut Vec<(f32, f32, f32, u32)>,
    axis_labels: &mut Vec<(Rect, String, Align, bool)>,
    center_donut_labels: &mut Option<(Rect, String, String)>,
) {
    let plot = cg.plot;
    let n = ev.x_labels.len();
    if n == 0 {
        return;
    }

    if matches!(c.kind, ChartKind::Pie | ChartKind::Donut) {
        let Some(vals) = ev.series_values.first() else {
            return;
        };
        let total: f64 = vals
            .iter()
            .enumerate()
            .filter(|(i, v)| !hidden.contains(i) && **v > 0.0)
            .map(|(_, v)| *v)
            .sum();
        if total <= 0.0 {
            return;
        }
        let cx = (plot.left + plot.right) * 0.5;
        let cy = (plot.top + plot.bottom) * 0.5;
        let r_out = plot.width().min(plot.height()) * 0.44;
        let r_in = if c.kind == ChartKind::Donut {
            r_out * 0.58
        } else {
            0.0
        };
        let mut a0 = -FRAC_PI_2;
        for (idx, &v) in vals.iter().enumerate() {
            if hidden.contains(&idx) || v <= 0.0 {
                continue;
            }
            let sweep = (v / total) as f32 * TAU;
            let a1 = a0 + sweep;
            let mid = (a0 + a1) * 0.5;
            let bump = if hover_point == Some(idx) { 5.0 } else { 0.0 };
            let scx = cx + mid.cos() * bump - ox;
            let scy = cy + mid.sin() * bump - oy;
            let gap = if sweep > 0.06 { 0.014 } else { 0.0 };
            let path = sector_path(scx, scy, r_in, r_out, a0 + gap, a1 - gap);
            let rgb = series_color(None, idx, dark);
            push_fill(scene, path, Paint { rgb, alpha: 0.92 }, None);
            a0 = a1;
        }
        if c.kind == ChartKind::Donut {
            let center_r = Rect::new(cx - r_in + 6.0, cy - 22.0, cx + r_in - 6.0, cy + 24.0);
            *center_donut_labels = Some((
                center_r,
                c.format.format(total),
                mochi_i18n::text("surfaces.gen_ui.total").to_owned(),
            ));
        }
        return;
    }

    // 收集可见序列的最大最小值
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for (si, vals) in ev.series_values.iter().enumerate() {
        if hidden.contains(&si) {
            continue;
        }
        for &v in vals {
            if v.is_finite() {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
    }
    if !min_v.is_finite() || !max_v.is_finite() {
        min_v = 0.0;
        max_v = 100.0;
    }

    let force_min = c.y_min.or(match c.kind {
        ChartKind::Area | ChartKind::Bar | ChartKind::HorizontalBar if min_v >= 0.0 => Some(0.0),
        _ => None,
    });
    let (y_lo, y_hi, ticks) = nice_ticks(min_v, max_v, force_min, c.y_max);
    let span = (y_hi - y_lo).max(1e-9);
    let tick_step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    let grid_paint = Paint {
        rgb: mp.foreground,
        alpha: if dark { 0.10 } else { 0.09 },
    };
    let baseline_paint = Paint {
        rgb: mp.foreground,
        alpha: if dark { 0.22 } else { 0.18 },
    };

    if c.kind == ChartKind::HorizontalBar {
        // 横向条形图：X 轴为数值，Y 轴为分类标签
        for &tv in &ticks {
            let tx = plot.left + ((tv - y_lo) / span) as f32 * plot.width();
            push_stroke(
                scene,
                vec![(tx - ox, plot.top - oy), (tx - ox, plot.bottom - oy)],
                grid_paint,
                1.0,
                vec![3.0, 4.0],
            );
            axis_labels.push((
                Rect::new(tx - 32.0, cg.x_ticks_top, tx + 32.0, cg.x_ticks_top + 18.0),
                c.format.format_axis_tick(tv, tick_step),
                Align::Center,
                false,
            ));
        }
        let visible_series: Vec<usize> = (0..c.series.len())
            .filter(|i| !hidden.contains(i))
            .collect();
        let row_h = plot.height() / n as f32;
        let zero_x = plot.left + ((0.0_f64.clamp(y_lo, y_hi) - y_lo) / span) as f32 * plot.width();
        for (ri, label) in ev.x_labels.iter().enumerate() {
            let rtop = plot.top + ri as f32 * row_h;
            axis_labels.push((
                Rect::new(cg.y_gutter_left, rtop, plot.left - 8.0, rtop + row_h),
                text::ellipsize(
                    label,
                    TextStyle::Caption,
                    (plot.left - 8.0 - cg.y_gutter_left).max(16.0),
                ),
                Align::Trailing,
                hover_point == Some(ri),
            ));
            let group_h = (row_h * 0.64).clamp(6.0, 28.0);
            let bar_h = group_h / visible_series.len().max(1) as f32;
            let gtop = rtop + (row_h - group_h) * 0.5;
            for (rank, &si) in visible_series.iter().enumerate() {
                let v = ev
                    .series_values
                    .get(si)
                    .and_then(|vs| vs.get(ri))
                    .copied()
                    .unwrap_or(0.0);
                let vx = plot.left + ((v.clamp(y_lo, y_hi) - y_lo) / span) as f32 * plot.width();
                let bl = zero_x.min(vx);
                let bw = (vx - zero_x).abs().max(2.0);
                let bt = gtop + rank as f32 * bar_h;
                let rgb = series_color(c.series[si].color, si, dark);
                push_fill(
                    scene,
                    rounded_rect_path(bl - ox, bt - oy, bw, (bar_h - 1.5).max(3.0), 3.0),
                    Paint {
                        rgb,
                        alpha: if hover_point == Some(ri) { 1.0 } else { 0.86 },
                    },
                    None,
                );
            }
        }
        return;
    }

    // 常规直角坐标（折线 / 阴影面积 / 柱状图）：水平虚线网格 + Y 轴右对齐刻度
    for (ti, &tv) in ticks.iter().enumerate() {
        let py = plot.bottom - ((tv - y_lo) / span) as f32 * plot.height();
        let is_base = ti == 0;
        push_stroke(
            scene,
            vec![(plot.left - ox, py - oy), (plot.right - ox, py - oy)],
            if is_base { baseline_paint } else { grid_paint },
            1.0,
            if is_base { Vec::new() } else { vec![3.0, 4.0] },
        );
        axis_labels.push((
            Rect::new(cg.y_gutter_left, py - 9.0, plot.left - 8.0, py + 9.0),
            c.format.format_axis_tick(tv, tick_step),
            Align::Trailing,
            false,
        ));
    }

    // X 轴抽稀刻度（自动避免长标签或 20+ 年份挤成一团，始终保留首尾点如 `0 .. 20`）
    let max_ticks = ((plot.width() / 52.0).floor() as usize).clamp(2, 9);
    let chosen_x = choose_x_tick_indices(n, max_ticks);
    for xi in chosen_x {
        let px = x_coord_at(c.kind, plot, xi, n);
        axis_labels.push((
            Rect::new(px - 34.0, cg.x_ticks_top, px + 34.0, cg.x_ticks_top + 18.0),
            ev.x_labels[xi].clone(),
            Align::Center,
            hover_point == Some(xi),
        ));
    }

    let base_y = plot.bottom - ((0.0_f64.clamp(y_lo, y_hi) - y_lo) / span) as f32 * plot.height();

    if c.kind == ChartKind::Bar {
        let visible_series: Vec<usize> = (0..c.series.len())
            .filter(|i| !hidden.contains(i))
            .collect();
        let slot_w = plot.width() / n as f32;
        let group_w = (slot_w * 0.66).clamp(6.0, 48.0);
        let bar_w = group_w / visible_series.len().max(1) as f32;
        if let Some(hi) = hover_point.filter(|&i| i < n) {
            let sl = plot.left + hi as f32 * slot_w;
            push_fill(
                scene,
                rounded_rect_path(sl - ox, plot.top - oy, slot_w, plot.height(), 4.0),
                Paint {
                    rgb: mp.foreground,
                    alpha: if dark { 0.05 } else { 0.04 },
                },
                None,
            );
        }
        for xi in 0..n {
            let gl = plot.left + xi as f32 * slot_w + (slot_w - group_w) * 0.5;
            for (rank, &si) in visible_series.iter().enumerate() {
                let v = ev
                    .series_values
                    .get(si)
                    .and_then(|vs| vs.get(xi))
                    .copied()
                    .unwrap_or(0.0);
                let vy = plot.bottom - ((v.clamp(y_lo, y_hi) - y_lo) / span) as f32 * plot.height();
                let top = vy.min(base_y);
                let bh = (base_y - vy).abs().max(2.0);
                let bl = gl + rank as f32 * bar_w;
                let rgb = series_color(c.series[si].color, si, dark);
                push_fill(
                    scene,
                    rounded_rect_path(bl - ox, top - oy, (bar_w - 1.5).max(2.5), bh, 3.0),
                    Paint {
                        rgb,
                        alpha: if hover_point == Some(xi) { 1.0 } else { 0.86 },
                    },
                    None,
                );
            }
        }
        return;
    }

    // Line / Area：先画线性渐变阴影面积，再画平滑抗锯齿折线，最后收集数据圆点
    for (si, s) in c.series.iter().enumerate() {
        if hidden.contains(&si) {
            continue;
        }
        let Some(vals) = ev.series_values.get(si) else {
            continue;
        };
        if vals.is_empty() {
            continue;
        }
        let rgb = series_color(s.color, si, dark);
        let pts: Vec<(f32, f32)> = vals
            .iter()
            .enumerate()
            .map(|(xi, &v)| {
                let px = x_coord_at(c.kind, plot, xi, n);
                let py = plot.bottom - ((v.clamp(y_lo, y_hi) - y_lo) / span) as f32 * plot.height();
                (px, py)
            })
            .collect();

        if (s.area || c.kind == ChartKind::Area) && pts.len() >= 2 {
            let peak_y = pts.iter().map(|(_, y)| *y).fold(plot.bottom, f32::min);
            let mut poly: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (x - ox, y - oy)).collect();
            poly.push((pts.last().unwrap().0 - ox, base_y - oy));
            poly.push((pts[0].0 - ox, base_y - oy));
            let top_alpha = if dark { 0.25 } else { 0.20 };
            push_fill(
                scene,
                poly,
                Paint {
                    rgb,
                    alpha: top_alpha * 0.5,
                },
                Some(LinearGradient {
                    start: (0.0, peak_y - oy),
                    end: (0.0, base_y - oy),
                    stops: vec![
                        (
                            0.0,
                            Paint {
                                rgb,
                                alpha: top_alpha,
                            },
                        ),
                        (1.0, Paint { rgb, alpha: 0.02 }),
                    ],
                }),
            );
        }

        let local_pts: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (x - ox, y - oy)).collect();
        if local_pts.len() >= 2 {
            push_stroke(
                scene,
                local_pts,
                Paint { rgb, alpha: 0.96 },
                2.2,
                if s.dashed { vec![5.0, 4.0] } else { Vec::new() },
            );
        }

        let show_dots = s
            .dots
            .unwrap_or(n <= 10 || (variant == Variant::Minimal && n <= 14));
        for (xi, &(px, py)) in pts.iter().enumerate() {
            if hover_point == Some(xi) {
                overlay_dots.push((px, py, 4.6, rgb));
            } else if show_dots {
                overlay_dots.push((px, py, 3.3, rgb));
            }
        }
    }

    // 悬停竖向虚线准星
    if let Some(hi) = hover_point.filter(|&i| i < n) {
        let hx = x_coord_at(c.kind, plot, hi, n);
        push_stroke(
            scene,
            vec![(hx - ox, plot.top - oy), (hx - ox, plot.bottom - oy)],
            Paint {
                rgb: mp.foreground,
                alpha: if dark { 0.34 } else { 0.26 },
            },
            1.0,
            vec![3.0, 3.0],
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_hover_tooltip(
    list: &mut DrawList,
    area: Rect,
    c: &ChartSpec,
    cg: &ChartGeometry,
    ev: &EvaluatedChart,
    hidden: &HashSet<usize>,
    pt_idx: usize,
    dark: bool,
    mp: &Palette,
) {
    let Some(header) = ev.x_labels.get(pt_idx) else {
        return;
    };
    let mut rows: Vec<(u32, String, String)> = Vec::new();
    if matches!(c.kind, ChartKind::Pie | ChartKind::Donut) {
        if let Some(vals) = ev.series_values.first() {
            let total: f64 = vals
                .iter()
                .enumerate()
                .filter(|(i, v)| !hidden.contains(i) && **v > 0.0)
                .map(|(_, v)| *v)
                .sum();
            if let Some(&v) = vals.get(pt_idx) {
                let pct = if total > 0.0 { v / total * 100.0 } else { 0.0 };
                rows.push((
                    series_color(None, pt_idx, dark),
                    header.clone(),
                    format!("{} ({pct:.1}%)", c.format.format(v)),
                ));
            }
        }
    } else {
        for (si, s) in c.series.iter().enumerate() {
            if hidden.contains(&si) {
                continue;
            }
            if let Some(&v) = ev.series_values.get(si).and_then(|vs| vs.get(pt_idx)) {
                rows.push((
                    series_color(s.color, si, dark),
                    s.name.clone(),
                    c.format.format(v),
                ));
            }
        }
    }
    if rows.is_empty() {
        return;
    }

    let is_radial = matches!(c.kind, ChartKind::Pie | ChartKind::Donut);
    let mut max_w = if is_radial {
        0.0
    } else {
        text::measure(header, TextStyle::Caption)
    };
    for (_, name, val) in &rows {
        let w = 16.0
            + text::measure(name, TextStyle::Caption)
            + 16.0
            + text::measure(val, TextStyle::Caption);
        max_w = max_w.max(w);
    }
    let box_w = (max_w + 24.0).clamp(132.0, (area.width() - 16.0).max(132.0));
    let header_h = if is_radial { 0.0 } else { 20.0 };
    let box_h = 12.0 + header_h + rows.len() as f32 * 20.0;

    let anchor_x = if is_radial {
        (cg.plot.left + cg.plot.right) * 0.5
    } else {
        x_coord_at(c.kind, cg.plot, pt_idx, ev.x_labels.len())
    };
    let prefer_right = anchor_x + 14.0 + box_w <= area.right - 8.0;
    let left = if prefer_right {
        anchor_x + 14.0
    } else {
        (anchor_x - 14.0 - box_w).max(area.left + 8.0)
    };
    let top = (cg.plot.top + 6.0).clamp(
        area.top + 6.0,
        (area.bottom - box_h - 6.0).max(area.top + 6.0),
    );
    let tip = Rect::new(left, top, left + box_w, top + box_h);

    surfaces::solid_card(list, tip, 8.0, mp);
    let mut ty = tip.top + 6.0;
    if !is_radial {
        let title = if c.x_label.is_empty() {
            header.clone()
        } else {
            format!("{} · {header}", c.x_label)
        };
        list.text_run(
            Rect::new(tip.left + 10.0, ty, tip.right - 10.0, ty + 18.0),
            text::ellipsize(&title, TextStyle::Caption, box_w - 20.0),
            TextStyle::Caption,
            mp.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        ty += 20.0;
    }
    for (rgb, name, val) in rows {
        list.circle(tip.left + 14.0, ty + 9.0, 3.6, rgb);
        let val_w = text::measure(&val, TextStyle::Caption) + 4.0;
        let name_right = (tip.right - 10.0 - val_w - 8.0).max(tip.left + 24.0);
        list.text(
            Rect::new(tip.left + 22.0, ty, name_right, ty + 18.0),
            text::ellipsize(
                &name,
                TextStyle::Caption,
                (name_right - tip.left - 22.0).max(8.0),
            ),
            TextStyle::Caption,
            mp.muted,
        );
        list.text_run(
            Rect::new(name_right, ty, tip.right - 10.0, ty + 18.0),
            val,
            TextStyle::Caption,
            mp.foreground,
            Align::Trailing,
            Emphasis::Bold,
        );
        ty += 20.0;
    }
}

fn paint_wrapped_text(
    list: &mut DrawList,
    rect: Rect,
    content: &str,
    style: TextStyle,
    color: u32,
    bold: bool,
) {
    let emphasis = if bold { Emphasis::Bold } else { Emphasis::None };
    let rows = text::wrap_runs(
        &[Run {
            text: content.to_owned(),
            emphasis,
        }],
        style,
        rect.width().max(20.0),
    );
    let lh = style.line_height().max(18.0);
    for (idx, row) in rows.into_iter().enumerate() {
        let top = rect.top + idx as f32 * lh;
        if top >= rect.bottom + 2.0 {
            break;
        }
        let line: String = row.into_iter().map(|r| r.text).collect();
        list.text_run(
            Rect::new(rect.left, top, rect.right, top + lh),
            line,
            style,
            color,
            Align::Leading,
            emphasis,
        );
    }
}

fn x_coord_at(kind: ChartKind, plot: Rect, idx: usize, count: usize) -> f32 {
    if count <= 1 {
        return (plot.left + plot.right) * 0.5;
    }
    if kind == ChartKind::Bar {
        let slot = plot.width() / count as f32;
        plot.left + (idx as f32 + 0.5) * slot
    } else {
        plot.left + (idx as f32 / (count - 1) as f32) * plot.width()
    }
}

fn choose_x_tick_indices(n: usize, max_ticks: usize) -> Vec<usize> {
    if n <= max_ticks {
        return (0..n).collect();
    }
    let step = (n - 1).div_ceil(max_ticks.saturating_sub(1).max(1));
    let mut indices: Vec<usize> = (0..n).step_by(step.max(1)).collect();
    if let Some(&last) = indices.last() {
        if last != n - 1 {
            // 若倒数第二个离末尾太近导致重叠，只在间距足够时保留两者，否则紧凑衔接（如 `18, 20`）
            if n - 1 - last == 1 && n > 12 {
                *indices.last_mut().unwrap() = n - 1;
            } else {
                indices.push(n - 1);
            }
        }
    }
    indices
}

fn push_fill(
    scene: &mut Scene,
    path: Vec<(f32, f32)>,
    paint: Paint,
    gradient: Option<LinearGradient>,
) {
    if path.len() >= 3 {
        scene.ops.push(Op::Fill {
            paths: vec![path],
            paint,
            gradient,
            even_odd: false,
            shadow: None,
        });
    }
}

fn push_stroke(scene: &mut Scene, path: Vec<(f32, f32)>, paint: Paint, width: f32, dash: Vec<f32>) {
    if path.len() >= 2 {
        scene.ops.push(Op::Stroke {
            paths: vec![path],
            paint,
            gradient: None,
            width,
            cap: Cap::Round,
            join: Join::Round,
            dash,
            shadow: None,
        });
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
    let w = w.max(0.5);
    let h = h.max(0.5);
    let r = r.clamp(0.0, (w * 0.5).min(h * 0.5));
    if r <= 0.25 {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    }
    let segs = 5_usize;
    let mut pts = Vec::with_capacity((segs + 1) * 4);
    let corners = [
        (x + w - r, y + r, -FRAC_PI_2, 0.0),
        (x + w - r, y + h - r, 0.0, FRAC_PI_2),
        (x + r, y + h - r, FRAC_PI_2, std::f32::consts::PI),
        (
            x + r,
            y + r,
            std::f32::consts::PI,
            std::f32::consts::PI + FRAC_PI_2,
        ),
    ];
    for (cx, cy, a0, a1) in corners {
        for i in 0..=segs {
            let a = a0 + (a1 - a0) * (i as f32 / segs as f32);
            pts.push((cx + a.cos() * r, cy + a.sin() * r));
        }
    }
    pts
}

fn sector_path(cx: f32, cy: f32, r_in: f32, r_out: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
    let sweep = (a1 - a0).max(0.01);
    let segs = ((sweep / TAU * 48.0).ceil() as usize).clamp(6, 56);
    let mut pts = Vec::with_capacity(segs * 2 + 4);
    for i in 0..=segs {
        let a = a0 + sweep * (i as f32 / segs as f32);
        pts.push((cx + a.cos() * r_out, cy + a.sin() * r_out));
    }
    if r_in <= 0.5 {
        pts.push((cx, cy));
    } else {
        for i in (0..=segs).rev() {
            let a = a0 + sweep * (i as f32 / segs as f32);
            pts.push((cx + a.cos() * r_in, cy + a.sin() * r_in));
        }
    }
    pts
}
