use super::{
    Command, Kind, State, COMPONENT_GAP, COMPONENT_GROUPS, CONTROL_ROW, CONTROL_SIZE,
    INSPECTOR_GAP, INSPECTOR_MAX_WIDTH, STUDIO_COMPONENT_HEADING_TOP, STUDIO_COMPONENT_ITEMS_TOP,
    STUDIO_INSPECTOR_TOP,
};
use crate::ui::layout::Rect;

const NARROW_WIDTH: f32 = 500.0;
const NARROW_INSPECTOR_TOP: f32 = 160.0;
const NARROW_SWITCH_TOP: f32 = 118.0;
const NARROW_COMPONENT_HEADING_TOP: f32 = 160.0;
const NARROW_COMPONENT_ITEMS_TOP: f32 = 188.0;
const NARROW_COMPONENT_COLUMNS: usize = 7;

pub(super) fn is_narrow(body: Rect) -> bool {
    body.width() < NARROW_WIDTH
}

pub(super) fn show_canvas(s: &State, body: Rect) -> bool {
    !is_narrow(body) || !s.studio_editor.narrow_properties
}

pub(super) fn show_inspector(s: &State, body: Rect) -> bool {
    !is_narrow(body) || s.studio_editor.narrow_properties
}

pub(super) fn inspector(s: &State, body: Rect) -> Rect {
    if is_narrow(body) {
        let top = (body.top + NARROW_INSPECTOR_TOP).min(body.bottom.max(body.top));
        if !s.studio_editor.narrow_properties {
            return Rect::new(body.right, top, body.right, top);
        }
        return Rect::new(
            body.left,
            top,
            body.right.max(body.left),
            body.bottom.max(top),
        );
    }

    let width = ((body.width() - INSPECTOR_GAP).max(0.0) * 0.42)
        .clamp(160.0, INSPECTOR_MAX_WIDTH)
        .min(body.width().max(0.0));
    let top = (body.top + STUDIO_INSPECTOR_TOP).min(body.bottom.max(body.top));
    Rect::new(
        body.right - width,
        top,
        body.right.max(body.left),
        body.bottom.max(top),
    )
}

pub(super) fn canvas_zone(s: &State, body: Rect) -> Rect {
    if !show_canvas(s, body) {
        return Rect::new(body.left, body.top, body.left, body.bottom.max(body.top));
    }
    if is_narrow(body) {
        return Rect::new(
            body.left,
            body.top,
            body.right.max(body.left),
            body.bottom.max(body.top),
        );
    }
    let right = (inspector(s, body).left - INSPECTOR_GAP).max(body.left);
    Rect::new(body.left, body.top, right, body.bottom.max(body.top))
}

pub(super) fn component_heading_top(body: Rect) -> f32 {
    if is_narrow(body) {
        NARROW_COMPONENT_HEADING_TOP
    } else {
        STUDIO_COMPONENT_HEADING_TOP
    }
}

pub(super) fn component_items_top(body: Rect) -> f32 {
    if is_narrow(body) {
        NARROW_COMPONENT_ITEMS_TOP
    } else {
        STUDIO_COMPONENT_ITEMS_TOP
    }
}

pub(super) fn view_controls(body: Rect) -> Vec<(Rect, Command)> {
    if !is_narrow(body) {
        return Vec::new();
    }
    let gap = 8.0;
    let width = ((body.width() - gap) / 2.0).max(0.0);
    let y = body.top + NARROW_SWITCH_TOP;
    vec![
        (
            Rect::from_size(body.left, y, width, CONTROL_SIZE),
            Command::NarrowCanvas,
        ),
        (
            Rect::from_size(body.left + width + gap, y, width, CONTROL_SIZE),
            Command::NarrowProperties,
        ),
    ]
}

pub(super) fn component_layout(s: &State, body: Rect) -> Vec<(Rect, Kind)> {
    if !show_canvas(s, body) {
        return Vec::new();
    }
    let zone = canvas_zone(s, body);
    if zone.width() < CONTROL_SIZE {
        return Vec::new();
    }
    let size = CONTROL_SIZE;

    if is_narrow(body) {
        let columns = (((zone.width() + COMPONENT_GAP) / (size + COMPONENT_GAP)).floor() as usize)
            .clamp(1, NARROW_COMPONENT_COLUMNS);
        let mut out = Vec::with_capacity(Kind::ALL.len());
        for (index, kind) in COMPONENT_GROUPS
            .iter()
            .flat_map(|group| group.iter().copied())
            .filter(|kind| super::component_available(*kind))
            .enumerate()
        {
            let column = index % columns;
            let row = index / columns;
            out.push((
                Rect::from_size(
                    zone.left + column as f32 * (size + COMPONENT_GAP),
                    body.top + NARROW_COMPONENT_ITEMS_TOP + row as f32 * CONTROL_ROW,
                    size,
                    size,
                ),
                kind,
            ));
        }
        return out;
    }

    let mut out = Vec::with_capacity(Kind::ALL.len());
    let mut x = zone.left;
    let mut row = 0;
    let mut occupied = false;
    for group in COMPONENT_GROUPS {
        let group: Vec<_> = group
            .iter()
            .copied()
            .filter(|kind| super::component_available(*kind))
            .collect();
        if group.is_empty() {
            continue;
        }
        let group_width = group.len() as f32 * size + group.len().saturating_sub(1) as f32 * 4.0;
        if group_width <= zone.width() {
            let gap = if occupied { 12.0 } else { 0.0 };
            if occupied && x + gap + group_width > zone.right {
                row += 1;
                x = zone.left;
                occupied = false;
            } else if occupied {
                x += gap;
            }
            for kind in &group {
                out.push((
                    Rect::from_size(
                        x,
                        body.top + STUDIO_COMPONENT_ITEMS_TOP + row as f32 * CONTROL_ROW,
                        size,
                        size,
                    ),
                    *kind,
                ));
                x += size + 4.0;
                occupied = true;
            }
            x -= 4.0;
        } else {
            if occupied {
                row += 1;
                x = zone.left;
                occupied = false;
            }
            for kind in &group {
                if occupied && x + 4.0 + size > zone.right {
                    row += 1;
                    x = zone.left;
                    occupied = false;
                }
                if occupied {
                    x += 4.0;
                }
                out.push((
                    Rect::from_size(
                        x,
                        body.top + STUDIO_COMPONENT_ITEMS_TOP + row as f32 * CONTROL_ROW,
                        size,
                        size,
                    ),
                    *kind,
                ));
                x += size;
                occupied = true;
            }
        }
    }
    out
}

pub(super) fn palette_bottom(s: &State, body: Rect) -> f32 {
    component_layout(s, body)
        .iter()
        .map(|(rect, _)| rect.bottom)
        .fold(body.top + component_items_top(body), f32::max)
}
