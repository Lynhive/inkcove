//! DrawList → Skia CPU 光栅 → PNG（Linux headless 渲染后端 L05）。
//!
//! 与 Windows 基线 `mochi-app/src/gfx.rs` 的对应关系：每个 `DrawCmd` 变体在这里
//! 有一条 Skia 实现（没有 Canvas 变体：真实指令层已删掉它）。差异集中在文字：
//! 基线用 DWrite 的「单行文本 + 段落居中」，这里用「rustybuzz 成形 + draw_glyphs_at
//! + 段落居中求基线」，见 `text_baseline`。
//!
//! 坐标系：整帧只在 `replay_to_png` 里 `canvas.scale(dpi)` 一次，之后所有指令都用
//! 逻辑像素回放；输出像素宽 = 调用方给的 `width_px`（= round(width×dpi)）。

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use anyhow::{Context, Result};
use skia_safe::{
    canvas::SrcRectConstraint, gradient, surfaces, AlphaType, ColorType, Data, EncodedImageFormat,
    Image, ImageInfo, Paint, PathBuilder, PathEffect, PathFillType, Point, Rect as SkRect,
    SamplingOptions,
};

use crate::render::fonts::{FontManager, ShapedText};
use crate::render::skia_cmd::{
    self, aligned_x, color, fill_paint, rrect, stroke_paint, FamilyRole, FontRequest,
    RenderOptions, ReplayStats,
};
use crate::ui::draw::{Align, DrawCmd, DrawList, TextStyle};
use crate::ui::icons::{self, Icon, IconFill, PathCmd, ShapeStyle, STROKE_WIDTH, VIEW_BOX};
use crate::ui::layout::Rect;
use crate::ui::measurement::Shape;
use crate::ui::text::Emphasis;

struct CachedShape {
    measurement: Rc<Shape>,
    glyphs: ShapedText,
}

/// 成形缓存键：**文本内容 + 字体请求**。只按请求做键会把不同文本混成同一份字形
/// （第一版踩过：两段 14px 常规文本互相顶替）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    request: FontRequest,
}

/// Skia 回放后端。持有字体管理器与三层缓存（成形 / 图片 / 数学位图告警）。
pub struct SkiaReplay {
    fonts: FontManager,
    images: HashMap<String, Option<Image>>,
    /// `image_dimensions()`（布局期图片尺寸查询）的解码结果缓存：以前每次 layout 都重新解码图片
    /// → 打开手册 27s、演示换到带图页 0.5–3s 的卡顿。懒缓存，无界（与 images 同生命周期）。
    image_dims: HashMap<String, Option<(u32, u32)>>,
    shapes: HashMap<ShapeKey, Rc<CachedShape>>,
    math_warned: HashSet<String>,
    stats: ReplayStats,
}

impl SkiaReplay {
    /// 构造后端。字体全缺也不失败（回放降级为提示条，错误只在 CLI 层报）。
    pub fn new() -> Result<Self> {
        let fonts = FontManager::new();
        Ok(Self {
            fonts,
            images: HashMap::new(),
            image_dims: HashMap::new(),
            shapes: HashMap::new(),
            math_warned: HashSet::new(),
            stats: ReplayStats::default(),
        })
    }

    /// 供 `ui::measurement::Backend` 使用：与回放共享同一份成形的 `Shape`。
    /// 文字无法成形（空串 / 字体全缺）时返回 `None`，调用方回退到 `advance_em` 估算。
    pub fn shape(&mut self, text: &str, style: TextStyle, emphasis: Emphasis) -> Option<Rc<Shape>> {
        if text.is_empty() || self.fonts.is_empty() {
            return None;
        }
        let request = skia_cmd::font_request(style, emphasis.font_emphasis());
        Some(self.shape_request(text, &request).measurement.clone())
    }

    /// 布局期的图片尺寸查询：只解码文件，不写入回放缓存。
    pub fn image_dimensions(&mut self, src: &str) -> Option<(u32, u32)> {
        if src.is_empty() {
            return None;
        }
        if let Some(cached) = self.image_dims.get(src) {
            return *cached;
        }
        let bytes = std::fs::read(src).ok()?;
        // 只读图片头拿尺寸（不解码像素）：19 张 WebP 全解码约 3.5s，是打开手册慢的大头之一。
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok())
            .or_else(|| {
                decode_image(&bytes).map(|image| (image.width() as u32, image.height() as u32))
            });
        self.image_dims.insert(src.to_string(), dims);
        dims
    }

    /// 回放整帧到 PNG。`background` 是 0xRRGGBB；`dpi` 同时用于画布缩放与数学位图密度。
    ///
    /// `encode_to_data` 在 skia-safe 0.159 标了 deprecated（针对 GPU-backed image），
    /// 这里全是 CPU raster image，没有 context 可传，行为与旧版一致，故局部允许。
    #[allow(deprecated)]
    pub fn replay_to_png(
        &mut self,
        list: &DrawList,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        background: u32,
    ) -> Result<Vec<u8>> {
        anyhow::ensure!(width_px > 0 && height_px > 0, "输出尺寸必须是正数");
        anyhow::ensure!(dpi.is_finite() && dpi > 0.0, "dpi 必须是正数");
        let mut surface = surfaces::raster_n32_premul((width_px as i32, height_px as i32))
            .context("创建 Skia CPU 光栅 surface 失败")?;
        let canvas = surface.canvas();
        canvas.clear(color(background));
        // 整帧唯一的 dpi 缩放：之后全部逻辑坐标，线宽/圆角不再乘 dpi。
        canvas.scale((dpi, dpi));
        let options = RenderOptions {
            dpi,
            anti_alias: true,
        };
        self.stats.clips_unbalanced = 0;
        self.stats.opacity_unbalanced = 0;
        self.replay(canvas, list.cmds(), &options);
        let image = surface.image_snapshot();
        let png = image
            .encode_to_data(EncodedImageFormat::PNG)
            .context("PNG 编码失败")?;
        Ok(png.as_bytes().to_vec())
    }

    /// 回放整帧到 **BGRA premultiplied** 原始像素（给 CGImage 上屏用）。
    ///
    /// 与 [`Self::replay_to_png`] 同一套 Skia surface / dpi 缩放 / 指令回放；
    /// 只是不编码 PNG。返回长度 = width_px * height_px * 4（行序 top-down）。
    pub fn replay_to_rgba(
        &mut self,
        list: &DrawList,
        width_px: u32,
        height_px: u32,
        dpi: f32,
        background: u32,
    ) -> Result<Vec<u8>> {
        anyhow::ensure!(width_px > 0 && height_px > 0, "输出尺寸必须是正数");
        anyhow::ensure!(dpi.is_finite() && dpi > 0.0, "dpi 必须是正数");
        let mut surface = surfaces::raster_n32_premul((width_px as i32, height_px as i32))
            .context("创建 Skia CPU 光栅 surface 失败")?;
        let canvas = surface.canvas();
        canvas.clear(color(background));
        canvas.scale((dpi, dpi));
        let options = RenderOptions {
            dpi,
            anti_alias: true,
        };
        self.stats.clips_unbalanced = 0;
        self.stats.opacity_unbalanced = 0;
        self.replay(canvas, list.cmds(), &options);
        let image = surface.image_snapshot();
        let info = ImageInfo::new(
            (width_px as i32, height_px as i32),
            ColorType::BGRA8888,
            AlphaType::Premul,
            None,
        );
        let mut pixels = vec![0u8; width_px as usize * height_px as usize * 4];
        let ok = image.read_pixels(
            &info,
            &mut pixels,
            width_px as usize * 4,
            (0, 0),
            skia_safe::image::CachingHint::Allow,
        );
        anyhow::ensure!(ok, "Skia 读取光栅像素失败");
        Ok(pixels)
    }

    /// 已注册字体链（诊断/CLI 打印）；sans 在前，mono 在后。
    pub fn font_chain(&self) -> Vec<String> {
        let mut chain = self.fonts.sans_chain();
        chain.extend(self.fonts.mono_chain());
        chain
    }

    /// (未配平裁剪栈次数, 未配平透明度层次数)。每帧 `replay_to_png` 开头清零。
    pub fn balance_stats(&self) -> (u64, u64) {
        (self.stats.clips_unbalanced, self.stats.opacity_unbalanced)
    }

    pub fn stats(&self) -> &ReplayStats {
        &self.stats
    }

    /// 页面底色（供 backend 把 `dark: bool` 折算成 `background: u32`）。
    pub fn page_background(dark: bool) -> u32 {
        crate::ui::theme::tokens().palette(dark).background
    }

    /// 成形缓存。键 = 文本 + (角色 + 字号 + 字重 + 斜体)；测量与绘制共用。
    fn shape_request(&mut self, text: &str, request: &FontRequest) -> Rc<CachedShape> {
        let key = ShapeKey {
            text: text.to_string(),
            request: request.clone(),
        };
        if let Some(cached) = self.shapes.get(&key) {
            self.stats.shape_cache_hits += 1;
            return cached.clone();
        }
        self.stats.shape_cache_misses += 1;
        let glyphs = self.fonts.shape(text, request);
        self.stats.texts += 1;
        self.stats.glyphs += glyphs
            .runs
            .iter()
            .map(|run| run.glyphs.len())
            .sum::<usize>() as u64;
        self.stats.missing_glyph_chars += glyphs.missing as u64;
        let cached = Rc::new(CachedShape {
            measurement: Rc::new(glyphs.measurement_shape()),
            glyphs,
        });
        self.shapes.insert(key, cached.clone());
        cached
    }

    // ------------------------------------------------------------------
    // 回放主循环
    // ------------------------------------------------------------------

    fn replay(&mut self, canvas: &skia_safe::Canvas, cmds: &[DrawCmd], options: &RenderOptions) {
        let mut clip_depth: u32 = 0;
        let mut layer_depth: u32 = 0;
        for cmd in cmds {
            match cmd {
                DrawCmd::Text {
                    rect,
                    text,
                    style,
                    color: rgb,
                    align,
                    emphasis,
                } => {
                    // Windows 基线口径：Styled 背景先铺底色，强调色只覆盖前景。
                    if let Some(bg) = skia_cmd::emphasis_bg(*emphasis) {
                        canvas.draw_rect(
                            SkRect::from(*rect),
                            &fill_paint(bg, 1.0, options.anti_alias),
                        );
                    }
                    let request = skia_cmd::font_request(*style, emphasis.font_emphasis());
                    let shaped = self.shape_request(text, &request);
                    let ink = skia_cmd::emphasis_fg(*emphasis, *rgb);
                    self.draw_text_box(canvas, &shaped.glyphs, *rect, *align, ink, options);
                    self.draw_emphasis_lines(canvas, *rect, *emphasis, ink);
                }
                DrawCmd::ScaledText {
                    rect,
                    text,
                    style,
                    color: rgb,
                    align,
                    scale,
                } => {
                    // 基线实现：局部变换 scale + 平移 rect.left/top，layout 尺寸除以 scale。
                    let scale = if scale.is_finite() {
                        scale.clamp(0.001, 64.0)
                    } else {
                        1.0
                    };
                    let request = skia_cmd::font_request(*style, Emphasis::None);
                    let shaped = self.shape_request(text, &request);
                    if rect.width() <= 0.0 || rect.height() <= 0.0 {
                        continue;
                    }
                    let local =
                        Rect::from_size(0.0, 0.0, rect.width() / scale, rect.height() / scale);
                    canvas.save();
                    canvas.translate((rect.left, rect.top));
                    canvas.scale((scale, scale));
                    self.draw_text_box(canvas, &shaped.glyphs, local, *align, *rgb, options);
                    canvas.restore();
                }
                DrawCmd::FontText {
                    rect,
                    text,
                    family,
                    size,
                    color: rgb,
                    align,
                } => {
                    // 基线 `preview_size`：字体选择器的实时预览夹到 8..96。
                    let size = if size.is_finite() {
                        size.clamp(8.0, 96.0)
                    } else {
                        14.0
                    };
                    let request =
                        FontRequest::new(FamilyRole::Explicit(family.clone()), size, 400, false);
                    let shaped = self.shape_request(text, &request);
                    self.draw_text_box(canvas, &shaped.glyphs, *rect, *align, *rgb, options);
                }
                DrawCmd::Rect { rect, color: rgb } => {
                    // 不透明矩形关抗锯齿：与 D2D 版一致，避免非整数 DPI 下的灰边。
                    canvas.draw_rect(SkRect::from(*rect), &fill_paint(*rgb, 1.0, false));
                }
                DrawCmd::RectAlpha {
                    rect,
                    color: rgb,
                    alpha,
                } => {
                    canvas.draw_rect(SkRect::from(*rect), &fill_paint(*rgb, *alpha, false));
                }
                DrawCmd::RoundedRect {
                    rect,
                    radius,
                    color: rgb,
                }
                | DrawCmd::SolidButton {
                    rect,
                    radius,
                    color: rgb,
                }
                | DrawCmd::Surface {
                    rect,
                    radius,
                    color: rgb,
                } => {
                    canvas.draw_rrect(
                        rrect(*rect, *radius),
                        &fill_paint(*rgb, 1.0, options.anti_alias),
                    );
                }
                DrawCmd::RoundedRectAlpha {
                    rect,
                    radius,
                    color: rgb,
                    alpha,
                } => {
                    canvas.draw_rrect(
                        rrect(*rect, *radius),
                        &fill_paint(*rgb, *alpha, options.anti_alias),
                    );
                }
                DrawCmd::RoundedBorder {
                    rect,
                    radius,
                    color: rgb,
                } => {
                    canvas.draw_rrect(
                        rrect(*rect, *radius),
                        &stroke_paint(*rgb, 1.0, 1.0, options.anti_alias),
                    );
                }
                DrawCmd::ShapeBorder {
                    rect,
                    ellipse,
                    width,
                    color: rgb,
                } => {
                    let paint = stroke_paint(*rgb, 1.0, *width, options.anti_alias);
                    if *ellipse {
                        canvas.draw_oval(SkRect::from(*rect), &paint);
                    } else {
                        canvas.draw_rect(SkRect::from(*rect), &paint);
                    }
                }
                DrawCmd::Line {
                    from,
                    to,
                    color: rgb,
                    width,
                } => {
                    if *width > 0.0 {
                        canvas.draw_line(
                            Point::new(from.0, from.1),
                            Point::new(to.0, to.1),
                            &stroke_paint(*rgb, 1.0, *width, options.anti_alias),
                        );
                    }
                }
                DrawCmd::Polyline {
                    points,
                    color: rgb,
                    width,
                } => {
                    if let Some(path) = polyline_path(points) {
                        canvas
                            .draw_path(&path, &stroke_paint(*rgb, 1.0, *width, options.anti_alias));
                    }
                }
                DrawCmd::CubicBezier {
                    from,
                    control1,
                    control2,
                    to,
                    color: rgb,
                    width,
                } => {
                    let mut builder = PathBuilder::new();
                    builder.move_to(Point::new(from.0, from.1));
                    builder.cubic_to(
                        Point::new(control1.0, control1.1),
                        Point::new(control2.0, control2.1),
                        Point::new(to.0, to.1),
                    );
                    let path = builder.detach();
                    canvas.draw_path(&path, &stroke_paint(*rgb, 1.0, *width, options.anti_alias));
                }
                DrawCmd::Circle {
                    center,
                    radius,
                    color: rgb,
                } => {
                    canvas.draw_circle(
                        Point::new(center.0, center.1),
                        *radius,
                        &fill_paint(*rgb, 1.0, options.anti_alias),
                    );
                }
                DrawCmd::Caret {
                    rect,
                    color: rgb,
                    visible,
                } => {
                    if *visible {
                        canvas.draw_rect(SkRect::from(*rect), &fill_paint(*rgb, 1.0, false));
                    }
                }
                DrawCmd::PatternedLine {
                    rect,
                    color: rgb,
                    alpha,
                    dash,
                    gap,
                } => {
                    let y = (rect.top + rect.bottom) / 2.0;
                    let mut paint = stroke_paint(*rgb, *alpha, rect.height().max(1.0), true);
                    if *gap > 0.0 {
                        if let Some(effect) = PathEffect::dash(&[*dash, *gap], 0.0) {
                            paint.set_path_effect(effect);
                        }
                    }
                    canvas.draw_line(Point::new(rect.left, y), Point::new(rect.right, y), &paint);
                }
                DrawCmd::BeginOpacity { rect, opacity } => {
                    // 对应 D2D 的 PushLayer(contentBounds, opacity)。
                    canvas.save_layer_alpha_f(Some(SkRect::from(*rect)), opacity.clamp(0.0, 1.0));
                    layer_depth += 1;
                }
                DrawCmd::EndOpacity => {
                    if layer_depth > 0 {
                        canvas.restore();
                        layer_depth -= 1;
                    } else {
                        self.stats.opacity_unbalanced += 1;
                        eprintln!("[inkcove-render] EndOpacity 没有配对的 BeginOpacity");
                    }
                }
                DrawCmd::PushClip { rect } => {
                    // 对应 PushAxisAlignedClip：轴对齐、不抗锯齿、与父裁剪求交。
                    canvas.save();
                    canvas.clip_rect(
                        SkRect::from(*rect),
                        skia_safe::ClipOp::Intersect,
                        Some(false),
                    );
                    clip_depth += 1;
                }
                DrawCmd::PopClip => {
                    if clip_depth > 0 {
                        canvas.restore();
                        clip_depth -= 1;
                    } else {
                        self.stats.clips_unbalanced += 1;
                        eprintln!("[inkcove-render] PopClip 没有配对的 PushClip");
                    }
                }
                DrawCmd::Math {
                    rect,
                    tex,
                    font_size,
                    color: rgb,
                    wrap,
                } => {
                    self.draw_math(canvas, *rect, tex, *font_size, *rgb, *wrap, options);
                }
                DrawCmd::Icon {
                    rect,
                    icon,
                    color: rgb,
                } => {
                    self.draw_icon(canvas, *rect, *icon, *rgb, options);
                }
                DrawCmd::Logo { rect } => {
                    draw_logo(canvas, *rect);
                }
                DrawCmd::Image {
                    rect,
                    src,
                    alt,
                    rotation,
                    fill,
                    thumbnail: _,
                } => {
                    self.draw_image(canvas, *rect, src, alt, *rotation, *fill, options);
                }
                DrawCmd::WallpaperSurface {
                    rect,
                    radius,
                    color: rgb,
                    alpha,
                    src,
                    image_rect,
                } => {
                    canvas.save();
                    canvas.clip_rrect(
                        rrect(*rect, *radius),
                        skia_safe::ClipOp::Intersect,
                        Some(true),
                    );
                    if let Some(image) = self.image(src) {
                        canvas.draw_image_rect(
                            &image,
                            None,
                            SkRect::from(*image_rect),
                            &fill_paint(0xFFFFFF, 1.0, true),
                        );
                    }
                    // alpha 是表面色对壁纸的不透明度。
                    canvas.draw_rect(SkRect::from(*rect), &fill_paint(*rgb, *alpha, true));
                    canvas.restore();
                }
                // 互动页画布：Scene/Op（路径/文字/Clear）按 Canvas 的 rect 等比映射到 Skia。
                DrawCmd::Canvas {
                    rect,
                    size,
                    scene,
                    backdrop,
                    clear,
                } => {
                    self.draw_canvas(canvas, *rect, *size, scene, *backdrop, *clear, options);
                }
            }
        }
        // 防御：构建方没配平也要把 canvas 栈恢复，否则后续帧全错位。
        if clip_depth != 0 {
            self.stats.clips_unbalanced += 1;
            eprintln!("[inkcove-render] 帧结束时裁剪栈还剩 {clip_depth} 层，强制恢复");
            while clip_depth > 0 {
                canvas.restore();
                clip_depth -= 1;
            }
        }
        while layer_depth > 0 {
            canvas.restore();
            layer_depth -= 1;
            self.stats.opacity_unbalanced += 1;
            eprintln!("[inkcove-render] 帧结束时透明度层未闭合，强制恢复");
        }
    }

    // ------------------------------------------------------------------
    // 文字
    // ------------------------------------------------------------------

    /// 在排版框里画一行文本（水平对齐 + 居中基线 + 按 rect 裁剪）。
    ///
    /// 基线口径抄 Windows 基线：DWrite 单行文本 `SetParagraphAlignment(CENTER)`，
    /// 行盒高 = `ascent+descent+line_gap`，于是
    /// `baseline = rect.top + (rect.height - line_spacing)/2 + ascent`。
    /// 直接用 `top+ascent` 只在 rect 高恰好等于行盒高时成立。
    fn draw_text_box(
        &self,
        canvas: &skia_safe::Canvas,
        shaped: &ShapedText,
        rect: Rect,
        align: Align,
        rgb: u32,
        options: &RenderOptions,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let x = aligned_x(rect, align, shaped.width);
        let baseline = rect.top + (rect.height() - shaped.line_spacing()) / 2.0 + shaped.ascent;
        canvas.save();
        // 单行不换行：内容超出排版框时按当前裁剪区裁掉。
        canvas.clip_rect(
            SkRect::from(rect),
            skia_safe::ClipOp::Intersect,
            Some(false),
        );
        self.fonts
            .draw(canvas, shaped, x, baseline, color(rgb), options.anti_alias);
        canvas.restore();
    }

    /// `Styled.flags` 的 4/8 位：下划线 / 删除线（与 Windows 基线同口径）。
    fn draw_emphasis_lines(
        &self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        emphasis: Emphasis,
        rgb: u32,
    ) {
        let (underline, strikethrough) = skia_cmd::emphasis_lines(emphasis);
        if !underline && !strikethrough {
            return;
        }
        let paint = stroke_paint(rgb, 1.0, 1.0, true);
        if underline {
            canvas.draw_line(
                Point::new(rect.left, rect.bottom - 4.0),
                Point::new(rect.right, rect.bottom - 4.0),
                &paint,
            );
        }
        if strikethrough {
            let y = (rect.top + rect.bottom) / 2.0;
            canvas.draw_line(Point::new(rect.left, y), Point::new(rect.right, y), &paint);
        }
    }

    // ------------------------------------------------------------------
    // 数学 / 图标 / Logo / 图片
    // ------------------------------------------------------------------

    fn draw_math(
        &mut self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        tex: &str,
        font_size: f32,
        rgb: u32,
        wrap: Option<f32>,
        options: &RenderOptions,
    ) {
        // 基线口径：math_density = (dpi/96 * 1.5).clamp(2,4)；本 crate 的 dpi 是倍数
        // （1.0 = 96 DPI），所以等价于 dpi*1.5。位图设备像素 / dpi = 逻辑尺寸，
        // 直接画到 rect 即可（Skia 用画布 CTM 缩放）。
        let density = (options.dpi * 1.5).clamp(2.0, 4.0);
        match crate::ui::math_layout::pixels_for(tex, font_size, rgb, density, wrap) {
            Ok(bitmap) => {
                let info = ImageInfo::new(
                    (bitmap.width as i32, bitmap.height as i32),
                    ColorType::BGRA8888,
                    AlphaType::Premul,
                    None,
                );
                let row_bytes = bitmap.width as usize * 4;
                // 非 deprecated 版本：raster 图像不需要 GPU context。
                let image = skia_safe::images::raster_from_data(
                    &info,
                    Data::new_copy(bitmap.pixels.as_slice()),
                    row_bytes,
                );
                match image {
                    Some(image) => {
                        let mut paint = Paint::default();
                        paint.set_anti_alias(true);
                        canvas.draw_image_rect(&image, None, SkRect::from(rect), &paint);
                    }
                    None => self.draw_placeholder(canvas, rect, tex, options),
                }
            }
            Err(error) => {
                if self.math_warned.insert(tex.to_string()) {
                    eprintln!("[inkcove-render] 公式光栅失败（降级占位）：{error}");
                }
                self.draw_placeholder(canvas, rect, tex, options);
            }
        }
    }

    /// 公式/图片的兜底占位：浅色底 + 1px 边框 + 标签文字，绝不 panic。
    fn draw_placeholder(
        &mut self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        label: &str,
        options: &RenderOptions,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let palette = crate::ui::theme::tokens().palette(false);
        canvas.draw_rect(
            SkRect::from(rect),
            &fill_paint(palette.surface_muted, 1.0, false),
        );
        canvas.draw_rect(
            SkRect::from(rect.inset(crate::ui::layout::Edges::xy(0.5, 0.5))),
            &stroke_paint(palette.border, 1.0, 1.0, true),
        );
        let request = FontRequest::new(FamilyRole::Ui, TextStyle::Caption.font_size(), 400, false);
        let shaped = self.shape_request(label, &request);
        canvas.save();
        canvas.clip_rect(
            SkRect::from(rect.inset(crate::ui::layout::Edges::xy(3.0, 2.0))),
            skia_safe::ClipOp::Intersect,
            Some(false),
        );
        self.fonts.draw(
            canvas,
            &shaped.glyphs,
            rect.left + 4.0,
            rect.top + shaped.glyphs.ascent + 2.0,
            color(palette.muted),
            options.anti_alias,
        );
        canvas.restore();
    }

    fn draw_icon(
        &self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        icon: Icon,
        rgb: u32,
        options: &RenderOptions,
    ) {
        let Some(shapes) = icons::lookup(icon) else {
            // 未收录图标：画一个斜叉占位，不静默丢。
            let paint = stroke_paint(rgb, 1.0, 1.0, options.anti_alias);
            canvas.draw_line(
                Point::new(rect.left, rect.top),
                Point::new(rect.right, rect.bottom),
                &paint,
            );
            canvas.draw_line(
                Point::new(rect.right, rect.top),
                Point::new(rect.left, rect.bottom),
                &paint,
            );
            return;
        };
        let side = rect.width().min(rect.height());
        if side <= 0.0 {
            return;
        }
        let scale = side / VIEW_BOX;
        canvas.save();
        canvas.translate((
            rect.left + (rect.width() - side) / 2.0,
            rect.top + (rect.height() - side) / 2.0,
        ));
        canvas.scale((scale, scale));
        for shape in shapes {
            let mut builder = PathBuilder::new();
            builder.set_fill_type(match shape.fill_rule {
                icons::FillRule::Nonzero => PathFillType::Winding,
                icons::FillRule::EvenOdd => PathFillType::EvenOdd,
            });
            let mut cursor = (0.0f32, 0.0f32);
            let mut subpath_start = cursor;
            for command in &shape.cmds {
                match command {
                    PathCmd::MoveTo(x, y) => {
                        builder.move_to(Point::new(*x, *y));
                        cursor = (*x, *y);
                        subpath_start = cursor;
                    }
                    PathCmd::LineTo(x, y) => {
                        builder.line_to(Point::new(*x, *y));
                        cursor = (*x, *y);
                    }
                    PathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                        builder.cubic_to(
                            Point::new(*x1, *y1),
                            Point::new(*x2, *y2),
                            Point::new(*x, *y),
                        );
                        cursor = (*x, *y);
                    }
                    PathCmd::ArcTo {
                        rx,
                        ry,
                        rotation,
                        large,
                        sweep,
                        x,
                        y,
                    } => {
                        // SVG 端点弧 → 折线采样（见 skia_cmd::svg_arc_points）。
                        for point in skia_cmd::svg_arc_points(
                            cursor,
                            *rx,
                            *ry,
                            *rotation,
                            *large,
                            *sweep,
                            (*x, *y),
                        ) {
                            builder.line_to(Point::new(point.0, point.1));
                        }
                        cursor = (*x, *y);
                    }
                    PathCmd::Close => {
                        builder.close();
                        cursor = subpath_start;
                    }
                }
            }
            let path = builder.detach();
            match shape.style {
                ShapeStyle::Fill(fill) => {
                    let fill_rgb = match fill {
                        IconFill::CurrentColor => rgb,
                        IconFill::Rgb(value) => value,
                    };
                    canvas.draw_path(&path, &fill_paint(fill_rgb, 1.0, options.anti_alias));
                }
                ShapeStyle::Stroke => {
                    // 基线 icon_stroke：圆头、圆角、线宽 2（视图盒单位，随 canvas 缩放）。
                    let mut paint = stroke_paint(rgb, 1.0, STROKE_WIDTH, options.anti_alias);
                    paint.set_stroke_cap(skia_safe::PaintCap::Round);
                    paint.set_stroke_join(skia_safe::PaintJoin::Round);
                    canvas.draw_path(&path, &paint);
                }
            }
        }
        canvas.restore();
    }

    fn draw_image(
        &mut self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        src: &str,
        alt: &str,
        rotation: u16,
        fill: bool,
        options: &RenderOptions,
    ) {
        match self.image(src) {
            Some(image) => {
                let image_width = image.width() as f32;
                let image_height = image.height() as f32;
                // 基线：fill=true 填满（查看器已算好）；fill=false 文档图按宽度等比、顶部对齐、
                // 不放大（scale = min(rect.w/img.w, 1)），高度不超过 rect。
                let dest = if fill || image_width <= 0.0 {
                    rect
                } else {
                    let scale = (rect.width() / image_width).min(1.0);
                    let width = image_width * scale;
                    let height = (image_height * scale).min(rect.height());
                    Rect::from_size(rect.left, rect.top, width, height)
                };
                canvas.save();
                if rotation != 0 {
                    // 绕矩形中心旋转（0/90/180/270）。
                    let cx = (rect.left + rect.right) / 2.0;
                    let cy = (rect.top + rect.bottom) / 2.0;
                    canvas.translate((cx, cy));
                    canvas.rotate(rotation as f32, None);
                    canvas.translate((-cx, -cy));
                }
                canvas.save();
                canvas.clip_rect(
                    SkRect::from(rect),
                    skia_safe::ClipOp::Intersect,
                    Some(false),
                );
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                canvas.draw_image_rect_with_sampling_options(
                    &image,
                    None::<(&SkRect, SrcRectConstraint)>,
                    SkRect::from(dest),
                    SamplingOptions::new(
                        skia_safe::FilterMode::Linear,
                        skia_safe::MipmapMode::Linear,
                    ),
                    &paint,
                );
                canvas.restore();
                canvas.restore();
            }
            None => self.draw_image_placeholder(canvas, rect, src, alt, options),
        }
    }

    /// 图片占位：与 Windows 基线同结构（上沿 56px 高的提示框 + 1px 边框 + Caption 文案），
    /// 只是不再有平台的「远程图片正在加载」状态。
    fn draw_image_placeholder(
        &mut self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        src: &str,
        alt: &str,
        options: &RenderOptions,
    ) {
        let palette = crate::ui::theme::tokens().palette(false);
        let placeholder = Rect::new(
            rect.left,
            rect.top,
            rect.right,
            (rect.top + 56.0).min(rect.bottom),
        );
        canvas.draw_rect(
            SkRect::from(placeholder),
            &stroke_paint(palette.border, 1.0, 1.0, true),
        );
        let label = if skia_cmd::is_remote_source(src) {
            if alt.is_empty() {
                "正在加载图片…".to_string()
            } else {
                format!("{alt}（加载中…）")
            }
        } else if alt.is_empty() {
            format!("图片加载失败：{src}")
        } else {
            format!("{alt}（图片加载失败：{src}）")
        };
        let request = FontRequest::new(FamilyRole::Ui, TextStyle::Caption.font_size(), 400, false);
        let shaped = self.shape_request(&label, &request);
        canvas.save();
        canvas.clip_rect(
            SkRect::from(Rect::new(
                (rect.left + 8.0).min(placeholder.right),
                (rect.top + 6.0).min(placeholder.bottom),
                (placeholder.right - 8.0).max(rect.left + 8.0),
                (placeholder.bottom - 6.0).max(rect.top + 6.0),
            )),
            skia_safe::ClipOp::Intersect,
            Some(false),
        );
        self.fonts.draw(
            canvas,
            &shaped.glyphs,
            (rect.left + 8.0).min(placeholder.right),
            (rect.top + 6.0).min(placeholder.bottom) + shaped.glyphs.ascent,
            color(palette.muted),
            options.anti_alias,
        );
        canvas.restore();
    }

    fn image(&mut self, src: &str) -> Option<Image> {
        if src.is_empty() {
            return None;
        }
        let profile = std::env::var_os("INKCOVE_C012_PROFILE").is_some();
        if !self.images.contains_key(src) {
            // C-012 B1 evidence-only timing: default path keeps the same cache
            // and success/failure semantics; the env just emits the parts.
            let read_started = std::time::Instant::now();
            let bytes = std::fs::read(src).ok();
            let read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
            let bytes_len = bytes.as_ref().map_or(0, Vec::len);
            let decode_started = std::time::Instant::now();
            let decoded = bytes.as_deref().and_then(decode_image);
            let decode_ms = decode_started.elapsed().as_secs_f64() * 1000.0;
            if profile {
                eprintln!(
                    "[c012] image_miss src={src} bytes={bytes_len} read_ms={read_ms:.3} decode_ms={decode_ms:.3} total_ms={:.3} ok={}",
                    read_ms + decode_ms,
                    decoded.is_some()
                );
            }
            if decoded.is_some() {
                self.stats.images_decoded += 1;
            }
            // 失败也缓存 None：避免每帧重复 IO + 解码。
            self.images.insert(src.to_string(), decoded);
        } else if profile {
            eprintln!("[c012] image_hit src={src}");
        }
        self.images.get(src).and_then(|image| image.clone())
    }

    // ------------------------------------------------------------------
    // 互动页画布（ui::interactive::Scene）
    // ------------------------------------------------------------------

    /// `DrawCmd::Canvas`：把 `Scene` 的 Op 按 canvas 坐标系（`size`）画进 `rect`（窗口坐标）。
    fn draw_canvas(
        &mut self,
        canvas: &skia_safe::Canvas,
        rect: Rect,
        size: (f32, f32),
        scene: &crate::ui::interactive::Scene,
        backdrop: Option<(u32, f32)>,
        clear: u32,
        options: &RenderOptions,
    ) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 || size.0 <= 0.0 || size.1 <= 0.0 {
            return;
        }
        use crate::ui::interactive::Op;
        let sx = rect.width() / size.0;
        let sy = rect.height() / size.1;
        canvas.save();
        canvas.clip_rect(SkRect::from(rect), skia_safe::ClipOp::Intersect, Some(true));
        canvas.translate((rect.left, rect.top));
        canvas.scale((sx, sy));
        let full = SkRect::new(0.0, 0.0, size.0, size.1);
        if let Some((rgb, alpha)) = backdrop {
            canvas.draw_rect(full, &fill_paint(rgb, alpha, true));
        }
        for op in &scene.ops {
            match op {
                Op::Fill {
                    paths,
                    paint,
                    gradient,
                    even_odd,
                    shadow,
                } => {
                    let Some(path) = canvas_path(paths, true, *even_odd) else {
                        continue;
                    };
                    if let Some(shadow) = shadow {
                        canvas_shadow(canvas, &path, shadow, true, 0.0, options);
                    }
                    let mut sk = fill_paint(paint.rgb, paint.alpha, options.anti_alias);
                    if let Some(shader) = gradient.as_ref().and_then(canvas_gradient) {
                        sk.set_shader(shader);
                    }
                    canvas.draw_path(&path, &sk);
                }
                Op::Stroke {
                    paths,
                    paint,
                    gradient,
                    width,
                    cap,
                    join,
                    dash,
                    shadow,
                } => {
                    let Some(path) = canvas_path(paths, false, false) else {
                        continue;
                    };
                    if let Some(shadow) = shadow {
                        canvas_shadow(canvas, &path, shadow, false, *width, options);
                    }
                    let mut sk = canvas_stroke_paint(*paint, *width, *cap, *join, dash, options);
                    if let Some(shader) = gradient.as_ref().and_then(canvas_gradient) {
                        sk.set_shader(shader);
                    }
                    canvas.draw_path(&path, &sk);
                }
                Op::Text {
                    text,
                    x,
                    y,
                    size: font_size,
                    paint,
                    align,
                    baseline,
                    bold,
                    mono,
                    max_width,
                    shadow,
                } => {
                    self.draw_canvas_text(
                        canvas,
                        text,
                        *x,
                        *y,
                        *font_size,
                        *paint,
                        *align,
                        *baseline,
                        *bold,
                        *mono,
                        *max_width,
                        shadow.as_ref(),
                        options,
                    );
                }
                Op::Clear { x, y, w, h } => {
                    let mut r = SkRect::new(*x, *y, x + w, y + h);
                    if r.intersect(full) {
                        canvas.draw_rect(r, &fill_paint(clear, 1.0, false));
                        if let Some((rgb, alpha)) = backdrop.filter(|(_, a)| *a < 0.99) {
                            canvas.draw_rect(r, &fill_paint(rgb, alpha, false));
                        }
                    }
                }
            }
        }
        canvas.restore();
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_canvas_text(
        &mut self,
        canvas: &skia_safe::Canvas,
        text: &str,
        x: f32,
        y: f32,
        font_size: f32,
        paint: crate::ui::interactive::Paint,
        align: crate::ui::interactive::TextAlign,
        baseline: crate::ui::interactive::Baseline,
        bold: bool,
        mono: bool,
        max_width: f32,
        shadow: Option<&crate::ui::interactive::Shadow>,
        options: &RenderOptions,
    ) {
        use crate::ui::interactive::{Baseline, TextAlign};
        if text.is_empty() || font_size <= 0.0 {
            return;
        }
        let style = if mono {
            TextStyle::Mono
        } else {
            TextStyle::Body
        };
        let emphasis = if bold { Emphasis::Bold } else { Emphasis::None };
        let request = skia_cmd::font_request(style, emphasis);
        let shaped = self.shape_request(text, &request).clone();
        let shape = &shaped.glyphs;
        let em = style.font_size().max(1.0);
        let mut k = font_size / em;
        let mut width = shape.width * if bold { 1.06 } else { 1.0 };
        if max_width > 0.0 && width * k > max_width {
            k = max_width / width.max(0.01);
            width = max_width / k;
        }
        let left = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - width * k / 2.0,
            TextAlign::Right => x - width * k,
        };
        let center = match baseline {
            Baseline::Middle => y,
            Baseline::Alphabetic => y - font_size * 0.3,
            Baseline::Top => y + font_size * 0.5,
            Baseline::Bottom => y - font_size * 0.5,
        };
        let box_h = em * 1.4;
        canvas.save();
        canvas.translate((left, center - box_h * k / 2.0));
        canvas.scale((k, k));
        let baseline_y = (box_h - shape.line_spacing()) / 2.0 + shape.ascent;
        if let Some(shadow) = shadow {
            if shadow.offset != (0.0, 0.0) {
                canvas.save();
                canvas.translate((shadow.offset.0 / k, shadow.offset.1 / k));
                self.fonts.draw(
                    canvas,
                    shape,
                    0.0,
                    baseline_y,
                    canvas_color(shadow.color.rgb, shadow.color.alpha),
                    options.anti_alias,
                );
                canvas.restore();
            }
        }
        self.fonts.draw(
            canvas,
            shape,
            0.0,
            baseline_y,
            canvas_color(paint.rgb, paint.alpha),
            options.anti_alias,
        );
        canvas.restore();
    }
}

fn canvas_color(rgb: u32, alpha: f32) -> skia_safe::Color {
    let r = ((rgb >> 16) & 0xFF) as u8;
    let g = ((rgb >> 8) & 0xFF) as u8;
    let b = (rgb & 0xFF) as u8;
    skia_safe::Color::from_argb((alpha.clamp(0.0, 1.0) * 255.0).round() as u8, r, g, b)
}

fn canvas_path(
    paths: &[Vec<(f32, f32)>],
    close: bool,
    even_odd: bool,
) -> Option<skia_safe::Path> {
    let mut builder = PathBuilder::new();
    let mut any = false;
    for points in paths {
        if points.len() < 2 {
            continue;
        }
        builder.move_to(Point::new(points[0].0, points[0].1));
        for point in &points[1..] {
            builder.line_to(Point::new(point.0, point.1));
        }
        if close {
            builder.close();
        }
        any = true;
    }
    if !any {
        return None;
    }
    if even_odd {
        builder.set_fill_type(PathFillType::EvenOdd);
    }
    Some(builder.detach())
}

fn canvas_gradient(g: &crate::ui::interactive::LinearGradient) -> Option<skia_safe::Shader> {
    if g.stops.is_empty() {
        return None;
    }
    let colors: Vec<skia_safe::Color4f> = g
        .stops
        .iter()
        .map(|(_, p)| {
            skia_safe::Color4f::new(
                ((p.rgb >> 16) & 0xFF) as f32 / 255.0,
                ((p.rgb >> 8) & 0xFF) as f32 / 255.0,
                (p.rgb & 0xFF) as f32 / 255.0,
                p.alpha.clamp(0.0, 1.0),
            )
        })
        .collect();
    let positions: Vec<f32> = g.stops.iter().map(|(t, _)| *t).collect();
    let spec = gradient::Colors::new(&colors, Some(&positions), skia_safe::TileMode::Clamp, None);
    let gradient = gradient::Gradient::new(spec, gradient::Interpolation::default());
    gradient::shaders::linear_gradient(
        (
            Point::new(g.start.0, g.start.1),
            Point::new(g.end.0, g.end.1),
        ),
        &gradient,
        None,
    )
}

fn canvas_stroke_paint(
    paint: crate::ui::interactive::Paint,
    width: f32,
    cap: crate::ui::interactive::Cap,
    join: crate::ui::interactive::Join,
    dash: &[f32],
    options: &RenderOptions,
) -> skia_safe::Paint {
    use crate::ui::interactive::{Cap, Join};
    let mut sk = fill_paint(paint.rgb, paint.alpha, options.anti_alias);
    sk.set_style(skia_safe::PaintStyle::Stroke);
    sk.set_stroke_width(width.max(0.01));
    sk.set_stroke_cap(match cap {
        Cap::Butt => skia_safe::PaintCap::Butt,
        Cap::Round => skia_safe::PaintCap::Round,
        Cap::Square => skia_safe::PaintCap::Square,
    });
    sk.set_stroke_join(match join {
        Join::Miter => skia_safe::PaintJoin::Miter,
        Join::Round => skia_safe::PaintJoin::Round,
        Join::Bevel => skia_safe::PaintJoin::Bevel,
    });
    if !dash.is_empty() {
        if let Some(effect) = PathEffect::dash(dash, 0.0) {
            sk.set_path_effect(effect);
        }
    }
    sk
}

fn canvas_shadow(
    canvas: &skia_safe::Canvas,
    path: &skia_safe::Path,
    shadow: &crate::ui::interactive::Shadow,
    is_fill: bool,
    width: f32,
    options: &RenderOptions,
) {
    let mut sk = fill_paint(shadow.color.rgb, shadow.color.alpha, options.anti_alias);
    if !is_fill {
        sk.set_style(skia_safe::PaintStyle::Stroke);
        sk.set_stroke_width(width.max(0.01));
    }
    if let Some(filter) = skia_safe::MaskFilter::blur(
        skia_safe::BlurStyle::Normal,
        (shadow.blur * 0.5).max(0.01),
        true,
    ) {
        sk.set_mask_filter(filter);
    }
    canvas.save();
    canvas.translate((shadow.offset.0, shadow.offset.1));
    canvas.draw_path(path, &sk);
    canvas.restore();
}

fn polyline_path(points: &[(f32, f32)]) -> Option<skia_safe::Path> {
    if points.len() < 2 {
        return None;
    }
    let mut builder = PathBuilder::new();
    builder.move_to(Point::new(points[0].0, points[0].1));
    for point in &points[1..] {
        builder.line_to(Point::new(point.0, point.1));
    }
    Some(builder.detach())
}

/// 品牌标志：真实资源（章鱼图形）不在本 crate；用同一套机制（Path + 线性渐变）画示意标记，
/// 保证 `DrawCmd::Logo` 不静默丢、布局占位与真实资源一致（512 视图盒 → 短边缩放）。
fn draw_logo(canvas: &skia_safe::Canvas, rect: Rect) {
    let side = rect.width().min(rect.height());
    if side <= 0.0 {
        return;
    }
    let radius = side * 0.28;
    let colors = [
        skia_safe::Color4f::new(0.14, 0.39, 0.92, 1.0),
        skia_safe::Color4f::new(0.55, 0.36, 0.96, 1.0),
    ];
    let positions = [0.0f32, 1.0];
    let spec = gradient::Colors::new(&colors, Some(&positions), skia_safe::TileMode::Clamp, None);
    let gradient = gradient::Gradient::new(spec, gradient::Interpolation::default());
    let shader = gradient::shaders::linear_gradient(
        (
            Point::new(rect.left, rect.top),
            Point::new(rect.right, rect.bottom),
        ),
        &gradient,
        None,
    );
    let mut paint = Paint::default();
    if let Some(shader) = shader {
        paint.set_shader(shader);
    } else {
        paint.set_color(color(0x2563EB));
    }
    paint.set_anti_alias(true);
    canvas.draw_rrect(rrect(rect, radius), &paint);
    let mut white = fill_paint(0xFFFFFF, 1.0, true);
    white.set_alpha_f(0.92);
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let eye = side * 0.07;
    canvas.draw_circle(Point::new(cx - eye * 2.2, cy - eye * 0.4), eye, &white);
    canvas.draw_circle(Point::new(cx + eye * 2.2, cy - eye * 0.4), eye, &white);
}

/// 先走 Skia 内建编解码（PNG/JPEG），失败再用纯 Rust `image` 兜底（WebP）。
///
/// 为什么需要：`skia-safe` 的预编译二进制按 features 选变体，本轮按契约 §6.1 选的是
/// `jpegd-jpege-pdf`（无 webp 编解码）；而 `mochi-core/assets/first-workspace-manual/assets/`
/// 的 19 张插图里 18 张是 `.webp`（契约 §2.6 写「19 张 PNG」是笔误，实测 1 png + 18 webp，
/// 已在 `05-里程碑与验收.md` 已知差异表登记）。`image` crate 的 webp 解码是纯 Rust，
/// 无 C 依赖；解出的 RGBA 交给 Skia `raster_from_data`，之后与普通位图同一路径绘制。
fn decode_image(bytes: &[u8]) -> Option<Image> {
    if let Some(image) = Image::from_encoded(Data::new_copy(bytes)) {
        return Some(image);
    }
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    let info = skia_safe::ImageInfo::new(
        (width as i32, height as i32),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Unpremul,
        None,
    );
    let data = Data::new_copy(rgba.as_raw().as_slice());
    skia_safe::images::raster_from_data(&info, data, (width * 4) as usize)
}
