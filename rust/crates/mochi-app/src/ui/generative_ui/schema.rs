//! 声明式交互图表与参数推演卡片的 JSON 规格解析。
//!
//! 容忍模型输出中的 `camelCase` / `snake_case` 命名差异，同时支持：
//! 1. 完整参数推演卡片（KPI 指标条 + 多序列面积/折线/柱状/饼环图 + 预设情景 + 实时滑块/开关）；
//! 2. 轻量无边框内联图表（支持折线、柱状与数值悬浮提示）。

use std::collections::HashMap;

use serde_json::Value;

use super::expr::{Expr, ValueFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// 带边框磨砂卡片（含标题、KPI 指标栏、图表与可调参数区）。
    Card,
    /// 轻量无边框内联图表（支持折线、柱状与数值悬浮提示）。
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricTone {
    Default,
    Positive,
    Warning,
    Danger,
    Accent,
}

#[derive(Debug, Clone)]
pub struct MetricSpec {
    pub label: String,
    pub value: MetricValue,
    pub format: ValueFormat,
    pub tone: MetricTone,
}

#[derive(Debug, Clone)]
pub enum MetricValue {
    Static(String),
    Number(f64),
    Formula(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Line,
    Area,
    Bar,
    HorizontalBar,
    Pie,
    Donut,
}

#[derive(Debug, Clone)]
pub enum XAxisSource {
    Labels(Vec<String>),
    Range {
        from: RangeBound,
        to: RangeBound,
        step: Option<f64>,
        points: Option<usize>,
        format: ValueFormat,
    },
}

#[derive(Debug, Clone)]
pub enum RangeBound {
    Const(f64),
    Formula(Expr),
}

impl RangeBound {
    pub fn eval(&self, vars: &HashMap<String, f64>) -> f64 {
        match self {
            Self::Const(v) => *v,
            Self::Formula(e) => e.eval(vars),
        }
    }
}

#[derive(Debug, Clone)]
pub enum SeriesSource {
    Static(Vec<f64>),
    Formulas(Vec<Expr>),
    Formula(Expr),
}

#[derive(Debug, Clone)]
pub struct SeriesSpec {
    pub name: String,
    pub source: SeriesSource,
    pub color: Option<u32>,
    pub area: bool,
    pub dashed: bool,
    pub dots: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct ChartSpec {
    pub kind: ChartKind,
    pub x_axis: XAxisSource,
    pub x_label: String,
    pub y_label: String,
    pub y_min: Option<f64>,
    pub y_max: Option<f64>,
    pub format: ValueFormat,
    pub series: Vec<SeriesSpec>,
    pub show_legend: Option<bool>,
    pub plot_height: f32,
}

#[derive(Debug, Clone)]
pub enum ControlKind {
    Slider {
        min: f64,
        max: f64,
        step: f64,
        default: f64,
        format: ValueFormat,
    },
    Toggle {
        default: bool,
    },
    Segment {
        options: Vec<(String, f64)>,
        default: f64,
    },
}

#[derive(Debug, Clone)]
pub struct ControlSpec {
    pub id: String,
    pub label: String,
    pub kind: ControlKind,
}

#[derive(Debug, Clone)]
pub struct PresetSpec {
    pub label: String,
    pub values: Vec<(String, f64)>,
}

#[derive(Debug, Clone)]
pub struct WidgetSpec {
    pub title: String,
    pub subtitle: String,
    pub variant: Variant,
    pub metrics: Vec<MetricSpec>,
    pub chart: Option<ChartSpec>,
    pub controls_title: String,
    pub presets: Vec<PresetSpec>,
    pub controls: Vec<ControlSpec>,
    pub footnote: String,
}

/// 代码围栏语言是否属于原生声明式交互图表/演示组件。
pub fn is_generative_fence(language: &str, source: &str) -> bool {
    let lang = language.trim();
    if lang.eq_ignore_ascii_case("mochi-widget")
        || lang.eq_ignore_ascii_case("mochi-chart")
        || lang.eq_ignore_ascii_case("mochi-demo")
    {
        return true;
    }
    if lang.eq_ignore_ascii_case("chart") || lang.eq_ignore_ascii_case("widget") {
        let trimmed = source.trim_start();
        return trimmed.is_empty() || trimmed.starts_with('{');
    }
    false
}

/// 流式输出尚未闭合时，从半截 JSON 中提取 `"title"` 供骨架卡片展示。
pub fn extract_streaming_title(source: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<Value>(source.trim()) {
        if let Some(t) = str_field(&v, &["title", "heading", "name"]) {
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    let idx = source.find("\"title\"")?;
    let rest = &source[idx + "\"title\"".len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let content = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut escaped = false;
    for ch in content.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' || ch == '\n' || ch == '\r' {
            break;
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub fn parse_spec(source: &str) -> Result<WidgetSpec, String> {
    let root: Value =
        serde_json::from_str(source.trim()).map_err(|e| format!("JSON parse error: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| String::from("widget root must be a JSON object"))?;
    let _ = obj;

    let title = str_field(&root, &["title", "heading"]).unwrap_or_default();
    let subtitle = str_field(&root, &["subtitle", "description", "desc"]).unwrap_or_default();
    let footnote = str_field(
        &root,
        &["footnote", "caption", "disclaimer", "note", "footer"],
    )
    .unwrap_or_default();
    let controls_title = str_field(
        &root,
        &[
            "controlsTitle",
            "controls_title",
            "assumptionsTitle",
            "assumptions_title",
            "paramsTitle",
        ],
    )
    .unwrap_or_default();

    let metrics = parse_metrics(&root);
    let controls = parse_controls(&root);
    let presets = parse_presets(&root);
    let chart = parse_chart_section(&root);

    if metrics.is_empty() && chart.is_none() && controls.is_empty() {
        return Err("widget contains neither metrics, chart, nor controls".into());
    }

    let explicit_variant = str_field(&root, &["variant", "style", "chrome"]);
    let frameless = bool_field(&root, &["frameless", "minimal", "inline"]).unwrap_or(false);
    let variant = if frameless
        || explicit_variant
            .as_deref()
            .is_some_and(|v| matches!(v, "minimal" | "clean" | "inline" | "frameless" | "plain"))
    {
        Variant::Minimal
    } else if explicit_variant.as_deref() == Some("card")
        || !metrics.is_empty()
        || !controls.is_empty()
        || !presets.is_empty()
        || !title.is_empty()
    {
        Variant::Card
    } else {
        Variant::Minimal
    };

    Ok(WidgetSpec {
        title,
        subtitle,
        variant,
        metrics,
        chart,
        controls_title,
        presets,
        controls,
        footnote,
    })
}

fn parse_metrics(root: &Value) -> Vec<MetricSpec> {
    let Some(arr) = arr_field(root, &["metrics", "kpis", "stats", "summary"]) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let label = str_field(item, &["label", "name", "title"])?;
            let format = parse_format(item, None);
            let tone = match str_field(item, &["tone", "color", "status", "semantic"])
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "positive" | "success" | "green" | "good" | "up" => MetricTone::Positive,
                "warning" | "warn" | "amber" | "yellow" => MetricTone::Warning,
                "danger" | "negative" | "error" | "red" | "down" => MetricTone::Danger,
                "accent" | "primary" | "blue" | "highlight" => MetricTone::Accent,
                _ => MetricTone::Default,
            };
            let value = if let Some(expr_str) = str_field(item, &["formula", "expr", "expression"])
            {
                let expr = Expr::parse(&expr_str).ok()?;
                MetricValue::Formula(expr)
            } else if let Some(n) = num_field(item, &["value", "val", "number"]) {
                MetricValue::Number(n)
            } else if let Some(s) = str_field(item, &["value", "text", "display"]) {
                if let Ok(expr) = Expr::parse(&s) {
                    if !matches!(expr, Expr::Var(_)) {
                        MetricValue::Formula(expr)
                    } else {
                        MetricValue::Static(s)
                    }
                } else {
                    MetricValue::Static(s)
                }
            } else {
                return None;
            };
            Some(MetricSpec {
                label,
                value,
                format,
                tone,
            })
        })
        .collect()
}

fn parse_chart_section(root: &Value) -> Option<ChartSpec> {
    if let Some(c) = root.get("chart").filter(|v| v.is_object()) {
        return parse_single_chart(c, Some(root));
    }
    if let Some(first) = root
        .get("charts")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    {
        return parse_single_chart(first, Some(root));
    }
    if root.get("series").is_some()
        || root.get("slices").is_some()
        || root.get("data").is_some()
        || root.get("x").is_some()
        || root.get("labels").is_some()
    {
        return parse_single_chart(root, None);
    }
    None
}

fn parse_single_chart(c: &Value, fallback: Option<&Value>) -> Option<ChartSpec> {
    let kind_str = str_field(c, &["type", "kind", "chartType", "chart_type"])
        .or_else(|| fallback.and_then(|f| str_field(f, &["type", "kind", "chartType"])))
        .unwrap_or_else(|| "line".into())
        .to_ascii_lowercase();
    let kind = match kind_str.as_str() {
        "area" | "stacked_area" => ChartKind::Area,
        "bar" | "column" | "grouped_bar" | "bars" => ChartKind::Bar,
        "horizontal_bar" | "hbar" | "bar_horizontal" => ChartKind::HorizontalBar,
        "pie" => ChartKind::Pie,
        "donut" | "doughnut" | "ring" => ChartKind::Donut,
        _ => ChartKind::Line,
    };

    let format = parse_format(c, fallback);
    let x_label = str_field(c, &["xLabel", "x_label", "xTitle", "x_title"]).unwrap_or_default();
    let y_label = str_field(c, &["yLabel", "y_label", "yTitle", "y_title"]).unwrap_or_default();
    let y_min = num_field(c, &["yMin", "y_min", "min"]);
    let y_max = num_field(c, &["yMax", "y_max", "max"]);
    let show_legend = bool_field(c, &["legend", "showLegend", "show_legend"]);
    let plot_height = num_field(c, &["height", "plotHeight", "plot_height"])
        .map(|h| (h as f32).clamp(150.0, 380.0))
        .unwrap_or(match kind {
            ChartKind::Pie | ChartKind::Donut => 210.0,
            ChartKind::HorizontalBar => 200.0,
            _ => 228.0,
        });

    // 支持饼/环图的 `slices` 简写：`[{"label": "股票", "value": 60, "color": "#60a5fa"}, ...]`
    if let Some(slices) = arr_field(c, &["slices", "segments", "items"]) {
        let mut labels = Vec::new();
        let mut exprs = Vec::new();
        for s in slices {
            let label = str_field(s, &["label", "name", "title"]).unwrap_or_default();
            let expr = if let Some(f) = str_field(s, &["formula", "expr"]) {
                Expr::parse(&f).unwrap_or(Expr::Num(0.0))
            } else {
                Expr::Num(num_field(s, &["value", "val", "y"]).unwrap_or(0.0))
            };
            labels.push(label);
            exprs.push(expr);
        }
        if !labels.is_empty() {
            return Some(ChartSpec {
                kind: if matches!(kind, ChartKind::Line) {
                    ChartKind::Donut
                } else {
                    kind
                },
                x_axis: XAxisSource::Labels(labels),
                x_label,
                y_label,
                y_min,
                y_max,
                format,
                series: vec![SeriesSpec {
                    name: str_field(c, &["name", "title"]).unwrap_or_default(),
                    source: SeriesSource::Formulas(exprs),
                    color: None,
                    area: false,
                    dashed: false,
                    dots: None,
                }],
                show_legend,
                plot_height,
            });
        }
    }

    let x_axis = parse_x_axis(c)?;
    let mut series = Vec::new();
    if let Some(arr) = arr_field(c, &["series", "datasets", "lines"]) {
        for (idx, item) in arr.iter().enumerate() {
            if let Some(s) = parse_series(item, idx, kind == ChartKind::Area) {
                series.push(s);
            }
        }
    } else if let Some(vals) = arr_field(c, &["values", "data", "y"]) {
        let nums: Vec<f64> = vals.iter().filter_map(as_f64).collect();
        if !nums.is_empty() {
            series.push(SeriesSpec {
                name: y_label.clone(),
                source: SeriesSource::Static(nums),
                color: str_field(c, &["color"]).and_then(|s| parse_hex_or_named_color(&s)),
                area: kind == ChartKind::Area,
                dashed: false,
                dots: bool_field(c, &["dots", "points", "markers"]),
            });
        }
    }
    if series.is_empty() {
        return None;
    }

    Some(ChartSpec {
        kind,
        x_axis,
        x_label,
        y_label,
        y_min,
        y_max,
        format,
        series,
        show_legend,
        plot_height,
    })
}

fn parse_x_axis(c: &Value) -> Option<XAxisSource> {
    if let Some(xr) = c
        .get("xRange")
        .or_else(|| c.get("x_range"))
        .or_else(|| c.get("domain"))
        .or_else(|| c.get("x").filter(|v| v.is_object()))
    {
        let from = parse_bound(
            xr.get("from")
                .or_else(|| xr.get("min"))
                .or_else(|| xr.get("start")),
        )
        .unwrap_or(RangeBound::Const(0.0));
        let to = parse_bound(
            xr.get("to")
                .or_else(|| xr.get("max"))
                .or_else(|| xr.get("end")),
        )?;
        let step = num_field(xr, &["step", "interval"]).filter(|s| *s > 0.0);
        let points =
            num_field(xr, &["points", "steps", "count"]).map(|n| (n as usize).clamp(2, 120));
        let format = parse_format(xr, None);
        return Some(XAxisSource::Range {
            from,
            to,
            step,
            points,
            format,
        });
    }
    if let Some(arr) = arr_field(c, &["x", "labels", "categories", "xLabels", "x_labels"]) {
        let labels: Vec<String> = arr
            .iter()
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                other => other.to_string(),
            })
            .collect();
        if !labels.is_empty() {
            return Some(XAxisSource::Labels(labels));
        }
    }
    // 未提供 x 但有公式时，默认生成 0..20 步长 1
    Some(XAxisSource::Range {
        from: RangeBound::Const(0.0),
        to: RangeBound::Const(20.0),
        step: Some(1.0),
        points: None,
        format: ValueFormat::default(),
    })
}

fn parse_bound(v: Option<&Value>) -> Option<RangeBound> {
    let v = v?;
    if let Some(n) = as_f64(v) {
        return Some(RangeBound::Const(n));
    }
    if let Some(s) = v.as_str() {
        if let Ok(n) = s.trim().parse::<f64>() {
            return Some(RangeBound::Const(n));
        }
        return Expr::parse(s).ok().map(RangeBound::Formula);
    }
    None
}

fn parse_series(item: &Value, idx: usize, chart_is_area: bool) -> Option<SeriesSpec> {
    let name = str_field(item, &["name", "label", "title"])
        .unwrap_or_else(|| format!("Series {}", idx + 1));
    let color =
        str_field(item, &["color", "stroke", "fill"]).and_then(|s| parse_hex_or_named_color(&s));
    let area =
        bool_field(item, &["area", "fillArea", "shaded"]).unwrap_or(chart_is_area && idx == 0);
    let dashed = bool_field(item, &["dashed", "dash"]).unwrap_or(false);
    let dots = bool_field(item, &["dots", "points", "markers", "showDots"]);

    if let Some(expr_str) = str_field(item, &["formula", "expr", "expression", "fn"]) {
        let expr = Expr::parse(&expr_str).ok()?;
        return Some(SeriesSpec {
            name,
            source: SeriesSource::Formula(expr),
            color,
            area,
            dashed,
            dots,
        });
    }
    if let Some(arr) = arr_field(item, &["values", "data", "y"]) {
        let mut all_num = Vec::with_capacity(arr.len());
        let mut any_expr = false;
        let mut exprs = Vec::with_capacity(arr.len());
        for v in arr {
            if let Some(n) = as_f64(v) {
                all_num.push(n);
                exprs.push(Expr::Num(n));
            } else if let Some(s) = v.as_str().and_then(|s| Expr::parse(s).ok()) {
                any_expr = true;
                exprs.push(s);
            }
        }
        if any_expr && !exprs.is_empty() {
            return Some(SeriesSpec {
                name,
                source: SeriesSource::Formulas(exprs),
                color,
                area,
                dashed,
                dots,
            });
        }
        if !all_num.is_empty() {
            return Some(SeriesSpec {
                name,
                source: SeriesSource::Static(all_num),
                color,
                area,
                dashed,
                dots,
            });
        }
    }
    None
}

fn parse_controls(root: &Value) -> Vec<ControlSpec> {
    let Some(arr) = arr_field(
        root,
        &["controls", "sliders", "parameters", "params", "inputs"],
    ) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let id = str_field(item, &["id", "key", "var", "name"])
                .unwrap_or_else(|| format!("param_{idx}"));
            let label = str_field(item, &["label", "title", "name"]).unwrap_or_else(|| id.clone());
            let kind_str = str_field(item, &["type", "kind"])
                .unwrap_or_else(|| "slider".into())
                .to_ascii_lowercase();
            let kind = match kind_str.as_str() {
                "toggle" | "checkbox" | "switch" | "bool" => ControlKind::Toggle {
                    default: bool_field(item, &["default", "value", "checked"]).unwrap_or(false),
                },
                "segment" | "select" | "radio" | "choice" => {
                    let options: Vec<(String, f64)> =
                        arr_field(item, &["options", "choices", "items"])?
                            .iter()
                            .enumerate()
                            .filter_map(|(oi, opt)| {
                                if let Some(s) = opt.as_str() {
                                    Some((s.to_owned(), oi as f64))
                                } else {
                                    let l = str_field(opt, &["label", "name", "title"])?;
                                    let v = num_field(opt, &["value", "val"]).unwrap_or(oi as f64);
                                    Some((l, v))
                                }
                            })
                            .collect();
                    if options.is_empty() {
                        return None;
                    }
                    let default =
                        num_field(item, &["default", "value"]).unwrap_or_else(|| options[0].1);
                    ControlKind::Segment { options, default }
                }
                _ => {
                    let min = num_field(item, &["min", "from"]).unwrap_or(0.0);
                    let mut max = num_field(item, &["max", "to"]).unwrap_or(100.0);
                    if max <= min {
                        max = min + 1.0;
                    }
                    let step = num_field(item, &["step", "interval"])
                        .filter(|s| *s > 0.0)
                        .unwrap_or_else(|| ((max - min) / 100.0).max(0.01));
                    let default = num_field(item, &["default", "value", "initial"])
                        .unwrap_or((min + max) * 0.5)
                        .clamp(min, max);
                    let format = parse_format(item, None);
                    ControlKind::Slider {
                        min,
                        max,
                        step,
                        default,
                        format,
                    }
                }
            };
            Some(ControlSpec { id, label, kind })
        })
        .collect()
}

fn parse_presets(root: &Value) -> Vec<PresetSpec> {
    let Some(arr) = arr_field(root, &["presets", "scenarios"]) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let label = str_field(item, &["label", "name", "title"])?;
            let map = item
                .get("values")
                .or_else(|| item.get("params"))
                .and_then(Value::as_object)?;
            let values: Vec<(String, f64)> = map
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), as_f64(v)?)))
                .collect();
            (!values.is_empty()).then_some(PresetSpec { label, values })
        })
        .collect()
}

fn parse_format(v: &Value, fallback: Option<&Value>) -> ValueFormat {
    let prefix = str_field(v, &["prefix", "currency", "yPrefix", "y_prefix"])
        .or_else(|| fallback.and_then(|f| str_field(f, &["prefix", "currency", "yPrefix"])))
        .unwrap_or_default();
    let suffix = str_field(v, &["suffix", "unit", "ySuffix", "y_suffix"])
        .or_else(|| fallback.and_then(|f| str_field(f, &["suffix", "unit", "ySuffix"])))
        .unwrap_or_default();
    let decimals = num_field(v, &["decimals", "precision"])
        .or_else(|| fallback.and_then(|f| num_field(f, &["decimals", "precision"])))
        .map(|n| (n.round().clamp(0.0, 6.0)) as usize);
    ValueFormat {
        prefix,
        suffix,
        decimals,
    }
}

fn str_field(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| {
        v.get(*k)
            .and_then(Value::as_str)
            .map(|s| s.trim().to_owned())
    })
}

fn num_field(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| v.get(*k).and_then(as_f64))
}

fn bool_field(v: &Value, keys: &[&str]) -> Option<bool> {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_bool))
}

fn arr_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Vec<Value>> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_array))
}

fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|n| n.is_finite())
}

pub fn parse_hex_or_named_color(raw: &str) -> Option<u32> {
    let s = raw.trim();
    if s.starts_with('#') {
        return mochi_core::color::parse_hex_rgb(s);
    }
    match s.to_ascii_lowercase().as_str() {
        "blue" | "sky" | "lightblue" => Some(0x60a5fa),
        "green" | "emerald" | "positive" => Some(0x22c55e),
        "yellow" | "gold" => Some(0xfacc15),
        "amber" | "orange" => Some(0xf59e0b),
        "pink" | "coral" | "rose" => Some(0xf472b6),
        "red" | "danger" => Some(0xef4444),
        "purple" | "violet" | "lavender" => Some(0xa78bfa),
        "cyan" | "teal" => Some(0x22d3ee),
        "indigo" => Some(0x818cf8),
        "slate" | "gray" | "grey" => Some(0x94a3b8),
        _ => None,
    }
}
