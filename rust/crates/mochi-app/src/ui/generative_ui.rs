//! 墨池 AI 原生声明式交互图表与参数推演引擎（Generative UI）。
//!
//! 将 `mochi-widget` / `mochi-chart` / `mochi-demo` JSON 规格编译为响应式公式树与 Direct2D 矢量场景，支持：
//! - 参数推演卡片（多列 KPI 指标栏、面积/折线/柱状/饼环图与滑块实时联动）；
//! - 轻量无边框内联图表（支持折线、柱状与数值悬浮提示）。

use crate::ui::interaction::hit_region;
pub mod expr;
pub mod layout;
pub mod paint;
pub mod schema;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{
    draw::{Align, DrawList, TextStyle},
    layout::Rect,
    surfaces,
    theme::Palette,
};

pub use layout::{ControlGeometry, Hit, WidgetLayout};
#[cfg(test)]
pub use schema::Variant;
pub use schema::{extract_streaming_title, is_generative_fence, parse_spec, WidgetSpec};

/// 根据可用宽度计算完整声明式组件的精确自适应高度；JSON 尚未闭合或语法无效时返回 `None`。
pub fn measure_height(source: &str, width: f32) -> Option<f32> {
    let spec = parse_spec(source).ok()?;
    let dummy = Rect::new(0.0, 0.0, width.max(180.0), 2000.0);
    Some(layout::compute_layout(&spec, dummy, false).total_height)
}

/// JSON 代码块是否已具备可解析的完整结构。
pub fn is_spec_ready(source: &str) -> bool {
    parse_spec(source).is_ok()
}

#[derive(Clone)]
pub struct WidgetHandle(Rc<RefCell<Inner>>);

impl PartialEq for WidgetHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

struct Inner {
    source: Rc<str>,
    fallback_title: String,
    parsed: Result<WidgetSpec, String>,
    vars: HashMap<String, f64>,
    defaults: HashMap<String, f64>,
    hidden_series: HashSet<usize>,
    last_area: Option<Rect>,
    pressed_slider: Option<usize>,
    hover_hit: Option<Hit>,
    hover_point: Option<usize>,
}

impl WidgetHandle {
    pub fn new(fallback_title: &str, source: &str) -> Self {
        let parsed = parse_spec(source);
        let mut defaults = HashMap::new();
        if let Ok(spec) = &parsed {
            for ctrl in &spec.controls {
                let v = match &ctrl.kind {
                    schema::ControlKind::Slider { default, .. } => *default,
                    schema::ControlKind::Toggle { default } => {
                        if *default {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    schema::ControlKind::Segment { default, .. } => *default,
                };
                defaults.insert(ctrl.id.clone(), v);
            }
        }
        let vars = defaults.clone();
        Self(Rc::new(RefCell::new(Inner {
            source: Rc::from(source),
            fallback_title: fallback_title.to_owned(),
            parsed,
            vars,
            defaults,
            hidden_series: HashSet::new(),
            last_area: None,
            pressed_slider: None,
            hover_hit: None,
            hover_point: None,
        })))
    }

    pub fn source(&self) -> Rc<str> {
        self.0.borrow().source.clone()
    }

    pub fn last_area(&self) -> Option<Rect> {
        self.0.borrow().last_area
    }

    pub fn is_modified(&self) -> bool {
        let inner = self.0.borrow();
        !inner.hidden_series.is_empty()
            || inner.defaults.iter().any(|(k, def)| {
                inner
                    .vars
                    .get(k)
                    .is_some_and(|cur| (*cur - *def).abs() > 1e-6)
            })
    }

    pub fn hit_at(&self, area: Rect, x: f32, y: f32) -> Option<Hit> {
        let modified = self.is_modified();
        let inner = self.0.borrow();
        let Ok(spec) = &inner.parsed else {
            return None;
        };
        let lay = layout::compute_layout(spec, area, modified);
        hit_region(lay.hits.into_iter().rev(), x, y, |(rect, _)| *rect).map(|(_, h)| h)
    }

    /// 处理左键按下。若按在滑块上则返回 `true`（请求宿主进入拖拽捕获）。
    pub fn press(&self, area: Rect, x: f32, y: f32) -> bool {
        let modified = self.is_modified();
        let mut inner = self.0.borrow_mut();
        let Ok(spec) = inner.parsed.clone() else {
            return false;
        };
        let lay = layout::compute_layout(&spec, area, modified);
        let Some((_, hit)) = hit_region(lay.hits.iter().rev(), x, y, |(rect, _)| *rect).copied()
        else {
            return false;
        };
        match hit {
            Hit::Reset => {
                inner.vars = inner.defaults.clone();
                inner.hidden_series.clear();
                false
            }
            Hit::Legend(idx) => {
                let total_items = spec.chart.as_ref().map_or(0, |c| {
                    if matches!(c.kind, schema::ChartKind::Pie | schema::ChartKind::Donut) {
                        match &c.x_axis {
                            schema::XAxisSource::Labels(ls) => ls.len(),
                            _ => 0,
                        }
                    } else {
                        c.series.len()
                    }
                });
                if inner.hidden_series.contains(&idx) {
                    inner.hidden_series.remove(&idx);
                } else if inner.hidden_series.len() + 1 < total_items {
                    // 至少保留一条可见序列，避免整张图表被全部点空
                    inner.hidden_series.insert(idx);
                }
                false
            }
            Hit::Preset(idx) => {
                if let Some(pr) = spec.presets.get(idx) {
                    for (k, v) in &pr.values {
                        inner.vars.insert(k.clone(), *v);
                    }
                }
                false
            }
            Hit::Toggle(idx) => {
                if let Some(ctrl) = spec.controls.get(idx) {
                    let cur = inner.vars.get(&ctrl.id).copied().unwrap_or(0.0);
                    inner
                        .vars
                        .insert(ctrl.id.clone(), if cur > 0.5 { 0.0 } else { 1.0 });
                }
                false
            }
            Hit::SegmentOption(idx, oi) => {
                if let Some(ctrl) = spec.controls.get(idx) {
                    if let schema::ControlKind::Segment { options, .. } = &ctrl.kind {
                        if let Some((_, val)) = options.get(oi) {
                            inner.vars.insert(ctrl.id.clone(), *val);
                        }
                    }
                }
                false
            }
            Hit::Slider(idx) => {
                apply_slider_at(&mut inner, &spec, &lay, idx, x);
                inner.pressed_slider = Some(idx);
                true
            }
            Hit::Plot => false,
        }
    }

    pub fn drag_to(&self, x: f32, _y: f32) -> bool {
        let modified = self.is_modified();
        let mut inner = self.0.borrow_mut();
        let Some(idx) = inner.pressed_slider else {
            return false;
        };
        let Some(area) = inner.last_area else {
            return false;
        };
        let Ok(spec) = inner.parsed.clone() else {
            return false;
        };
        let lay = layout::compute_layout(&spec, area, modified);
        apply_slider_at(&mut inner, &spec, &lay, idx, x)
    }

    pub fn release(&self) -> bool {
        let mut inner = self.0.borrow_mut();
        inner.pressed_slider.take().is_some()
    }

    pub fn hover(&self, area: Rect, x: f32, y: f32) -> bool {
        let modified = self.is_modified();
        let mut inner = self.0.borrow_mut();
        let Ok(spec) = inner.parsed.clone() else {
            return false;
        };
        let lay = layout::compute_layout(&spec, area, modified);
        let next_hit = hit_region(lay.hits.iter().rev(), x, y, |(rect, _)| *rect).map(|(_, h)| *h);
        let next_pt = if let (Some(c), Some(cg)) = (&spec.chart, &lay.chart) {
            let ev = paint::evaluate_chart(c, &inner.vars);
            paint::snap_hover_index(c, cg, &ev, &inner.hidden_series, x, y)
        } else {
            None
        };
        let changed = inner.hover_hit != next_hit || inner.hover_point != next_pt;
        inner.hover_hit = next_hit;
        inner.hover_point = next_pt;
        changed
    }

    pub fn clear_hover(&self) -> bool {
        let mut inner = self.0.borrow_mut();
        let changed = inner.hover_hit.is_some() || inner.hover_point.is_some();
        inner.hover_hit = None;
        inner.hover_point = None;
        changed
    }

    pub fn paint(&self, list: &mut DrawList, area: Rect, p: &Palette) {
        let modified = self.is_modified();
        let mut inner = self.0.borrow_mut();
        inner.last_area = Some(area);
        match &inner.parsed {
            Ok(spec) => {
                let lay = layout::compute_layout(spec, area, modified);
                paint::paint_widget(
                    list,
                    spec,
                    &lay,
                    &inner.vars,
                    &inner.hidden_series,
                    inner.hover_hit,
                    inner.pressed_slider,
                    inner.hover_point,
                    p,
                );
            }
            Err(_) => {
                let mp = surfaces::material_palette(p);
                surfaces::card_box(list, area, 10.0, false, false, &mp);
                list.text_aligned(
                    Rect::new(
                        area.left + 16.0,
                        area.top + 16.0,
                        area.right - 16.0,
                        area.bottom - 16.0,
                    ),
                    format!(
                        "{} · {}",
                        inner.fallback_title,
                        mochi_i18n::text("surfaces.gen_ui.invalid_spec")
                    ),
                    TextStyle::Caption,
                    mp.muted,
                    Align::Center,
                );
            }
        }
    }

    // ---------- 测试与状态自省接口 ----------

    pub fn var(&self, id: &str) -> Option<f64> {
        self.0.borrow().vars.get(id).copied()
    }

    pub fn metric_values(&self) -> Vec<String> {
        let inner = self.0.borrow();
        let Ok(spec) = &inner.parsed else {
            return Vec::new();
        };
        spec.metrics
            .iter()
            .map(|m| paint::evaluate_metric(m, &inner.vars))
            .collect()
    }

    pub fn hovered_point(&self) -> Option<usize> {
        self.0.borrow().hover_point
    }

    pub fn slider_track(&self, index: usize) -> Option<Rect> {
        let modified = self.is_modified();
        let inner = self.0.borrow();
        let area = inner.last_area?;
        let spec = inner.parsed.as_ref().ok()?;
        let lay = layout::compute_layout(spec, area, modified);
        lay.controls.into_iter().find_map(|c| match c {
            ControlGeometry::Slider {
                index: i,
                track_bar,
                ..
            } if i == index => Some(track_bar),
            _ => None,
        })
    }

    pub fn plot_rect(&self) -> Option<Rect> {
        let modified = self.is_modified();
        let inner = self.0.borrow();
        let area = inner.last_area?;
        let spec = inner.parsed.as_ref().ok()?;
        layout::compute_layout(spec, area, modified)
            .chart
            .map(|c| c.plot)
    }

    pub fn reset_rect(&self) -> Option<Rect> {
        let modified = self.is_modified();
        let inner = self.0.borrow();
        let area = inner.last_area?;
        let spec = inner.parsed.as_ref().ok()?;
        layout::compute_layout(spec, area, modified).reset_rect
    }
}

fn apply_slider_at(
    inner: &mut Inner,
    spec: &WidgetSpec,
    lay: &WidgetLayout,
    idx: usize,
    x: f32,
) -> bool {
    let Some(ctrl) = spec.controls.get(idx) else {
        return false;
    };
    let schema::ControlKind::Slider { min, max, step, .. } = &ctrl.kind else {
        return false;
    };
    let Some(track_bar) = lay.controls.iter().find_map(|c| match c {
        ControlGeometry::Slider {
            index, track_bar, ..
        } if *index == idx => Some(*track_bar),
        _ => None,
    }) else {
        return false;
    };
    let frac = ((x - track_bar.left) / track_bar.width().max(1.0)).clamp(0.0, 1.0) as f64;
    let raw = *min + (*max - *min) * frac;
    let snapped = if *step > 0.0 {
        ((*min + ((raw - *min) / *step).round() * *step) * 1e8).round() / 1e8
    } else {
        raw
    }
    .clamp(*min, *max);
    let prev = inner.vars.insert(ctrl.id.clone(), snapped);
    prev.is_none_or(|old| (old - snapped).abs() > 1e-9)
}
