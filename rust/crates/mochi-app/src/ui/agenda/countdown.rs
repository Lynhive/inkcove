//! 倒数日主视图、今日概览卡片与面板辅助展示。

use chrono::NaiveDate;
use mochi_core::agenda::countdown::{self as core_cd, CountdownPhase, CountdownSummary};
use mochi_core::agenda::{Countdown, CountdownRepeat};

use super::visual::{self, Colors};
use super::*;

const PAGE_PAD_X: f32 = 24.0;
const PAGE_PAD_TOP: f32 = 16.0;
const PAGE_PAD_BOTTOM: f32 = 28.0;
const MAX_CONTENT_WIDTH: f32 = 980.0;
const WIDE_GRID_AT: f32 = 680.0;
const CARD_GAP_X: f32 = 12.0;
const CARD_GAP_Y: f32 = 10.0;
const CARD_HEIGHT: f32 = 104.0;
const HERO_HEIGHT: f32 = 124.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Upcoming,
    Elapsed,
}

/// 返回 `(总数, 即将到来含今日, 已过去)`。
pub fn counts(data: &AgendaData, today: NaiveDate) -> (usize, usize, usize) {
    let items = core_cd::sorted_live(data, today);
    let upcoming = items
        .iter()
        .filter(|(_, s)| matches!(s.phase, CountdownPhase::Today | CountdownPhase::Upcoming))
        .count();
    let elapsed = items.len().saturating_sub(upcoming);
    (items.len(), upcoming, elapsed)
}

pub fn accent_color(
    data: &AgendaData,
    countdown: &Countdown,
    summary: &CountdownSummary,
    c: &Colors,
) -> u32 {
    if let Some(color) = countdown.color.as_deref().and_then(visual::parse_color) {
        return color;
    }
    if let Some(color) = countdown
        .project_id
        .as_deref()
        .and_then(|id| data.project(id))
        .and_then(|project| project.color.as_deref())
        .and_then(visual::parse_color)
    {
        return color;
    }
    match summary.phase {
        CountdownPhase::Today => c.warning,
        CountdownPhase::Upcoming if summary.delta_days <= 3 => c.danger,
        CountdownPhase::Upcoming => c.countdown,
        CountdownPhase::Elapsed => c.muted,
    }
}

pub fn status_phrase(summary: &CountdownSummary) -> String {
    match summary.phase {
        CountdownPhase::Today => tr("ui.agenda.countdown.today_label").to_owned(),
        CountdownPhase::Upcoming => msg(
            "ui.agenda.countdown.days_left",
            &[("days", summary.abs_days().to_string())],
        ),
        CountdownPhase::Elapsed => msg(
            "ui.agenda.countdown.days_elapsed",
            &[("days", summary.abs_days().to_string())],
        ),
    }
}

fn date_meta(countdown: &Countdown, summary: &CountdownSummary) -> String {
    let mut parts = vec![format!(
        "{} · {}",
        at::date_key(summary.effective_date),
        at::weekday_label(summary.effective_date)
    )];
    if countdown.repeat != CountdownRepeat::Once && summary.origin_date != summary.effective_date {
        parts.push(msg(
            "ui.agenda.countdown.origin_date",
            &[("date", at::date_key(summary.origin_date))],
        ));
    }
    parts.join(" · ")
}

fn secondary_meta(data: &AgendaData, countdown: &Countdown) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(project) = countdown
        .project_id
        .as_deref()
        .and_then(|id| data.project(id))
        .filter(|project| project.deleted_at.is_none())
    {
        parts.push(project.name.clone());
    }
    if !countdown.tags.is_empty() {
        parts.push(
            countdown
                .tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let note = countdown.note.lines().next().unwrap_or("").trim();
    if !note.is_empty() {
        parts.push(note.to_owned());
    }
    parts.join(" · ")
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    st: &State,
    data: &AgendaData,
    lay: &mut Layout,
    p: &Palette,
) {
    let c = visual::colors(p);
    let today = st.today();
    let all = core_cd::sorted_live(data, today);

    if all.is_empty() {
        paint_empty_page(list, area, st, lay, p);
        return;
    }

    let total = all.len();
    let today_count = all
        .iter()
        .filter(|(_, s)| s.phase == CountdownPhase::Today)
        .count();
    let upcoming_count = all
        .iter()
        .filter(|(_, s)| matches!(s.phase, CountdownPhase::Today | CountdownPhase::Upcoming))
        .count();
    let elapsed_count = total.saturating_sub(upcoming_count);

    let filtered: Vec<(&Countdown, CountdownSummary)> = all
        .into_iter()
        .filter(|(_, summary)| match st.countdown_filter {
            Filter::All => true,
            Filter::Upcoming => {
                matches!(
                    summary.phase,
                    CountdownPhase::Today | CountdownPhase::Upcoming
                )
            }
            Filter::Elapsed => summary.phase == CountdownPhase::Elapsed,
        })
        .collect();

    list.push_clip(area);
    let width = (area.width() - PAGE_PAD_X * 2.0).clamp(0.0, MAX_CONTENT_WIDTH);
    let left = area.left + (area.width() - width) / 2.0;
    let right = left + width;
    let content_top = area.top + PAGE_PAD_TOP - st.scroll;
    let mut y = content_top;

    y = paint_metrics(
        list,
        left,
        right,
        y,
        total,
        upcoming_count,
        today_count,
        elapsed_count,
        &c,
        p,
    );
    y += 16.0;

    if filtered.is_empty() {
        let empty_area = Rect::new(left, y, right, (y + 220.0).max(area.bottom - 24.0));
        empty_state(
            list,
            empty_area,
            tr("ui.agenda.countdown.empty.filter_title"),
            tr("ui.agenda.countdown.empty.filter_hint"),
            p,
        );
        list.pop_clip();
        lay.viewport = area;
        lay.content_height = (y + 200.0 - content_top + PAGE_PAD_BOTTOM).max(0.0);
        return;
    }

    // 首条作为聚焦大卡片展示（优先置顶，其次最近到来的目标）。
    let (hero, hero_summary) = &filtered[0];
    let hero_rect = Rect::new(left, y, right, y + HERO_HEIGHT);
    paint_hero_card(
        list,
        lay,
        area,
        hero_rect,
        hero,
        hero_summary,
        data,
        st,
        &c,
        p,
    );
    y = hero_rect.bottom + 18.0;

    let rest = &filtered[1..];
    if !rest.is_empty() {
        match st.countdown_filter {
            Filter::All => {
                let upcoming: Vec<&(&Countdown, CountdownSummary)> = rest
                    .iter()
                    .filter(|(_, s)| {
                        matches!(s.phase, CountdownPhase::Today | CountdownPhase::Upcoming)
                    })
                    .collect();
                let elapsed: Vec<&(&Countdown, CountdownSummary)> = rest
                    .iter()
                    .filter(|(_, s)| s.phase == CountdownPhase::Elapsed)
                    .collect();
                if !upcoming.is_empty() {
                    y = paint_section_grid(
                        list,
                        lay,
                        area,
                        left,
                        right,
                        y,
                        tr("ui.agenda.countdown.section.upcoming"),
                        &upcoming,
                        data,
                        st,
                        &c,
                        p,
                    );
                    y += 16.0;
                }
                if !elapsed.is_empty() {
                    y = paint_section_grid(
                        list,
                        lay,
                        area,
                        left,
                        right,
                        y,
                        tr("ui.agenda.countdown.section.elapsed"),
                        &elapsed,
                        data,
                        st,
                        &c,
                        p,
                    );
                }
            }
            Filter::Upcoming => {
                let refs: Vec<&(&Countdown, CountdownSummary)> = rest.iter().collect();
                y = paint_section_grid(
                    list,
                    lay,
                    area,
                    left,
                    right,
                    y,
                    tr("ui.agenda.countdown.section.upcoming"),
                    &refs,
                    data,
                    st,
                    &c,
                    p,
                );
            }
            Filter::Elapsed => {
                let refs: Vec<&(&Countdown, CountdownSummary)> = rest.iter().collect();
                y = paint_section_grid(
                    list,
                    lay,
                    area,
                    left,
                    right,
                    y,
                    tr("ui.agenda.countdown.section.elapsed"),
                    &refs,
                    data,
                    st,
                    &c,
                    p,
                );
            }
        }
    }

    list.pop_clip();
    lay.viewport = area;
    lay.content_height = (y - content_top + PAGE_PAD_BOTTOM).max(0.0);
}

fn paint_empty_page(list: &mut DrawList, area: Rect, st: &State, lay: &mut Layout, p: &Palette) {
    empty_state(
        list,
        area,
        tr("ui.agenda.countdown.empty.title"),
        tr("ui.agenda.countdown.empty.hint"),
        p,
    );
    if !st.is_read_only() {
        let mid = area.top + (area.height() / 2.0).min(160.0);
        let hint_w = (area.width() - 40.0).clamp(0.0, 460.0);
        let lines = wrap_plain(
            tr("ui.agenda.countdown.empty.hint"),
            TextStyle::Small,
            hint_w,
        );
        let btn_y = mid + lines.len() as f32 * (TextStyle::Small.line_height() + 2.0) + 18.0;
        let label = tr("ui.agenda.header.new_countdown");
        let w = button_width(label, Some(Icon::PLUS));
        let cx = area.left + (area.width() - w) / 2.0;
        let rect = Rect::new(cx, btn_y, cx + w, btn_y + 32.0);
        button(
            list,
            lay,
            rect,
            label,
            Some(Icon::PLUS),
            Btn::Primary,
            Hit::New(Kind::Countdown),
            p,
        );
    }
    lay.viewport = area;
    lay.content_height = 0.0;
}

#[allow(clippy::too_many_arguments)]
fn paint_metrics(
    list: &mut DrawList,
    left: f32,
    right: f32,
    y: f32,
    total: usize,
    upcoming: usize,
    today: usize,
    elapsed: usize,
    c: &Colors,
    p: &Palette,
) -> f32 {
    let width = (right - left).max(0.0);
    let columns: usize = if width < 560.0 { 2 } else { 4 };
    let gap = 10.0;
    let cell_w = ((width - gap * (columns as f32 - 1.0)) / columns as f32).max(0.0);
    let cell_h = 64.0;
    let rows = 4_usize.div_ceil(columns);
    let metrics = [
        (
            tr("ui.agenda.countdown.metric.total"),
            total.to_string(),
            c.countdown,
        ),
        (
            tr("ui.agenda.countdown.metric.upcoming"),
            upcoming.to_string(),
            c.entry,
        ),
        (
            tr("ui.agenda.countdown.metric.today"),
            today.to_string(),
            if today > 0 { c.warning } else { p.muted },
        ),
        (
            tr("ui.agenda.countdown.metric.elapsed"),
            elapsed.to_string(),
            c.muted,
        ),
    ];
    for (index, (label, value, color)) in metrics.iter().enumerate() {
        let row = index / columns;
        let col = index % columns;
        let rect = Rect::new(
            left + col as f32 * (cell_w + gap),
            y + row as f32 * (cell_h + gap),
            left + col as f32 * (cell_w + gap) + cell_w,
            y + row as f32 * (cell_h + gap) + cell_h,
        );
        list.rounded_rect(rect, 9.0, p.surface_muted);
        list.rounded_rect(
            Rect::new(
                rect.left + 10.0,
                rect.top + 11.0,
                rect.left + 13.0,
                rect.bottom - 11.0,
            ),
            1.5,
            *color,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 22.0,
                rect.top + 8.0,
                rect.right - 8.0,
                rect.top + 26.0,
            ),
            *label,
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
        list.text_aligned(
            Rect::new(
                rect.left + 22.0,
                rect.top + 27.0,
                rect.right - 8.0,
                rect.bottom - 6.0,
            ),
            value,
            TextStyle::Body16,
            p.foreground,
            Align::Leading,
        );
    }
    y + rows as f32 * cell_h + rows.saturating_sub(1) as f32 * gap
}

#[allow(clippy::too_many_arguments)]
fn paint_hero_card(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    target: Rect,
    countdown: &Countdown,
    summary: &CountdownSummary,
    data: &AgendaData,
    st: &State,
    c: &Colors,
    p: &Palette,
) {
    lay.record_bounds.push((countdown.id.clone(), target));
    if target.bottom < clip.top || target.top > clip.bottom {
        return;
    }
    let accent = accent_color(data, countdown, summary, c);
    let open_hit = Hit::Open(countdown.id.clone());
    let selected = st.selected.as_deref() == Some(countdown.id.as_str());
    let hovered = lay.hovered.as_ref() == Some(&open_hit);
    let painted = control_rect(lay, target, &open_hit);

    let tint = if selected {
        0.16
    } else if hovered {
        0.13
    } else {
        0.09
    };
    list.rounded_surface(painted, 12.0, theme::mix(accent, p.surface, tint));
    list.rounded_border(
        painted,
        12.0,
        if selected {
            accent
        } else {
            theme::mix(accent, p.border, if hovered { 0.52 } else { 0.30 })
        },
    );
    list.rounded_rect(
        Rect::new(
            painted.left,
            painted.top + 14.0,
            painted.left + 4.0,
            painted.bottom - 14.0,
        ),
        2.0,
        accent,
    );

    let counter_w = if painted.width() >= 480.0 {
        156.0
    } else {
        116.0
    };
    let counter_rect = Rect::new(
        painted.right - counter_w - 14.0,
        painted.top + 14.0,
        painted.right - 14.0,
        painted.bottom - 14.0,
    );
    let content_left = painted.left + 18.0;
    let content_right = (counter_rect.left - 14.0).max(content_left + 40.0);

    // 顶部徽章行：置顶 / 最近倒数 + 重复周期 + 周年。
    let mut bx = content_left;
    let by = painted.top + 14.0;
    let lead_badge = if countdown.pinned {
        tr("ui.agenda.countdown.badge.pinned")
    } else if summary.phase != CountdownPhase::Elapsed {
        tr("ui.agenda.countdown.badge.featured")
    } else {
        tr("ui.agenda.countdown.status.elapsed")
    };
    bx += visual::badge(list, bx, by, lead_badge, accent, p);
    if countdown.repeat != CountdownRepeat::Once && bx + 48.0 < content_right {
        bx += visual::badge(list, bx, by, countdown.repeat.label(), c.routine, p);
    }
    if let Some(years) = summary.anniversary_years {
        let label = msg(
            "ui.agenda.countdown.badge.anniversary",
            &[("years", years.to_string())],
        );
        if bx + text::measure(&label, TextStyle::Tiny) + 16.0 < content_right {
            visual::badge(list, bx, by, &label, c.wish, p);
        }
    }

    // 标题与日期。
    list.text_aligned(
        Rect::new(
            content_left,
            painted.top + 40.0,
            content_right,
            painted.top + 70.0,
        ),
        text::ellipsize(
            &countdown.title,
            TextStyle::Large,
            (content_right - content_left).max(0.0),
        ),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
    );
    let date_text = date_meta(countdown, summary);
    list.text_aligned(
        Rect::new(
            content_left,
            painted.top + 74.0,
            content_right,
            painted.top + 94.0,
        ),
        text::ellipsize(
            &date_text,
            TextStyle::Small,
            (content_right - content_left).max(0.0),
        ),
        TextStyle::Small,
        p.muted,
        Align::Leading,
    );
    let extra = secondary_meta(data, countdown);
    if !extra.is_empty() {
        list.text_aligned(
            Rect::new(
                content_left,
                painted.top + 96.0,
                content_right,
                painted.bottom - 8.0,
            ),
            text::ellipsize(
                &extra,
                TextStyle::Tiny,
                (content_right - content_left).max(0.0),
            ),
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
    }

    // 右侧大号倒数区块。
    list.rounded_rect(counter_rect, 10.0, theme::mix(accent, p.background, 0.10));
    paint_day_counter(list, counter_rect, summary, accent, true, p);

    // 注册整卡命中，再在右上角叠加置顶快捷按钮。
    lay.push_clipped(target, clip, open_hit);
    if !st.is_read_only() {
        let pin_rect = Rect::new(
            counter_rect.right - 26.0,
            counter_rect.top + 4.0,
            counter_rect.right - 2.0,
            counter_rect.top + 28.0,
        );
        paint_pin_button(list, lay, clip, pin_rect, countdown, accent, p);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_section_grid(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    left: f32,
    right: f32,
    mut y: f32,
    title: &str,
    items: &[&(&Countdown, CountdownSummary)],
    data: &AgendaData,
    st: &State,
    c: &Colors,
    p: &Palette,
) -> f32 {
    section_title(
        list,
        Rect::new(left, y, right, y + 20.0),
        title,
        Some(items.len()),
        p.muted,
        p,
    );
    y += 28.0;
    let width = (right - left).max(0.0);
    let columns: usize = if width >= WIDE_GRID_AT { 2 } else { 1 };
    let card_w =
        ((width - CARD_GAP_X * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
    for (index, (countdown, summary)) in items.iter().enumerate() {
        let row = index / columns;
        let col = index % columns;
        let x = left + col as f32 * (card_w + CARD_GAP_X);
        let top = y + row as f32 * (CARD_HEIGHT + CARD_GAP_Y);
        let rect = Rect::new(x, top, x + card_w, top + CARD_HEIGHT);
        paint_card(list, lay, clip, rect, countdown, summary, data, st, c, p);
    }
    let rows = items.len().div_ceil(columns);
    y + rows as f32 * CARD_HEIGHT + rows.saturating_sub(1) as f32 * CARD_GAP_Y
}

#[allow(clippy::too_many_arguments)]
fn paint_card(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    target: Rect,
    countdown: &Countdown,
    summary: &CountdownSummary,
    data: &AgendaData,
    st: &State,
    c: &Colors,
    p: &Palette,
) {
    lay.record_bounds.push((countdown.id.clone(), target));
    if target.bottom < clip.top || target.top > clip.bottom {
        return;
    }
    let accent = accent_color(data, countdown, summary, c);
    let open_hit = Hit::Open(countdown.id.clone());
    let selected = st.selected.as_deref() == Some(countdown.id.as_str());
    let hovered = lay.hovered.as_ref() == Some(&open_hit);
    let painted = control_rect(lay, target, &open_hit);

    let tint = if selected {
        0.15
    } else if hovered {
        0.11
    } else {
        0.06
    };
    list.rounded_surface(painted, 10.0, theme::mix(accent, p.surface, tint));
    list.rounded_border(
        painted,
        10.0,
        if selected {
            accent
        } else {
            theme::mix(accent, p.border, if hovered { 0.45 } else { 0.22 })
        },
    );
    list.rounded_rect(
        Rect::new(
            painted.left,
            painted.top + 12.0,
            painted.left + 3.0,
            painted.bottom - 12.0,
        ),
        1.5,
        accent,
    );

    let counter_w = 104.0;
    let counter_rect = Rect::new(
        painted.right - counter_w - 10.0,
        painted.top + 10.0,
        painted.right - 10.0,
        painted.bottom - 10.0,
    );
    let content_left = painted.left + 14.0;
    let content_right = (counter_rect.left - 10.0).max(content_left + 36.0);

    // 标题行
    let mut title_left = content_left;
    if countdown.pinned {
        list.icon_centered(
            Rect::new(
                content_left,
                painted.top + 13.0,
                content_left + 14.0,
                painted.top + 29.0,
            ),
            Icon::PIN,
            11.0,
            accent,
        );
        title_left += 18.0;
    }
    list.text_aligned(
        Rect::new(
            title_left,
            painted.top + 10.0,
            content_right,
            painted.top + 34.0,
        ),
        text::ellipsize(
            &countdown.title,
            TextStyle::Label,
            (content_right - title_left).max(0.0),
        ),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
    );

    // 日期与重复周期
    let date_text = date_meta(countdown, summary);
    list.text_aligned(
        Rect::new(
            content_left,
            painted.top + 38.0,
            content_right,
            painted.top + 56.0,
        ),
        text::ellipsize(
            &date_text,
            TextStyle::Caption,
            (content_right - content_left).max(0.0),
        ),
        TextStyle::Caption,
        p.muted,
        Align::Leading,
    );

    // 底部标签 / 备注 / 重复徽章
    let mut bx = content_left;
    let by = painted.bottom - 28.0;
    if countdown.repeat != CountdownRepeat::Once {
        bx += visual::badge(list, bx, by, countdown.repeat.label(), c.routine, p);
    }
    if let Some(years) = summary.anniversary_years {
        let label = msg(
            "ui.agenda.countdown.badge.anniversary",
            &[("years", years.to_string())],
        );
        if bx + text::measure(&label, TextStyle::Tiny) + 16.0 < content_right {
            bx += visual::badge(list, bx, by, &label, c.wish, p);
        }
    }
    let extra = secondary_meta(data, countdown);
    if !extra.is_empty() && bx + 28.0 < content_right {
        list.text_aligned(
            Rect::new(bx, by, content_right, by + 18.0),
            text::ellipsize(&extra, TextStyle::Tiny, (content_right - bx).max(0.0)),
            TextStyle::Tiny,
            p.muted,
            Align::Leading,
        );
    }

    // 右侧天数展示
    list.rounded_rect(counter_rect, 8.0, theme::mix(accent, p.background, 0.08));
    paint_day_counter(list, counter_rect, summary, accent, false, p);

    lay.push_clipped(target, clip, open_hit);
    if !st.is_read_only() {
        let pin_rect = Rect::new(
            counter_rect.right - 24.0,
            counter_rect.top + 2.0,
            counter_rect.right - 2.0,
            counter_rect.top + 24.0,
        );
        paint_pin_button(list, lay, clip, pin_rect, countdown, accent, p);
    }
}

fn paint_day_counter(
    list: &mut DrawList,
    rect: Rect,
    summary: &CountdownSummary,
    accent: u32,
    hero: bool,
    p: &Palette,
) {
    let eyebrow = match summary.phase {
        CountdownPhase::Today => tr("ui.agenda.countdown.status.today"),
        CountdownPhase::Upcoming => tr("ui.agenda.countdown.status.remaining"),
        CountdownPhase::Elapsed => tr("ui.agenda.countdown.status.elapsed"),
    };
    let eyebrow_top = rect.top + if hero { 14.0 } else { 10.0 };
    list.text_aligned(
        Rect::new(
            rect.left + 6.0,
            eyebrow_top,
            rect.right - 6.0,
            eyebrow_top + 16.0,
        ),
        eyebrow,
        TextStyle::Tiny,
        if summary.phase == CountdownPhase::Elapsed {
            p.muted
        } else {
            accent
        },
        Align::Center,
    );
    let num_top = eyebrow_top + if hero { 18.0 } else { 16.0 };
    let num_bottom = rect.bottom - if hero { 12.0 } else { 8.0 };
    if summary.phase == CountdownPhase::Today {
        list.text_aligned(
            Rect::new(rect.left + 4.0, num_top, rect.right - 4.0, num_bottom),
            tr("ui.agenda.countdown.today_label"),
            if hero {
                TextStyle::Large
            } else {
                TextStyle::Body16
            },
            accent,
            Align::Center,
        );
        return;
    }
    let number = summary.abs_days().to_string();
    let unit = tr("ui.agenda.countdown.unit.days");
    let style = if hero {
        TextStyle::Display
    } else {
        TextStyle::Metric
    };
    let num_w = text::measure(&number, style);
    let unit_w = text::measure(unit, TextStyle::Caption);
    let total_w = num_w + 3.0 + unit_w;
    let start_x = rect.left + ((rect.width() - total_w) / 2.0).max(4.0);
    let color = if summary.phase == CountdownPhase::Elapsed {
        p.foreground
    } else {
        accent
    };
    list.text_aligned(
        Rect::new(start_x, num_top, start_x + num_w + 2.0, num_bottom),
        number,
        style,
        color,
        Align::Leading,
    );
    list.text_aligned(
        Rect::new(
            start_x + num_w + 3.0,
            num_top + if hero { 10.0 } else { 8.0 },
            rect.right - 4.0,
            num_bottom,
        ),
        unit,
        TextStyle::Caption,
        p.muted,
        Align::Leading,
    );
}

fn paint_pin_button(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    rect: Rect,
    countdown: &Countdown,
    accent: u32,
    p: &Palette,
) {
    let hit = Hit::CountdownPin(countdown.id.clone());
    let hovered = lay.hovered.as_ref() == Some(&hit);
    let painted = control_rect(lay, rect, &hit);
    if hovered {
        list.rounded_rect(painted, 6.0, theme::mix(accent, p.surface_muted, 0.22));
    } else if countdown.pinned {
        list.rounded_rect(painted, 6.0, theme::mix(accent, p.background, 0.14));
    }
    list.icon_centered(
        painted,
        Icon::PIN,
        12.0,
        if countdown.pinned || hovered {
            accent
        } else {
            theme::mix(p.muted, p.background, 0.35)
        },
    );
    lay.push_clipped(rect, clip, hit);
}

/// 在今日日程顶部概览栏里绘制置顶 / 最近的倒数日卡片，点击直接切换到倒数日模块。
pub fn paint_day_summary_tile(
    list: &mut DrawList,
    lay: &mut Layout,
    tile: Rect,
    tile_r: f32,
    data: &AgendaData,
    today: NaiveDate,
    c: &Colors,
    p: &Palette,
) {
    let Some((countdown, summary)) = core_cd::featured(data, today) else {
        return;
    };
    let accent = accent_color(data, countdown, &summary, c);
    let hit = Hit::ViewSwitch(View::Countdowns);
    let hovered = lay.hovered.as_ref() == Some(&hit);
    let painted = control_rect(lay, tile, &hit);
    list.rounded_rect(
        painted,
        tile_r,
        theme::mix(accent, p.surface_muted, if hovered { 0.18 } else { 0.10 }),
    );
    list.rounded_border(
        painted,
        tile_r,
        theme::mix(accent, p.border, if hovered { 0.45 } else { 0.24 }),
    );
    list.icon_centered(
        Rect::new(
            painted.left + 8.0,
            painted.top + 6.0,
            painted.left + 22.0,
            painted.top + 20.0,
        ),
        Icon::TIMER,
        11.0,
        accent,
    );
    list.text(
        Rect::new(
            painted.left + 26.0,
            painted.top + 6.0,
            painted.right - 6.0,
            painted.top + 20.0,
        ),
        tr("ui.agenda.countdown.day_summary_label"),
        TextStyle::Tiny,
        accent,
    );
    let headline = match summary.phase {
        CountdownPhase::Today => msg(
            "ui.agenda.countdown.day_summary_today",
            &[("title", countdown.title.clone())],
        ),
        CountdownPhase::Upcoming => msg(
            "ui.agenda.countdown.day_summary_left",
            &[
                ("title", countdown.title.clone()),
                ("days", summary.abs_days().to_string()),
            ],
        ),
        CountdownPhase::Elapsed => msg(
            "ui.agenda.countdown.day_summary_elapsed",
            &[
                ("title", countdown.title.clone()),
                ("days", summary.abs_days().to_string()),
            ],
        ),
    };
    list.text(
        Rect::new(
            painted.left + 10.0,
            painted.top + 22.0,
            painted.right - 6.0,
            painted.top + 38.0,
        ),
        text::ellipsize(
            &headline,
            TextStyle::Small,
            (painted.width() - 16.0).max(0.0),
        ),
        TextStyle::Small,
        p.foreground,
    );
    list.rounded_rect(
        Rect::new(
            painted.left + 10.0,
            painted.top + 41.0,
            painted.right - 10.0,
            painted.top + 44.0,
        ),
        1.5,
        theme::mix(accent, p.border, 0.45),
    );
    lay.push(tile, hit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    fn sample_data() -> AgendaData {
        AgendaData {
            countdowns: vec![
                Countdown {
                    id: "cd-exam".into(),
                    title: "考研初试".into(),
                    target_date: "2026-12-20".into(),
                    repeat: CountdownRepeat::Once,
                    pinned: true,
                    note: "冲刺阶段".into(),
                    tags: vec!["考试".into()],
                    ..Default::default()
                },
                Countdown {
                    id: "cd-today".into(),
                    title: "版本发布".into(),
                    target_date: "2026-11-23".into(),
                    repeat: CountdownRepeat::Once,
                    ..Default::default()
                },
                Countdown {
                    id: "cd-past".into(),
                    title: "入职纪念".into(),
                    target_date: "2026-08-01".into(),
                    repeat: CountdownRepeat::Once,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn empty_countdown_view_renders_create_cta() {
        let mut state = State::default();
        state.view = View::Countdowns;
        let data = AgendaData::default();
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 960.0, 640.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );
        assert!(layout.rect_of(&Hit::New(Kind::Countdown)).is_some());
    }

    #[test]
    fn countdown_view_renders_hero_cards_and_pin_hits() {
        let mut state = State::default();
        state.view = View::Countdowns;
        state.now = NaiveDate::from_ymd_opt(2026, 11, 23)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        let data = sample_data();
        let mut list = DrawList::default();
        let mut layout = Layout::default();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 1000.0, 720.0),
            &state,
            &data,
            &mut layout,
            &theme::configured_palette(false),
        );

        assert!(layout.rect_of(&Hit::Open("cd-exam".into())).is_some());
        assert!(layout.rect_of(&Hit::Open("cd-today".into())).is_some());
        assert!(layout.rect_of(&Hit::Open("cd-past".into())).is_some());
        assert!(layout
            .rect_of(&Hit::CountdownPin("cd-exam".into()))
            .is_some());

        let pin = layout
            .rect_of(&Hit::CountdownPin("cd-exam".into()))
            .unwrap();
        assert_eq!(
            layout.hit((pin.left + pin.right) / 2.0, (pin.top + pin.bottom) / 2.0),
            Some(Hit::CountdownPin("cd-exam".into())),
            "pin button must take hit priority over card open"
        );

        let texts: Vec<&str> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t.contains("考研初试")));
        assert!(texts.contains(&"27"));
        assert!(texts.contains(&"就是今天"));
    }
}
