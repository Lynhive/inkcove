//! 互动页面画布的回放：画布像素坐标下的多边形与文字，按排版框缩放后用 Direct2D 绘制。
//!
//! 每个目标持有有界 LRU 离屏画布；场景修订不变时只合成位图。
use std::collections::HashMap;

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1BitmapRenderTarget, ID2D1Factory, ID2D1LinearGradientBrush,
    ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_CAP_STYLE,
    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_SQUARE,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_SOLID,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN,
    D2D1_LINE_JOIN_BEVEL, D2D1_LINE_JOIN_MITER_OR_BEVEL, D2D1_LINE_JOIN_ROUND,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Matrix3x2;

use super::{d2d_rect, pt, rgb, Brushes};
use crate::ui::draw::{Align, TextStyle};
use crate::ui::interactive::{
    Baseline, Cap, Join, LinearGradient, Op, Paint, Scene, Shadow, TextAlign,
};
use crate::ui::layout::Rect;
use crate::ui::text::Emphasis;

pub(super) struct Canvas<'a> {
    pub rect: Rect,
    pub size: (f32, f32),
    pub scene: &'a Scene,
    pub backdrop: Option<(u32, f32)>,
    pub clear: u32,
}

const MAX_CANVASES: usize = 16;
const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SURFACE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STROKES: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
struct SurfaceSpec {
    pixels: (u32, u32),
    dpi: (u32, u32),
    size: (u32, u32),
    source_size: (u32, u32),
}

impl SurfaceSpec {
    fn new(canvas: &Canvas<'_>, dpi: (f32, f32)) -> Option<Self> {
        let (width, height) = (canvas.rect.width(), canvas.rect.height());
        if [width, height, canvas.size.0, canvas.size.1, dpi.0, dpi.1]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return None;
        }
        Some(Self {
            pixels: (
                (width * dpi.0 / 96.0).ceil().max(1.0) as u32,
                (height * dpi.1 / 96.0).ceil().max(1.0) as u32,
            ),
            dpi: (dpi.0.to_bits(), dpi.1.to_bits()),
            size: (width.to_bits(), height.to_bits()),
            source_size: (canvas.size.0.to_bits(), canvas.size.1.to_bits()),
        })
    }

    fn bytes(self) -> u64 {
        (u64::from(self.pixels.0) * u64::from(self.pixels.1)).saturating_mul(4)
    }
}

struct Surface {
    identity: u64,
    revision: Option<u64>,
    spec: SurfaceSpec,
    target: ID2D1BitmapRenderTarget,
    bitmap: ID2D1Bitmap,
    brushes: Brushes,
}

#[derive(PartialEq, Eq, Hash)]
struct StrokeKey {
    cap: Cap,
    join: Join,
    dashes: Vec<u32>,
}

type Strokes = HashMap<StrokeKey, ID2D1StrokeStyle>;

#[derive(Default)]
pub(super) struct Cache {
    owner: Option<ID2D1RenderTarget>,
    // Oldest first; bounded to sixteen entries so lookup remains a small linear scan.
    surfaces: Vec<Surface>,
    strokes: Strokes,
    #[cfg(test)]
    replays: usize,
}

impl Cache {
    pub fn clear(&mut self) {
        self.surfaces.clear();
        self.owner = None;
    }

    pub fn draw(
        &mut self,
        target: &ID2D1RenderTarget,
        d2d: &ID2D1Factory,
        formats: &super::fonts::Formats,
        brushes: &mut Brushes,
        canvas: &Canvas<'_>,
    ) {
        if self
            .owner
            .as_ref()
            .is_none_or(|owner| owner.as_raw() != target.as_raw())
        {
            self.clear();
            self.owner = Some(target.clone());
        }
        let (mut dpi_x, mut dpi_y) = (96.0, 96.0);
        // SAFETY: target is valid on the rendering thread and output slots are live.
        unsafe { target.GetDpi(&mut dpi_x, &mut dpi_y) };
        let Some(spec) = SurfaceSpec::new(canvas, (dpi_x, dpi_y)) else {
            return;
        };
        // SAFETY: querying a capability does not change the active drawing session.
        let max_edge = unsafe { target.GetMaximumBitmapSize() };
        if spec.bytes() > MAX_SURFACE_BYTES || spec.pixels.0 > max_edge || spec.pixels.1 > max_edge
        {
            replay(
                target,
                d2d,
                formats,
                brushes,
                &mut self.strokes,
                canvas,
                false,
            );
            return;
        }
        let existing = self
            .surfaces
            .iter()
            .position(|s| s.identity == canvas.scene.identity && s.spec == spec);
        let surface = if let Some(index) = existing {
            Some(self.surfaces.remove(index))
        } else {
            if spec.bytes() <= MAX_CACHE_BYTES {
                // Evict before allocating, rather than briefly retaining two full budgets.
                self.make_room(spec.bytes());
            }
            Self::create_surface(target, canvas.scene.identity, spec)
        };
        let Some(mut surface) = surface else {
            // Keep the vector path available on targets that cannot allocate a compatible bitmap.
            replay(
                target,
                d2d,
                formats,
                brushes,
                &mut self.strokes,
                canvas,
                false,
            );
            return;
        };
        if surface.revision != Some(canvas.scene.canvas_rev) {
            let local = Canvas {
                rect: Rect::from_size(0.0, 0.0, canvas.rect.width(), canvas.rect.height()),
                size: canvas.size,
                scene: canvas.scene,
                backdrop: None,
                clear: 0,
            };
            // SAFETY: the compatible target owns its transparent pixels; draw sessions are paired.
            let drawn = unsafe {
                surface.target.BeginDraw();
                surface.target.Clear(Some(&D2D1_COLOR_F::default()));
                replay(
                    &surface.target,
                    d2d,
                    formats,
                    &mut surface.brushes,
                    &mut self.strokes,
                    &local,
                    true,
                );
                surface.target.EndDraw(None, None)
            };
            if let Err(error) = drawn {
                super::gfx_log(&format!("Canvas EndDraw failed: {error:?}"));
                replay(
                    target,
                    d2d,
                    formats,
                    brushes,
                    &mut self.strokes,
                    canvas,
                    false,
                );
                return;
            }
            surface.revision = Some(canvas.scene.canvas_rev);
            #[cfg(test)]
            {
                self.replays += 1;
            }
        }
        // The CSS background is outside the bitmap: clearRect reveals it and underlying content.
        if let Some((color, alpha)) = canvas.backdrop {
            if let Some(brush) = brushes.get_alpha(color, alpha) {
                // SAFETY: brush belongs to the destination render target.
                unsafe { target.FillRectangle(&d2d_rect(&canvas.rect), &brush) };
            }
        }
        let source = Rect::from_size(0.0, 0.0, canvas.rect.width(), canvas.rect.height());
        // SAFETY: bitmap belongs to the destination's compatible resource domain.
        unsafe {
            target.DrawBitmap(
                &surface.bitmap,
                Some(&d2d_rect(&canvas.rect)),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&d2d_rect(&source)),
            );
        }
        if spec.bytes() <= MAX_CACHE_BYTES {
            self.make_room(spec.bytes());
            self.surfaces.push(surface);
        }
    }

    fn make_room(&mut self, bytes: u64) {
        while self.surfaces.len() >= MAX_CANVASES
            || self.surfaces.iter().map(|s| s.spec.bytes()).sum::<u64>() + bytes > MAX_CACHE_BYTES
        {
            self.surfaces.remove(0);
        }
    }

    fn create_surface(
        target: &ID2D1RenderTarget,
        identity: u64,
        spec: SurfaceSpec,
    ) -> Option<Surface> {
        let pixels = D2D_SIZE_U {
            width: spec.pixels.0,
            height: spec.pixels.1,
        };
        let format = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        // SAFETY: sizes are positive; the compatible target is bound to this resource domain.
        let compatible = unsafe {
            target.CreateCompatibleRenderTarget(
                None,
                Some(&pixels),
                Some(&format),
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
        }
        .ok()?;
        // Keep parent DPI exactly; the ceil-sized pixel buffer can have a fractional spare DIP.
        unsafe {
            compatible.SetDpi(f32::from_bits(spec.dpi.0), f32::from_bits(spec.dpi.1));
            compatible.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        // SAFETY: the bitmap retains the compatible target's backing store and updates on redraw.
        let bitmap = unsafe { compatible.GetBitmap() }.ok()?;
        let brushes = Brushes::new(compatible.cast().ok()?);
        Some(Surface {
            identity,
            revision: None,
            spec,
            target: compatible,
            bitmap,
            brushes,
        })
    }
}

/// 画布像素到窗口 DIP 的变换。
fn mapping(c: &Canvas<'_>) -> Matrix3x2 {
    Matrix3x2 {
        M11: c.rect.width() / c.size.0.max(1.0),
        M12: 0.0,
        M21: 0.0,
        M22: c.rect.height() / c.size.1.max(1.0),
        M31: c.rect.left,
        M32: c.rect.top,
    }
}

fn translated(m: &Matrix3x2, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M31: m.M31 + dx * m.M11,
        M32: m.M32 + dy * m.M22,
        ..*m
    }
}

fn geometry(
    d2d: &ID2D1Factory,
    paths: &[Vec<(f32, f32)>],
    filled: bool,
    even_odd: bool,
) -> Option<ID2D1PathGeometry> {
    // SAFETY: `d2d` 为有效的 Direct2D 工厂 COM 接口。
    let geometry = unsafe { d2d.CreatePathGeometry() }.ok()?;
    // SAFETY: 新建路径几何尚未填充，调用 `Open` 获取一次性写入 `ID2D1GeometrySink`。
    let sink = unsafe { geometry.Open() }.ok()?;
    // SAFETY: 按 `SetFillMode -> BeginFigure -> AddLines -> EndFigure -> Close` 合法状态机顺序填充顶点切片。
    unsafe {
        sink.SetFillMode(if even_odd {
            D2D1_FILL_MODE_ALTERNATE
        } else {
            D2D1_FILL_MODE_WINDING
        });
        for path in paths {
            let Some((first, rest)) = path.split_first() else {
                continue;
            };
            let closed = filled || (path.len() > 2 && path.first() == path.last());
            sink.BeginFigure(
                pt(first.0, first.1),
                if filled {
                    D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                },
            );
            let points: Vec<_> = rest.iter().map(|p| pt(p.0, p.1)).collect();
            sink.AddLines(&points);
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
        }
        sink.Close().ok()?;
    }
    Some(geometry)
}

fn stroke_style(
    d2d: &ID2D1Factory,
    cache: &mut Strokes,
    cap: Cap,
    join: Join,
    dash: &[f32],
    width: f32,
) -> Option<ID2D1StrokeStyle> {
    // Direct2D custom dashes are expressed in stroke-width units.
    let dashes: Vec<f32> = dash.iter().map(|d| d / width.max(0.01)).collect();
    let key = StrokeKey {
        cap,
        join,
        dashes: dashes.iter().map(|v| v.to_bits()).collect(),
    };
    if let Some(style) = cache.get(&key) {
        return Some(style.clone());
    }
    let cap_style: D2D1_CAP_STYLE = match cap {
        Cap::Butt => D2D1_CAP_STYLE_FLAT,
        Cap::Round => D2D1_CAP_STYLE_ROUND,
        Cap::Square => D2D1_CAP_STYLE_SQUARE,
    };
    let line_join: D2D1_LINE_JOIN = match join {
        Join::Miter => D2D1_LINE_JOIN_MITER_OR_BEVEL,
        Join::Round => D2D1_LINE_JOIN_ROUND,
        Join::Bevel => D2D1_LINE_JOIN_BEVEL,
    };
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: cap_style,
        endCap: cap_style,
        dashCap: cap_style,
        lineJoin: line_join,
        miterLimit: 10.0,
        dashStyle: if dash.is_empty() {
            D2D1_DASH_STYLE_SOLID
        } else {
            D2D1_DASH_STYLE_CUSTOM
        },
        dashOffset: 0.0,
    };
    // Direct2D 的自定义虚线以线宽为单位。
    // SAFETY: 当 `dashStyle == CUSTOM` 时 `dashes` 非空且在同步调用期间有效；否则传 `None`。
    let style =
        unsafe { d2d.CreateStrokeStyle(&props, (!dashes.is_empty()).then_some(dashes.as_slice())) }
            .ok()?;
    if cache.len() >= MAX_STROKES {
        cache.clear();
    }
    cache.insert(key, style.clone());
    Some(style)
}

fn brush(brushes: &mut Brushes, paint: Paint) -> Option<ID2D1SolidColorBrush> {
    brushes.get_alpha(paint.rgb, paint.alpha)
}

fn gradient_brush(
    target: &ID2D1RenderTarget,
    grad: &LinearGradient,
) -> Option<ID2D1LinearGradientBrush> {
    if grad.stops.len() < 2 {
        return None;
    }
    let stops: Vec<D2D1_GRADIENT_STOP> = grad
        .stops
        .iter()
        .map(|(pos, paint)| {
            let mut color = rgb(paint.rgb);
            color.a = paint.alpha.clamp(0.0, 1.0);
            D2D1_GRADIENT_STOP {
                position: pos.clamp(0.0, 1.0),
                color,
            }
        })
        .collect();
    // SAFETY: `stops` 至少包含两个有效色标，且与当前 `target` 处于同一线程与设备上下文。
    unsafe {
        let collection = target
            .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            .ok()?;
        target
            .CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: pt(grad.start.0, grad.start.1),
                    endPoint: pt(grad.end.0, grad.end.1),
                },
                None,
                &collection,
            )
            .ok()
    }
}

/// 近似的阴影：在偏移位置用渐宽的半透明描边叠出柔和边缘。
fn shadow_pass(
    target: &ID2D1RenderTarget,
    brushes: &mut Brushes,
    base: &Matrix3x2,
    geometry: &ID2D1PathGeometry,
    shadow: Shadow,
    fill: bool,
) {
    let m = translated(base, shadow.offset.0, shadow.offset.1);
    // SAFETY: `target` 处于活动 `BeginDraw` 会话中，退出前恢复原始 `base` 变换矩阵。
    unsafe {
        target.SetTransform(&m);
        if fill {
            if let Some(b) = brush(
                brushes,
                Paint {
                    alpha: shadow.color.alpha * 0.5,
                    ..shadow.color
                },
            ) {
                target.FillGeometry(geometry, &b, None);
            }
        }
        if shadow.blur > 0.0 {
            if let Some(b) = brush(
                brushes,
                Paint {
                    alpha: shadow.color.alpha * 0.16,
                    ..shadow.color
                },
            ) {
                for step in 1..=3 {
                    target.DrawGeometry(geometry, &b, shadow.blur * step as f32 / 3.0 * 1.6, None);
                }
            }
        }
        target.SetTransform(base);
    }
}

fn replay(
    target: &ID2D1RenderTarget,
    d2d: &ID2D1Factory,
    formats: &super::fonts::Formats,
    brushes: &mut Brushes,
    strokes: &mut Strokes,
    canvas: &Canvas<'_>,
    transparent: bool,
) {
    let base = mapping(canvas);
    let full = Rect::new(0.0, 0.0, canvas.size.0, canvas.size.1);
    // SAFETY: `PushAxisAlignedClip` 与函数末尾的 `PopAxisAlignedClip` 严格成对执行。
    unsafe {
        target.PushAxisAlignedClip(&d2d_rect(&canvas.rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        target.SetTransform(&base);
        if let Some((rgb, alpha)) = canvas.backdrop {
            if let Some(b) = brushes.get_alpha(rgb, alpha) {
                target.FillRectangle(&d2d_rect(&full), &b);
            }
        }
    }
    for op in &canvas.scene.ops {
        match op {
            Op::Fill {
                paths,
                paint,
                gradient,
                even_odd,
                shadow,
            } => {
                let Some(g) = geometry(d2d, paths, true, *even_odd) else {
                    continue;
                };
                if let Some(s) = shadow {
                    shadow_pass(target, brushes, &base, &g, *s, true);
                }
                if let Some(gb) = gradient.as_ref().and_then(|gr| gradient_brush(target, gr)) {
                    // SAFETY: `g` 与 `gb` 分别属于同一 `d2d` 工厂与 `target` 设备上下文。
                    unsafe { target.FillGeometry(&g, &gb, None) };
                } else if let Some(b) = brush(brushes, *paint) {
                    // SAFETY: `g` 与缓存纯色画刷 `b` 在当前 `BeginDraw` 会话内有效。
                    unsafe { target.FillGeometry(&g, &b, None) };
                }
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
                let Some(g) = geometry(d2d, paths, false, false) else {
                    continue;
                };
                if let Some(s) = shadow {
                    shadow_pass(target, brushes, &base, &g, *s, false);
                }
                let style = stroke_style(d2d, strokes, *cap, *join, dash, *width);
                if let Some(gb) = gradient.as_ref().and_then(|gr| gradient_brush(target, gr)) {
                    // SAFETY: `g`、`gb` 与可选 `style` 均为有效的同工厂/同目标 D2D 资源。
                    unsafe { target.DrawGeometry(&g, &gb, *width, style.as_ref()) };
                } else if let Some(b) = brush(brushes, *paint) {
                    // SAFETY: `g`、`b` 与可选 `style` 均为有效的同工厂/同目标 D2D 资源。
                    unsafe { target.DrawGeometry(&g, &b, *width, style.as_ref()) };
                }
            }
            Op::Text {
                text,
                x,
                y,
                size,
                paint,
                align,
                baseline,
                bold,
                mono,
                max_width,
                shadow,
            } => {
                let style = if *mono {
                    TextStyle::Mono
                } else {
                    TextStyle::Body
                };
                let emphasis = if *bold {
                    Emphasis::Bold
                } else {
                    Emphasis::None
                };
                let Some(format) = formats
                    .get(&(style, Align::Leading, emphasis))
                    .or_else(|| formats.get(&(style, Align::Leading, Emphasis::None)))
                else {
                    continue;
                };
                let em = style.font_size().max(1.0);
                let mut k = size / em;
                let mut width =
                    crate::ui::text::measure(text, style) * if *bold { 1.06 } else { 1.0 };
                if *max_width > 0.0 && width * k > *max_width {
                    k = *max_width / width.max(0.01);
                    width = *max_width / k;
                }
                let left = match align {
                    TextAlign::Left => *x,
                    TextAlign::Center => x - width * k / 2.0,
                    TextAlign::Right => x - width * k,
                };
                let center = match baseline {
                    Baseline::Middle => *y,
                    Baseline::Alphabetic => y - size * 0.3,
                    Baseline::Top => y + size * 0.5,
                    Baseline::Bottom => y - size * 0.5,
                };
                let box_h = em * 1.4;
                let local = Rect::new(0.0, 0.0, width + em, box_h);
                let utf16: Vec<u16> = text.encode_utf16().collect();
                let place = |dx: f32, dy: f32| Matrix3x2 {
                    M11: k * base.M11,
                    M12: 0.0,
                    M21: 0.0,
                    M22: k * base.M22,
                    M31: base.M31 + (left + dx) * base.M11,
                    M32: base.M32 + (center - box_h * k / 2.0 + dy) * base.M22,
                };
                // SAFETY: `utf16`、`format` 与画刷在同步 `DrawText` 调用期间有效，结束后还原 `base` 变换。
                unsafe {
                    if let Some(s) = shadow.filter(|s| s.offset != (0.0, 0.0)) {
                        if let Some(b) = brush(brushes, s.color) {
                            target.SetTransform(&place(s.offset.0, s.offset.1));
                            target.DrawText(
                                &utf16,
                                &format,
                                &d2d_rect(&local),
                                &b,
                                Default::default(),
                                Default::default(),
                            );
                        }
                    }
                    if let Some(b) = brush(brushes, *paint) {
                        target.SetTransform(&place(0.0, 0.0));
                        target.DrawText(
                            &utf16,
                            &format,
                            &d2d_rect(&local),
                            &b,
                            Default::default(),
                            Default::default(),
                        );
                    }
                    target.SetTransform(&base);
                }
            }
            Op::Clear { x, y, w, h } => {
                let r = Rect::new(*x, *y, x + w, y + h).intersect(&full);
                if transparent {
                    if !r.is_empty() {
                        // Clear replaces premultiplied pixels, unlike a transparent source-over fill.
                        // SAFETY: this local clip is paired and Clear affects only the offscreen target.
                        unsafe {
                            target.PushAxisAlignedClip(
                                &d2d_rect(&r),
                                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            );
                            target.Clear(Some(&D2D1_COLOR_F::default()));
                            target.PopAxisAlignedClip();
                        }
                    }
                    continue;
                }
                if let (false, Some(b)) = (r.is_empty(), brushes.get(canvas.clear)) {
                    // SAFETY: `b` 为绑定到当前 `target` 的有效纯色画刷。
                    unsafe { target.FillRectangle(&d2d_rect(&r), &b) };
                    if let Some((rgb, alpha)) = canvas.backdrop.filter(|(_, a)| *a < 0.99) {
                        if let Some(b) = brushes.get_alpha(rgb, alpha) {
                            // SAFETY: 半透明底色画刷 `b` 属于当前 `target`。
                            unsafe { target.FillRectangle(&d2d_rect(&r), &b) };
                        }
                    }
                }
            }
        }
    }
    // SAFETY: 恢复单位矩阵并与函数入口的 `PushAxisAlignedClip` 成对弹出裁剪栈。
    unsafe {
        target.SetTransform(&Matrix3x2::identity());
        target.PopAxisAlignedClip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawList;
    use serde_json::json;
    use std::sync::Arc;

    fn scene() -> Arc<Scene> {
        let mut scene = Scene::default();
        scene.apply(
            false,
            &[
                json!([
                    "f",
                    "rgba(255,0,0,0.5)",
                    1,
                    0,
                    [[0, 0, 10, 0, 10, 10, 0, 10]]
                ]),
                json!(["c", 5, 0, 5, 10]),
            ],
        );
        Arc::new(scene)
    }

    fn list(scene: Arc<Scene>, rect: Rect, backdrop: Option<(u32, f32)>) -> DrawList {
        let mut list = DrawList::new();
        list.canvas(rect, (10.0, 10.0), scene, backdrop, 0xFFFFFF);
        list
    }

    fn render(renderer: &mut super::super::Renderer, list: &DrawList, background: Option<u32>) {
        let target = renderer.target.clone().unwrap();
        // SAFETY: fixture owns both target and render session on this test thread.
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&background.map(rgb).unwrap_or_default()));
            renderer.replay(&target, list);
            target.EndDraw(None, None).unwrap();
        }
    }

    fn pixel(snapshot: &super::super::Snapshot, x: i32, y: i32) -> [u8; 4] {
        use windows::Win32::Graphics::Imaging::WICRect;
        let mut value = [0; 4];
        // SAFETY: the one-pixel read fits its four-byte BGRA output buffer.
        unsafe {
            snapshot
                .bitmap
                .CopyPixels(
                    &WICRect {
                        X: x,
                        Y: y,
                        Width: 1,
                        Height: 1,
                    },
                    4,
                    &mut value,
                )
                .unwrap();
        }
        value
    }

    fn close(actual: [u8; 4], expected: [u8; 4]) {
        assert!(
            actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 3),
            "pixel {actual:?}, expected {expected:?}"
        );
    }

    #[test]
    fn compatible_canvas_preserves_alpha_clear_coordinates_and_backdrop() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let snapshot = renderer.prepare_snapshot(96, 96, 144.0).unwrap();
        let scene = scene();
        let rect = Rect::from_size(4.0, 6.0, 20.0, 20.0);
        let drawing = list(scene.clone(), rect, None);
        render(&mut renderer, &drawing, None);
        close(pixel(&snapshot, 12, 18), [0, 0, 128, 128]);
        close(pixel(&snapshot, 33, 18), [0, 0, 0, 0]);
        close(pixel(&snapshot, 2, 2), [0, 0, 0, 0]);
        assert_eq!(renderer.canvases.replays, 1);

        let drawing = list(scene, rect, Some((0x0000FF, 0.5)));
        render(&mut renderer, &drawing, Some(0xFFFFFF));
        close(pixel(&snapshot, 12, 18), [127, 63, 191, 255]);
        close(pixel(&snapshot, 33, 18), [255, 127, 127, 255]);
        assert_eq!(
            renderer.canvases.replays, 1,
            "background change must only composite"
        );
    }

    #[test]
    fn canvas_cache_reuses_moves_and_invalidates_revision_dpi_size_and_target() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let _snapshot = renderer.prepare_snapshot(96, 96, 96.0).unwrap();
        let scene = scene();
        let first = list(scene.clone(), Rect::from_size(2.0, 2.0, 20.0, 20.0), None);
        render(&mut renderer, &first, None);
        render(&mut renderer, &first, None);
        let moved = list(scene.clone(), Rect::from_size(30.0, 30.0, 20.0, 20.0), None);
        render(&mut renderer, &moved, None);
        assert_eq!(renderer.canvases.replays, 1);
        let mut revised = (*scene).clone();
        revised.apply(false, &[json!(["c", 0, 0, 1, 1])]);
        render(
            &mut renderer,
            &list(
                Arc::new(revised),
                Rect::from_size(2.0, 2.0, 20.0, 20.0),
                None,
            ),
            None,
        );
        assert_eq!(renderer.canvases.replays, 2);
        render(
            &mut renderer,
            &list(scene.clone(), Rect::from_size(2.0, 2.0, 30.0, 20.0), None),
            None,
        );
        assert_eq!(renderer.canvases.replays, 3);
        renderer.set_window_dpi(144, 144);
        render(&mut renderer, &first, None);
        assert_eq!(renderer.canvases.replays, 4);
        let _replacement = renderer.prepare_snapshot(96, 96, 144.0).unwrap();
        render(&mut renderer, &first, None);
        assert_eq!(renderer.canvases.replays, 5);
    }

    #[test]
    fn canvas_lru_is_bounded_and_reuses_normalized_stroke_styles() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let _snapshot = renderer.prepare_snapshot(16, 16, 96.0).unwrap();
        let mut scenes = Vec::new();
        for _ in 0..MAX_CANVASES + 1 {
            let scene = scene();
            render(
                &mut renderer,
                &list(scene.clone(), Rect::from_size(0.0, 0.0, 8.0, 8.0), None),
                None,
            );
            scenes.push(scene);
        }
        assert_eq!(renderer.canvases.surfaces.len(), MAX_CANVASES);
        assert!(!renderer
            .canvases
            .surfaces
            .iter()
            .any(|surface| surface.identity == scenes[0].identity));
        let replay_count = renderer.canvases.replays;
        render(
            &mut renderer,
            &list(
                scenes.last().unwrap().clone(),
                Rect::from_size(1.0, 1.0, 8.0, 8.0),
                None,
            ),
            None,
        );
        assert_eq!(renderer.canvases.replays, replay_count);
        let mut styles = Strokes::new();
        let first = stroke_style(
            &renderer.d2d,
            &mut styles,
            Cap::Round,
            Join::Round,
            &[4.0, 2.0],
            2.0,
        )
        .unwrap();
        let second = stroke_style(
            &renderer.d2d,
            &mut styles,
            Cap::Round,
            Join::Round,
            &[8.0, 4.0],
            4.0,
        )
        .unwrap();
        assert_eq!(first.as_raw(), second.as_raw());
        assert_eq!(styles.len(), 1);
        let spec = renderer.canvases.surfaces[0].spec;
        assert_eq!(spec.bytes(), 8 * 8 * 4);
        assert!(
            renderer
                .canvases
                .surfaces
                .iter()
                .map(|surface| surface.spec.bytes())
                .sum::<u64>()
                <= MAX_CACHE_BYTES
        );
    }

    #[test]
    fn canvas_lru_evicts_by_pixel_budget_before_entry_limit() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let _snapshot = renderer.prepare_snapshot(16, 16, 96.0).unwrap();
        let mut scenes = Vec::new();
        for _ in 0..9 {
            let scene = scene();
            render(
                &mut renderer,
                &list(
                    scene.clone(),
                    Rect::from_size(0.0, 0.0, 1024.0, 1024.0),
                    None,
                ),
                None,
            );
            scenes.push(scene);
        }
        assert_eq!(renderer.canvases.surfaces.len(), 8);
        assert!(!renderer
            .canvases
            .surfaces
            .iter()
            .any(|surface| surface.identity == scenes[0].identity));
        assert_eq!(
            renderer
                .canvases
                .surfaces
                .iter()
                .map(|surface| surface.spec.bytes())
                .sum::<u64>(),
            MAX_CACHE_BYTES
        );
    }

    #[test]
    fn oversize_canvas_keeps_vector_fallback_without_allocating_surface() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let snapshot = renderer.prepare_snapshot(16, 16, 96.0).unwrap();
        // WIC software targets can accept very wide bitmaps. Exceed our byte limit,
        // rather than assuming an implementation-specific maximum edge length.
        let width = (MAX_SURFACE_BYTES / (16 * 4) + 1) as f32;
        let rect = Rect::from_size(0.0, 0.0, width, 16.0);
        let scene = scene();
        let canvas = Canvas {
            rect,
            size: (10.0, 10.0),
            scene: &scene,
            backdrop: None,
            clear: 0xFFFFFF,
        };
        assert!(SurfaceSpec::new(&canvas, (96.0, 96.0)).unwrap().bytes() > MAX_SURFACE_BYTES);
        let mut drawing = DrawList::new();
        drawing.push_clip(Rect::from_size(0.0, 0.0, 8.0, 16.0));
        drawing.canvas(rect, (10.0, 10.0), scene, None, 0xFFFFFF);
        drawing.pop_clip();
        render(&mut renderer, &drawing, Some(0xFFFFFF));
        close(pixel(&snapshot, 4, 4), [127, 127, 255, 255]);
        close(pixel(&snapshot, 12, 4), [255, 255, 255, 255]);
        assert!(renderer.canvases.surfaces.is_empty());
        assert_eq!(renderer.canvases.replays, 0);
    }

    /// Real software Direct2D work: compare static bitmap reuse with forced vector replay.
    #[test]
    #[ignore]
    fn bench_canvas_static_redraw() {
        let mut renderer = super::super::Renderer::new().unwrap();
        let _snapshot = renderer.prepare_snapshot(640, 360, 96.0).unwrap();
        let mut scene = Scene::default();
        let ops: Vec<_> = (0..600)
            .map(|i| {
                let (x, y) = (i % 40 * 16, i / 40 * 24);
                json!([
                    "f",
                    "rgba(50,120,220,0.5)",
                    1,
                    0,
                    [[x, y, x + 12, y, x + 12, y + 18, x, y + 18]]
                ])
            })
            .collect();
        scene.apply(false, &ops);
        let mut drawing = DrawList::new();
        drawing.canvas(
            Rect::from_size(0.0, 0.0, 640.0, 360.0),
            (640.0, 360.0),
            Arc::new(scene),
            None,
            0xFFFFFF,
        );
        render(&mut renderer, &drawing, Some(0xFFFFFF));
        let started = std::time::Instant::now();
        for _ in 0..60 {
            render(&mut renderer, &drawing, Some(0xFFFFFF));
        }
        let cached = started.elapsed();
        let started = std::time::Instant::now();
        for _ in 0..60 {
            renderer.canvases.clear();
            render(&mut renderer, &drawing, Some(0xFFFFFF));
        }
        println!(
            "canvas 600 ops: cached {:?}/frame, replay {:?}/frame",
            cached / 60,
            started.elapsed() / 60
        );
    }
}
