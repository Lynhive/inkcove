//! 控制台实时桌面预览与交互式屏幕位置导览：按真实显示器工作区比例映射卡片坐标，支持拖拽定位与边缘停靠切换。
use super::{DesktopCard, DesktopPage, Hit, ModuleKind, State};
use crate::{
    desktop_window::{self, dock::Edge, Row, Spec, View},
    ui::{
        draw::{Align, DrawList, TextStyle},
        icons::Icon,
        layout::{Edges, Rect},
        text,
        theme::{self, Palette},
    },
};
use mochi_core::desktop_cards::{self as model, Interaction, RowMeta};
use windows::Win32::Foundation::RECT;

pub(super) fn desktop_mode(card: &DesktopCard) -> u8 {
    if card.appearance.edge_dock {
        2
    } else if card.appearance.pinned {
        1
    } else {
        0
    }
}

fn normalized_work(work: Rect) -> Rect {
    if work.width() >= 320.0 && work.height() >= 240.0 {
        work
    } else {
        Rect::new(0.0, 0.0, 1920.0, 1040.0)
    }
}

fn work_to_win32(work: Rect) -> RECT {
    let w = normalized_work(work);
    RECT {
        left: w.left.round() as i32,
        top: w.top.round() as i32,
        right: w.right.round() as i32,
        bottom: w.bottom.round() as i32,
    }
}

fn card_pixel_size(card: &DesktopCard, work: Rect, scale: f32) -> (f32, f32) {
    let w = normalized_work(work);
    let s = scale.clamp(0.75, 4.0);
    let pw = (card.width.max(160) as f32 * s).min(w.width().max(160.0));
    let raw_h = if card.appearance.capsule {
        44.0
    } else {
        card.height.max(96) as f32
    };
    let ph = (raw_h * s).min(w.height().max(96.0));
    (pw, ph)
}

pub(super) fn edge_to_index(edge: Edge) -> u8 {
    match edge {
        Edge::Left => 0,
        Edge::Right => 1,
        Edge::Top => 2,
        Edge::Bottom => 3,
    }
}

pub(super) fn index_to_edge(index: u8) -> Edge {
    match index {
        1 => Edge::Right,
        2 => Edge::Top,
        3 => Edge::Bottom,
        _ => Edge::Left,
    }
}

pub(super) fn current_dock_edge(card: &DesktopCard, work: Rect, scale: f32) -> u8 {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let edge = desktop_window::dock::resolve_edge(
        card.x,
        card.y,
        pw.round() as i32,
        ph.round() as i32,
        work_to_win32(w),
    );
    edge_to_index(edge)
}

pub(super) fn apply_dock_edge(card: &mut DesktopCard, edge: u8, work: Rect, scale: f32) -> bool {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let max_x = (w.right - pw).max(w.left).round() as i32;
    let max_y = (w.bottom - ph).max(w.top).round() as i32;
    let min_x = w.left.round() as i32;
    let min_y = w.top.round() as i32;
    let clamped_x = card.x.clamp(min_x, max_x);
    let clamped_y = card.y.clamp(min_y, max_y);
    let (nx, ny) = match index_to_edge(edge) {
        Edge::Left => (min_x, clamped_y),
        Edge::Right => (max_x, clamped_y),
        Edge::Top => (clamped_x, min_y),
        Edge::Bottom => (clamped_x, max_y),
    };
    let changed = card.x != nx || card.y != ny;
    card.x = nx;
    card.y = ny;
    changed
}

pub(super) fn current_dock_align(card: &DesktopCard, work: Rect, scale: f32) -> Option<u8> {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let margin = (24.0 * scale.clamp(0.75, 4.0)).round();
    let edge = index_to_edge(current_dock_edge(card, w, scale));
    let (pos, start, center, end) = match edge {
        Edge::Left | Edge::Right => {
            let s = (w.top + margin).min((w.bottom - ph).max(w.top));
            let e = (w.bottom - ph - margin).max(w.top);
            let c = w.top + (w.height() - ph).max(0.0) * 0.5;
            (card.y as f32, s, c, e)
        }
        Edge::Top | Edge::Bottom => {
            let s = (w.left + margin).min((w.right - pw).max(w.left));
            let e = (w.right - pw - margin).max(w.left);
            let c = w.left + (w.width() - pw).max(0.0) * 0.5;
            (card.x as f32, s, c, e)
        }
    };
    [start, center, end]
        .into_iter()
        .enumerate()
        .find(|(_, target)| (pos - *target).abs() <= 18.0)
        .map(|(idx, _)| idx as u8)
}

pub(super) fn apply_dock_align(card: &mut DesktopCard, align: u8, work: Rect, scale: f32) -> bool {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let margin = (24.0 * scale.clamp(0.75, 4.0)).round();
    let edge_idx = current_dock_edge(card, w, scale);
    let mut changed = apply_dock_edge(card, edge_idx, w, scale);
    match index_to_edge(edge_idx) {
        Edge::Left | Edge::Right => {
            let start = (w.top + margin).min((w.bottom - ph).max(w.top));
            let end = (w.bottom - ph - margin).max(w.top);
            let center = w.top + (w.height() - ph).max(0.0) * 0.5;
            let target = [start, center, end][align.min(2) as usize].round() as i32;
            changed |= card.y != target;
            card.y = target;
        }
        Edge::Top | Edge::Bottom => {
            let start = (w.left + margin).min((w.right - pw).max(w.left));
            let end = (w.right - pw - margin).max(w.left);
            let center = w.left + (w.width() - pw).max(0.0) * 0.5;
            let target = [start, center, end][align.min(2) as usize].round() as i32;
            changed |= card.x != target;
            card.x = target;
        }
    }
    changed
}

fn quick_place_coords(card: &DesktopCard, slot: u8, work: Rect, scale: f32) -> (i32, i32) {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let margin = (24.0 * scale.clamp(0.75, 4.0)).round();
    let left = (w.left + margin).min((w.right - pw).max(w.left)).round() as i32;
    let right = (w.right - pw - margin).max(w.left).round() as i32;
    let top = (w.top + margin).min((w.bottom - ph).max(w.top)).round() as i32;
    let bottom = (w.bottom - ph - margin).max(w.top).round() as i32;
    let cx = (w.left + (w.width() - pw).max(0.0) * 0.5).round() as i32;
    let cy = (w.top + (w.height() - ph).max(0.0) * 0.5).round() as i32;
    match slot {
        0 => (left, top),
        1 => (right, top),
        2 => (cx, cy),
        3 => (left, bottom),
        _ => (right, bottom),
    }
}

pub(super) fn current_quick_place(card: &DesktopCard, work: Rect, scale: f32) -> Option<u8> {
    (0..5).find(|&slot| {
        let (tx, ty) = quick_place_coords(card, slot, work, scale);
        (card.x - tx).abs() <= 18 && (card.y - ty).abs() <= 18
    })
}

pub(super) fn apply_quick_place(card: &mut DesktopCard, slot: u8, work: Rect, scale: f32) -> bool {
    let (nx, ny) = quick_place_coords(card, slot, work, scale);
    let changed = card.x != nx || card.y != ny;
    card.x = nx;
    card.y = ny;
    changed
}

pub(super) fn apply_desktop_mode(card: &mut DesktopCard, mode: u8, work: Rect, scale: f32) -> bool {
    let (edge_dock, pinned) = match mode {
        2 => (true, false),
        1 => (false, true),
        _ => (false, false),
    };
    let mut changed = card.appearance.edge_dock != edge_dock
        || card.appearance.pinned != pinned
        || card.appearance.capsule;
    if card.appearance.capsule {
        card.appearance.set_capsule(false);
    }
    card.appearance.pre_capsule_edge_dock = false;
    card.appearance.edge_dock = edge_dock;
    card.appearance.pinned = pinned;
    let w = normalized_work(work);
    if edge_dock {
        let edge = current_dock_edge(card, w, scale);
        changed |= apply_dock_edge(card, edge, w, scale);
    } else {
        let (pw, ph) = card_pixel_size(card, w, scale);
        let min_x = w.left.round() as i32;
        let max_x = (w.right - pw).max(w.left).round() as i32;
        let min_y = w.top.round() as i32;
        let max_y = (w.bottom - ph).max(w.top).round() as i32;
        let nx = card.x.clamp(min_x, max_x);
        let ny = card.y.clamp(min_y, max_y);
        changed |= card.x != nx || card.y != ny;
        card.x = nx;
        card.y = ny;
    }
    changed
}

pub(super) fn apply_stage_drag(
    card: &mut DesktopCard,
    others: &[DesktopCard],
    map_work: Rect,
    px: f32,
    py: f32,
    work: Rect,
    scale: f32,
) -> (bool, Vec<super::snap::SnapGuide>) {
    if map_work.width() < 16.0 || map_work.height() < 16.0 {
        return (false, Vec::new());
    }
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let nx = ((px - map_work.left) / map_work.width()).clamp(0.0, 1.0);
    let ny = ((py - map_work.top) / map_work.height()).clamp(0.0, 1.0);
    let min_x = w.left.round() as i32;
    let max_x = (w.right - pw).max(w.left).round() as i32;
    let min_y = w.top.round() as i32;
    let max_y = (w.bottom - ph).max(w.top).round() as i32;

    let raw_x = (w.left + nx * w.width() - pw * 0.5).round() as i32;
    let raw_y = (w.top + ny * w.height() - ph * 0.5).round() as i32;
    let clamped_x = raw_x.clamp(min_x, max_x);
    let clamped_y = raw_y.clamp(min_y, max_y);

    let (target_x, target_y, guides) = if card.appearance.edge_dock {
        let edge_idx = [(nx, 0_u8), (1.0 - nx, 1_u8), (ny, 2_u8), (1.0 - ny, 3_u8)]
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
            .unwrap_or(1);
        let (tx, ty) = match index_to_edge(edge_idx) {
            Edge::Left => (min_x, clamped_y),
            Edge::Right => (max_x, clamped_y),
            Edge::Top => (clamped_x, min_y),
            Edge::Bottom => (clamped_x, max_y),
        };
        (tx, ty, Vec::new())
    } else {
        let other_rects: Vec<Rect> = others
            .iter()
            .filter(|c| !c.appearance.edge_dock)
            .map(|c| {
                let (opw, oph) = card_pixel_size(c, w, scale);
                Rect::from_size(c.x as f32, c.y as f32, opw, oph)
            })
            .collect();
        let threshold = 14.0 * scale.clamp(0.75, 4.0);
        let snap = super::snap::solve_card_snap(
            Rect::from_size(clamped_x as f32, clamped_y as f32, pw, ph),
            &other_rects,
            w,
            threshold,
        );
        (
            (snap.rect.left.round() as i32).clamp(min_x, max_x),
            (snap.rect.top.round() as i32).clamp(min_y, max_y),
            snap.guides,
        )
    };
    let changed = card.x != target_x || card.y != target_y;
    card.x = target_x;
    card.y = target_y;
    (changed, guides)
}

pub(super) fn dock_edge_label(edge: u8) -> &'static str {
    match edge {
        1 => mochi_i18n::text("ui.desktop_cards.console.dock_right"),
        2 => mochi_i18n::text("ui.desktop_cards.console.dock_top"),
        3 => mochi_i18n::text("ui.desktop_cards.console.dock_bottom"),
        _ => mochi_i18n::text("ui.desktop_cards.console.dock_left"),
    }
}

pub(super) fn dock_align_label(edge: u8, align: u8) -> &'static str {
    let vertical_edge = matches!(edge, 0 | 1);
    match (vertical_edge, align) {
        (true, 0) => mochi_i18n::text("ui.desktop_cards.console.dock_align_start_v"),
        (false, 0) => mochi_i18n::text("ui.desktop_cards.console.dock_align_start_h"),
        (_, 1) => mochi_i18n::text("ui.desktop_cards.console.dock_align_center"),
        (true, _) => mochi_i18n::text("ui.desktop_cards.console.dock_align_end_v"),
        (false, _) => mochi_i18n::text("ui.desktop_cards.console.dock_align_end_h"),
    }
}

pub(super) fn quick_place_label(slot: u8) -> &'static str {
    match slot {
        0 => mochi_i18n::text("ui.desktop_cards.console.place_top_left"),
        1 => mochi_i18n::text("ui.desktop_cards.console.place_top_right"),
        2 => mochi_i18n::text("ui.desktop_cards.console.place_center"),
        3 => mochi_i18n::text("ui.desktop_cards.console.place_bottom_left"),
        _ => mochi_i18n::text("ui.desktop_cards.console.place_bottom_right"),
    }
}

pub(super) fn mode_label(mode: u8) -> &'static str {
    match mode {
        1 => mochi_i18n::text("ui.desktop_cards.console.mode_pinned"),
        2 => mochi_i18n::text("ui.desktop_cards.console.mode_dock"),
        _ => mochi_i18n::text("ui.desktop_cards.console.mode_desktop"),
    }
}

pub(super) fn mode_desc(mode: u8) -> &'static str {
    match mode {
        1 => mochi_i18n::text("ui.desktop_cards.console.mode_pinned_desc"),
        2 => mochi_i18n::text("ui.desktop_cards.console.mode_dock_desc"),
        _ => mochi_i18n::text("ui.desktop_cards.console.mode_desktop_desc"),
    }
}

pub(super) fn mode_icon(mode: u8) -> Icon {
    match mode {
        1 => Icon::PIN,
        2 => Icon::COLUMNS,
        _ => Icon::MONITOR,
    }
}

struct PaneGeometry {
    inner: Rect,
    map_stage: Rect,
    map_work: Rect,
    bar_top: f32,
    locate_btn: Rect,
    quick_rects: Vec<(Rect, Hit)>,
    card_header_top: f32,
    card_stage: Rect,
    footer_top: f32,
}

fn pane_geometry(pane: Rect, work: Rect, mode: u8) -> Option<PaneGeometry> {
    if pane.width() < 120.0 || pane.height() < 160.0 {
        return None;
    }
    let inner = pane.inset(Edges {
        left: 14.0,
        top: 12.0,
        right: 14.0,
        bottom: 12.0,
    });
    let w = normalized_work(work);
    let aspect = (w.width() / w.height().max(1.0)).clamp(1.48, 1.92);
    let max_map_h = (inner.height() * 0.32).clamp(96.0, 162.0);
    let map_h = (inner.width() / aspect).round().clamp(96.0, max_map_h);
    let map_stage = Rect::from_size(inner.left, inner.top + 24.0, inner.width(), map_h);
    let taskbar_h = 13.0_f32.min(map_h * 0.16);
    let map_work = Rect::new(
        map_stage.left,
        map_stage.top,
        map_stage.right,
        (map_stage.bottom - taskbar_h).max(map_stage.top + 16.0),
    );
    let bar_top = map_stage.bottom + 8.0;
    let locate_w = 78.0_f32.min((inner.width() * 0.34).max(32.0));
    let locate_btn = Rect::from_size(inner.right - locate_w, bar_top, locate_w, 26.0);
    let chips_track = Rect::new(
        inner.left,
        bar_top,
        (locate_btn.left - 6.0).max(inner.left + 4.0),
        bar_top + 26.0,
    );
    let count = if mode == 2 { 4 } else { 5 };
    let unit = (chips_track.width() / count as f32).max(1.0);
    let mut quick_rects = Vec::with_capacity(count);
    for i in 0..count {
        let left = chips_track.left + i as f32 * unit;
        let right = if i + 1 == count {
            chips_track.right
        } else {
            (left + unit).min(chips_track.right)
        };
        if right > left + 4.0 {
            let hit = if mode == 2 {
                Hit::DockEdge(i as u8)
            } else {
                Hit::QuickPlace(i as u8)
            };
            quick_rects.push((Rect::new(left, bar_top, right, bar_top + 26.0), hit));
        }
    }
    let card_header_top = bar_top + 54.0;
    let footer_top = (inner.bottom - 24.0).max(card_header_top + 32.0);
    let card_stage = if footer_top - (card_header_top + 26.0) >= 84.0 {
        Rect::new(
            inner.left,
            card_header_top + 26.0,
            inner.right,
            (footer_top - 8.0).max(card_header_top + 26.0),
        )
    } else {
        Rect::default()
    };
    Some(PaneGeometry {
        inner,
        map_stage,
        map_work,
        bar_top,
        locate_btn,
        quick_rects,
        card_header_top,
        card_stage,
        footer_top,
    })
}

pub(super) fn pane_map_work_rect(pane: Rect, work: Rect) -> Rect {
    pane_geometry(pane, work, 0)
        .map(|g| g.map_work)
        .unwrap_or_default()
}

pub(super) fn inline_map_work_rect(inline_rect: Rect, work: Rect) -> Rect {
    if inline_rect.width() < 180.0 || inline_rect.height() < 80.0 {
        return Rect::default();
    }
    let body = Rect::new(
        inline_rect.left,
        inline_rect.top + 26.0,
        inline_rect.right,
        inline_rect.bottom,
    );
    let map_w = (body.width() * 0.44).round().clamp(140.0, 240.0);
    let w = normalized_work(work);
    let aspect = (w.width() / w.height().max(1.0)).clamp(1.48, 1.92);
    let map_h = (map_w / aspect).round().min(body.height());
    let stage = Rect::from_size(
        body.left,
        body.top + (body.height() - map_h) * 0.5,
        map_w,
        map_h,
    );
    Rect::new(
        stage.left,
        stage.top,
        stage.right,
        (stage.bottom - 12.0).max(stage.top + 16.0),
    )
}

pub(super) fn pane_controls(state: &State, pane: Rect) -> Vec<(Rect, Hit)> {
    let Some(card) = state.selected_card_ref() else {
        return Vec::new();
    };
    let Some(g) = pane_geometry(pane, state.work_area, desktop_mode(card)) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(g.quick_rects.len() + 2);
    out.push((g.map_work, Hit::PreviewMap));
    out.extend(g.quick_rects);
    out.push((g.locate_btn, Hit::LocateSelected));
    out
}

pub(super) fn paint_pane(list: &mut DrawList, state: &State, pane: Rect, base_p: &Palette) {
    if pane.is_empty() {
        return;
    }
    let Some(card) = state.selected_card_ref() else {
        return;
    };
    let mp = super::chrome::material_palette(base_p);
    let p = &mp;
    let dark = theme::is_dark(p);
    let mode = desktop_mode(card);
    let Some(g) = pane_geometry(pane, state.work_area, mode) else {
        return;
    };
    list.rect(pane, base_p.area_assistant_default);
    list.rounded_rect_alpha(
        pane,
        0.0,
        if dark { base_p.surface } else { 0xffffff },
        if dark { 0.36 } else { 0.44 },
    );
    list.vline(pane.left, pane.top, pane.bottom, p.border);
    list.push_clip(pane);

    // 1. 屏幕位置导览标题与当前坐标摘要。
    let edge_idx = current_dock_edge(card, state.work_area, state.monitor_scale);
    let coord_summary = if mode == 2 {
        let axis = if matches!(edge_idx, 0 | 1) {
            format!("Y {}", card.y)
        } else {
            format!("X {}", card.x)
        };
        format!("{} · {axis}", dock_edge_label(edge_idx))
    } else {
        format!("X {} · Y {}", card.x, card.y)
    };
    let coord_w = (text::measure(&coord_summary, TextStyle::Caption) + 14.0).min(126.0);
    let coord_pill = Rect::from_size(g.inner.right - coord_w, g.inner.top, coord_w, 20.0);
    list.rounded_rect_alpha(
        coord_pill,
        10.0,
        if dark { p.surface_elevated } else { 0xffffff },
        0.90,
    );
    list.rounded_border(coord_pill, 10.0, super::chrome::card_border_color(p));
    list.text_aligned(
        coord_pill,
        &coord_summary,
        TextStyle::Caption,
        p.muted,
        Align::Center,
    );
    list.text(
        Rect::new(
            g.inner.left,
            g.inner.top,
            (coord_pill.left - 6.0).max(g.inner.left + 1.0),
            g.inner.top + 20.0,
        ),
        text::ellipsize(
            mochi_i18n::text("ui.desktop_cards.console.screen_map"),
            TextStyle::Label,
            (coord_pill.left - g.inner.left - 6.0).max(1.0),
        ),
        TextStyle::Label,
        p.foreground,
    );

    // 2. 交互式小屏幕导览图。
    paint_position_map(list, state, card, g.map_stage, g.map_work, p);

    // 3. 快捷停靠边/方位凹槽切换条 + 桌面定位按钮。
    let active_quick = current_quick_place(card, state.work_area, state.monitor_scale);
    if let (Some((first, _)), Some((last, _))) = (g.quick_rects.first(), g.quick_rects.last()) {
        super::chrome::segmented_track(
            list,
            Rect::new(first.left, first.top, last.right, last.bottom),
            p,
        );
    }
    for (rect, hit) in &g.quick_rects {
        let (selected, label) = match *hit {
            Hit::DockEdge(i) => (edge_idx == i, dock_edge_label(i)),
            Hit::QuickPlace(i) => (active_quick == Some(i), quick_place_label(i)),
            _ => (false, ""),
        };
        super::chrome::segmented_item(
            list,
            *rect,
            None,
            label,
            selected,
            state.is_hovered(*hit, *rect),
            state.focused == Some(*hit),
            TextStyle::Caption,
            p,
        );
    }

    let locate_label = mochi_i18n::text(if mode == 2 {
        "ui.desktop_cards.console.locate_dock_button"
    } else {
        "ui.desktop_cards.console.locate_button"
    });
    super::chrome::button(
        list,
        g.locate_btn,
        Some(Icon::CROSSHAIR),
        if g.locate_btn.width() >= 64.0 {
            locate_label
        } else {
            ""
        },
        super::chrome::ButtonTone::Primary,
        state.is_hovered(Hit::LocateSelected, g.locate_btn),
        state.focused == Some(Hit::LocateSelected),
        p,
    );

    list.text(
        Rect::new(
            g.inner.left,
            g.bar_top + 30.0,
            g.inner.right,
            g.bar_top + 48.0,
        ),
        text::ellipsize(
            mochi_i18n::text(if mode == 2 {
                "ui.desktop_cards.console.screen_map_dock_hint"
            } else {
                "ui.desktop_cards.console.screen_map_hint"
            }),
            TextStyle::Caption,
            g.inner.width().max(1.0),
        ),
        TextStyle::Caption,
        p.muted,
    );

    // 4. 下半区：高清卡片外观与内容实时预览。
    if !g.card_stage.is_empty() {
        list.hline(
            g.inner.left,
            g.inner.right,
            g.card_header_top - 4.0,
            p.border,
        );
        let badge_text = format!("{} × {}", card.width, card.height);
        let badge_w = (text::measure(&badge_text, TextStyle::Caption) + 14.0).min(96.0);
        let badge = Rect::from_size(
            g.inner.right - badge_w,
            g.card_header_top + 2.0,
            badge_w,
            20.0,
        );
        list.rounded_rect_alpha(
            badge,
            10.0,
            if dark { p.surface_elevated } else { 0xffffff },
            0.90,
        );
        list.rounded_border(badge, 10.0, super::chrome::card_border_color(p));
        list.text_aligned(
            badge,
            &badge_text,
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        list.text(
            Rect::new(
                g.inner.left,
                g.card_header_top + 2.0,
                (badge.left - 6.0).max(g.inner.left + 1.0),
                g.card_header_top + 22.0,
            ),
            text::ellipsize(
                mochi_i18n::text("ui.desktop_cards.console.live_preview"),
                TextStyle::Label,
                (badge.left - g.inner.left - 6.0).max(1.0),
            ),
            TextStyle::Label,
            p.foreground,
        );
        paint_card_showcase(list, state, card, g.card_stage, p);
    }

    // 5. 底部集成状态与锁定提示。
    if g.footer_top + 20.0 <= g.inner.bottom + 2.0 {
        let pill_label = mode_label(mode);
        let pill_w = (text::measure(pill_label, TextStyle::Caption) + 28.0).min(g.inner.width());
        let mode_pill = Rect::from_size(g.inner.left, g.footer_top, pill_w, 22.0);
        list.rounded_rect_alpha(
            mode_pill,
            11.0,
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                0.14,
            ),
            0.92,
        );
        list.rounded_border(mode_pill, 11.0, theme::mix(p.accent, p.border, 0.45));
        list.icon_centered(
            Rect::from_size(mode_pill.left + 6.0, mode_pill.top + 3.0, 16.0, 16.0),
            mode_icon(mode),
            11.0,
            p.accent,
        );
        list.text(
            Rect::new(
                mode_pill.left + 22.0,
                mode_pill.top,
                mode_pill.right - 6.0,
                mode_pill.bottom,
            ),
            pill_label,
            TextStyle::Caption,
            p.accent_text(),
        );
        let lock_text = mochi_i18n::text(if card.locked {
            "ui.desktop_cards.console.preview_locked"
        } else {
            "ui.desktop_cards.console.preview_unlocked"
        });
        if g.inner.right - mode_pill.right >= 56.0 {
            list.text_aligned(
                Rect::new(
                    mode_pill.right + 6.0,
                    g.footer_top,
                    g.inner.right,
                    g.footer_top + 22.0,
                ),
                text::ellipsize(
                    lock_text,
                    TextStyle::Caption,
                    g.inner.right - mode_pill.right - 6.0,
                ),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
        }
    }

    list.pop_clip();
}

pub(super) fn paint_inline(list: &mut DrawList, state: &State, rect: Rect, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let Some(card) = state.selected_card_ref() else {
        return;
    };
    list.text(
        Rect::new(rect.left, rect.top, rect.right - 120.0, rect.top + 22.0),
        mochi_i18n::text("ui.desktop_cards.console.live_preview"),
        TextStyle::Label,
        p.foreground,
    );
    list.text_aligned(
        Rect::new(rect.right - 118.0, rect.top, rect.right, rect.top + 22.0),
        format!(
            "{} · {}×{}",
            mode_label(desktop_mode(card)),
            card.width,
            card.height
        ),
        TextStyle::Caption,
        p.muted,
        Align::Trailing,
    );
    let body = Rect::new(rect.left, rect.top + 26.0, rect.right, rect.bottom);
    if body.width() >= 340.0 {
        let map_work = inline_map_work_rect(rect, state.work_area);
        let map_stage = Rect::new(
            map_work.left,
            map_work.top,
            map_work.right,
            (map_work.bottom + 12.0).min(body.bottom),
        );
        paint_position_map(list, state, card, map_stage, map_work, p);
        let showcase = Rect::new(map_stage.right + 10.0, body.top, body.right, body.bottom);
        paint_card_showcase(list, state, card, showcase, p);
    } else {
        paint_card_showcase(list, state, card, body, p);
    }
}

fn map_card_rect(card: &DesktopCard, map_work: Rect, work: Rect, scale: f32) -> Rect {
    let w = normalized_work(work);
    let (pw, ph) = card_pixel_size(card, w, scale);
    let sx = map_work.width() / w.width().max(1.0);
    let sy = map_work.height() / w.height().max(1.0);
    let cw = (pw * sx).clamp(26.0_f32.min(map_work.width()), map_work.width());
    let ch = (ph * sy).clamp(18.0_f32.min(map_work.height()), map_work.height());
    let mode = desktop_mode(card);
    let (left, top) = if mode == 2 {
        let edge_idx = current_dock_edge(card, w, scale);
        let rx = (map_work.left + (card.x as f32 - w.left) * sx)
            .clamp(map_work.left, (map_work.right - cw).max(map_work.left));
        let ry = (map_work.top + (card.y as f32 - w.top) * sy)
            .clamp(map_work.top, (map_work.bottom - ch).max(map_work.top));
        match index_to_edge(edge_idx) {
            Edge::Left => (map_work.left + 2.0, ry),
            Edge::Right => ((map_work.right - cw - 2.0).max(map_work.left), ry),
            Edge::Top => (rx, map_work.top + 2.0),
            Edge::Bottom => (rx, (map_work.bottom - ch - 2.0).max(map_work.top)),
        }
    } else {
        let rx = (map_work.left + (card.x as f32 - w.left) * sx).clamp(
            map_work.left + 2.0,
            (map_work.right - cw - 2.0).max(map_work.left),
        );
        let ry = (map_work.top + (card.y as f32 - w.top) * sy).clamp(
            map_work.top + 2.0,
            (map_work.bottom - ch - 2.0).max(map_work.top),
        );
        (rx, ry)
    };
    Rect::from_size(left.round(), top.round(), cw.round(), ch.round())
}

fn paint_position_map(
    list: &mut DrawList,
    state: &State,
    card: &DesktopCard,
    stage: Rect,
    map_work: Rect,
    p: &Palette,
) {
    if stage.width() < 40.0 || stage.height() < 32.0 {
        return;
    }
    let dark = state.preview_dark;
    let map_hot = state.is_hovered(Hit::PreviewMap, map_work) || state.preview_dragging();
    list.push_clip(stage);
    desktop_window::paint_preview_backdrop(list, dark, stage);

    // 桌面壁纸图标点阵。
    for row in 0..3 {
        let iy = map_work.top + 8.0 + row as f32 * 20.0;
        if iy + 12.0 > map_work.bottom {
            break;
        }
        list.rounded_rect_alpha(
            Rect::from_size(map_work.left + 8.0, iy, 9.0, 9.0),
            2.0,
            0xffffff,
            if dark { 0.18 } else { 0.44 },
        );
    }

    // 悬停或拖拽时显示三分参考线，方便精确对齐中心或象限。
    if map_hot {
        let guide_color = if dark { 0xffffff } else { 0x1e293b };
        list.rect_alpha(
            Rect::from_size(
                map_work.left + map_work.width() * 0.5,
                map_work.top + 4.0,
                1.0,
                map_work.height() - 8.0,
            ),
            guide_color,
            0.18,
        );
        list.rect_alpha(
            Rect::from_size(
                map_work.left + 4.0,
                map_work.top + map_work.height() * 0.5,
                map_work.width() - 8.0,
                1.0,
            ),
            guide_color,
            0.18,
        );
    }

    // 其他已启用卡片的淡化轮廓，帮助避免多张卡片互相遮挡。
    for other in state
        .config
        .cards
        .iter()
        .filter(|c| c.enabled && c.id != card.id)
    {
        let r = map_card_rect(other, map_work, state.work_area, state.monitor_scale);
        list.rounded_rect_alpha(r, 4.0, if dark { 0x0f172a } else { 0xffffff }, 0.34);
        list.rounded_border(r, 4.0, if dark { 0x64748b } else { 0x94a3b8 });
    }

    // 当前选中卡片的真实屏幕映射块。
    let rect = map_card_rect(card, map_work, state.work_area, state.monitor_scale);
    list.rounded_rect_alpha(
        rect,
        5.0,
        theme::mix(p.accent, p.surface, 0.28),
        if dark { 0.88 } else { 0.92 },
    );
    list.rounded_border(rect, 5.0, p.accent);
    if rect.width() >= 38.0 && rect.height() >= 20.0 {
        list.text_aligned(
            Rect::new(rect.left + 4.0, rect.top, rect.right - 4.0, rect.bottom),
            text::ellipsize(
                &card.title,
                TextStyle::Caption,
                (rect.width() - 8.0).max(1.0),
            ),
            TextStyle::Caption,
            p.foreground,
            Align::Center,
        );
    }

    if !state.snap_guides.is_empty() {
        super::snap::paint_stage_guides(
            list,
            &state.snap_guides,
            normalized_work(state.work_area),
            map_work,
            p.accent,
            0x10b981,
        );
    }

    // 贴边抽屉模式：在对应屏幕边缘高亮停靠唤醒条。
    if desktop_mode(card) == 2 {
        let edge_idx = current_dock_edge(card, state.work_area, state.monitor_scale);
        let bar = match index_to_edge(edge_idx) {
            Edge::Left => Rect::from_size(map_work.left + 1.0, rect.top, 3.5, rect.height()),
            Edge::Right => Rect::from_size(map_work.right - 4.5, rect.top, 3.5, rect.height()),
            Edge::Top => Rect::from_size(rect.left, map_work.top + 1.0, rect.width(), 3.5),
            Edge::Bottom => Rect::from_size(rect.left, map_work.bottom - 4.5, rect.width(), 3.5),
        };
        list.rounded_rect(bar, 1.75, p.accent);
    }

    // 底部迷你任务栏。
    let taskbar = Rect::new(stage.left, map_work.bottom, stage.right, stage.bottom);
    list.rect_alpha(
        taskbar,
        if dark { 0x0f141c } else { 0xf3f6fa },
        if dark { 0.74 } else { 0.80 },
    );
    let dots_w = 40.0;
    let dots_left = (taskbar.left + taskbar.right - dots_w) * 0.5;
    for i in 0..4 {
        let dot = Rect::from_size(
            dots_left + i as f32 * 11.0,
            taskbar.top + (taskbar.height() - 6.0) * 0.5,
            6.0,
            6.0,
        );
        list.rounded_rect_alpha(
            dot,
            2.0,
            if i == 0 {
                p.accent
            } else if dark {
                0xdbe4f0
            } else {
                0x475569
            },
            if i == 0 { 0.85 } else { 0.45 },
        );
    }

    list.pop_clip();
    list.rounded_border(stage, 8.0, if map_hot { p.accent } else { p.border });
}

fn paint_card_showcase(
    list: &mut DrawList,
    state: &State,
    card: &DesktopCard,
    stage: Rect,
    p: &Palette,
) {
    if stage.width() < 40.0 || stage.height() < 40.0 {
        return;
    }
    let dark = state.preview_dark;
    list.push_clip(stage);
    desktop_window::paint_preview_backdrop(list, dark, stage);
    list.rounded_rect_alpha(
        Rect::from_size(
            stage.left + stage.width() * 0.12,
            stage.top + stage.height() * 0.10,
            stage.width() * 0.58,
            stage.height() * 0.46,
        ),
        24.0,
        0xffffff,
        if dark { 0.05 } else { 0.18 },
    );

    let mode = desktop_mode(card);
    if mode == 1 && stage.width() >= 140.0 && stage.height() >= 100.0 {
        let app_rect = Rect::new(
            stage.left + 18.0,
            stage.top + 14.0,
            stage.right - 28.0,
            stage.bottom - 18.0,
        );
        list.rounded_rect_alpha(
            app_rect,
            8.0,
            if dark { 0x18202c } else { 0xfafbfc },
            if dark { 0.50 } else { 0.60 },
        );
    }

    let avail_w = (stage.width() - 20.0).max(80.0);
    let avail_h = (stage.height() - 20.0).max(64.0);
    let raw_w = card.width.max(160) as f32;
    let raw_h = if card.appearance.capsule {
        44.0
    } else {
        card.height.max(96) as f32
    };
    let stage_scale = (avail_w / raw_w).min(avail_h / raw_h).min(1.0);
    let card_w = (raw_w * stage_scale).clamp(156.0_f32.min(avail_w), avail_w);
    let card_h = if card.appearance.capsule {
        36.0_f32.min(avail_h)
    } else {
        (raw_h * stage_scale).clamp(104.0_f32.min(avail_h), avail_h)
    };
    let card_rect = Rect::from_size(
        (stage.left + (stage.width() - card_w) * 0.5).round(),
        (stage.top + (stage.height() - card_h) * 0.5).round(),
        card_w.round(),
        card_h.round(),
    );

    let (spec, view) = build_preview_model(state, card, stage_scale);
    desktop_window::paint_preview(list, &spec, &view, card_rect);

    list.pop_clip();
    list.rounded_border(stage, 8.0, p.border);
}

pub(super) fn build_preview_model(
    state: &State,
    card: &DesktopCard,
    stage_scale: f32,
) -> (Spec, View) {
    let fallback_page = DesktopPage::new(ModuleKind::Home);
    let page = state
        .selected_page_ref()
        .or_else(|| card.active_page())
        .unwrap_or(&fallback_page);
    let available = super::model::module_available(page.module);

    let mut appearance = card.appearance.clone();
    let text_scale = (stage_scale * 1.18).clamp(0.68, 1.0);
    appearance.font_size = ((card.appearance.font_size as f32 * text_scale).round() as u8)
        .clamp(model::MIN_CARD_FONT_SIZE, model::MAX_CARD_FONT_SIZE);
    appearance.row_padding =
        ((card.appearance.row_padding as f32 * text_scale).round() as u8).min(64);

    let snap = state
        .preview_snapshot
        .pages
        .get(&model::page_key(&card.id, &page.id))
        .filter(|_| available);

    let (sample_sub, sample_rows) = if available {
        sample_content(page)
    } else {
        (String::new(), Vec::new())
    };
    let rows: Vec<Row> = match snap.filter(|s| !s.rows.is_empty()) {
        Some(s) => s
            .rows
            .iter()
            .map(|r| Row {
                id: r.id.clone(),
                title: r.title.clone(),
                detail: r.detail.clone(),
                meta: r.meta.clone(),
                checked: if page.interaction == Interaction::Smart
                    && matches!(r.action, Some(model::Action::ToggleTask { .. }))
                {
                    r.checked
                } else {
                    None
                },
            })
            .collect(),
        None => sample_rows,
    };

    let mut live = state.preview_live.clone();
    if live.now == 0 {
        live.now = chrono::Local::now().timestamp();
    }
    if available && page.module == ModuleKind::Pomodoro && live.timer.is_empty() {
        live.timer = "25:00".into();
        live.title = mochi_i18n::text("desktop.module.pomodoro").into();
    }

    let mut studio = page.studio.clone();
    studio.nodes.retain(super::studio::node_available);
    if page.module == ModuleKind::Shortcuts && studio.nodes.is_empty() {
        for (i, title) in ["Notepad", "Explorer", "Calculator"]
            .into_iter()
            .enumerate()
        {
            let mut node = model::studio::Node::new(model::studio::Kind::Shortcut);
            node.id = format!("preview-shortcut-{i}");
            node.title = title.into();
            studio.nodes.push(node);
        }
    }

    let widget_rows = studio
        .nodes
        .iter()
        .filter(|n| n.kind == model::studio::Kind::Data)
        .map(|n| {
            let key = format!("{}:node:{}", model::page_key(&card.id, &page.id), n.id);
            let node_rows = state
                .preview_snapshot
                .pages
                .get(&key)
                .filter(|s| !s.rows.is_empty())
                .map(|s| {
                    s.rows
                        .iter()
                        .map(|r| Row {
                            id: r.id.clone(),
                            title: r.title.clone(),
                            detail: r.detail.clone(),
                            checked: r.checked,
                            meta: r.meta.clone(),
                        })
                        .collect()
                })
                .unwrap_or_else(|| sample_schedule_rows(page));
            (n.id.clone(), node_rows)
        })
        .collect();

    let limited_rows = if page.limit > 0 && rows.len() > page.limit {
        rows.into_iter().take(page.limit).collect()
    } else {
        rows
    };

    let view = View {
        folder_selected: Default::default(),
        workspace: state.icon_workspace.clone(),
        tree_rows: vec![],
        tree_loading: vec![],
        item_styles: page.item_styles.clone(),
        tab_scroll: None,
        shortcut_insertion: None,
        widget_offsets: Default::default(),
        chat_offsets: Default::default(),
        widget_rows,
        studio,
        live,
        module: available.then_some(page.module),
        interaction: page.interaction,
        search_query: page.utility.query.clone(),
        active_input: Default::default(),
        presentation: page.presentation.clone(),
        collapsed: Default::default(),
        month_offset: 0,
        page_id: page.id.clone(),
        tabs: card
            .pages
            .iter()
            .filter(|page| super::model::module_available(page.module))
            .map(|p| (p.id.clone(), p.title.clone()))
            .collect(),
        subtitle: snap
            .map(|s| s.subtitle.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or(sample_sub),
        rows: limited_rows,
        empty: mochi_i18n::text("app.desktop.empty_content").into(),
        error: false,
        pending: false,
    };

    let spec = Spec {
        appearance,
        id: card.id.clone(),
        title: card.title.clone(),
        x: card.x,
        y: card.y,
        width: card.width,
        height: card.height,
        locked: card.locked,
        dark: state.preview_dark,
        embedded: false,
    };

    (spec, view)
}

fn sample_schedule_rows(page: &DesktopPage) -> Vec<Row> {
    let today = chrono::Local::now().date_naive().to_string();
    let checks = page.interaction == Interaction::Smart && page.presentation.show_checks;
    vec![
        Row {
            id: "s1".into(),
            title: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_1").into(),
            detail: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_1_detail").into(),
            checked: checks.then_some(false),
            meta: RowMeta {
                date: today.clone(),
                icon: "schedule".into(),
                ..Default::default()
            },
        },
        Row {
            id: "s2".into(),
            title: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_2").into(),
            detail: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_2_detail").into(),
            checked: checks.then_some(false),
            meta: RowMeta {
                date: today.clone(),
                icon: "schedule".into(),
                ..Default::default()
            },
        },
        Row {
            id: "s3".into(),
            title: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_3").into(),
            detail: mochi_i18n::text("ui.desktop_cards.console.sample_schedule_3_detail").into(),
            checked: checks.then_some(true),
            meta: RowMeta {
                date: today,
                icon: "schedule".into(),
                ..Default::default()
            },
        },
    ]
}

fn sample_content(page: &DesktopPage) -> (String, Vec<Row>) {
    match page.module {
        ModuleKind::Schedule => (page.module.label().into(), sample_schedule_rows(page)),
        ModuleKind::Inbox | ModuleKind::QuickNote => (
            page.module.label().into(),
            vec![
                Row {
                    id: "i1".into(),
                    title: mochi_i18n::text("ui.desktop_cards.appearance.sample_note").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.appearance.sample_status").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "inbox".into(),
                        ..Default::default()
                    },
                },
                Row {
                    id: "i2".into(),
                    title: mochi_i18n::text("ui.desktop_cards.appearance.sample_reading").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_1_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "quickNote".into(),
                        ..Default::default()
                    },
                },
            ],
        ),
        ModuleKind::Folder => (
            if page.folder.path.is_empty() {
                page.module.label().into()
            } else {
                page.folder.path.clone()
            },
            vec![
                Row {
                    id: "f1".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_folder_1").into(),
                    detail: String::new(),
                    checked: None,
                    meta: RowMeta {
                        icon: "folder".into(),
                        directory: true,
                        ..Default::default()
                    },
                },
                Row {
                    id: "f2".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_folder_2").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_1_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "file".into(),
                        ..Default::default()
                    },
                },
                Row {
                    id: "f3".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_folder_3").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_2_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "file".into(),
                        ..Default::default()
                    },
                },
            ],
        ),
        ModuleKind::Clock
        | ModuleKind::Pomodoro
        | ModuleKind::Ai
        | ModuleKind::Custom
        | ModuleKind::Shortcuts => (page.module.label().into(), vec![]),
        _ => (
            page.module.label().into(),
            vec![
                Row {
                    id: "d1".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_doc_1").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_1_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "file".into(),
                        ..Default::default()
                    },
                },
                Row {
                    id: "d2".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_doc_2").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_2_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "knowledge".into(),
                        ..Default::default()
                    },
                },
                Row {
                    id: "d3".into(),
                    title: mochi_i18n::text("ui.desktop_cards.console.sample_doc_3").into(),
                    detail: mochi_i18n::text("ui.desktop_cards.console.sample_doc_3_detail").into(),
                    checked: None,
                    meta: RowMeta {
                        icon: "favorites".into(),
                        ..Default::default()
                    },
                },
            ],
        ),
    }
}
