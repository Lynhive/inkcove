//! Skia 回放辅助类型。
//!
//! 这里**不再镜像 `DrawCmd`**：真实层已经有一份完整的 `crate::ui::draw::DrawCmd`，
//! 回放直接对它写 `match`，镜像 + converter 只会让两边漂移。本模块只放回放循环和
//! 字体层共享的小结构：颜色/画笔、字体请求解析、字形缓存键、SVG 弧线采样、统计。

use skia_safe::{Color, Paint, PaintStyle, RRect, Rect as SkRect};

use crate::ui::draw::{Align, TextStyle};
use crate::ui::text::Emphasis;

/// 本地 `Rect` → Skia `Rect`。两个类型都是 ltrb；集中在这里做坐标桥接，
/// 回放层不需要再写 `SkRect::new(left, top, right, bottom)`。
impl From<crate::ui::layout::Rect> for SkRect {
    fn from(rect: crate::ui::layout::Rect) -> Self {
        SkRect::new(rect.left, rect.top, rect.right, rect.bottom)
    }
}

/// 指令层颜色是 `0xRRGGBB`（无 alpha），alpha 永远是独立字段，不能塞进高字节。
pub fn color(rgb: u32) -> Color {
    Color::from_rgb(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

pub fn fill_paint(rgb: u32, alpha: f32, anti_alias: bool) -> Paint {
    let mut paint = Paint::default();
    paint.set_color(color(rgb));
    if alpha < 1.0 {
        // N32 premul surface + unpremul Paint：Skia 绘制时自己预乘。
        paint.set_alpha_f(alpha.clamp(0.0, 1.0));
    }
    paint.set_anti_alias(anti_alias);
    paint.set_style(PaintStyle::Fill);
    paint
}

pub fn stroke_paint(rgb: u32, alpha: f32, width: f32, anti_alias: bool) -> Paint {
    let mut paint = fill_paint(rgb, alpha, anti_alias);
    paint.set_style(PaintStyle::Stroke);
    paint.set_stroke_width(width.max(0.01));
    paint.set_stroke_cap(skia_safe::PaintCap::Round);
    paint.set_stroke_join(skia_safe::PaintJoin::Round);
    paint
}

/// D2D 会把圆角半径夹到短边一半，Skia 的 SkRRect 不会，必须自己夹。
pub fn rrect(rect: crate::ui::layout::Rect, radius: f32) -> RRect {
    let r = radius
        .max(0.0)
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0);
    RRect::new_rect_xy(SkRect::from(rect), r, r)
}

pub fn aligned_x(rect: crate::ui::layout::Rect, align: Align, width: f32) -> f32 {
    match align {
        Align::Leading => rect.left,
        Align::Center => rect.left + (rect.width() - width) / 2.0,
        Align::Trailing => rect.right - width,
    }
}

/// 回放选项。`dpi` 只在整帧入口 `canvas.scale` 用一次。
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub dpi: f32,
    pub anti_alias: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            dpi: 1.0,
            anti_alias: true,
        }
    }
}

/// 回放统计：诊断 + CLI 汇报用，不参与绘制。
#[derive(Debug, Default, Clone)]
pub struct ReplayStats {
    pub texts: u64,
    pub glyphs: u64,
    pub shape_cache_hits: u64,
    pub shape_cache_misses: u64,
    pub images_decoded: u64,
    pub missing_glyph_chars: u64,
    /// 未配平的裁剪栈 / 透明度层（每帧清零）。
    pub clips_unbalanced: u64,
    pub opacity_unbalanced: u64,
}

/// 字体角色。对应 Windows 版 `gfx/fonts.rs::create_format` 里的 family 选择：
/// UI / 文档 / 代码。Linux 上 UI 与文档暂时共用同一 sans 链（Noto Sans CJK SC），
/// 代码走 mono 链；以后要加衬线文档字体只需给 `Document` 单独一条链。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FamilyRole {
    Ui,
    Document,
    Code,
    /// `DrawCmd::FontText` 的显式家族名。
    Explicit(String),
}

/// 一次成形的字体请求。`size_bits` 用 `f32::to_bits` 是让结构可 `Hash`（缓存键）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontRequest {
    pub role: FamilyRole,
    pub size_bits: u32,
    pub weight: u16,
    pub italic: bool,
}

impl FontRequest {
    pub fn new(role: FamilyRole, size: f32, weight: u16, italic: bool) -> Self {
        Self {
            role,
            size_bits: size.to_bits(),
            weight,
            italic,
        }
    }

    pub fn size(&self) -> f32 {
        f32::from_bits(self.size_bits)
    }
}

impl FontRequest {
    /// 缓存键（与 `FontRequest` 等价，单独命名便于阅读）。
    pub fn key(&self) -> String {
        let role = match &self.role {
            FamilyRole::Ui => "ui".to_string(),
            FamilyRole::Document => "doc".to_string(),
            FamilyRole::Code => "code".to_string(),
            FamilyRole::Explicit(name) => format!("family:{name}"),
        };
        format!(
            "{role}/{}/{}",
            self.size_bits,
            if self.italic { "i" } else { "n" },
        ) + &format!("/w{}", self.weight)
    }
}

/// 由真实 `TextStyle` + `Emphasis` 解析字体请求。**测量与绘制必须共用这一张表**，
/// 否则 layout 的 advance 和绘制出来的宽度会不一致。
///
/// 口径抄自 Windows 基线 `mochi-app/src/gfx/fonts.rs::create_format`：
/// - 基础字重：Ai 1..=4 → 650；DocumentTitle → 700；Title/Large/Display/Metric → 600；
///   Heading1..6 → `editor_preferences.heading_weight[i]`；其余 400。
/// - 强调：Bold/BoldItalic（或 Styled flags&1）→ 700；Italic/BoldItalic（或 flags&2）→ 斜体。
/// - 行内代码：代码族，AI 正文里再乘 0.9；行内公式：字号乘 `text::math_scale`。
pub fn font_request(style: TextStyle, emphasis: Emphasis) -> FontRequest {
    let emphasis = emphasis.font_emphasis();
    let base = emphasis.base();
    let mut size = style.font_size();
    let mut role = role_for_style(style);
    if base == Emphasis::Code {
        role = FamilyRole::Code;
        if matches!(style, TextStyle::Ai { .. }) {
            size *= 0.9;
        }
    } else if base == Emphasis::Math {
        size *= crate::ui::text::math_scale(style);
    }
    let bold = matches!(base, Emphasis::Bold | Emphasis::BoldItalic);
    let italic = matches!(base, Emphasis::Italic | Emphasis::BoldItalic);
    FontRequest::new(
        role,
        size,
        if bold { 700 } else { base_weight(style) },
        italic,
    )
}

pub fn base_weight(style: TextStyle) -> u16 {
    match style {
        TextStyle::Ai { kind: 1..=4, .. } => 650,
        TextStyle::DocumentTitle => 700,
        TextStyle::Title | TextStyle::Large | TextStyle::Display | TextStyle::Metric => 600,
        TextStyle::Heading1 => heading_weight(0),
        TextStyle::Heading2 => heading_weight(1),
        TextStyle::Heading3 => heading_weight(2),
        TextStyle::Heading4 => heading_weight(3),
        TextStyle::Heading5 => heading_weight(4),
        TextStyle::Heading6 => heading_weight(5),
        _ => 400,
    }
}

fn heading_weight(index: usize) -> u16 {
    crate::ui::editor_preferences::current()
        .heading_weight
        .get(index)
        .copied()
        .unwrap_or(700)
        .clamp(1, 1000) as u16
}

pub fn role_for_style(style: TextStyle) -> FamilyRole {
    match style {
        TextStyle::Ai { kind: 5, .. } => FamilyRole::Code,
        TextStyle::Mono | TextStyle::DocumentMono | TextStyle::Clock => FamilyRole::Code,
        TextStyle::Document
        | TextStyle::DocumentTitle
        | TextStyle::Heading1
        | TextStyle::Heading2
        | TextStyle::Heading3
        | TextStyle::Heading4
        | TextStyle::Heading5
        | TextStyle::Heading6
        | TextStyle::Table => FamilyRole::Document,
        _ => FamilyRole::Ui,
    }
}

/// `Text` 强调的前景色/背景色覆盖（与 Windows 基线一致：只认 `Styled` 的 fg/bg，
/// `Link` 沿用调用方给的 color）。
pub fn emphasis_fg(emphasis: Emphasis, color: u32) -> u32 {
    match emphasis {
        Emphasis::Styled { fg: Some(fg), .. } => fg,
        _ => color,
    }
}

pub fn emphasis_bg(emphasis: Emphasis) -> Option<u32> {
    match emphasis {
        Emphasis::Styled { bg: Some(bg), .. } => Some(bg),
        _ => None,
    }
}

/// `Styled.flags` 的 4/8 位：下划线 / 删除线（与 Windows 基线同一位定义）。
pub fn emphasis_lines(emphasis: Emphasis) -> (bool, bool) {
    match emphasis {
        Emphasis::Styled { flags, .. } => (flags & 4 != 0, flags & 8 != 0),
        _ => (false, false),
    }
}

/// SVG 端点式椭圆弧（`PathCmd::ArcTo`）采样成折线。
///
/// Skia 的 `PathBuilder::arc_to` 是「圆心角 + 椭圆框」形式，而 SVG 给的是端点式
/// （W3C SVG 1.1 附录 F.6 参数化）。这里做端点→圆心转换后按 ~10° 采样成折线，
/// 视觉上与基线 WIC/D2D 的弧一致（lucide 图标的弧都是小半径装饰弧）。
pub fn svg_arc_points(
    from: (f32, f32),
    rx: f32,
    ry: f32,
    rotation_deg: f32,
    large: bool,
    sweep: bool,
    to: (f32, f32),
) -> Vec<(f32, f32)> {
    let (x1, y1) = from;
    let (x2, y2) = to;
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-6 || ry < 1e-6 || (x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6 {
        return vec![to];
    }
    let phi = rotation_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx2 = (x1 - x2) / 2.0;
    let dy2 = (y1 - y2) / 2.0;
    let x1p = cos_phi * dx2 + sin_phi * dy2;
    let y1p = -sin_phi * dx2 + cos_phi * dy2;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let numerator = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let denominator = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let coefficient = if denominator <= 0.0 {
        0.0
    } else {
        let sign = if large == sweep { -1.0 } else { 1.0 };
        sign * (numerator.max(0.0) / denominator).sqrt()
    };
    let cxp = coefficient * rx * y1p / ry;
    let cyp = -coefficient * ry * x1p / rx;
    let cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) / 2.0;
    let theta1 = ((y1p - cyp) / ry).atan2((x1p - cxp) / rx);
    let theta2 = ((-y1p - cyp) / ry).atan2((-x1p - cxp) / rx);
    let mut delta = theta2 - theta1;
    use std::f32::consts::{PI, TAU};
    if !sweep && delta > 0.0 {
        delta -= TAU;
    } else if sweep && delta < 0.0 {
        delta += TAU;
    }
    let steps = ((delta.abs() / (PI / 18.0)).ceil() as usize).clamp(2, 64);
    let mut points = Vec::with_capacity(steps);
    for index in 1..=steps {
        let theta = theta1 + delta * index as f32 / steps as f32;
        let (sin_theta, cos_theta) = theta.sin_cos();
        let x = cx + rx * cos_phi * cos_theta - ry * sin_phi * sin_theta;
        let y = cy + rx * sin_phi * cos_theta + ry * cos_phi * sin_theta;
        points.push((x, y));
    }
    points
}

/// 图片路径是不是远程 URL（占位文案用，与 Windows 基线同判据）。
pub fn is_remote_source(src: &str) -> bool {
    src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:")
}
