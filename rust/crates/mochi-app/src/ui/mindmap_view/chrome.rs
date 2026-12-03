//! 思维导图的悬浮操作栏和操作提示。

use super::super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::{self, Palette},
};
use super::{
    painting::{branch_color, canvas_color, expand, offset},
    Hit, Layout, State,
};

pub(super) fn paint(
    list: &mut DrawList,
    area: Rect,
    state: &State,
    layout: &Layout,
    hover: Option<Hit>,
    p: &Palette,
) {
    list.push_clip(area);
    let accent = branch_color(&[], p);
    let canvas = canvas_color(p);
    let muted = theme::mix(p.muted, canvas, 0.82);
    if area.width() > 210.0 && area.height() > 120.0 {
        list.icon_centered(
            Rect::from_size(area.left + 20.0, area.top + 20.0, 18.0, 18.0),
            Icon::NETWORK,
            16.0,
            muted,
        );
        list.text(
            Rect::from_size(area.left + 46.0, area.top + 18.0, 76.0, 22.0),
            mochi_i18n::text("surfaces.mindmap.title"),
            TextStyle::Small,
            muted,
        );
        let label = if state.has_unsaved_changes() {
            mochi_i18n::text("surfaces.mindmap.unsaved")
        } else {
            mochi_i18n::text("surfaces.mindmap.saved")
        };
        list.text(
            Rect::from_size(area.left + 124.0, area.top + 18.0, 76.0, 22.0),
            label,
            TextStyle::Tiny,
            theme::mix(p.muted, canvas, 0.64),
        );
    }
    if area.width() > 630.0 {
        list.text_aligned(
            Rect::new(
                area.right - 282.0,
                area.top + 18.0,
                area.right - 22.0,
                area.top + 40.0,
            ),
            mochi_i18n::text("surfaces.mindmap.pan_hint"),
            TextStyle::Tiny,
            muted,
            Align::Trailing,
        );
    }
    let toolbar = layout.toolbar;
    if toolbar.is_empty() {
        list.pop_clip();
        return;
    }
    let fill = if theme::is_dark(p) {
        0x242931
    } else {
        0xFFFFFF
    };
    for layer in (1..=8).rev() {
        let spread = layer as f32 * 0.75;
        list.rounded_rect_alpha(
            offset(expand(toolbar, spread), 0.0, 1.0 + layer as f32 * 0.35),
            16.0 + spread,
            0x000000,
            if theme::is_dark(p) { 0.009 } else { 0.006 },
        );
    }
    list.rounded_surface(toolbar, 16.0, fill);
    list.rounded_border(
        toolbar,
        16.0,
        theme::mix(p.muted, fill, if theme::is_dark(p) { 0.24 } else { 0.19 }),
    );

    for (rect, hit) in &layout.entries {
        if matches!(
            hit,
            Hit::Surface | Hit::Toolbar | Hit::Node(_) | Hit::NodeLink(_) | Hit::FoldNode(_)
        ) {
            continue;
        }
        if matches!(hit, Hit::Undo | Hit::ZoomOut)
            && layout.entries.iter().any(|(previous, _)| {
                (previous.top - rect.top).abs() < 0.5
                    && previous.right <= rect.left
                    && previous.right >= rect.left - 6.0
            })
        {
            list.vline(
                rect.left - 4.0,
                rect.top + 8.0,
                rect.bottom - 8.0,
                theme::mix(p.muted, fill, 0.18),
            );
        }
        paint_button(
            list,
            *rect,
            *hit,
            state,
            hover == Some(*hit),
            fill,
            accent,
            p,
        );
    }
    if let Some(hit) =
        hover.filter(|hit| !matches!(hit, Hit::Surface | Hit::Toolbar | Hit::Node(_)))
    {
        if let Some((rect, _)) = layout
            .entries
            .iter()
            .find(|(_, candidate)| *candidate == hit)
        {
            if let Some(label) = hint(hit, layout) {
                let width =
                    (text::measure(&label, TextStyle::Small) + 24.0).min(area.width() - 16.0);
                if width > 0.0 {
                    let left = ((rect.left + rect.right - width) / 2.0).clamp(
                        area.left + 8.0,
                        (area.right - width - 8.0).max(area.left + 8.0),
                    );
                    let top = (rect.top - 42.0).max(area.top + 8.0);
                    let tip = Rect::from_size(left, top, width, 30.0);
                    list.rounded_rect_alpha(offset(tip, 0.0, 2.0), 7.0, 0x000000, 0.08);
                    list.rounded_surface(tip, 7.0, fill);
                    list.rounded_border(tip, 7.0, theme::mix(p.muted, fill, 0.22));
                    list.text_aligned(tip, label, TextStyle::Small, p.foreground, Align::Center);
                }
            }
        }
    }
    list.pop_clip();
}

fn paint_button(
    list: &mut DrawList,
    rect: Rect,
    hit: Hit,
    state: &State,
    hovered: bool,
    fill: u32,
    accent: u32,
    p: &Palette,
) {
    let folded = state
        .selected_path()
        .and_then(|path| state.document.node_folded(path))
        .unwrap_or(false);
    let has_link = state
        .selected_path()
        .and_then(|path| state.document.node_link(path))
        .is_some();
    let disabled = match hit {
        Hit::AddChild
        | Hit::AddSibling
        | Hit::Rename
        | Hit::LinkNode
        | Hit::Delete
        | Hit::ToggleFold => {
            state.selected.is_none()
                || (matches!(hit, Hit::AddSibling | Hit::Delete)
                    && state.selected.as_ref().is_some_and(Vec::is_empty))
                || (hit == Hit::ToggleFold
                    && state
                        .selected_path()
                        .and_then(|path| state.document.node_children(path))
                        .is_none_or(|children| children.is_empty()))
        }
        Hit::Undo => state.undo.is_empty(),
        Hit::Redo => state.redo.is_empty(),
        _ => false,
    };
    let primary = hit == Hit::AddChild;
    if primary
        || (hovered && !disabled)
        || (hit == Hit::ToggleFold && folded)
        || (hit == Hit::LinkNode && has_link)
    {
        list.rounded_surface(
            rect,
            8.0,
            theme::mix(
                if hit == Hit::Delete { p.danger } else { accent },
                fill,
                if primary && hovered {
                    0.21
                } else if primary {
                    0.13
                } else {
                    0.10
                },
            ),
        );
    }
    let color = if disabled {
        theme::mix(p.muted, fill, 0.37)
    } else if primary || (hit == Hit::LinkNode && has_link) {
        accent
    } else if hovered && hit == Hit::Delete {
        p.danger
    } else {
        theme::mix(p.foreground, p.muted, 0.72)
    };
    if primary {
        list.icon_centered(rect, Icon::PLUS, 16.0, color);
        return;
    }
    if hit == Hit::ResetZoom {
        list.text_aligned(
            rect,
            format!("{}%", (state.view.zoom * 100.0).round() as i32),
            TextStyle::Small,
            color,
            Align::Center,
        );
        return;
    }
    let icon = match hit {
        Hit::AddSibling => Icon::GIT_BRANCH,
        Hit::Rename => Icon::PENCIL_LINE,
        Hit::LinkNode => Icon::LINK2,
        Hit::ToggleFold => {
            if folded {
                Icon::CHEVRONS_UP_DOWN
            } else {
                Icon::CHEVRONS_DOWN_UP
            }
        }
        Hit::Delete => Icon::TRASH2,
        Hit::Undo => Icon::ROTATE_CCW,
        Hit::Redo => Icon::ROTATE_CW,
        Hit::ZoomOut => Icon::MINUS,
        Hit::ZoomIn => Icon::PLUS,
        Hit::FitContent => Icon::MAXIMIZE2,
        _ => return,
    };
    list.icon_centered(rect, icon, 16.0, color);
}

fn hint(hit: Hit, layout: &Layout) -> Option<String> {
    if let Hit::NodeLink(index) = hit {
        let link = layout.nodes.get(index)?.link.as_deref()?;
        let formatted = mochi_core::base::format_base_reference(link);
        return Some(format!("打开关联链接：{formatted}"));
    }
    Some(
        match hit {
            Hit::AddChild => mochi_i18n::text("surfaces.mindmap.add_child"),
            Hit::AddSibling => mochi_i18n::text("surfaces.mindmap.add_sibling"),
            Hit::Rename => mochi_i18n::text("surfaces.mindmap.rename"),
            Hit::LinkNode => "挂载文档链接",
            Hit::Delete => mochi_i18n::text("surfaces.mindmap.delete"),
            Hit::ToggleFold => mochi_i18n::text("surfaces.mindmap.fold"),
            Hit::Undo => mochi_i18n::text("surfaces.mindmap.undo"),
            Hit::Redo => mochi_i18n::text("surfaces.mindmap.redo"),
            Hit::ZoomOut => mochi_i18n::text("surfaces.mindmap.zoom_out"),
            Hit::ZoomIn => mochi_i18n::text("surfaces.mindmap.zoom_in"),
            Hit::ResetZoom => mochi_i18n::text("surfaces.mindmap.reset"),
            Hit::FitContent => mochi_i18n::text("surfaces.mindmap.fit"),
            Hit::FoldNode(index) => {
                if layout.nodes.get(index)?.folded {
                    mochi_i18n::text("surfaces.mindmap.expand_branch")
                } else {
                    mochi_i18n::text("surfaces.mindmap.collapse_branch")
                }
            }
            _ => return None,
        }
        .to_owned(),
    )
}
