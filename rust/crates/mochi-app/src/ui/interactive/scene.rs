//! 画布场景：保存页面脚本画出的多边形与文字，由渲染后端按矢量回放。
//!
//! 脚本端已把曲线展平并变换到画布像素坐标；这里只解码颜色、限制总量。
//! 整块清空（`clearRect` 覆盖画布）会丢弃之前的指令，因此逐帧重绘的动画不会累积。
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

/// 单个画布最多保留的指令数。超过时丢弃最早的指令，避免不清屏的轨迹动画无限增长。
pub const MAX_OPS: usize = 30_000;

/// 不透明 RGB 加独立的透明度。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub rgb: u32,
    pub alpha: f32,
}

/// 线性渐变画刷（画布像素坐标，随路径一同按目标框等比缩放）。
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    pub start: (f32, f32),
    pub end: (f32, f32),
    pub stops: Vec<(f32, Paint)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub color: Paint,
    pub offset: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Baseline {
    Alphabetic,
    Top,
    Middle,
    Bottom,
}

pub type Path = Vec<(f32, f32)>;

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Fill {
        paths: Vec<Path>,
        paint: Paint,
        gradient: Option<LinearGradient>,
        even_odd: bool,
        shadow: Option<Shadow>,
    },
    Stroke {
        paths: Vec<Path>,
        paint: Paint,
        gradient: Option<LinearGradient>,
        width: f32,
        cap: Cap,
        join: Join,
        dash: Vec<f32>,
        shadow: Option<Shadow>,
    },
    Text {
        text: String,
        x: f32,
        y: f32,
        size: f32,
        paint: Paint,
        align: TextAlign,
        baseline: Baseline,
        bold: bool,
        mono: bool,
        max_width: f32,
        shadow: Option<Shadow>,
    },
    /// 局部 `clearRect`：清除画布像素。
    Clear { x: f32, y: f32, w: f32, h: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// Stable across copy-on-write snapshots; DOM ids are only local to a page.
    pub identity: u64,
    pub canvas_rev: u64,
    pub ops: Vec<Op>,
    size: Option<(f32, f32)>,
}

impl Default for Scene {
    fn default() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            identity: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            canvas_rev: 0,
            ops: Vec::new(),
            size: None,
        }
    }
}

impl Scene {
    /// A full reset needs no copy of the previous frame's retained path data.
    pub fn submit_shared(
        scene: &mut std::sync::Arc<Self>,
        reset: bool,
        ops: &[Value],
        size: (f32, f32),
    ) -> bool {
        let resized = scene.size != Some(size);
        if (reset || resized) && std::sync::Arc::strong_count(scene) > 1 {
            let mut next = Self {
                identity: scene.identity,
                canvas_rev: scene.canvas_rev,
                ops: Vec::new(),
                size: Some(size),
            };
            let changed = next.submit_inner(false, ops, resized || !scene.ops.is_empty());
            if changed {
                *scene = std::sync::Arc::new(next);
            }
            return changed;
        }
        std::sync::Arc::make_mut(scene).submit(reset, ops, size)
    }

    /// 合并脚本一帧的输出；`reset` 表示脚本清空过整块画布。
    pub fn apply(&mut self, reset: bool, ops: &[Value]) -> bool {
        self.submit_inner(reset, ops, false)
    }

    /// Canvas dimensions travel with submissions, so an empty resized canvas invalidates too.
    pub fn submit(&mut self, reset: bool, ops: &[Value], size: (f32, f32)) -> bool {
        let resized = self.size != Some(size);
        self.size = Some(size);
        self.submit_inner(reset || resized, ops, resized)
    }

    fn submit_inner(&mut self, reset: bool, ops: &[Value], resized: bool) -> bool {
        let mut changed = resized || (reset && !self.ops.is_empty());
        if reset {
            self.ops.clear();
        }
        for op in ops.iter().filter_map(decode) {
            self.ops.push(op);
            changed = true;
        }
        if self.ops.len() > MAX_OPS {
            let excess = self.ops.len() - MAX_OPS;
            self.ops.drain(..excess);
        }
        if changed {
            self.canvas_rev = self.canvas_rev.wrapping_add(1);
        }
        changed
    }
}

fn num(v: Option<&Value>) -> f32 {
    v.and_then(Value::as_f64).unwrap_or(0.0) as f32
}

fn finite(v: f32) -> bool {
    v.is_finite() && v.abs() < 1.0e7
}

fn paint(color: Option<&Value>, global_alpha: Option<&Value>) -> Option<Paint> {
    let (rgb, alpha) = parse_color(color?.as_str()?)?;
    let alpha = alpha * global_alpha.and_then(Value::as_f64).unwrap_or(1.0) as f32;
    (alpha > 0.0).then_some(Paint {
        rgb,
        alpha: alpha.min(1.0),
    })
}

fn gradient(v: Option<&Value>, global_alpha: Option<&Value>) -> Option<LinearGradient> {
    let a = v?.as_array()?;
    if a.len() < 5 {
        return None;
    }
    let (x0, y0, x1, y1) = (num(a.first()), num(a.get(1)), num(a.get(2)), num(a.get(3)));
    if !finite(x0) || !finite(y0) || !finite(x1) || !finite(y1) {
        return None;
    }
    let ga = global_alpha.and_then(Value::as_f64).unwrap_or(1.0) as f32;
    if ga <= 0.0 {
        return None;
    }
    let raw_stops = a.get(4)?.as_array()?;
    let mut stops: Vec<(f32, Paint)> = raw_stops
        .iter()
        .filter_map(|item| {
            let pair = item.as_array()?;
            let pos = num(pair.first()).clamp(0.0, 1.0);
            let (rgb, alpha) = parse_color(pair.get(1)?.as_str()?)?;
            Some((
                pos,
                Paint {
                    rgb,
                    alpha: (alpha * ga).clamp(0.0, 1.0),
                },
            ))
        })
        .collect();
    if stops.len() < 2 {
        return None;
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(LinearGradient {
        start: (x0, y0),
        end: (x1, y1),
        stops,
    })
}

fn shadow(v: Option<&Value>) -> Option<Shadow> {
    let a = v?.as_array()?;
    let (rgb, alpha) = parse_color(a.get(1)?.as_str()?)?;
    (alpha > 0.0).then_some(Shadow {
        blur: num(a.first()).clamp(0.0, 200.0),
        color: Paint { rgb, alpha },
        offset: (num(a.get(2)), num(a.get(3))),
    })
}

fn paths(v: Option<&Value>, min_points: usize) -> Vec<Path> {
    let Some(list) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|path| {
            let flat = path.as_array()?;
            let points: Path = flat
                .chunks_exact(2)
                .map(|p| (num(p.first()), num(p.get(1))))
                .filter(|(x, y)| finite(*x) && finite(*y))
                .collect();
            (points.len() >= min_points).then_some(points)
        })
        .collect()
}

fn decode(v: &Value) -> Option<Op> {
    let a = v.as_array()?;
    match a.first()?.as_str()? {
        "f" => {
            let paths = paths(a.get(4), 3);
            (!paths.is_empty()).then_some(())?;
            let grad = gradient(a.get(6), a.get(2));
            let solid = paint(a.get(1), a.get(2))
                .or_else(|| grad.as_ref().and_then(|g| g.stops.first().map(|(_, p)| *p)))?;
            Some(Op::Fill {
                paths,
                paint: solid,
                gradient: grad,
                even_odd: a.get(3).and_then(Value::as_i64) == Some(1),
                shadow: shadow(a.get(5)),
            })
        }
        "s" => {
            let paths = paths(a.get(4), 2);
            (!paths.is_empty()).then_some(())?;
            let width = num(a.get(3));
            (width > 0.0 && finite(width)).then_some(())?;
            let grad = gradient(a.get(9), a.get(2));
            let solid = paint(a.get(1), a.get(2))
                .or_else(|| grad.as_ref().and_then(|g| g.stops.first().map(|(_, p)| *p)))?;
            Some(Op::Stroke {
                paths,
                paint: solid,
                gradient: grad,
                width: width.min(1000.0),
                cap: match a.get(5).and_then(Value::as_str) {
                    Some("round") => Cap::Round,
                    Some("square") => Cap::Square,
                    _ => Cap::Butt,
                },
                join: match a.get(6).and_then(Value::as_str) {
                    Some("round") => Join::Round,
                    Some("bevel") => Join::Bevel,
                    _ => Join::Miter,
                },
                dash: a
                    .get(7)
                    .and_then(Value::as_array)
                    .map(|d| d.iter().map(|v| num(Some(v)).max(0.0)).collect())
                    .filter(|d: &Vec<f32>| d.iter().any(|v| *v > 0.0))
                    .unwrap_or_default(),
                shadow: shadow(a.get(8)),
            })
        }
        "t" => {
            let text = a.get(1)?.as_str()?.to_owned();
            let (x, y, size) = (num(a.get(2)), num(a.get(3)), num(a.get(4)));
            (!text.is_empty() && finite(x) && finite(y) && size > 0.5).then_some(())?;
            Some(Op::Text {
                text,
                x,
                y,
                size: size.min(400.0),
                paint: paint(a.get(5), a.get(6))?,
                align: match a.get(7).and_then(Value::as_i64) {
                    Some(1) => TextAlign::Center,
                    Some(2) => TextAlign::Right,
                    _ => TextAlign::Left,
                },
                baseline: match a.get(8).and_then(Value::as_i64) {
                    Some(1) => Baseline::Top,
                    Some(2) => Baseline::Middle,
                    Some(3) => Baseline::Bottom,
                    _ => Baseline::Alphabetic,
                },
                bold: a.get(9).and_then(Value::as_i64) == Some(1),
                max_width: num(a.get(10)).max(0.0),
                shadow: shadow(a.get(11)),
                mono: a.get(12).and_then(Value::as_i64) == Some(1),
            })
        }
        "c" => {
            let (x, y, w, h) = (num(a.get(1)), num(a.get(2)), num(a.get(3)), num(a.get(4)));
            (finite(x) && finite(y) && w > 0.0 && h > 0.0).then_some(Op::Clear { x, y, w, h })
        }
        _ => None,
    }
}

// ---------- CSS 颜色 ----------

const NAMED: &[(&str, u32)] = &[
    ("black", 0x000000),
    ("white", 0xFFFFFF),
    ("red", 0xFF0000),
    ("green", 0x008000),
    ("blue", 0x0000FF),
    ("yellow", 0xFFFF00),
    ("orange", 0xFFA500),
    ("purple", 0x800080),
    ("gray", 0x808080),
    ("grey", 0x808080),
    ("silver", 0xC0C0C0),
    ("maroon", 0x800000),
    ("olive", 0x808000),
    ("lime", 0x00FF00),
    ("aqua", 0x00FFFF),
    ("cyan", 0x00FFFF),
    ("teal", 0x008080),
    ("navy", 0x000080),
    ("fuchsia", 0xFF00FF),
    ("magenta", 0xFF00FF),
    ("pink", 0xFFC0CB),
    ("hotpink", 0xFF69B4),
    ("deeppink", 0xFF1493),
    ("brown", 0xA52A2A),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("indigo", 0x4B0082),
    ("violet", 0xEE82EE),
    ("orchid", 0xDA70D6),
    ("plum", 0xDDA0DD),
    ("coral", 0xFF7F50),
    ("salmon", 0xFA8072),
    ("tomato", 0xFF6347),
    ("orangered", 0xFF4500),
    ("darkorange", 0xFF8C00),
    ("crimson", 0xDC143C),
    ("firebrick", 0xB22222),
    ("darkred", 0x8B0000),
    ("chocolate", 0xD2691E),
    ("sienna", 0xA0522D),
    ("peru", 0xCD853F),
    ("tan", 0xD2B48C),
    ("wheat", 0xF5DEB3),
    ("beige", 0xF5F5DC),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("turquoise", 0x40E0D0),
    ("skyblue", 0x87CEEB),
    ("lightblue", 0xADD8E6),
    ("steelblue", 0x4682B4),
    ("royalblue", 0x4169E1),
    ("dodgerblue", 0x1E90FF),
    ("deepskyblue", 0x00BFFF),
    ("cornflowerblue", 0x6495ED),
    ("cadetblue", 0x5F9EA0),
    ("midnightblue", 0x191970),
    ("darkblue", 0x00008B),
    ("slateblue", 0x6A5ACD),
    ("mediumpurple", 0x9370DB),
    ("rebeccapurple", 0x663399),
    ("darkgreen", 0x006400),
    ("forestgreen", 0x228B22),
    ("seagreen", 0x2E8B57),
    ("limegreen", 0x32CD32),
    ("lightgreen", 0x90EE90),
    ("springgreen", 0x00FF7F),
    ("yellowgreen", 0x9ACD32),
    ("lightgray", 0xD3D3D3),
    ("lightgrey", 0xD3D3D3),
    ("darkgray", 0xA9A9A9),
    ("darkgrey", 0xA9A9A9),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("gainsboro", 0xDCDCDC),
    ("whitesmoke", 0xF5F5F5),
    ("snow", 0xFFFAFA),
    ("ghostwhite", 0xF8F8FF),
    ("aliceblue", 0xF0F8FF),
    ("azure", 0xF0FFFF),
    ("honeydew", 0xF0FFF0),
    ("mintcream", 0xF5FFFA),
    ("linen", 0xFAF0E6),
    ("seashell", 0xFFF5EE),
    ("mistyrose", 0xFFE4E1),
];

/// 解析 CSS 颜色：`#rgb[a]`、`#rrggbb[aa]`、`rgb()/rgba()`、`hsl()/hsla()` 与常用颜色名。
pub fn parse_color(text: &str) -> Option<(u32, f32)> {
    let s = text.trim().to_ascii_lowercase();
    if s == "transparent" {
        return Some((0, 0.0));
    }
    if let Some(hex) = s.strip_prefix('#') {
        let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
        let pair = |i: usize| digits[i] * 16 + digits[i + 1];
        return match digits.len() {
            3 | 4 => {
                let rgb = digits[..3].iter().fold(0, |acc, d| (acc << 8) | (d * 17));
                let alpha = digits.get(3).map_or(1.0, |a| (a * 17) as f32 / 255.0);
                Some((rgb, alpha))
            }
            6 | 8 => {
                let rgb = (pair(0) << 16) | (pair(2) << 8) | pair(4);
                let alpha = if digits.len() == 8 {
                    pair(6) as f32 / 255.0
                } else {
                    1.0
                };
                Some((rgb, alpha))
            }
            _ => None,
        };
    }
    if let Some((name, args)) = s.split_once('(') {
        let args = args.strip_suffix(')')?;
        let parts: Vec<&str> = args
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        let alpha = parts.get(3).map_or(Some(1.0), |a| channel(a, 1.0))?;
        return match name.trim() {
            "rgb" | "rgba" if parts.len() >= 3 => {
                let c =
                    |i: usize| channel(parts[i], 255.0).map(|v| v.round().clamp(0.0, 255.0) as u32);
                Some(((c(0)? << 16) | (c(1)? << 8) | c(2)?, alpha.clamp(0.0, 1.0)))
            }
            "hsl" | "hsla" if parts.len() >= 3 => {
                let h = parts[0].trim_end_matches("deg").parse::<f32>().ok()?;
                let sat = channel(parts[1], 1.0)?.clamp(0.0, 1.0);
                let light = channel(parts[2], 1.0)?.clamp(0.0, 1.0);
                Some((hsl(h, sat, light), alpha.clamp(0.0, 1.0)))
            }
            _ => None,
        };
    }
    NAMED
        .iter()
        .find(|(name, _)| *name == s)
        .map(|(_, rgb)| (*rgb, 1.0))
}

/// 百分比按 `scale` 换算；纯数字原样返回（rgb 分量 0–255、alpha 0–1）。
fn channel(text: &str, scale: f32) -> Option<f32> {
    match text.strip_suffix('%') {
        Some(p) => p.parse::<f32>().ok().map(|v| v / 100.0 * scale),
        None => text.parse::<f32>().ok(),
    }
}

fn hsl(h: f32, s: f32, l: f32) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let v = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (v(r) << 16) | (v(g) << 8) | v(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canvas_identity_and_revision_follow_submissions() {
        let mut scene = Scene::default();
        assert_ne!(scene.identity, Scene::default().identity);
        assert_eq!(scene.clone().identity, scene.identity);
        assert!(scene.submit(true, &[], (100.0, 50.0)));
        let revision = scene.canvas_rev;
        assert!(!scene.submit(false, &[], (100.0, 50.0)));
        assert!(!scene.submit(true, &[], (100.0, 50.0)));
        assert!(!scene.submit(false, &[json!(["unknown"])], (100.0, 50.0)));
        assert_eq!(scene.canvas_rev, revision);
        assert!(scene.submit(false, &[json!(["c", 1, 2, 3, 4])], (100.0, 50.0)));
        assert_eq!(scene.canvas_rev, revision + 1);
        assert!(scene.submit(true, &[], (100.0, 50.0)));
        assert!(scene.ops.is_empty());
        assert_eq!(scene.canvas_rev, revision + 2);
        assert!(scene.submit(true, &[], (200.0, 50.0)));
        assert_eq!(scene.canvas_rev, revision + 3);
    }

    #[test]
    fn reset_snapshot_keeps_identity_without_changing_retained_frame() {
        let mut scene = std::sync::Arc::new(Scene::default());
        assert!(Scene::submit_shared(
            &mut scene,
            false,
            &[json!(["c", 0, 0, 1, 1])],
            (10.0, 10.0)
        ));
        let old = scene.clone();
        assert!(Scene::submit_shared(&mut scene, true, &[], (10.0, 10.0)));
        assert_eq!(scene.identity, old.identity);
        assert_eq!(scene.canvas_rev, old.canvas_rev + 1);
        assert!(scene.ops.is_empty());
        assert_eq!(old.ops.len(), 1);
    }
}
