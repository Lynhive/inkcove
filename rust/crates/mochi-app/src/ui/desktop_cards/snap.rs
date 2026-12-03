//! 桌面卡片边缘对齐与等距磁吸求解器，供工作台预览图与真实桌面窗口拖拽共用。

use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::layout::Rect;

/// 磁吸辅助线类型：边缘/中心对齐线，或三卡等距间隔标尺。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SnapGuide {
    /// `vertical == true` 时 `pos` 为 X 坐标，区间 `[start, end]` 为 Y 范围；反之亦然。
    Align {
        vertical: bool,
        pos: f32,
        start: f32,
        end: f32,
    },
    /// `horizontal == true` 时每段为 `(left, right, center_y)`；否则为 `(top, bottom, center_x)`。
    EqualGap {
        horizontal: bool,
        gap: f32,
        first: (f32, f32, f32),
        second: (f32, f32, f32),
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SnapOutput {
    pub rect: Rect,
    pub guides: Vec<SnapGuide>,
}

#[derive(Clone, Copy)]
struct Candidate {
    delta: f32,
    guide: SnapGuide,
}

fn center_x(r: Rect) -> f32 {
    (r.left + r.right) * 0.5
}

fn center_y(r: Rect) -> f32 {
    (r.top + r.bottom) * 0.5
}

fn mid_band_y(a: Rect, b: Rect) -> f32 {
    let top = a.top.max(b.top);
    let bottom = a.bottom.min(b.bottom);
    if bottom >= top {
        (top + bottom) * 0.5
    } else {
        (center_y(a) + center_y(b)) * 0.5
    }
}

fn mid_band_x(a: Rect, b: Rect) -> f32 {
    let left = a.left.max(b.left);
    let right = a.right.min(b.right);
    if right >= left {
        (left + right) * 0.5
    } else {
        (center_x(a) + center_x(b)) * 0.5
    }
}

fn bands_relate_y(a: Rect, b: Rect) -> bool {
    let overlap = a.bottom.min(b.bottom) - a.top.max(b.top);
    overlap > -160.0
}

fn bands_relate_x(a: Rect, b: Rect) -> bool {
    let overlap = a.right.min(b.right) - a.left.max(b.left);
    overlap > -160.0
}

/// 求解 `moving` 相对于兄弟卡片 `siblings` 与工作区边界 `work` 的边缘对齐及等距磁吸。
pub(crate) fn solve_card_snap(
    moving: Rect,
    siblings: &[Rect],
    work: Rect,
    threshold: f32,
) -> SnapOutput {
    if threshold <= 0.0 || moving.is_empty() {
        return SnapOutput {
            rect: moving,
            guides: Vec::new(),
        };
    }

    let mut x_cands = Vec::new();
    let mut y_cands = Vec::new();

    if !work.is_empty() {
        for (target, anchor) in [(work.left, moving.left), (work.right, moving.right)] {
            let delta = target - anchor;
            if delta.abs() <= threshold {
                x_cands.push(Candidate {
                    delta,
                    guide: SnapGuide::Align {
                        vertical: true,
                        pos: target,
                        start: work.top,
                        end: work.bottom,
                    },
                });
            }
        }
        for (target, anchor) in [(work.top, moving.top), (work.bottom, moving.bottom)] {
            let delta = target - anchor;
            if delta.abs() <= threshold {
                y_cands.push(Candidate {
                    delta,
                    guide: SnapGuide::Align {
                        vertical: false,
                        pos: target,
                        start: work.left,
                        end: work.right,
                    },
                });
            }
        }
    }

    let m_cx = center_x(moving);
    let m_cy = center_y(moving);
    for s in siblings {
        if s.is_empty() {
            continue;
        }
        let s_cx = center_x(*s);
        let s_cy = center_y(*s);
        for (target, anchor) in [
            (s.left, moving.left),
            (s.right, moving.left),
            (s.left, moving.right),
            (s.right, moving.right),
            (s_cx, m_cx),
        ] {
            let delta = target - anchor;
            if delta.abs() <= threshold {
                x_cands.push(Candidate {
                    delta,
                    guide: SnapGuide::Align {
                        vertical: true,
                        pos: target,
                        start: moving.top.min(s.top),
                        end: moving.bottom.max(s.bottom),
                    },
                });
            }
        }
        for (target, anchor) in [
            (s.top, moving.top),
            (s.bottom, moving.top),
            (s.top, moving.bottom),
            (s.bottom, moving.bottom),
            (s_cy, m_cy),
        ] {
            let delta = target - anchor;
            if delta.abs() <= threshold {
                y_cands.push(Candidate {
                    delta,
                    guide: SnapGuide::Align {
                        vertical: false,
                        pos: target,
                        start: moving.left.min(s.left),
                        end: moving.right.max(s.right),
                    },
                });
            }
        }
    }

    // 横向与纵向三卡等距磁吸（A - B - M、M - A - B、A - M - B）
    for (i, a) in siblings.iter().enumerate() {
        for (j, b) in siblings.iter().enumerate() {
            if i == j || a.is_empty() || b.is_empty() {
                continue;
            }
            let h_gap = b.left - a.right;
            if h_gap >= 4.0 && bands_relate_y(*a, *b) {
                // 1) M 在 B 右侧：gap(A, B) == gap(B, M)
                let target_left = b.right + h_gap;
                let dx = target_left - moving.left;
                if dx.abs() <= threshold && bands_relate_y(*b, moving) {
                    let m2 =
                        Rect::from_size(target_left, moving.top, moving.width(), moving.height());
                    x_cands.push(Candidate {
                        delta: dx,
                        guide: SnapGuide::EqualGap {
                            horizontal: true,
                            gap: h_gap,
                            first: (a.right, b.left, mid_band_y(*a, *b)),
                            second: (b.right, m2.left, mid_band_y(*b, m2)),
                        },
                    });
                }
                // 2) M 在 A 左侧：gap(M, A) == gap(A, B)
                let target_right = a.left - h_gap;
                let dx = target_right - moving.right;
                if dx.abs() <= threshold && bands_relate_y(*a, moving) {
                    let m2 = Rect::from_size(
                        target_right - moving.width(),
                        moving.top,
                        moving.width(),
                        moving.height(),
                    );
                    x_cands.push(Candidate {
                        delta: dx,
                        guide: SnapGuide::EqualGap {
                            horizontal: true,
                            gap: h_gap,
                            first: (m2.right, a.left, mid_band_y(m2, *a)),
                            second: (a.right, b.left, mid_band_y(*a, *b)),
                        },
                    });
                }
                // 3) M 在 A 与 B 中间：gap(A, M) == gap(M, B)
                if h_gap >= moving.width() + 8.0 && bands_relate_y(*a, moving) {
                    let mid_gap = (h_gap - moving.width()) * 0.5;
                    let target_left = a.right + mid_gap;
                    let dx = target_left - moving.left;
                    if dx.abs() <= threshold {
                        let m2 = Rect::from_size(
                            target_left,
                            moving.top,
                            moving.width(),
                            moving.height(),
                        );
                        x_cands.push(Candidate {
                            delta: dx,
                            guide: SnapGuide::EqualGap {
                                horizontal: true,
                                gap: mid_gap,
                                first: (a.right, m2.left, mid_band_y(*a, m2)),
                                second: (m2.right, b.left, mid_band_y(m2, *b)),
                            },
                        });
                    }
                }
            }

            let v_gap = b.top - a.bottom;
            if v_gap >= 4.0 && bands_relate_x(*a, *b) {
                // 1) M 在 B 下方：gap(A, B) == gap(B, M)
                let target_top = b.bottom + v_gap;
                let dy = target_top - moving.top;
                if dy.abs() <= threshold && bands_relate_x(*b, moving) {
                    let m2 =
                        Rect::from_size(moving.left, target_top, moving.width(), moving.height());
                    y_cands.push(Candidate {
                        delta: dy,
                        guide: SnapGuide::EqualGap {
                            horizontal: false,
                            gap: v_gap,
                            first: (a.bottom, b.top, mid_band_x(*a, *b)),
                            second: (b.bottom, m2.top, mid_band_x(*b, m2)),
                        },
                    });
                }
                // 2) M 在 A 上方：gap(M, A) == gap(A, B)
                let target_bottom = a.top - v_gap;
                let dy = target_bottom - moving.bottom;
                if dy.abs() <= threshold && bands_relate_x(*a, moving) {
                    let m2 = Rect::from_size(
                        moving.left,
                        target_bottom - moving.height(),
                        moving.width(),
                        moving.height(),
                    );
                    y_cands.push(Candidate {
                        delta: dy,
                        guide: SnapGuide::EqualGap {
                            horizontal: false,
                            gap: v_gap,
                            first: (m2.bottom, a.top, mid_band_x(m2, *a)),
                            second: (a.bottom, b.top, mid_band_x(*a, *b)),
                        },
                    });
                }
                // 3) M 在 A 与 B 中间：gap(A, M) == gap(M, B)
                if v_gap >= moving.height() + 8.0 && bands_relate_x(*a, moving) {
                    let mid_gap = (v_gap - moving.height()) * 0.5;
                    let target_top = a.bottom + mid_gap;
                    let dy = target_top - moving.top;
                    if dy.abs() <= threshold {
                        let m2 = Rect::from_size(
                            moving.left,
                            target_top,
                            moving.width(),
                            moving.height(),
                        );
                        y_cands.push(Candidate {
                            delta: dy,
                            guide: SnapGuide::EqualGap {
                                horizontal: false,
                                gap: mid_gap,
                                first: (a.bottom, m2.top, mid_band_x(*a, m2)),
                                second: (m2.bottom, b.top, mid_band_x(m2, *b)),
                            },
                        });
                    }
                }
            }
        }
    }

    let best_x = x_cands
        .iter()
        .copied()
        .min_by(|l, r| l.delta.abs().total_cmp(&r.delta.abs()));
    let best_y = y_cands
        .iter()
        .copied()
        .min_by(|l, r| l.delta.abs().total_cmp(&r.delta.abs()));

    let dx = best_x.map_or(0.0, |c| c.delta);
    let dy = best_y.map_or(0.0, |c| c.delta);
    let snapped = Rect::from_size(
        moving.left + dx,
        moving.top + dy,
        moving.width(),
        moving.height(),
    );

    let mut guides = Vec::new();
    if best_x.is_some() {
        for c in &x_cands {
            if (c.delta - dx).abs() <= 0.5 {
                let adjusted = match c.guide {
                    SnapGuide::Align {
                        vertical: true,
                        pos,
                        start,
                        end,
                    } => SnapGuide::Align {
                        vertical: true,
                        pos,
                        start: start.min(snapped.top),
                        end: end.max(snapped.bottom),
                    },
                    other => other,
                };
                if !guides.contains(&adjusted) {
                    guides.push(adjusted);
                }
            }
        }
    }
    if best_y.is_some() {
        for c in &y_cands {
            if (c.delta - dy).abs() <= 0.5 {
                let adjusted = match c.guide {
                    SnapGuide::Align {
                        vertical: false,
                        pos,
                        start,
                        end,
                    } => SnapGuide::Align {
                        vertical: false,
                        pos,
                        start: start.min(snapped.left),
                        end: end.max(snapped.right),
                    },
                    other => other,
                };
                if !guides.contains(&adjusted) {
                    guides.push(adjusted);
                }
            }
        }
    }

    SnapOutput {
        rect: snapped,
        guides,
    }
}

/// 在工作台屏幕缩略图内绘制对齐磁吸线与等距间隔标尺（由屏幕像素坐标映射到 `stage` 坐标）。
pub(crate) fn paint_stage_guides(
    list: &mut DrawList,
    guides: &[SnapGuide],
    work: Rect,
    stage: Rect,
    accent: u32,
    gap_color: u32,
) {
    if guides.is_empty() || work.is_empty() || stage.is_empty() {
        return;
    }
    let map_x = |px: f32| stage.left + ((px - work.left) / work.width()) * stage.width();
    let map_y = |py: f32| stage.top + ((py - work.top) / work.height()) * stage.height();

    list.push_clip(stage);
    for g in guides {
        match *g {
            SnapGuide::Align {
                vertical: true,
                pos,
                start,
                end,
            } => {
                let x = map_x(pos).clamp(stage.left, stage.right - 1.0);
                let y1 = (map_y(start) - 4.0).clamp(stage.top, stage.bottom);
                let y2 = (map_y(end) + 4.0).clamp(stage.top, stage.bottom);
                list.line_seg((x, y1), (x, y2), accent, 1.25);
            }
            SnapGuide::Align {
                vertical: false,
                pos,
                start,
                end,
            } => {
                let y = map_y(pos).clamp(stage.top, stage.bottom - 1.0);
                let x1 = (map_x(start) - 4.0).clamp(stage.left, stage.right);
                let x2 = (map_x(end) + 4.0).clamp(stage.left, stage.right);
                list.line_seg((x1, y), (x2, y), accent, 1.25);
            }
            SnapGuide::EqualGap {
                horizontal: true,
                gap,
                first,
                second,
            } => {
                for (l, r, cy) in [first, second] {
                    let x1 = map_x(l);
                    let x2 = map_x(r);
                    let y = map_y(cy).clamp(stage.top + 5.0, stage.bottom - 5.0);
                    if x2 > x1 + 1.0 {
                        list.line_seg((x1, y), (x2, y), gap_color, 1.5);
                        list.line_seg((x1, y - 3.5), (x1, y + 3.5), gap_color, 1.5);
                        list.line_seg((x2, y - 3.5), (x2, y + 3.5), gap_color, 1.5);
                    }
                }
                let mid_x = (map_x(second.0) + map_x(second.1)) * 0.5;
                let mid_y = map_y(second.2).clamp(stage.top + 10.0, stage.bottom - 10.0);
                let badge = Rect::from_size(mid_x - 16.0, mid_y - 14.0, 32.0, 12.0);
                list.rounded_rect_alpha(badge, 4.0, gap_color, 0.9);
                list.text_aligned(
                    badge,
                    format!("{}", gap.round() as i32),
                    TextStyle::Tiny,
                    0xffffff,
                    Align::Center,
                );
            }
            SnapGuide::EqualGap {
                horizontal: false,
                gap,
                first,
                second,
            } => {
                for (t, b, cx) in [first, second] {
                    let y1 = map_y(t);
                    let y2 = map_y(b);
                    let x = map_x(cx).clamp(stage.left + 5.0, stage.right - 5.0);
                    if y2 > y1 + 1.0 {
                        list.line_seg((x, y1), (x, y2), gap_color, 1.5);
                        list.line_seg((x - 3.5, y1), (x + 3.5, y1), gap_color, 1.5);
                        list.line_seg((x - 3.5, y2), (x + 3.5, y2), gap_color, 1.5);
                    }
                }
                let mid_x = map_x(second.2).clamp(stage.left + 18.0, stage.right - 18.0);
                let mid_y = (map_y(second.0) + map_y(second.1)) * 0.5;
                let badge = Rect::from_size(mid_x + 4.0, mid_y - 6.0, 32.0, 12.0);
                list.rounded_rect_alpha(badge, 4.0, gap_color, 0.9);
                list.text_aligned(
                    badge,
                    format!("{}", gap.round() as i32),
                    TextStyle::Tiny,
                    0xffffff,
                    Align::Center,
                );
            }
        }
    }
    list.pop_clip();
}
