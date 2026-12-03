//! 轻画布、柔和曲线与分层主题卡片。

use super::super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::{self, Palette},
};
use super::{
    layout::{
        editing_box_and_input_rect, fold_rect, link_badge_rect, node_text_style, Layout, NodeLayout,
    },
    DropPlacement, Hit, ReparentDrag, State,
};

pub(super) fn canvas_color(p: &Palette) -> u32 {
    theme::mix(
        if theme::is_dark(p) {
            0x202433
        } else {
            0xEEF1F9
        },
        p.background,
        0.32,
    )
}

pub(super) fn branch_color(path: &[usize], p: &Palette) -> u32 {
    let colors = if theme::is_dark(p) {
        [0x91A9E8, 0x74BDB2, 0xBA9CD9, 0xD2AF75, 0xD894A4]
    } else {
        [0x617FBF, 0x398E81, 0x9472B4, 0xAC803E, 0xB66980]
    };
    colors[path.first().copied().unwrap_or(0) % colors.len()]
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    state: &State,
    layout: &Layout,
    hover: Option<Hit>,
    p: &Palette,
) {
    let canvas = canvas_color(p);
    list.surface(area, canvas);
    list.push_clip(layout.body);
    paint_grid(list, layout.body, state, p);
    let zoom = state.view.zoom as f32;
    let active_drag = state.reparent_drag.as_ref().filter(|drag| drag.active);
    for node in &layout.nodes {
        if let Some(parent_path) = &node.parent {
            if let Ok(index) = layout
                .nodes
                .binary_search_by(|candidate| candidate.path.as_slice().cmp(parent_path.as_slice()))
            {
                paint_connection(list, &layout.nodes[index], node, zoom, p);
            }
        }
    }
    if let Some(drag) = active_drag {
        paint_reparent_target_preview(list, layout, drag, zoom, p);
    }
    for (index, node) in layout.nodes.iter().enumerate() {
        let is_editing = state
            .editing
            .as_ref()
            .is_some_and(|edit| edit.path == node.path);
        if is_editing {
            paint_editing_node(list, node, state, layout, zoom, p);
        } else if list.rect_visible(node.rect) {
            let drag_source = active_drag.is_some_and(|drag| drag.source_path == node.path);
            paint_node(
                list,
                node,
                state.selected.as_deref() == Some(node.path.as_slice()),
                hover == Some(Hit::Node(index)),
                hover == Some(Hit::NodeLink(index)),
                drag_source,
                zoom,
                p,
            );
        }
        if node.child_count > 0 {
            paint_fold(list, node, hover == Some(Hit::FoldNode(index)), zoom, p);
        }
    }
    if let Some(drag) = active_drag {
        paint_reparent_ghost(list, layout, drag, p);
    }
    list.pop_clip();
    super::chrome::paint(list, area, state, layout, hover, p);
}

fn paint_grid(list: &mut DrawList, body: Rect, state: &State, p: &Palette) {
    // 相机移动时网点跟随世界坐标；缩远时减密，避免摩尔纹和过量绘制。
    let mut step = 24.0 * state.view.zoom;
    while step < 18.0 {
        step *= 2.0;
    }
    let (cx, cy) = super::center(body);
    let offset_x = (f64::from(cx - body.left) - state.view.x * state.view.zoom).rem_euclid(step);
    let offset_y = (f64::from(cy - body.top) - state.view.y * state.view.zoom).rem_euclid(step);
    let color = theme::mix(
        p.muted,
        canvas_color(p),
        if theme::is_dark(p) { 0.19 } else { 0.18 },
    );
    let mut y = body.top + offset_y as f32;
    while y < body.bottom {
        let mut x = body.left + offset_x as f32;
        while x < body.right {
            list.rounded_rect(Rect::from_size(x, y, 1.25, 1.25), 0.625, color);
            x += step as f32;
        }
        y += step as f32;
    }
}

fn paint_connection(
    list: &mut DrawList,
    parent: &NodeLayout,
    child: &NodeLayout,
    zoom: f32,
    p: &Palette,
) {
    let from_x = if child.side >= 0 {
        parent.rect.right
    } else {
        parent.rect.left
    };
    let to_x = if child.side >= 0 {
        child.rect.left
    } else {
        child.rect.right
    };
    let parent_y = super::center(parent.rect).1;
    let child_y = super::center(child.rect).1;
    let bounds = Rect::new(
        from_x.min(to_x),
        parent_y.min(child_y) - 2.0,
        from_x.max(to_x),
        parent_y.max(child_y) + 2.0,
    );
    if !list.rect_visible(bounds) {
        return;
    }
    let handle = (to_x - from_x) * 0.52;
    list.cubic_bezier(
        (from_x, parent_y),
        (from_x + handle, parent_y),
        (to_x - handle, child_y),
        (to_x, child_y),
        theme::mix(
            branch_color(&child.path, p),
            canvas_color(p),
            if theme::is_dark(p) { 0.64 } else { 0.68 },
        ),
        (1.6 * zoom).clamp(0.8, 2.4),
    );
}

fn paint_node(
    list: &mut DrawList,
    node: &NodeLayout,
    selected: bool,
    hovered: bool,
    link_hovered: bool,
    drag_source: bool,
    zoom: f32,
    p: &Palette,
) {
    let root = node.depth == 0;
    let accent = branch_color(&node.path, p);
    let canvas = canvas_color(p);
    let base = if theme::is_dark(p) {
        0x242932
    } else {
        0xFFFFFF
    };
    let mut fill = if root {
        if theme::is_dark(p) {
            0x617AB8
        } else {
            0x526EAD
        }
    } else {
        theme::mix(
            accent,
            base,
            if hovered || link_hovered {
                0.16
            } else if node.depth == 1 {
                0.09
            } else {
                0.025
            },
        )
    };
    if drag_source {
        fill = theme::mix(fill, canvas, 0.45);
    }
    let radius = (if root { 10.0 } else { 7.0 }) * zoom;
    if selected {
        list.rounded_rect(
            expand(node.rect, 3.5 * zoom),
            radius + 3.5 * zoom,
            theme::mix(accent, canvas, if theme::is_dark(p) { 0.20 } else { 0.16 }),
        );
    }
    list.rounded_rect_alpha(
        offset(node.rect, 0.0, 2.0 * zoom),
        radius,
        0x000000,
        if theme::is_dark(p) { 0.12 } else { 0.045 },
    );
    list.rounded_surface(node.rect, radius, fill);
    let border = if selected || hovered || link_hovered {
        theme::mix(accent, fill, 0.78)
    } else if root {
        theme::mix(0xFFFFFF, fill, 0.12)
    } else {
        theme::mix(accent, fill, if theme::is_dark(p) { 0.22 } else { 0.24 })
    };
    list.rounded_border(node.rect, radius, border);

    let style = node_text_style(node.depth);
    let lines: Vec<_> = node.display_title.split('\n').collect();
    let height = style.line_height() * zoom;
    let top = node.rect.top + (node.rect.height() - lines.len() as f32 * height) / 2.0;
    let color = if root {
        0xFFFFFF
    } else if drag_source {
        p.muted
    } else if node.depth == 1 {
        theme::mix(
            accent,
            p.foreground,
            if theme::is_dark(p) { 0.62 } else { 0.55 },
        )
    } else {
        p.foreground
    };
    let right_inset = if node.link.is_some() {
        (26.0 * zoom).min(node.rect.width() * 0.45)
    } else {
        14.0 * zoom
    };
    let start = list.len();
    for (index, line) in lines.iter().enumerate() {
        list.text_aligned(
            Rect::new(
                node.rect.left + 14.0 * zoom,
                top + index as f32 * height,
                (node.rect.right - right_inset).max(node.rect.left + 14.0 * zoom),
                top + (index + 1) as f32 * height,
            ),
            *line,
            style,
            color,
            Align::Center,
        );
    }
    list.scale_text_since(start, zoom.max(0.05));

    if let Some(link) = node.link.as_deref() {
        let badge = link_badge_rect(node, zoom);
        if !badge.is_empty() {
            let badge_fg = if root { 0xFFFFFF } else { accent };
            let badge_bg = if root {
                theme::mix(0xFFFFFF, fill, if link_hovered { 0.28 } else { 0.14 })
            } else {
                theme::mix(accent, fill, if link_hovered { 0.26 } else { 0.12 })
            };
            list.rounded_rect(badge, badge.height() * 0.4, badge_bg);
            if link_hovered {
                list.rounded_border(
                    badge,
                    badge.height() * 0.4,
                    theme::mix(badge_fg, badge_bg, 0.55),
                );
            }
            let icon = if link.starts_with("inkcove://") {
                Icon::FILE_TEXT
            } else {
                Icon::EXTERNAL_LINK
            };
            list.icon_centered(
                badge,
                icon,
                (12.5 * zoom.clamp(0.45, 2.5)).min(badge.height() * 0.72),
                badge_fg,
            );
        }
    }
}

fn paint_editing_node(
    list: &mut DrawList,
    node: &NodeLayout,
    state: &State,
    layout: &Layout,
    zoom: f32,
    p: &Palette,
) {
    let Some(edit) = state.editing.as_ref().filter(|edit| edit.path == node.path) else {
        return;
    };
    let Some((box_rect, input_rect)) = editing_box_and_input_rect(state, layout) else {
        return;
    };
    if !list.rect_visible(box_rect) {
        return;
    }
    let root = node.depth == 0;
    let accent = branch_color(&node.path, p);
    let canvas = canvas_color(p);
    let fill = if root {
        if theme::is_dark(p) {
            0x617AB8
        } else {
            0x526EAD
        }
    } else if theme::is_dark(p) {
        0x242932
    } else {
        0xFFFFFF
    };
    let scale = zoom.clamp(0.8, 1.4);
    let radius = (if root { 10.0 } else { 7.0 }) * scale;
    list.rounded_rect(
        expand(box_rect, 3.5),
        radius + 3.5,
        theme::mix(
            p.accent,
            canvas,
            if theme::is_dark(p) { 0.28 } else { 0.22 },
        ),
    );
    list.rounded_rect_alpha(
        offset(box_rect, 0.0, 2.0),
        radius,
        0x000000,
        if theme::is_dark(p) { 0.16 } else { 0.06 },
    );
    list.rounded_surface(box_rect, radius, fill);
    list.rounded_border(box_rect, radius, if root { 0x93C5FD } else { p.accent });

    let mut node_palette = *p;
    node_palette.surface = fill;
    if root {
        node_palette.foreground = 0xFFFFFF;
        node_palette.accent = 0x93C5FD;
    } else {
        node_palette.accent = accent;
    }
    let mut field = edit.field.clone();
    field.paint_multiline_with_look(
        list,
        input_rect,
        true,
        &node_palette,
        crate::ui::widgets::FieldLook::bare(),
    );
}

fn paint_reparent_target_preview(
    list: &mut DrawList,
    layout: &Layout,
    drag: &ReparentDrag,
    zoom: f32,
    p: &Palette,
) {
    let Some(placement) = &drag.target else {
        return;
    };
    let scale = zoom.clamp(0.75, 1.5);
    match placement {
        DropPlacement::IntoParent(target_path, target_side) => {
            let Some(target) = layout.nodes.iter().find(|node| &node.path == target_path) else {
                return;
            };
            let canvas = canvas_color(p);
            let radius = (if target.depth == 0 { 10.0 } else { 7.0 }) * scale;
            let glow = expand(target.rect, 5.0 * scale);
            list.rounded_rect(
                glow,
                radius + 5.0 * scale,
                theme::mix(
                    p.accent,
                    canvas,
                    if theme::is_dark(p) { 0.30 } else { 0.24 },
                ),
            );
            list.rounded_border(
                expand(target.rect, 2.0 * scale),
                radius + 2.0 * scale,
                p.accent,
            );

            let on_left = match target_side {
                Some(mochi_core::mindmap::NodePosition::Left) => true,
                Some(mochi_core::mindmap::NodePosition::Right) => false,
                None => target.side < 0,
            };
            let from_x = if on_left {
                target.rect.left
            } else {
                target.rect.right
            };
            let from_y = super::center(target.rect).1;
            let (to_x, to_y) = drag.pointer;
            let handle = (to_x - from_x) * 0.5;
            list.cubic_bezier(
                (from_x, from_y),
                (from_x + handle, from_y),
                (to_x - handle, to_y),
                (to_x, to_y),
                p.accent,
                2.0,
            );
        }
        DropPlacement::BeforeNode(target_path) | DropPlacement::AfterNode(target_path) => {
            let Some(target) = layout.nodes.iter().find(|node| &node.path == target_path) else {
                return;
            };
            let after = matches!(placement, DropPlacement::AfterNode(_));
            let line_y = if after {
                target.rect.bottom + 6.5 * scale
            } else {
                target.rect.top - 6.5 * scale
            };
            let bar_left = target.rect.left - 4.0 * scale;
            let bar_right = target.rect.right + 4.0 * scale;
            let glow_h = 6.0 * scale;
            list.rounded_rect_alpha(
                Rect::new(
                    bar_left,
                    line_y - glow_h * 0.5,
                    bar_right,
                    line_y + glow_h * 0.5,
                ),
                glow_h * 0.5,
                p.accent,
                0.22,
            );
            let bar_h = (2.8 * scale).clamp(2.0, 4.0);
            list.rounded_rect(
                Rect::new(
                    bar_left,
                    line_y - bar_h * 0.5,
                    bar_right,
                    line_y + bar_h * 0.5,
                ),
                bar_h * 0.5,
                p.accent,
            );
            let dot_r = (4.5 * scale).clamp(3.5, 6.5);
            let dot_x = if target.side < 0 { bar_right } else { bar_left };
            list.rounded_rect(
                Rect::new(dot_x - dot_r, line_y - dot_r, dot_x + dot_r, line_y + dot_r),
                dot_r,
                p.accent,
            );
        }
    }
}

fn paint_reparent_ghost(list: &mut DrawList, layout: &Layout, drag: &ReparentDrag, p: &Palette) {
    let label = layout
        .nodes
        .iter()
        .find(|node| node.path == drag.source_path)
        .map(|node| node.title.as_str())
        .unwrap_or("节点");
    let shown = text::ellipsize(label, TextStyle::Label, 180.0);
    let width = (text::measure(&shown, TextStyle::Label) + 28.0).clamp(84.0, 220.0);
    let height = 34.0;
    let (px, py) = drag.pointer;
    let rect = Rect::from_size(px - width * 0.5, py - height * 0.5, width, height);
    let fill = if theme::is_dark(p) {
        0x2A303C
    } else {
        0xFFFFFF
    };
    list.rounded_rect_alpha(offset(rect, 0.0, 4.0), 8.0, 0x000000, 0.16);
    list.rounded_surface(rect, 8.0, fill);
    list.rounded_border(rect, 8.0, p.accent);
    list.text_aligned(rect, shown, TextStyle::Label, p.foreground, Align::Center);
}

fn paint_fold(list: &mut DrawList, node: &NodeLayout, hovered: bool, zoom: f32, p: &Palette) {
    let rect = fold_rect(node, zoom);
    if !list.rect_visible(rect) {
        return;
    }
    let color = branch_color(&node.path, p);
    let fill = theme::mix(color, canvas_color(p), if hovered { 0.24 } else { 0.10 });
    list.rounded_rect(rect, rect.width() / 2.0, fill);
    list.rounded_border(rect, rect.width() / 2.0, theme::mix(color, fill, 0.4));
    if node.folded {
        let start = list.len();
        list.text_aligned(
            rect,
            if node.child_count > 99 {
                "99+".into()
            } else {
                node.child_count.to_string()
            },
            TextStyle::Tiny,
            color,
            Align::Center,
        );
        list.scale_text_since(
            start,
            zoom.max(0.05) * if node.child_count > 9 { 0.8 } else { 1.0 },
        );
    } else {
        let (x, y) = super::center(rect);
        list.polyline(
            vec![(x - 3.0 * zoom, y), (x + 3.0 * zoom, y)],
            color,
            (1.1 * zoom).clamp(0.75, 1.8),
        );
    }
}

pub(super) fn expand(rect: Rect, amount: f32) -> Rect {
    Rect::new(
        rect.left - amount,
        rect.top - amount,
        rect.right + amount,
        rect.bottom + amount,
    )
}

pub(super) fn offset(rect: Rect, x: f32, y: f32) -> Rect {
    Rect::new(rect.left + x, rect.top + y, rect.right + x, rect.bottom + y)
}
