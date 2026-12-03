//! 文档图片位图、点击区域、选框与缩放手柄共用的边界几何。
use super::*;

pub fn image_frame(line: &LaidOutLine, area: Rect, scroll: f32) -> Rect {
    let frame = image_local_frame(line, content_width(area));
    Rect::new(
        area.left + padding_x() + frame.left,
        area.top + frame.top - scroll,
        area.left + padding_x() + frame.right,
        area.top + frame.bottom - scroll,
    )
}

pub(crate) fn image_local_frame(line: &LaidOutLine, width: f32) -> Rect {
    let available = (width - line.x).max(1.0);
    let requested = line
        .runs
        .get(2)
        .and_then(|run| run.text.parse::<f32>().ok())
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(available);
    let width = requested.min(available);
    Rect::from_size(
        line.x,
        line.y,
        width,
        (line.height * width / requested).max(1.0),
    )
}
