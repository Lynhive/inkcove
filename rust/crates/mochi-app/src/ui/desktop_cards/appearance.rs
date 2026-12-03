//! 桌面卡片「位置与尺寸、桌面集成、卡片外观」分组卡片几何与绘制。
use super::{
    chrome::{self, ButtonTone, CARD_PAD_X},
    Field, Hit, State,
};
use crate::ui::{
    draw::{Align, DrawList, Elevation, TextStyle},
    icons::Icon,
    layout::{Edges, Rect},
    text,
    theme::{self, Palette},
};
use mochi_core::desktop_cards::{
    GLASS_BACKGROUND, MAX_CARD_CORNER_RADIUS, MAX_CARD_FONT_SIZE, MAX_CARD_OPACITY,
    MIN_CARD_CORNER_RADIUS, MIN_CARD_FONT_SIZE, MIN_CARD_OPACITY,
};

const COLORS: [Option<u32>; 8] = [
    None,
    Some(0x20242b),
    Some(0xffffff),
    Some(0x64748b),
    Some(0x2563eb),
    Some(0x15803d),
    Some(0xbe123c),
    Some(0x9333ea),
];
const BACKGROUNDS: [Option<u32>; 9] = [
    Some(GLASS_BACKGROUND),
    None,
    Some(0xf5f5f2),
    Some(0xe7e2d8),
    Some(0xd6e5ee),
    Some(0xdde7df),
    Some(0xe4dfe9),
    Some(0x30343b),
    Some(0x152c42),
];

const STEP_BTN: f32 = 28.0;
const COLOR_STEP: f32 = 32.0;
const COLOR_SIZE: f32 = 28.0;
const MIN_LABEL_WIDTH: f32 = 76.0;

struct Sections {
    wide_form: bool,
    geometry_columns: usize,
    dock_split_rows: bool,
    toggle_columns: usize,
    geo_card_top: f32,
    mode_top: f32,
    coords_label_top: f32,
    coords_top: f32,
    pos_label_top: f32,
    pos_top: f32,
    presets_label_top: f32,
    presets_top: f32,
    geo_card_bottom: f32,
    style_card_top: f32,
    slider0_label_top: f32,
    slider0_top: f32,
    slider1_label_top: f32,
    slider1_top: f32,
    slider2_label_top: f32,
    slider2_top: f32,
    font_color_label_top: f32,
    font_color_top: f32,
    bg_color_label_top: f32,
    background_top: f32,
    spacing_label_top: f32,
    spacing_top: f32,
    toggles_label_top: f32,
    toggles_top: f32,
    style_card_bottom: f32,
    preview_card_top: f32,
    content_height: f32,
}

fn inner_bounds(body: Rect) -> (f32, f32, f32) {
    let pad = if body.width() >= 300.0 {
        CARD_PAD_X
    } else {
        8.0
    };
    let left = body.left + pad;
    let right = (body.right - pad).max(left + 1.0);
    (left, right, right - left)
}

fn label_width(body: Rect) -> f32 {
    let (_, _, inner_w) = inner_bounds(body);
    if inner_w < 330.0 {
        return 0.0;
    }
    let measured = [
        "ui.desktop_cards.appearance.font_color",
        "ui.desktop_cards.appearance.background_color",
        "ui.desktop_cards.console.quick_place",
        "ui.desktop_cards.console.size_preset",
        "ui.desktop_cards.console.elements",
    ]
    .into_iter()
    .map(|key| text::measure(mochi_i18n::text(key), TextStyle::Caption))
    .reduce(f32::max)
    .unwrap_or_default();
    (measured + 14.0)
        .max(MIN_LABEL_WIDTH)
        .min((inner_w * 0.32).max(MIN_LABEL_WIDTH))
}

fn color_columns(body: Rect) -> usize {
    let (_, _, inner_w) = inner_bounds(body);
    let avail = (inner_w - label_width(body)).max(COLOR_STEP);
    (((avail + 4.0) / COLOR_STEP) as usize).clamp(1, 10)
}

fn sections(body: Rect, mode: u8, inline_preview: bool) -> Sections {
    let (_, _, inner_w) = inner_bounds(body);
    let wide_form = inner_w >= 330.0;
    let geometry_columns = if inner_w >= 390.0 { 4 } else { 2 };
    let dock_split_rows = mode == 2 && inner_w < 430.0;
    let ctrl_avail = (inner_w - if wide_form { label_width(body) } else { 0.0 }).max(1.0);
    let toggle_columns = if ctrl_avail >= 300.0 { 4 } else { 2 };

    let geo_card_top = 2.0;
    let mode_top = geo_card_top + 48.0;
    let divider_y = mode_top + 60.0;

    let coords_label_top = divider_y + 10.0;
    let coords_top = if wide_form {
        coords_label_top
    } else {
        coords_label_top + 20.0
    };
    let coords_h = if geometry_columns == 4 { 30.0 } else { 66.0 };

    let pos_label_top = coords_top + coords_h + 10.0;
    let pos_top = if wide_form {
        pos_label_top
    } else {
        pos_label_top + 20.0
    };
    let pos_h = if dock_split_rows { 62.0 } else { 28.0 };

    let presets_label_top = pos_top + pos_h + 10.0;
    let presets_top = if wide_form {
        presets_label_top
    } else {
        presets_label_top + 20.0
    };
    let geo_card_bottom = presets_top + 28.0 + 14.0;

    let style_card_top = geo_card_bottom + 12.0;
    let slider0_label_top = style_card_top + 48.0;
    let slider0_top = if wide_form {
        slider0_label_top
    } else {
        slider0_label_top + 18.0
    };
    let slider1_label_top = slider0_top + 38.0;
    let slider1_top = if wide_form {
        slider1_label_top
    } else {
        slider1_label_top + 18.0
    };
    let slider2_label_top = slider1_top + 38.0;
    let slider2_top = if wide_form {
        slider2_label_top
    } else {
        slider2_label_top + 18.0
    };

    let cols = color_columns(body);
    let font_color_label_top = slider2_top + 40.0;
    let font_color_top = if wide_form {
        font_color_label_top
    } else {
        font_color_label_top + 20.0
    };
    let font_rows_h = 9_usize.div_ceil(cols) as f32 * COLOR_STEP;

    let bg_color_label_top = font_color_top + font_rows_h + 8.0;
    let background_top = if wide_form {
        bg_color_label_top
    } else {
        bg_color_label_top + 20.0
    };
    let bg_rows_h = 10_usize.div_ceil(cols) as f32 * COLOR_STEP;

    let spacing_label_top = background_top + bg_rows_h + 8.0;
    let spacing_top = if wide_form {
        spacing_label_top
    } else {
        spacing_label_top + 20.0
    };

    let toggles_label_top = spacing_top + 38.0;
    let toggles_top = if wide_form {
        toggles_label_top
    } else {
        toggles_label_top + 20.0
    };
    let toggles_h = if toggle_columns == 4 { 28.0 } else { 62.0 };
    let style_card_bottom = toggles_top + toggles_h + 14.0;

    let preview_card_top = style_card_bottom + 12.0;
    let content_height = if inline_preview {
        preview_card_top + 212.0 + 12.0
    } else {
        style_card_bottom + 12.0
    };

    Sections {
        wide_form,
        geometry_columns,
        dock_split_rows,
        toggle_columns,
        geo_card_top,
        mode_top,
        coords_label_top,
        coords_top,
        pos_label_top,
        pos_top,
        presets_label_top,
        presets_top,
        geo_card_bottom,
        style_card_top,
        slider0_label_top,
        slider0_top,
        slider1_label_top,
        slider1_top,
        slider2_label_top,
        slider2_top,
        font_color_label_top,
        font_color_top,
        bg_color_label_top,
        background_top,
        spacing_label_top,
        spacing_top,
        toggles_label_top,
        toggles_top,
        style_card_bottom,
        preview_card_top,
        content_height,
    }
}

pub(super) fn content_height_for(state: &State, body: Rect, inline_preview: bool) -> f32 {
    let mode = state
        .selected_card_ref()
        .map(super::preview::desktop_mode)
        .unwrap_or(0);
    sections(body, mode, inline_preview).content_height
}

pub(super) fn inline_preview_rect(body: Rect) -> Option<Rect> {
    let s = sections(body, 0, true);
    let (left, right, _) = inner_bounds(body);
    Some(Rect::new(
        left,
        body.top + s.preview_card_top + 12.0,
        right,
        body.top + s.preview_card_top + 200.0,
    ))
}

fn locate_button_rect(body: Rect, s: &Sections) -> Rect {
    let (_, right, inner_w) = inner_bounds(body);
    let w = 88.0_f32.min((inner_w * 0.38).max(32.0));
    Rect::from_size(right - w, body.top + s.geo_card_top + 7.0, w, 24.0)
}

fn desktop_mode_rect(body: Rect, s: &Sections, index: usize) -> Rect {
    let (left0, right0, inner_w) = inner_bounds(body);
    let group_w = inner_w.min(504.0);
    let gap = 8.0;
    let w = ((group_w - gap * 2.0) / 3.0).max(1.0);
    let left = left0 + index as f32 * (w + gap);
    let right = if index == 2 {
        (left0 + group_w).min(right0)
    } else {
        (left + w).min(right0)
    };
    let top = body.top + s.mode_top;
    Rect::new(left, top, right.max(left + 1.0), top + 34.0)
}

fn geometry_rect(body: Rect, s: &Sections, index: usize) -> Rect {
    let (left0, right0, inner_w) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let avail = (right0 - ctrl_left)
        .max(1.0)
        .min(if s.geometry_columns == 4 {
            424.0
        } else {
            inner_w
        });
    let gap = 6.0;
    let cols = s.geometry_columns;
    let w = ((avail - (cols - 1) as f32 * gap) / cols as f32).max(1.0);
    let left = ctrl_left + (index % cols) as f32 * (w + gap);
    let right = if index % cols == cols - 1 {
        (ctrl_left + avail).min(right0)
    } else {
        (left + w).min(right0)
    };
    let top = body.top + s.coords_top + (index / cols) as f32 * 36.0;
    Rect::new(left, top, right.max(left + 1.0), top + 30.0)
}

fn geometry_fields() -> [Field; 4] {
    [
        Field::CardX,
        Field::CardY,
        Field::CardWidth,
        Field::CardHeight,
    ]
}

fn position_tracks_and_controls(
    body: Rect,
    s: &Sections,
    mode: u8,
) -> (Vec<Rect>, Vec<(Rect, Hit)>) {
    let (left0, right0, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let avail = (right0 - ctrl_left).max(8.0);
    let top = body.top + s.pos_top;
    let mut tracks = Vec::with_capacity(2);
    let mut out = Vec::with_capacity(7);

    if mode == 2 {
        if !s.dock_split_rows {
            let total_w = avail.min(424.0);
            let group_gap = 8.0;
            let unit = ((total_w - group_gap) / 7.0).max(1.0);
            let edge_track = Rect::from_size(ctrl_left, top, unit * 4.0, 28.0);
            let align_left = edge_track.right + group_gap;
            let align_track = Rect::new(
                align_left,
                top,
                (ctrl_left + total_w).max(align_left + 3.0),
                top + 28.0,
            );
            tracks.push(edge_track);
            tracks.push(align_track);
            for i in 0..4 {
                let l = edge_track.left + i as f32 * unit;
                out.push((
                    Rect::new(l, top, (l + unit).min(edge_track.right), top + 28.0),
                    Hit::DockEdge(i as u8),
                ));
            }
            let align_u = (align_track.width() / 3.0).max(1.0);
            for j in 0..3 {
                let l = align_track.left + j as f32 * align_u;
                let r = if j == 2 {
                    align_track.right
                } else {
                    (l + align_u).min(align_track.right)
                };
                out.push((
                    Rect::new(l, top, r.max(l + 1.0), top + 28.0),
                    Hit::DockAlign(j as u8),
                ));
            }
        } else {
            let track1 = Rect::from_size(ctrl_left, top, avail.min(340.0), 28.0);
            let u1 = (track1.width() / 4.0).max(1.0);
            tracks.push(track1);
            for i in 0..4 {
                let l = track1.left + i as f32 * u1;
                let r = if i == 3 { track1.right } else { l + u1 };
                out.push((
                    Rect::new(l, top, r.max(l + 1.0), top + 28.0),
                    Hit::DockEdge(i as u8),
                ));
            }
            let top2 = top + 34.0;
            let track2 = Rect::from_size(ctrl_left, top2, avail.min(280.0), 28.0);
            let u2 = (track2.width() / 3.0).max(1.0);
            tracks.push(track2);
            for j in 0..3 {
                let l = track2.left + j as f32 * u2;
                let r = if j == 2 { track2.right } else { l + u2 };
                out.push((
                    Rect::new(l, top2, r.max(l + 1.0), top2 + 28.0),
                    Hit::DockAlign(j as u8),
                ));
            }
        }
    } else {
        let track = Rect::from_size(ctrl_left, top, avail.min(350.0), 28.0);
        let unit = (track.width() / 5.0).max(1.0);
        tracks.push(track);
        for i in 0..5 {
            let l = track.left + i as f32 * unit;
            let r = if i == 4 { track.right } else { l + unit };
            out.push((
                Rect::new(l, top, r.max(l + 1.0), top + 28.0),
                Hit::QuickPlace(i as u8),
            ));
        }
    }
    (tracks, out)
}

fn size_preset_track(body: Rect, s: &Sections) -> Rect {
    let (left0, right0, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let w = (right0 - ctrl_left).clamp(3.0, 276.0);
    Rect::from_size(ctrl_left, body.top + s.presets_top, w, 28.0)
}

fn size_preset_item_rect(body: Rect, s: &Sections, index: usize) -> Rect {
    let track = size_preset_track(body, s);
    let unit = (track.width() / 3.0).max(1.0);
    let left = track.left + index as f32 * unit;
    let right = if index == 2 {
        track.right
    } else {
        (left + unit).min(track.right)
    };
    Rect::new(left, track.top, right.max(left + 1.0), track.bottom)
}

fn slider_top_for(body: Rect, mode: u8, row: usize) -> f32 {
    let s = sections(body, mode, false);
    body.top
        + match row {
            0 => s.slider0_top,
            1 => s.slider1_top,
            _ => s.slider2_top,
        }
}

fn slider_minus_for(body: Rect, mode: u8, row: usize) -> Rect {
    let s = sections(body, mode, false);
    let (left0, _, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    Rect::from_size(
        ctrl_left,
        slider_top_for(body, mode, row),
        STEP_BTN,
        STEP_BTN,
    )
}

#[cfg(test)]
pub(super) fn track_rect(body: Rect, row: usize) -> Rect {
    track_rect_for_mode(body, 0, row)
}

pub(super) fn track_rect_for(state: &State, body: Rect, row: usize) -> Rect {
    let mode = state
        .selected_card_ref()
        .map(super::preview::desktop_mode)
        .unwrap_or(0);
    track_rect_for_mode(body, mode, row)
}

fn track_rect_for_mode(body: Rect, mode: u8, row: usize) -> Rect {
    let minus = slider_minus_for(body, mode, row);
    let (_, right0, _) = inner_bounds(body);
    let max_right = (right0 - STEP_BTN - 58.0).max(minus.right + 24.0);
    let left = minus.right + 8.0;
    let right = max_right.min(left + 248.0).max(left + 12.0);
    Rect::new(left, minus.top, right, minus.bottom)
}

fn slider_plus_for(body: Rect, mode: u8, row: usize) -> Rect {
    let track = track_rect_for_mode(body, mode, row);
    Rect::from_size(track.right + 8.0, track.top, STEP_BTN, STEP_BTN)
}

fn color_rect(body: Rect, s: &Sections, top: f32, index: usize) -> Rect {
    let (left0, _, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let cols = color_columns(body);
    Rect::from_size(
        ctrl_left + (index % cols) as f32 * COLOR_STEP,
        body.top + top + (index / cols) as f32 * COLOR_STEP,
        COLOR_SIZE,
        COLOR_SIZE,
    )
}

fn spacing_track(body: Rect, s: &Sections) -> Rect {
    let (left0, right0, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let w = (right0 - ctrl_left).clamp(3.0, 276.0);
    Rect::from_size(ctrl_left, body.top + s.spacing_top, w, 28.0)
}

fn spacing_item_rect(body: Rect, s: &Sections, index: usize) -> Rect {
    let track = spacing_track(body, s);
    let unit = (track.width() / 3.0).max(1.0);
    let left = track.left + index as f32 * unit;
    let right = if index == 2 {
        track.right
    } else {
        (left + unit).min(track.right)
    };
    Rect::new(left, track.top, right.max(left + 1.0), track.bottom)
}

fn toggle_rect(body: Rect, s: &Sections, index: usize) -> Rect {
    let (left0, right0, _) = inner_bounds(body);
    let ctrl_left = left0 + if s.wide_form { label_width(body) } else { 0.0 };
    let cols = s.toggle_columns;
    let avail = (right0 - ctrl_left)
        .max(8.0)
        .min(if cols == 4 { 384.0 } else { 260.0 });
    let gap = 6.0;
    let w = ((avail - (cols - 1) as f32 * gap) / cols as f32).max(1.0);
    let left = ctrl_left + (index % cols) as f32 * (w + gap);
    let right = if index % cols == cols - 1 {
        (ctrl_left + avail).min(right0)
    } else {
        (left + w).min(right0)
    };
    let top = body.top + s.toggles_top + (index / cols) as f32 * 34.0;
    Rect::new(left, top, right.max(left + 1.0), top + 28.0)
}

#[cfg(test)]
pub fn controls(body: Rect) -> Vec<(Rect, Hit)> {
    controls_for_mode(body, 0)
}

pub(super) fn controls_for(state: &State, body: Rect) -> Vec<(Rect, Hit)> {
    let mode = state
        .selected_card_ref()
        .map(super::preview::desktop_mode)
        .unwrap_or(0);
    controls_for_mode(body, mode)
}

fn controls_for_mode(body: Rect, mode: u8) -> Vec<(Rect, Hit)> {
    let mut controls = Vec::new();
    let s = sections(body, mode, false);
    controls.push((locate_button_rect(body, &s), Hit::LocateSelected));
    for m in 0..3 {
        controls.push((desktop_mode_rect(body, &s, m), Hit::DesktopMode(m as u8)));
    }
    for (i, field) in geometry_fields().into_iter().enumerate() {
        controls.push((geometry_rect(body, &s, i), Hit::EditPreference(field)));
    }
    controls.extend(position_tracks_and_controls(body, &s, mode).1);
    for (i, preset) in super::CardSizePreset::ALL.iter().copied().enumerate() {
        controls.push((size_preset_item_rect(body, &s, i), Hit::CardSize(preset)));
    }
    for (row, hit, minus, plus) in [
        (0, Hit::OpacityTrack(0.0), Hit::Opacity(-1), Hit::Opacity(1)),
        (
            1,
            Hit::FontSizeTrack(0.0),
            Hit::FontSize(-1),
            Hit::FontSize(1),
        ),
        (
            2,
            Hit::CornerRadiusTrack(0.0),
            Hit::CornerRadius(-1),
            Hit::CornerRadius(1),
        ),
    ] {
        controls.push((track_rect_for_mode(body, mode, row), hit));
        controls.push((slider_minus_for(body, mode, row), minus));
        controls.push((slider_plus_for(body, mode, row), plus));
    }
    for (i, hit) in COLORS
        .into_iter()
        .map(Hit::FontColor)
        .chain([Hit::FontCustom])
        .enumerate()
    {
        controls.push((color_rect(body, &s, s.font_color_top, i), hit));
    }
    for (i, hit) in BACKGROUNDS
        .into_iter()
        .map(Hit::BackgroundColor)
        .chain([Hit::BackgroundCustom])
        .enumerate()
    {
        controls.push((color_rect(body, &s, s.background_top, i), hit));
    }
    for i in 0..3 {
        controls.push((spacing_item_rect(body, &s, i), Hit::Spacing(i as u8)));
    }
    for (i, hit) in [
        Hit::ToggleDetails,
        Hit::ToggleSeparators,
        Hit::ToggleBorder,
        Hit::ToggleSidebar,
    ]
    .into_iter()
    .enumerate()
    {
        controls.push((toggle_rect(body, &s, i), hit));
    }
    controls
}

pub fn track_hit_value_for(state: &State, body: Rect, row: usize, x: f32) -> f32 {
    let track = track_rect_for(state, body, row);
    ((x - track.left) / track.width().max(1.0)).clamp(0.0, 1.0)
}

pub(super) fn track_hit_value_for_mode(body: Rect, mode: u8, row: usize, x: f32) -> f32 {
    let track = track_rect_for_mode(body, mode, row);
    ((x - track.left) / track.width().max(1.0)).clamp(0.0, 1.0)
}

fn paint_form_label(
    list: &mut DrawList,
    body: Rect,
    s: &Sections,
    top: f32,
    h: f32,
    label: &str,
    p: &Palette,
) {
    let (left0, right0, _) = inner_bounds(body);
    if s.wide_form {
        let w = (label_width(body) - 8.0).max(1.0);
        list.text(
            Rect::from_size(left0, body.top + top, w, h),
            text::ellipsize(label, TextStyle::Caption, w),
            TextStyle::Caption,
            p.muted,
        );
    } else {
        list.text(
            Rect::new(left0, body.top + top, right0, body.top + top + 18.0),
            text::ellipsize(label, TextStyle::Caption, (right0 - left0).max(1.0)),
            TextStyle::Caption,
            p.muted,
        );
    }
}

pub fn paint(
    list: &mut DrawList,
    state: &mut State,
    body: Rect,
    inline_preview: bool,
    base_p: &Palette,
) {
    let Some(card) = state.selected_card_ref().cloned() else {
        return;
    };
    let p = &chrome::material_palette(base_p);
    let current_mode = super::preview::desktop_mode(&card);
    let edge_idx = super::preview::current_dock_edge(&card, state.work_area, state.monitor_scale);
    let align_idx = super::preview::current_dock_align(&card, state.work_area, state.monitor_scale);
    let quick_idx =
        super::preview::current_quick_place(&card, state.work_area, state.monitor_scale);
    let s = sections(body, current_mode, inline_preview);
    let (left0, right0, _) = inner_bounds(body);
    let locate_rect = locate_button_rect(body, &s);

    // ==================== 分组卡片 1：位置与尺寸 + 桌面集成 ====================
    let geo_card = Rect::new(
        body.left,
        body.top + s.geo_card_top,
        body.right,
        body.top + s.geo_card_bottom,
    );
    chrome::section_card(
        list,
        geo_card,
        Some(mochi_i18n::text("ui.desktop_cards.console.geometry")),
        locate_rect.width() + 10.0,
        p,
    );

    // 桌面集成方式说明（紧随三张模式选择卡下方）。
    let mode_desc_top = body.top + s.mode_top + 37.0;
    list.text(
        Rect::new(left0, mode_desc_top, right0, mode_desc_top + 18.0),
        text::ellipsize(
            super::preview::mode_desc(current_mode),
            TextStyle::Caption,
            (right0 - left0).max(1.0),
        ),
        TextStyle::Caption,
        p.muted,
    );
    list.hline(
        geo_card.left + CARD_PAD_X,
        geo_card.right - CARD_PAD_X,
        body.top + s.mode_top + 60.0,
        theme::mix(p.border, p.surface, 0.38),
    );

    // 坐标尺寸、屏幕定位、尺寸预设左侧对齐标签 + 凹槽轨道。
    paint_form_label(
        list,
        body,
        &s,
        s.coords_label_top,
        30.0,
        mochi_i18n::text("ui.desktop_cards.console.coords_label"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.pos_label_top,
        28.0,
        mochi_i18n::text(if current_mode == 2 {
            "ui.desktop_cards.console.dock_edge"
        } else {
            "ui.desktop_cards.console.quick_place"
        }),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.presets_label_top,
        28.0,
        mochi_i18n::text("ui.desktop_cards.console.size_preset"),
        p,
    );

    let (pos_tracks, _) = position_tracks_and_controls(body, &s, current_mode);
    for track in pos_tracks {
        chrome::segmented_track(list, track, p);
    }
    chrome::segmented_track(list, size_preset_track(body, &s), p);

    for (i, field) in geometry_fields().into_iter().enumerate() {
        let rect = geometry_rect(body, &s, i);
        let label = ["X", "Y", "W", "H"][i];
        let unit = if i < 2 { "px" } else { "DIP" };
        let focused = state.focus_field == Some(field);
        let hovered = state.is_hovered(Hit::EditPreference(field), rect);
        let value_rect = chrome::prefixed_input(list, rect, label, unit, focused, hovered, p);
        if focused {
            state.preference_text.paint(
                list,
                value_rect,
                true,
                p,
                chrome::bare_field_look(0.0, 0.0, None),
            );
        } else {
            list.text(
                value_rect,
                state.card_geometry_value(field).unwrap_or_default(),
                TextStyle::Caption,
                p.foreground,
            );
        }
    }

    for (i, preset) in super::CardSizePreset::ALL.iter().copied().enumerate() {
        let rect = size_preset_item_rect(body, &s, i);
        let hit = Hit::CardSize(preset);
        let selected = preset.matches(card.width, card.height);
        let hovered = state.is_hovered(hit, rect);
        let focused = state.focused == Some(hit);
        let label = match preset {
            super::CardSizePreset::Compact => {
                mochi_i18n::text("ui.desktop_cards.manager.size_compact")
            }
            super::CardSizePreset::Medium => {
                mochi_i18n::text("ui.desktop_cards.manager.size_medium")
            }
            super::CardSizePreset::Spacious => {
                mochi_i18n::text("ui.desktop_cards.manager.size_spacious")
            }
        };
        chrome::segmented_item(
            list,
            rect,
            None,
            label,
            selected,
            hovered,
            focused,
            TextStyle::Caption,
            p,
        );
    }

    // ==================== 分组卡片 2：卡片视觉外观 ====================
    let style_card = Rect::new(
        body.left,
        body.top + s.style_card_top,
        body.right,
        body.top + s.style_card_bottom,
    );
    chrome::section_card(
        list,
        style_card,
        Some(mochi_i18n::text("ui.desktop_cards.manager.appearance")),
        0.0,
        p,
    );

    paint_form_label(
        list,
        body,
        &s,
        s.slider0_label_top,
        STEP_BTN,
        mochi_i18n::text("ui.desktop_cards.appearance.opacity"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.slider1_label_top,
        STEP_BTN,
        mochi_i18n::text("ui.desktop_cards.appearance.font_size"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.slider2_label_top,
        STEP_BTN,
        mochi_i18n::text("ui.desktop_cards.console.corner_radius"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.font_color_label_top,
        COLOR_SIZE,
        mochi_i18n::text("ui.desktop_cards.appearance.font_color"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.bg_color_label_top,
        COLOR_SIZE,
        mochi_i18n::text("ui.desktop_cards.appearance.background_color"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.spacing_label_top,
        28.0,
        mochi_i18n::text("ui.desktop_cards.appearance.spacing"),
        p,
    );
    paint_form_label(
        list,
        body,
        &s,
        s.toggles_label_top,
        28.0,
        mochi_i18n::text("ui.desktop_cards.console.elements"),
        p,
    );

    chrome::segmented_track(list, spacing_track(body, &s), p);

    for (row, value, min, max, suffix, active) in [
        (
            0,
            card.appearance.opacity,
            MIN_CARD_OPACITY,
            MAX_CARD_OPACITY,
            "%",
            matches!(
                state.hover.or(state.focused),
                Some(Hit::OpacityTrack(_) | Hit::Opacity(_))
            ),
        ),
        (
            1,
            card.appearance.font_size,
            MIN_CARD_FONT_SIZE,
            MAX_CARD_FONT_SIZE,
            " px",
            matches!(
                state.hover.or(state.focused),
                Some(Hit::FontSizeTrack(_) | Hit::FontSize(_))
            ),
        ),
        (
            2,
            card.appearance.corner_radius,
            MIN_CARD_CORNER_RADIUS,
            MAX_CARD_CORNER_RADIUS,
            " px",
            matches!(
                state.hover.or(state.focused),
                Some(Hit::CornerRadiusTrack(_) | Hit::CornerRadius(_))
            ),
        ),
    ] {
        let track = track_rect_for_mode(body, current_mode, row);
        let plus = slider_plus_for(body, current_mode, row);
        paint_track(list, track, value, min, max, active, p);
        let badge = Rect::new(
            plus.right + 6.0,
            plus.top + 2.0,
            (plus.right + 54.0).min(right0),
            plus.bottom - 2.0,
        );
        if badge.width() >= 28.0 {
            list.rounded_rect_alpha(
                badge,
                5.0,
                p.foreground,
                if theme::is_dark(p) { 0.10 } else { 0.05 },
            );
            list.text_aligned(
                badge,
                format!("{value}{suffix}"),
                TextStyle::Caption,
                p.foreground,
                Align::Center,
            );
        }
    }

    for (rect, hit) in controls_for_mode(body, current_mode) {
        let hovered = state.is_hovered(hit, rect);
        let focused = state.focused == Some(hit);
        match hit {
            Hit::LocateSelected => {
                let label = mochi_i18n::text(if current_mode == 2 {
                    "ui.desktop_cards.console.locate_dock_button"
                } else {
                    "ui.desktop_cards.console.locate_button"
                });
                chrome::button(
                    list,
                    rect,
                    Some(Icon::CROSSHAIR),
                    label,
                    ButtonTone::AccentSoft,
                    hovered,
                    focused,
                    p,
                );
            }
            Hit::DesktopMode(mode) => {
                chrome::mode_card(
                    list,
                    rect,
                    super::preview::mode_icon(mode),
                    super::preview::mode_label(mode),
                    current_mode == mode,
                    hovered,
                    focused,
                    p,
                );
            }
            Hit::DockEdge(i) | Hit::DockAlign(i) | Hit::QuickPlace(i) => {
                let (selected, label) = match hit {
                    Hit::DockEdge(_) => (edge_idx == i, super::preview::dock_edge_label(i)),
                    Hit::DockAlign(_) => (
                        align_idx == Some(i),
                        super::preview::dock_align_label(edge_idx, i),
                    ),
                    _ => (quick_idx == Some(i), super::preview::quick_place_label(i)),
                };
                chrome::segmented_item(
                    list,
                    rect,
                    None,
                    label,
                    selected,
                    hovered,
                    focused,
                    TextStyle::Caption,
                    p,
                );
            }
            Hit::Opacity(delta) | Hit::FontSize(delta) | Hit::CornerRadius(delta) => {
                chrome::button(
                    list,
                    rect,
                    Some(if delta < 0 { Icon::MINUS } else { Icon::PLUS }),
                    "",
                    ButtonTone::Secondary,
                    hovered,
                    focused,
                    p,
                );
            }
            Hit::FontColor(color) | Hit::BackgroundColor(color) => {
                let selected = if matches!(hit, Hit::BackgroundColor(_)) {
                    card.appearance.background_color == color
                } else {
                    card.appearance.font_color == color
                };
                let circle = rect.inset(Edges::xy(3.0, 3.0));
                if let Some(c) = color {
                    list.rounded_rect(circle, 11.0, c);
                } else {
                    list.rounded_rect_alpha(
                        circle,
                        11.0,
                        if theme::is_dark(p) {
                            p.surface_elevated
                        } else {
                            0xffffff
                        },
                        0.92,
                    );
                }
                if matches!(hit, Hit::BackgroundColor(Some(GLASS_BACKGROUND))) {
                    list.rounded_rect_alpha(
                        Rect::new(
                            circle.left + 3.0,
                            circle.top + 2.0,
                            circle.right - 3.0,
                            circle.top + 8.0,
                        ),
                        4.0,
                        0xffffff,
                        0.32,
                    );
                }
                list.rounded_border(
                    circle,
                    11.0,
                    if selected || hovered {
                        p.accent
                    } else {
                        chrome::control_border_color(p, false)
                    },
                );
                if color.is_none() {
                    list.icon_centered(circle, Icon::ROTATE_CCW, 12.0, p.foreground);
                } else if selected {
                    let contrast = if color.is_some_and(|c| {
                        ((c >> 16) & 255) * 299 + ((c >> 8) & 255) * 587 + (c & 255) * 114 > 150000
                    }) {
                        0x20242b
                    } else {
                        0xffffff
                    };
                    list.icon_centered(circle, Icon::CHECK, 12.0, contrast);
                }
                if selected || focused {
                    list.rounded_border(rect, 14.0, p.accent);
                }
            }
            Hit::FontCustom | Hit::BackgroundCustom => {
                let selected = if hit == Hit::BackgroundCustom {
                    !BACKGROUNDS.contains(&card.appearance.background_color)
                } else {
                    !COLORS.contains(&card.appearance.font_color)
                };
                chrome::button(
                    list,
                    rect,
                    Some(Icon::PALETTE),
                    "",
                    if selected {
                        ButtonTone::AccentSoft
                    } else {
                        ButtonTone::Secondary
                    },
                    hovered,
                    focused,
                    p,
                );
            }
            Hit::Spacing(value) => {
                let selected = card.appearance.spacing == value;
                let label = [
                    mochi_i18n::text("ui.desktop_cards.appearance.compact"),
                    mochi_i18n::text("ui.desktop_cards.appearance.comfortable"),
                    mochi_i18n::text("ui.desktop_cards.appearance.spacious"),
                ][value as usize];
                chrome::segmented_item(
                    list,
                    rect,
                    None,
                    label,
                    selected,
                    hovered,
                    focused,
                    TextStyle::Caption,
                    p,
                );
            }
            Hit::ToggleDetails | Hit::ToggleBorder | Hit::ToggleSeparators | Hit::ToggleSidebar => {
                let (checked, label) = match hit {
                    Hit::ToggleSidebar => (
                        card.appearance.sidebar,
                        mochi_i18n::text("ui.desktop_cards.appearance.sidebar"),
                    ),
                    Hit::ToggleDetails => (
                        card.appearance.show_details,
                        mochi_i18n::text("ui.desktop_cards.appearance.details"),
                    ),
                    Hit::ToggleBorder => (
                        card.appearance.show_border,
                        mochi_i18n::text("ui.desktop_cards.appearance.border"),
                    ),
                    _ => (
                        card.appearance.show_separators,
                        mochi_i18n::text("ui.desktop_cards.appearance.separators"),
                    ),
                };
                chrome::check_pill(list, rect, label, checked, hovered, focused, p);
            }
            _ => {}
        }
    }

    if inline_preview {
        let preview_card = Rect::new(
            body.left,
            body.top + s.preview_card_top,
            body.right,
            body.top + s.preview_card_top + 212.0,
        );
        chrome::list_card(list, preview_card, p);
        super::preview::paint_inline(
            list,
            state,
            Rect::new(
                left0,
                preview_card.top + 12.0,
                right0,
                preview_card.bottom - 12.0,
            ),
            p,
        );
    }
}

fn paint_track(
    list: &mut DrawList,
    rect: Rect,
    value: u8,
    min: u8,
    max: u8,
    active: bool,
    p: &Palette,
) {
    let center = (rect.top + rect.bottom) * 0.5;
    let rail = Rect::new(rect.left, center - 3.0, rect.right, center + 3.0);
    let fraction = ((value as f32 - min as f32) / (max - min) as f32).clamp(0.0, 1.0);
    let thumb_x = rect.left + rect.width() * fraction;
    list.rounded_rect_alpha(
        rail,
        3.0,
        if theme::is_dark(p) {
            0x000000
        } else {
            p.foreground
        },
        if theme::is_dark(p) { 0.35 } else { 0.10 },
    );
    list.rounded_border(rail, 3.0, theme::mix(p.foreground, p.border, 0.14));
    if fraction > 0.0 {
        list.rounded_rect(
            Rect::new(
                rail.left,
                rail.top,
                thumb_x.max(rail.left + 2.0),
                rail.bottom,
            ),
            3.0,
            p.accent,
        );
    }
    let r = if active { 7.5 } else { 6.5 };
    let thumb = Rect::from_size(thumb_x - r, center - r, r * 2.0, r * 2.0);
    list.elevation(thumb, r, Elevation::Card, p);
    list.rounded_rect_alpha(thumb, r, 0xffffff, 0.98);
    list.rounded_border(thumb, r, if active { p.accent_hover } else { p.accent });
}
