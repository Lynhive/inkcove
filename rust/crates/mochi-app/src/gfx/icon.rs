//! 图标几何与样式一起缓存；填充路径显式采用 SVG 的环绕规则。

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_ALTERNATE, D2D1_FILL_MODE_WINDING,
    D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows_numerics::Matrix3x2;

use crate::ui::icons::{self, FillRule, Icon, IconFill, IconShape, PathCmd, ShapeStyle};
use crate::ui::layout::Rect;

use super::{gfx_log, pt, Brushes};

struct CachedShape<G = ID2D1PathGeometry> {
    geometry: Option<G>,
    style: ShapeStyle,
}

pub(super) struct CachedIcon {
    view_box: f32,
    shapes: Vec<CachedShape>,
}

impl CachedIcon {
    pub(super) fn build(d2d: &ID2D1Factory, icon: Icon) -> Self {
        let shapes = icons::lookup(icon).unwrap_or(&[]);
        let mut index = 0;
        let cached = cache_shapes(shapes, |shape| {
            let result = build_geometry_styled(
                d2d,
                &shape.cmds,
                matches!(shape.style, ShapeStyle::Fill(_)),
                shape.fill_rule,
            );
            if let Err(error) = &result {
                gfx_log(&format!("图标 {} 路径 {index} 构建失败: {error}", icon.0));
            }
            index += 1;
            result.ok()
        });
        Self {
            view_box: icons::view_box(icon),
            shapes: cached,
        }
    }

    pub(super) fn draw(
        &self,
        target: &ID2D1RenderTarget,
        brushes: &mut Brushes,
        rect: Rect,
        color: u32,
        stroke: &ID2D1StrokeStyle,
    ) {
        let size = rect.width().min(rect.height());
        let scale = size / self.view_box;
        let transform = Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: rect.left + (rect.width() - size) / 2.0,
            M32: rect.top + (rect.height() - size) / 2.0,
        };
        // SAFETY: `target` 处于活动绘制会话中，所有缓存路径几何均由同一 D2D 工厂创建，退出前还原 `previous` 变换。
        unsafe {
            let mut previous = Matrix3x2::identity();
            target.GetTransform(&mut previous);
            target.SetTransform(&transform);
            for shape in &self.shapes {
                let Some(geometry) = &shape.geometry else {
                    continue;
                };
                let paint = match shape.style {
                    ShapeStyle::Fill(IconFill::Rgb(rgb)) => rgb,
                    ShapeStyle::Stroke | ShapeStyle::Fill(IconFill::CurrentColor) => color,
                };
                let Some(brush) = brushes.get(paint) else {
                    continue;
                };
                match shape.style {
                    ShapeStyle::Stroke => {
                        target.DrawGeometry(geometry, &brush, icons::STROKE_WIDTH, Some(stroke));
                    }
                    ShapeStyle::Fill(_) => target.FillGeometry(geometry, &brush, None),
                }
            }
            target.SetTransform(&previous);
        }
    }
}

/// 每个输入路径始终产生一项缓存；失败不会把后续样式移到错误的几何上。
fn cache_shapes<G>(
    shapes: &[IconShape],
    mut build: impl FnMut(&IconShape) -> Option<G>,
) -> Vec<CachedShape<G>> {
    shapes
        .iter()
        .map(|shape| CachedShape {
            geometry: build(shape),
            style: shape.style,
        })
        .collect()
}

#[cfg(test)]
pub(super) fn build_geometry(d2d: &ID2D1Factory, cmds: &[PathCmd]) -> Result<ID2D1PathGeometry> {
    build_geometry_with(d2d, cmds, false)
}

pub(super) fn build_geometry_with(
    d2d: &ID2D1Factory,
    cmds: &[PathCmd],
    filled: bool,
) -> Result<ID2D1PathGeometry> {
    build_geometry_styled(d2d, cmds, filled, FillRule::Nonzero)
}

/// SVG 的 A 参数与 D2D AddArc 对应；sweep=1 在 y 轴朝下时为顺时针。
fn build_geometry_styled(
    d2d: &ID2D1Factory,
    cmds: &[PathCmd],
    filled: bool,
    fill_rule: FillRule,
) -> Result<ID2D1PathGeometry> {
    // SAFETY: `d2d` 为有效的 Direct2D 工厂接口。
    let geometry = unsafe { d2d.CreatePathGeometry()? };
    // SAFETY: 新创建的 `ID2D1PathGeometry` 仅在此处 `Open` 一次。
    let sink = unsafe { geometry.Open()? };
    let mut open = false;
    let begin = if filled {
        D2D1_FIGURE_BEGIN_FILLED
    } else {
        D2D1_FIGURE_BEGIN_HOLLOW
    };
    // SAFETY: `open` 状态保证所有曲线/直线命令仅在 `BeginFigure` 之后发出，并在 `Close` 前闭合未结束的子路径。
    unsafe {
        // D2D 默认为 ALTERNATE；SVG 默认 nonzero，必须在 BeginFigure 前设置。
        sink.SetFillMode(match fill_rule {
            FillRule::Nonzero => D2D1_FILL_MODE_WINDING,
            FillRule::EvenOdd => D2D1_FILL_MODE_ALTERNATE,
        });
        for cmd in cmds {
            match *cmd {
                PathCmd::MoveTo(x, y) => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(pt(x, y), begin);
                    open = true;
                }
                PathCmd::LineTo(x, y) => {
                    if open {
                        sink.AddLine(pt(x, y));
                    }
                }
                PathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                    if open {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: pt(x1, y1),
                            point2: pt(x2, y2),
                            point3: pt(x, y),
                        });
                    }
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
                    if open {
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: pt(x, y),
                            size: D2D_SIZE_F {
                                width: rx,
                                height: ry,
                            },
                            rotationAngle: rotation,
                            sweepDirection: if sweep {
                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                            } else {
                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                            },
                            arcSize: if large {
                                D2D1_ARC_SIZE_LARGE
                            } else {
                                D2D1_ARC_SIZE_SMALL
                            },
                        });
                    }
                }
                PathCmd::Close => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                }
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
    }
    Ok(geometry)
}

#[cfg(test)]
mod tests;
