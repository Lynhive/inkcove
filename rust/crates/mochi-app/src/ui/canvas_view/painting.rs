//! 计算并绘制画布网格、分区框、有向连线、引用卡片、笔迹和文字元素。
use super::super::{draw::DrawCmd, text::Emphasis, widgets::FieldLook};
use super::*;
use mochi_core::canvas::{build_connector_curve, cubic_bezier_point};

const TOOLBAR_INSET_X: f32 = 10.0;
const TOOLBAR_BUTTON: f32 = 30.0;
const TOOLBAR_GAP: f32 = 4.0;
const TOOLBAR_ROW_HEIGHT: f32 = 30.0;

pub fn layout(state: &State, area: Rect) -> Layout {
    if area.is_empty() {
        return Layout::default();
    }
    let mut entries = Vec::new();
    let left = area.left + TOOLBAR_INSET_X;
    let right = (area.right - TOOLBAR_INSET_X).max(left);
    let available = (right - left).max(0.0);
    let controls = [
        Hit::Tool(Tool::Select),
        Hit::Tool(Tool::Frame),
        Hit::Tool(Tool::Connector),
        Hit::Tool(Tool::Pen),
        Hit::Tool(Tool::Text),
        Hit::Tool(Tool::Eraser),
        Hit::Tool(Tool::Hand),
        Hit::AddReference,
        Hit::Undo,
        Hit::Redo,
        Hit::Delete,
        Hit::Grid,
    ];
    let mut y = area.top + 8.0;
    y = append_wrapped(
        &mut entries,
        left,
        right,
        y,
        controls.iter().copied().map(|hit| (hit, TOOLBAR_BUTTON)),
    );

    let text_mode = state.tool == Tool::Text || matches!(state.selected, Some(Element::Text(_)));
    let color_items: Vec<_> = (0..COLORS.len())
        .map(|index| (Hit::Color(index), 24.0))
        .collect();
    let mut style_items: Vec<_> = (0..3)
        .map(|index| {
            (
                if text_mode {
                    Hit::FontSize(index)
                } else {
                    Hit::Width(index)
                },
                TOOLBAR_BUTTON,
            )
        })
        .collect();
    if state.selection.len() <= 1
        && matches!(
            state.selected,
            Some(Element::Text(_) | Element::Connector(_) | Element::Frame(_))
        )
        && state.editor.is_none()
    {
        style_items.push((Hit::EditText, TOOLBAR_BUTTON));
    }
    if state.can_align() {
        for mode in [
            AlignMode::Left,
            AlignMode::CenterH,
            AlignMode::Right,
            AlignMode::Top,
            AlignMode::CenterV,
            AlignMode::Bottom,
        ] {
            style_items.push((Hit::Align(mode), TOOLBAR_BUTTON));
        }
    }
    let color_width = row_width(color_items.iter().map(|(_, width)| *width));
    let style_width = row_width(style_items.iter().map(|(_, width)| *width));
    y += 8.0;
    if color_width + 16.0 + style_width <= available {
        let combined = color_items
            .iter()
            .copied()
            .chain(std::iter::once((Hit::Surface, 8.0)))
            .chain(style_items.iter().copied());
        y = append_wrapped(&mut entries, left, right, y, combined);
    } else {
        y = append_wrapped(&mut entries, left, right, y, color_items);
        y += TOOLBAR_GAP;
        y = append_wrapped(&mut entries, left, right, y, style_items);
    }

    let body = Rect::new(
        area.left,
        (y + TOOLBAR_GAP + 2.0).min(area.bottom),
        area.right,
        (area.bottom - 38.0).max((y + TOOLBAR_GAP + 2.0).min(area.bottom)),
    );
    entries.insert(0, (body, Hit::Surface));
    if state.editor.is_none() && state.tool == Tool::Select && state.selection.len() <= 1 {
        if let Some(Element::Text(i)) = state.selected {
            if let Some(b) = state.bounds(Element::Text(i)) {
                let rect = state.screen_rect(body, b);
                let handle = Rect::from_size(rect.right - 6.0, rect.bottom - 6.0, 12.0, 12.0)
                    .intersect(&body);
                if !handle.is_empty() {
                    entries.push((handle, Hit::Resize));
                }
            }
        }
    }
    let mut x = area.right - TOOLBAR_INSET_X;
    for hit in [Hit::FitContent, Hit::ZoomIn, Hit::ResetZoom, Hit::ZoomOut] {
        let width = if hit == Hit::ResetZoom {
            52.0
        } else {
            TOOLBAR_BUTTON
        };
        x -= width;
        if x >= area.left + TOOLBAR_INSET_X {
            entries.push((Rect::from_size(x, area.bottom - 34.0, width, 28.0), hit));
        }
        x -= TOOLBAR_GAP;
    }
    Layout { body, entries }
}

fn row_width(widths: impl Iterator<Item = f32>) -> f32 {
    let widths: Vec<_> = widths.collect();
    widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32 * TOOLBAR_GAP
}

fn append_wrapped(
    entries: &mut Vec<(Rect, Hit)>,
    left: f32,
    right: f32,
    y: f32,
    controls: impl IntoIterator<Item = (Hit, f32)>,
) -> f32 {
    let available = (right - left).max(0.0);
    let mut x = left;
    let mut top = y;
    let mut in_row = false;
    for (hit, natural_width) in controls {
        if hit == Hit::Surface {
            if in_row {
                x += natural_width;
            }
            continue;
        }
        let width = natural_width.min(available);
        let gap = if in_row { TOOLBAR_GAP } else { 0.0 };
        if in_row && x + gap + width > right {
            top += TOOLBAR_ROW_HEIGHT + TOOLBAR_GAP;
            x = left;
            in_row = false;
        }
        let gap = if in_row { TOOLBAR_GAP } else { 0.0 };
        x += gap;
        entries.push((
            Rect::from_size(
                x,
                top + (TOOLBAR_ROW_HEIGHT
                    - if matches!(hit, Hit::Color(_)) {
                        24.0
                    } else {
                        TOOLBAR_ROW_HEIGHT
                    })
                    / 2.0,
                width,
                if matches!(hit, Hit::Color(_)) {
                    24.0
                } else {
                    TOOLBAR_ROW_HEIGHT
                },
            ),
            hit,
        ));
        x += width;
        in_row = true;
    }
    if in_row {
        top + TOOLBAR_ROW_HEIGHT
    } else {
        y
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    state: &State,
    layout: &Layout,
    hover: Option<Hit>,
    p: &Palette,
) {
    list.surface(layout.body, p.background);
    list.push_clip(layout.body);
    if state.grid {
        paint_grid(list, state, layout.body, p);
    }

    // 1. 底层：视觉分区框（Frames）
    for (i, frame) in state.document.frames.iter().enumerate() {
        paint_frame(list, state, layout.body, i, frame, p);
    }
    if let Some(Gesture::CreateFrame { start, current }) = &state.gesture {
        let b = Bounds::from_points(*start, *current);
        let r = state.screen_rect(layout.body, b);
        if !r.is_empty() {
            let tint = ink_color(COLORS[state.color], p);
            list.rounded_rect_alpha(r, 12.0, tint, 0.08);
            list.rounded_border(r, 12.0, tint);
        }
    }

    // 2. 连线层（先画连线曲线与箭头，再画卡片，最后补连线上的关系词胶囊以便不被遮挡）
    for (i, conn) in state.document.connectors.iter().enumerate() {
        paint_connector_curve(list, state, layout.body, i, conn, p);
    }
    if let Some(Gesture::Connect {
        from,
        current,
        snap_target,
        ..
    }) = &state.gesture
    {
        if let Some((start_pt, start_side)) = state.document.resolve_endpoint(from) {
            let end_side = snap_target.as_ref().map(|(_, s, _)| *s);
            let curve = build_connector_curve(start_pt, start_side, *current, end_side);
            paint_raw_bezier_arrow(
                list,
                state,
                layout.body,
                curve,
                ink_color(COLORS[state.color], p),
                2.2,
                true,
            );
        }
    }

    // 3. 引用卡片（含微缩正文摘要与图片缩略图）
    for (i, card) in state.document.cards.iter().enumerate() {
        let r = state.screen_rect(layout.body, state.bounds(Element::Card(i)).unwrap());
        if !list.rect_visible(r) {
            continue;
        }
        card_preview::paint_card(list, state, card, r, p);
    }

    // 4. 连线关系词胶囊 & 原位输入框
    for (i, conn) in state.document.connectors.iter().enumerate() {
        paint_connector_label(list, state, layout.body, i, conn, p);
    }

    // 5. 自由涂鸦笔迹
    for stroke in state.document.strokes.iter().chain(state.draft.iter()) {
        paint_stroke(list, state, layout.body, stroke, p);
    }

    // 6. 自由文字卡片
    for (index, note) in state.document.texts.iter().enumerate() {
        let rect = state.screen_rect(layout.body, note.bounds());
        if !list.rect_visible(rect) {
            continue;
        }
        let focused = state
            .editor
            .as_ref()
            .is_some_and(|e| e.kind == EditKind::Text(index));
        let mut field = state
            .editor
            .as_ref()
            .filter(|e| e.kind == EditKind::Text(index))
            .map(|e| e.field.clone())
            .unwrap_or_else(|| TextField::new("").with_text(&note.text));
        let mut palette = *p;
        palette.foreground = ink_color(note.color, p);
        let mut local = DrawList::new();
        field.paint_multiline_with_look(
            &mut local,
            super::interaction::logical_text_rect(note),
            focused,
            &palette,
            FieldLook {
                radius: 0.0,
                background: None,
                border: None,
                focus_ring: None,
                padding_left: 12.0,
                padding_right: 12.0,
                leading_icon: None,
            },
        );
        let scale = note.font_size as f32 / TextStyle::Body.font_size()
            * state.document.viewport.zoom as f32;
        paint_text_commands(list, local, rect.left, rect.top, scale);
    }

    // 7. 选中框、四角缩放手柄、连线端点手柄与四边连接锚点
    paint_selection_and_handles(list, state, layout.body, p);

    // 8. 橡皮筋框选（Marquee）半透明选框
    if let Some(Gesture::Marquee { start, current, .. }) = &state.gesture {
        let rect = state.screen_rect(layout.body, Bounds::from_points(*start, *current));
        if rect.width() >= 1.0 || rect.height() >= 1.0 {
            list.rect_alpha(rect, p.accent, 0.10);
            list.rounded_border(rect, 2.0, p.accent);
        }
    }

    // 9. 空画布引导文案
    if state.document.bounds().is_none() && state.draft.is_none() && state.gesture.is_none() {
        let cy = layout.body.top + layout.body.height() * 0.36;
        let title_height = TextStyle::Display.line_height().max(40.0);
        let body_height = TextStyle::Body.line_height().max(30.0);
        let hint_height = TextStyle::Small.line_height().max(26.0);
        let body_top = cy + title_height + 10.0;
        let hint_top = body_top + body_height + 2.0;
        list.text_aligned(
            Rect::new(
                layout.body.left + 20.0,
                cy,
                layout.body.right - 20.0,
                cy + title_height,
            ),
            mochi_i18n::text("surfaces.canvas.empty_title"),
            TextStyle::Display,
            p.foreground,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                layout.body.left + 20.0,
                body_top,
                layout.body.right - 20.0,
                body_top + body_height,
            ),
            mochi_i18n::text("surfaces.canvas.empty_hint"),
            TextStyle::Body,
            p.muted,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                layout.body.left + 20.0,
                hint_top,
                layout.body.right - 20.0,
                hint_top + hint_height,
            ),
            mochi_i18n::text("surfaces.canvas.empty_note"),
            TextStyle::Small,
            p.muted,
            Align::Center,
        );
    }
    list.pop_clip();

    list.surface(
        Rect::new(area.left, area.top, area.right, layout.body.top),
        p.surface,
    );
    list.hline(area.left, area.right, layout.body.top - 1.0, p.border);
    list.surface(
        Rect::new(area.left, layout.body.bottom, area.right, area.bottom),
        p.surface,
    );
    list.hline(area.left, area.right, layout.body.bottom, p.border);
    for (rect, hit) in &layout.entries {
        if *hit != Hit::Surface {
            paint_button(list, *rect, *hit, state, hover == Some(*hit), p);
        }
    }
    if let Some(hit) = hover.filter(|hit| *hit != Hit::Surface) {
        if let Some((rect, _)) = layout
            .entries
            .iter()
            .find(|(_, candidate)| *candidate == hit)
        {
            let label = hint(hit, state);
            let width = (crate::ui::text::measure(&label, TextStyle::Small) + 24.0)
                .min((area.width() - 16.0).max(0.0));
            if width > 0.0 {
                let left = ((rect.left + rect.right - width) / 2.0).clamp(
                    area.left + 8.0,
                    (area.right - width - 8.0).max(area.left + 8.0),
                );
                let top = (rect.top - 38.0)
                    .max(layout.body.top + 8.0)
                    .min((area.bottom - 38.0).max(layout.body.top + 8.0));
                let tip = Rect::from_size(left, top, width, 30.0);
                list.rounded_rect_alpha(
                    Rect::new(tip.left, tip.top + 2.0, tip.right, tip.bottom + 2.0),
                    7.0,
                    0x000000,
                    0.08,
                );
                list.rounded_surface(tip, 7.0, p.surface_elevated);
                list.rounded_border(tip, 7.0, theme::mix(p.muted, p.surface_elevated, 0.22));
                list.text_aligned(tip, label, TextStyle::Small, p.foreground, Align::Center);
            }
        }
    } else if area.width() > 600.0 {
        let label = match state.editor.as_ref().map(|e| e.kind) {
            Some(EditKind::Text(_)) => mochi_i18n::text("surfaces.canvas.edit_hint"),
            Some(EditKind::ConnectorLabel(_) | EditKind::FrameTitle(_)) => {
                mochi_i18n::text("surfaces.canvas.single_line_edit_hint")
            }
            None => mochi_i18n::text("surfaces.canvas.pan_hint"),
        };
        list.text(
            Rect::new(
                area.left + 12.0,
                area.bottom - 34.0,
                area.right - 208.0,
                area.bottom - 4.0,
            ),
            label,
            TextStyle::Small,
            p.muted,
        );
    }
}

fn paint_frame(
    list: &mut DrawList,
    state: &State,
    body: Rect,
    index: usize,
    frame: &Frame,
    p: &Palette,
) {
    let r = state.screen_rect(body, frame.bounds());
    if !list.rect_visible(r) {
        return;
    }
    let tint = ink_color(frame.color, p);
    list.rounded_rect_alpha(r, 12.0, tint, 0.055);
    list.rounded_border(r, 12.0, theme::mix(tint, p.border, 0.48));

    let editing = state
        .editor
        .as_ref()
        .filter(|e| e.kind == EditKind::FrameTitle(index));
    if let Some(ed) = editing {
        if let Some(edit_rect) = state.frame_title_edit_rect(body, index) {
            let mut field = ed.field.clone();
            field.paint(
                list,
                edit_rect,
                true,
                p,
                FieldLook {
                    radius: 6.0,
                    background: Some(p.surface_elevated),
                    border: Some(p.accent),
                    focus_ring: None,
                    padding_left: 8.0,
                    padding_right: 8.0,
                    leading_icon: None,
                },
            );
        }
        return;
    }

    let zoom = state.document.viewport.zoom as f32;
    list.push_clip(r);
    let badge_h = (24.0 * zoom).clamp(16.0, 32.0);
    let title = if frame.title.trim().is_empty() {
        format!(
            "{} {}",
            mochi_i18n::text("surfaces.canvas.frame_default"),
            index + 1
        )
    } else {
        frame.title.clone()
    };
    let title_w = (crate::ui::text::measure(&title, TextStyle::Small) * zoom + 20.0 * zoom)
        .min((r.width() - 16.0).max(24.0));
    let pill = Rect::from_size(r.left + 10.0 * zoom, r.top + 8.0 * zoom, title_w, badge_h);
    list.rounded_rect_alpha(pill, 6.0, tint, 0.14);
    let start = list.cmds().len();
    list.text_run(
        Rect::from_size(
            pill.left + 8.0 * zoom,
            pill.top + 2.0 * zoom,
            (pill.width() - 12.0 * zoom).max(10.0),
            badge_h,
        ),
        title,
        TextStyle::Small,
        tint,
        Align::Leading,
        Emphasis::Bold,
    );
    list.scale_text_since(start, zoom);
    list.pop_clip();
}

fn paint_connector_curve(
    list: &mut DrawList,
    state: &State,
    body: Rect,
    index: usize,
    conn: &mochi_core::canvas::Connector,
    p: &Palette,
) {
    let Some(curve) = state.document.connector_curve(conn) else {
        return;
    };
    let selected = state.is_selected(Element::Connector(index));
    let stroke_color = if selected {
        p.accent
    } else {
        ink_color(conn.color, p)
    };
    let width = (conn.width * state.document.viewport.zoom) as f32;
    if selected {
        paint_raw_bezier_arrow(
            list,
            state,
            body,
            curve,
            theme::mix(p.accent, p.background, 0.35),
            (width + 4.0).max(5.0),
            false,
        );
    }
    paint_raw_bezier_arrow(list, state, body, curve, stroke_color, width.max(1.5), true);
}

fn paint_raw_bezier_arrow(
    list: &mut DrawList,
    state: &State,
    body: Rect,
    curve: [Point; 4],
    color: u32,
    width: f32,
    arrow_head: bool,
) {
    let steps = 24usize;
    let pts: Vec<(f32, f32)> = (0..=steps)
        .map(|i| {
            let p = cubic_bezier_point(curve, i as f64 / steps as f64);
            state.screen_point(body, p)
        })
        .collect();
    list.polyline(pts.clone(), color, width);
    if !arrow_head || pts.len() < 2 {
        return;
    }
    let tip = *pts.last().unwrap();
    let prev = pts[pts.len() - 2];
    let mut dx = tip.0 - prev.0;
    let mut dy = tip.1 - prev.1;
    let len = dx.hypot(dy);
    if len <= 0.001 {
        let start = pts[0];
        dx = tip.0 - start.0;
        dy = tip.1 - start.1;
    }
    let norm = dx.hypot(dy).max(0.001);
    let (ux, uy) = (dx / norm, dy / norm);
    let head_len = (9.5 * state.document.viewport.zoom as f32).clamp(7.0, 15.0);
    let head_half = head_len * 0.56;
    let base = (tip.0 - ux * head_len, tip.1 - uy * head_len);
    let left_wing = (base.0 - uy * head_half, base.1 + ux * head_half);
    let right_wing = (base.0 + uy * head_half, base.1 - ux * head_half);
    list.polyline(
        vec![left_wing, tip, right_wing],
        color,
        (width * 1.1).max(1.8),
    );
}

fn paint_connector_label(
    list: &mut DrawList,
    state: &State,
    body: Rect,
    index: usize,
    conn: &mochi_core::canvas::Connector,
    p: &Palette,
) {
    let Some(pill) = state.connector_label_pill_rect(body, index) else {
        return;
    };
    if !list.rect_visible(pill) {
        return;
    }
    if let Some(ed) = state
        .editor
        .as_ref()
        .filter(|e| e.kind == EditKind::ConnectorLabel(index))
    {
        let mut field = ed.field.clone();
        field.paint(
            list,
            pill,
            true,
            p,
            FieldLook {
                radius: pill.height() / 2.0,
                background: Some(p.surface_elevated),
                border: Some(p.accent),
                focus_ring: None,
                padding_left: 10.0,
                padding_right: 10.0,
                leading_icon: None,
            },
        );
        return;
    }
    let selected = state.is_selected(Element::Connector(index));
    let is_placeholder = conn.label.is_empty();
    list.rounded_surface(pill, pill.height() / 2.0, p.surface_elevated);
    list.rounded_border(
        pill,
        pill.height() / 2.0,
        if selected {
            p.accent
        } else {
            ink_color(conn.color, p)
        },
    );
    let text = if is_placeholder {
        mochi_i18n::text("surfaces.canvas.relation_add_hint").to_owned()
    } else {
        conn.label.clone()
    };
    list.text_aligned(
        pill,
        text,
        TextStyle::Small,
        if is_placeholder {
            p.muted
        } else {
            p.foreground
        },
        Align::Center,
    );
}

fn paint_selection_and_handles(list: &mut DrawList, state: &State, body: Rect, p: &Palette) {
    let items: Vec<Element> = if !state.selection.is_empty() {
        state.selection.clone()
    } else {
        state.selected.into_iter().collect()
    };

    for &elem in &items {
        if matches!(elem, Element::Connector(_)) {
            continue;
        }
        if let Some(bounds) = state.bounds(elem) {
            let rect = state.screen_rect(body, bounds);
            list.rounded_border(
                Rect::new(
                    rect.left - 2.0,
                    rect.top - 2.0,
                    rect.right + 2.0,
                    rect.bottom + 2.0,
                ),
                if matches!(elem, Element::Card(_) | Element::Frame(_)) {
                    10.0
                } else {
                    4.0
                },
                p.accent,
            );
        }
    }

    // 单选 Card 或 Frame 时绘制四角缩放手柄
    if state.editor.is_none() && state.tool == Tool::Select && items.len() == 1 {
        let elem = items[0];
        if matches!(elem, Element::Card(_) | Element::Frame(_)) {
            if let Some(bounds) = state.bounds(elem) {
                let rect = state.screen_rect(body, bounds);
                for (cx, cy) in [
                    (rect.left, rect.top),
                    (rect.right, rect.top),
                    (rect.left, rect.bottom),
                    (rect.right, rect.bottom),
                ] {
                    let handle = Rect::from_size(cx - 5.0, cy - 5.0, 10.0, 10.0);
                    list.rounded_surface(handle, 2.5, p.surface_elevated);
                    list.rounded_border(handle, 2.5, p.accent);
                }
            }
        }
        if let Element::Connector(index) = elem {
            if let Some(conn) = state.document.connectors.get(index) {
                for end in [&conn.from, &conn.to] {
                    if let Some((pt, _)) = state.document.resolve_endpoint(end) {
                        let (sx, sy) = state.screen_point(body, pt);
                        let dot = Rect::from_size(sx - 5.0, sy - 5.0, 10.0, 10.0);
                        list.rounded_surface(dot, 5.0, p.surface_elevated);
                        list.rounded_border(dot, 5.0, p.accent);
                    }
                }
            }
        }
    }

    // 四边连接锚点（悬停卡片/选中卡片/磁性吸附目标）
    for port in state.visible_ports(body) {
        let radius = if port.hot { 6.5 } else { 5.0 };
        let rect = Rect::from_size(
            port.screen.0 - radius,
            port.screen.1 - radius,
            radius * 2.0,
            radius * 2.0,
        );
        if port.hot {
            list.rounded_rect_alpha(
                Rect::from_size(
                    port.screen.0 - radius - 3.0,
                    port.screen.1 - radius - 3.0,
                    (radius + 3.0) * 2.0,
                    (radius + 3.0) * 2.0,
                ),
                radius + 3.0,
                p.accent,
                0.22,
            );
            list.rounded_rect(rect, radius, p.accent);
        } else {
            list.rounded_surface(rect, radius, p.surface_elevated);
            list.rounded_border(rect, radius, p.accent);
        }
    }
}

fn paint_grid(list: &mut DrawList, state: &State, body: Rect, p: &Palette) {
    let v = &state.document.viewport;
    let grid_spacing = crate::ui::settings_values::number("canvas.gridSpacing", 28.0) as f64;
    let mut step = grid_spacing * v.zoom;
    while step < grid_spacing * (18.0 / 28.0) {
        step *= 2.0;
    }
    while step > grid_spacing * 2.0 {
        step /= 2.0;
    }
    let mut x = body.left - (v.x * v.zoom).rem_euclid(step) as f32;
    let color = crate::ui::settings_values::color(
        "canvas.gridColor",
        theme::mix(p.border, p.background, 0.65),
    );
    let dot_size = crate::ui::settings_values::number("canvas.gridDotSize", 1.5);
    while x < body.right {
        let mut y = body.top - (v.y * v.zoom).rem_euclid(step) as f32;
        while y < body.bottom {
            list.rect(Rect::from_size(x, y, dot_size, dot_size), color);
            y += step as f32;
        }
        x += step as f32;
    }
}

fn ink_color(color: u32, p: &Palette) -> u32 {
    if color == COLORS[0] {
        p.foreground
    } else {
        color
    }
}

fn paint_stroke(list: &mut DrawList, state: &State, body: Rect, stroke: &Stroke, p: &Palette) {
    let Some(bounds) = stroke.bounds() else {
        return;
    };
    if !list.rect_visible(state.screen_rect(body, bounds)) {
        return;
    }
    let v = &state.document.viewport;
    let width = (stroke.width * v.zoom) as f32;
    let color = ink_color(stroke.color, p);
    let points: Vec<_> = stroke
        .points
        .iter()
        .map(|point| {
            (
                body.left + ((point.x - v.x) * v.zoom) as f32,
                body.top + ((point.y - v.y) * v.zoom) as f32,
            )
        })
        .collect();
    list.polyline(points.clone(), color, width);
    for (x, y) in points {
        list.rounded_rect(
            Rect::from_size(x - width / 2.0, y - width / 2.0, width, width),
            width / 2.0,
            color,
        );
    }
}

fn paint_text_commands(list: &mut DrawList, local: DrawList, x: f32, y: f32, scale: f32) {
    let transform = |r: Rect| {
        Rect::from_size(
            x + r.left * scale,
            y + r.top * scale,
            r.width() * scale,
            r.height() * scale,
        )
    };
    for command in local.cmds() {
        match command {
            DrawCmd::Text {
                rect,
                text,
                style,
                color,
                ..
            } => {
                let start = list.cmds().len();
                list.text(transform(*rect), text, *style, *color);
                list.scale_text_since(start, scale);
            }
            DrawCmd::Rect { rect, color } => list.rect(transform(*rect), *color),
            DrawCmd::Caret { rect, color, .. } => list.caret(transform(*rect), *color),
            DrawCmd::PushClip { rect } => list.push_clip(transform(*rect)),
            DrawCmd::PopClip => list.pop_clip(),
            _ => {}
        }
    }
}

fn paint_button(list: &mut DrawList, rect: Rect, hit: Hit, state: &State, hot: bool, p: &Palette) {
    let selected = match hit {
        Hit::Tool(t) => state.tool == t,
        Hit::Color(i) => state.color == i,
        Hit::Width(i) => state.width == i,
        Hit::FontSize(i) => state.font_size == i,
        Hit::Grid => state.grid,
        _ => false,
    };
    let disabled = match hit {
        Hit::Undo => state.undo.is_empty() && state.editor.is_none(),
        Hit::Redo => state.redo.is_empty(),
        Hit::Delete => state.selection.is_empty() && state.selected.is_none(),
        _ => false,
    };
    if selected || hot {
        list.rounded_surface(
            rect,
            6.0,
            if selected {
                theme::mix(p.accent, p.surface, 0.12)
            } else {
                p.surface_muted
            },
        );
    }
    let color = if disabled {
        theme::mix(p.muted, p.surface, 0.4)
    } else if selected {
        p.accent
    } else {
        p.foreground
    };
    match hit {
        Hit::Color(i) => {
            let diameter = 14.0;
            let dot = Rect::from_size(
                (rect.left + rect.right - diameter) / 2.0,
                (rect.top + rect.bottom - diameter) / 2.0,
                diameter,
                diameter,
            );
            list.rounded_rect(dot, diameter / 2.0, ink_color(COLORS[i], p));
            if selected {
                list.rounded_border(rect, rect.width() / 2.0, p.accent);
            }
            return;
        }
        Hit::Width(i) => {
            let y = (rect.top + rect.bottom) / 2.0;
            let width = [1.4, 2.8, 4.4][i];
            list.polyline(
                vec![(rect.left + 7.0, y), (rect.right - 7.0, y)],
                ink_color(COLORS[state.color], p),
                width,
            );
            return;
        }
        Hit::FontSize(i) => {
            list.icon_centered(rect, Icon::TYPE, [13.0, 16.0, 19.0][i], color);
            return;
        }
        Hit::Resize => {
            list.rounded_rect(rect, 2.0, p.accent);
            return;
        }
        Hit::Tool(Tool::Frame) => {
            paint_frame_icon(list, rect, color);
            return;
        }
        Hit::Tool(Tool::Connector) => {
            paint_connector_icon(list, rect, color);
            return;
        }
        Hit::Tool(Tool::Hand) => {
            paint_pan_icon(list, rect, color);
            return;
        }
        Hit::Tool(Tool::Eraser) => {
            paint_eraser_icon(list, rect, color);
            return;
        }
        Hit::Align(mode) => {
            paint_align_icon(list, rect, mode, color);
            return;
        }
        _ => {}
    }
    if hit == Hit::AddReference {
        list.icon_centered(
            Rect::new(
                rect.left + 3.0,
                rect.top + 3.0,
                rect.right - 3.0,
                rect.bottom - 3.0,
            ),
            Icon::LINK2,
            17.0,
            color,
        );
        list.icon_centered(
            Rect::from_size(rect.right - 13.0, rect.top + 2.0, 12.0, 12.0),
            Icon::PLUS,
            9.0,
            color,
        );
        return;
    }
    if hit == Hit::ResetZoom {
        list.icon_centered(
            Rect::from_size(rect.left + 3.0, rect.top + 3.0, 22.0, 22.0),
            Icon::CROSSHAIR,
            15.0,
            color,
        );
        list.text_aligned(
            Rect::new(rect.left + 23.0, rect.top, rect.right - 2.0, rect.bottom),
            format!("{}%", (state.document.viewport.zoom * 100.0).round() as i32),
            TextStyle::Tiny,
            color,
            Align::Center,
        );
        return;
    }
    let icon = match hit {
        Hit::Tool(Tool::Select) => Icon::MOUSE_POINTER2,
        Hit::Tool(Tool::Pen) => Icon::PENCIL_LINE,
        Hit::Tool(Tool::Text) => Icon::TYPE,
        Hit::Undo => Icon::ROTATE_CCW,
        Hit::Redo => Icon::ROTATE_CW,
        Hit::Delete => Icon::TRASH2,
        Hit::Grid => Icon("Grid3x3"),
        Hit::ZoomIn => Icon::PLUS,
        Hit::ZoomOut => Icon::MINUS,
        Hit::ResetZoom => Icon::CROSSHAIR,
        Hit::FitContent => Icon::MAXIMIZE2,
        Hit::EditText => Icon::PENCIL_LINE,
        _ => return,
    };
    list.icon_centered(rect, icon, 17.0, color);
}

fn paint_frame_icon(list: &mut DrawList, rect: Rect, color: u32) {
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let box_r = Rect::new(cx - 6.5, cy - 5.5, cx + 6.5, cy + 6.5);
    list.rounded_border(box_r, 2.5, color);
    list.polyline(
        vec![
            (box_r.left + 2.0, box_r.top + 3.5),
            (box_r.left + 7.0, box_r.top + 3.5),
        ],
        color,
        1.5,
    );
}

fn paint_connector_icon(list: &mut DrawList, rect: Rect, color: u32) {
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let start = (cx - 6.0, cy + 5.0);
    let end = (cx + 6.0, cy - 5.0);
    list.rounded_rect(
        Rect::from_size(start.0 - 2.0, start.1 - 2.0, 4.0, 4.0),
        2.0,
        color,
    );
    list.polyline(
        vec![start, (cx - 1.0, cy + 5.0), (cx + 1.0, cy - 5.0), end],
        color,
        1.6,
    );
    list.polyline(
        vec![(end.0 - 4.0, end.1), end, (end.0 - 1.0, end.1 + 4.0)],
        color,
        1.6,
    );
}

fn paint_align_icon(list: &mut DrawList, rect: Rect, mode: AlignMode, color: u32) {
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let w = 1.6;
    match mode {
        AlignMode::Left => {
            list.polyline(vec![(cx - 6.5, cy - 6.5), (cx - 6.5, cy + 6.5)], color, w);
            list.rounded_rect(Rect::from_size(cx - 4.0, cy - 4.5, 9.5, 3.5), 1.0, color);
            list.rounded_rect(Rect::from_size(cx - 4.0, cy + 1.0, 6.5, 3.5), 1.0, color);
        }
        AlignMode::CenterH => {
            list.polyline(vec![(cx, cy - 7.0), (cx, cy + 7.0)], color, 1.3);
            list.rounded_rect(Rect::from_size(cx - 5.5, cy - 4.5, 11.0, 3.5), 1.0, color);
            list.rounded_rect(Rect::from_size(cx - 3.5, cy + 1.0, 7.0, 3.5), 1.0, color);
        }
        AlignMode::Right => {
            list.polyline(vec![(cx + 6.5, cy - 6.5), (cx + 6.5, cy + 6.5)], color, w);
            list.rounded_rect(Rect::from_size(cx - 5.5, cy - 4.5, 9.5, 3.5), 1.0, color);
            list.rounded_rect(Rect::from_size(cx - 2.5, cy + 1.0, 6.5, 3.5), 1.0, color);
        }
        AlignMode::Top => {
            list.polyline(vec![(cx - 6.5, cy - 6.5), (cx + 6.5, cy - 6.5)], color, w);
            list.rounded_rect(Rect::from_size(cx - 4.5, cy - 4.0, 3.5, 9.5), 1.0, color);
            list.rounded_rect(Rect::from_size(cx + 1.0, cy - 4.0, 3.5, 6.5), 1.0, color);
        }
        AlignMode::CenterV => {
            list.polyline(vec![(cx - 7.0, cy), (cx + 7.0, cy)], color, 1.3);
            list.rounded_rect(Rect::from_size(cx - 4.5, cy - 5.5, 3.5, 11.0), 1.0, color);
            list.rounded_rect(Rect::from_size(cx + 1.0, cy - 3.5, 3.5, 7.0), 1.0, color);
        }
        AlignMode::Bottom => {
            list.polyline(vec![(cx - 6.5, cy + 6.5), (cx + 6.5, cy + 6.5)], color, w);
            list.rounded_rect(Rect::from_size(cx - 4.5, cy - 5.5, 3.5, 9.5), 1.0, color);
            list.rounded_rect(Rect::from_size(cx + 1.0, cy - 2.5, 3.5, 6.5), 1.0, color);
        }
    }
}

fn paint_pan_icon(list: &mut DrawList, rect: Rect, color: u32) {
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let arm = 6.0;
    let head = 3.0;
    let width = 1.6;
    list.polyline(vec![(cx - arm, cy), (cx + arm, cy)], color, width);
    list.polyline(vec![(cx, cy - arm), (cx, cy + arm)], color, width);
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let tip = (cx + dx * arm, cy + dy * arm);
        let base = (tip.0 - dx * head, tip.1 - dy * head);
        for side in [-1.0, 1.0] {
            list.polyline(
                vec![
                    tip,
                    (
                        base.0 - dy * side * head * 0.7,
                        base.1 + dx * side * head * 0.7,
                    ),
                ],
                color,
                width,
            );
        }
    }
}

fn paint_eraser_icon(list: &mut DrawList, rect: Rect, color: u32) {
    let cx = (rect.left + rect.right) / 2.0;
    let cy = (rect.top + rect.bottom) / 2.0;
    let width = 1.7;
    list.polyline(
        vec![
            (cx - 6.0, cy + 1.0),
            (cx - 1.0, cy - 6.0),
            (cx + 6.0, cy - 1.0),
            (cx + 1.0, cy + 6.0),
            (cx - 6.0, cy + 1.0),
        ],
        color,
        width,
    );
    list.polyline(
        vec![(cx - 2.5, cy - 1.5), (cx + 4.5, cy + 3.5)],
        color,
        width,
    );
}

fn hint(hit: Hit, _state: &State) -> String {
    match hit {
        Hit::Tool(Tool::Select) => mochi_i18n::text("controls.canvas.select_hint").into(),
        Hit::Tool(Tool::Frame) => mochi_i18n::text("controls.canvas.frame_hint").into(),
        Hit::Tool(Tool::Connector) => mochi_i18n::text("controls.canvas.connector_hint").into(),
        Hit::Tool(Tool::Pen) => mochi_i18n::text("controls.canvas.pen_hint").into(),
        Hit::Tool(Tool::Text) => mochi_i18n::text("controls.canvas.text_hint").into(),
        Hit::Tool(Tool::Eraser) => mochi_i18n::text("controls.canvas.eraser_hint").into(),
        Hit::Tool(Tool::Hand) => mochi_i18n::text("controls.canvas.hand_hint").into(),
        Hit::Align(AlignMode::Left) => mochi_i18n::text("controls.canvas.align_left_hint").into(),
        Hit::Align(AlignMode::CenterH) => {
            mochi_i18n::text("controls.canvas.align_center_h_hint").into()
        }
        Hit::Align(AlignMode::Right) => mochi_i18n::text("controls.canvas.align_right_hint").into(),
        Hit::Align(AlignMode::Top) => mochi_i18n::text("controls.canvas.align_top_hint").into(),
        Hit::Align(AlignMode::CenterV) => {
            mochi_i18n::text("controls.canvas.align_center_v_hint").into()
        }
        Hit::Align(AlignMode::Bottom) => {
            mochi_i18n::text("controls.canvas.align_bottom_hint").into()
        }
        Hit::AddReference => mochi_i18n::text("controls.canvas.link_hint").into(),
        Hit::Undo => mochi_i18n::text("controls.canvas.undo_hint").into(),
        Hit::Redo => mochi_i18n::text("controls.canvas.redo_hint").into(),
        Hit::Delete => mochi_i18n::text("controls.canvas.delete_hint").into(),
        Hit::ResetZoom => mochi_i18n::text("controls.canvas.reset_hint").into(),
        Hit::FitContent => mochi_i18n::text("controls.canvas.fit_hint").into(),
        Hit::ZoomIn => mochi_i18n::text("controls.canvas.zoom_in_hint").into(),
        Hit::ZoomOut => mochi_i18n::text("controls.canvas.zoom_out_hint").into(),
        Hit::Grid => mochi_i18n::text("controls.canvas.grid_hint").into(),
        Hit::EditText => mochi_i18n::text("controls.canvas.edit_hint").into(),
        Hit::Resize => mochi_i18n::text("controls.canvas.resize_hint").into(),
        Hit::Color(index) => mochi_i18n::text(
            [
                "controls.canvas.color_slate_hint",
                "controls.canvas.color_blue_hint",
                "controls.canvas.color_red_hint",
                "controls.canvas.color_green_hint",
                "controls.canvas.color_violet_hint",
                "controls.canvas.color_amber_hint",
            ][index],
        )
        .into(),
        Hit::Width(index) => format!(
            "{} · {} px",
            mochi_i18n::text(
                [
                    "surfaces.canvas.thin",
                    "surfaces.canvas.medium",
                    "surfaces.canvas.thick",
                ][index]
            ),
            WIDTHS[index] as u32
        ),
        Hit::FontSize(index) => mochi_i18n::text(
            [
                "controls.canvas.font_small_hint",
                "controls.canvas.font_medium_hint",
                "controls.canvas.font_large_hint",
            ][index],
        )
        .into(),
        Hit::Surface => String::new(),
    }
}
