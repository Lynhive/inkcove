//! 计算桌面卡片窗口的导航栏布局、控件位置和滚动范围。
use super::*;
use crate::ui::{draw::TextStyle, text};

/// 顶部分页标签的字号；左侧竖排沿用同一字号。
pub(super) const TAB_FONT: f32 = 13.5;
/// 分页标签高度。
pub(super) const TAB_HEIGHT: f32 = 30.0;
const TAB_GAP: f32 = 4.0;

/// 每个标签按文字宽度取宽，短标签不会被拉成一样长的大药丸。
fn tab_width(label: &str) -> f32 {
    (text::measure(label, TextStyle::Body16) * TAB_FONT / 16.0 + 28.0).clamp(52.0, 168.0)
}

fn horizontal_reserve(spec: &Spec, a: Rect) -> f32 {
    if spec.embedded {
        24.0
    } else if a.width() < 260.0 {
        44.0
    } else {
        // 真实桌面卡片右侧预留 4 个悬浮控制按钮胶囊区（112 DIP + 14 DIP 间距）。
        126.0
    }
}

/// (起始下标, 可见数量, 每个可见标签的主轴尺寸)。
fn geometry(spec: &Spec, view: &View, a: Rect) -> (usize, usize, Vec<f32>) {
    let left = spec.appearance.tabs_left;
    let raw_sizes: Vec<f32> = view
        .tabs
        .iter()
        .map(|(_, label)| if left { 36.0 } else { tab_width(label) })
        .collect();
    let total_raw = raw_sizes.iter().sum::<f32>()
        + raw_sizes.len().saturating_sub(1) as f32 * if left { 0.0 } else { TAB_GAP };
    let base_reserve = horizontal_reserve(spec, a);
    let available = if left {
        (a.height() - 92.0).max(36.0)
    } else if total_raw <= (a.width() - base_reserve).max(52.0) {
        (a.width() - base_reserve).max(52.0)
    } else {
        // 仅在标签放不下需要显示左右翻页箭头时，额外预留 56 DIP 箭头区。
        (a.width() - (base_reserve + 56.0)).max(52.0)
    };
    let sizes: Vec<f32> = raw_sizes
        .into_iter()
        .map(|w| if left { w } else { w.min(available) })
        .collect();
    let active = view
        .tabs
        .iter()
        .position(|(id, _)| id == &view.page_id)
        .unwrap_or(0);
    let fits = |start: usize| {
        let mut used = 0.0;
        let mut count = 0;
        for size in &sizes[start..] {
            let next = used + size + if count > 0 { TAB_GAP } else { 0.0 };
            if count > 0 && next > available {
                break;
            }
            used = next;
            count += 1;
        }
        count.max(1)
    };
    let last_start = (0..sizes.len())
        .find(|start| start + fits(*start) >= sizes.len())
        .unwrap_or(0);
    let start = match view.tab_scroll {
        Some(start) => start.min(last_start),
        // 默认让当前页可见：从当前页往前回退，直到再退一个就放不下。
        None => {
            let mut start = active.min(last_start);
            while start > 0 && start - 1 + fits(start - 1) > active {
                start -= 1;
            }
            start
        }
    };
    let count = fits(start).min(sizes.len().saturating_sub(start)).max(1);
    let visible = sizes[start..(start + count).min(sizes.len())].to_vec();
    (start, count, visible)
}

pub(super) fn controls(spec: &Spec, view: &View, a: Rect) -> Vec<(Rect, Hit)> {
    if view.tabs.len() <= 1 && !spec.appearance.show_single_page_name {
        return vec![];
    }
    let (start, capacity, sizes) = geometry(spec, view, a);
    let left = spec.appearance.tabs_left;
    let extent = super::painting::navigation_extent(spec, view, a);
    let mut hits = vec![];
    let overflow = view.tabs.len() > capacity;
    let mut cursor = 0.0;
    for (i, (id, _)) in view.tabs.iter().skip(start).take(capacity).enumerate() {
        let size = sizes.get(i).copied().unwrap_or(36.0);
        let r = if left {
            Rect::from_size(
                a.left + 8.0,
                a.top + 36.0 + cursor,
                (extent - 16.0).max(24.0),
                32.0,
            )
        } else {
            Rect::from_size(
                a.left + 12.0 + cursor,
                a.top + (extent - TAB_HEIGHT) / 2.0,
                size,
                TAB_HEIGHT,
            )
        };
        cursor += size + if left { 0.0 } else { TAB_GAP };
        hits.push((r, Hit::Page(id.clone())));
    }
    if overflow {
        let y = if left {
            a.bottom - 42.0
        } else {
            a.top + (extent - 28.0) / 2.0
        };
        let x = if left {
            a.left + 8.0
        } else {
            a.right - (horizontal_reserve(spec, a) + 40.0)
        };
        if start > 0 {
            hits.push((Rect::from_size(x, y, 26.0, 28.0), Hit::TabScroll(-1)));
        }
        if start + capacity < view.tabs.len() {
            hits.push((Rect::from_size(x + 28.0, y, 26.0, 28.0), Hit::TabScroll(1)));
        }
    }
    hits
}

pub(super) fn scroll(spec: &Spec, view: &mut View, a: Rect, delta: i32) {
    let (start, _, _) = geometry(spec, view, a);
    let max = view.tabs.len().saturating_sub(1) as i32;
    view.tab_scroll = Some((start as i32 + delta).clamp(0, max) as usize);
    // 再算一次，让滚动停在最后一屏完整可见的位置。
    let (clamped, _, _) = geometry(spec, view, a);
    view.tab_scroll = Some(clamped);
}
