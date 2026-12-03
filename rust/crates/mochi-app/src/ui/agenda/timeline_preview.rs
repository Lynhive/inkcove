//! 时间轴紧凑分列算法与虚线琥珀色待确认预览（AI 日程提案 & 自动排入）。

use std::collections::HashSet;

use chrono::NaiveDate;
use mochi_core::agenda::proposal::{Proposal, ProposalOp};
use serde_json::{json, Value};

use super::day::Geo;
use super::visual::{self, Colors};
use super::*;

/// 区分「真实时间重叠」与「最小可读高度延伸」的日程分列布局。
///
/// 1. 仅按真实时间段 `[start, end)` 调用 `query::assign_lanes` 分列，保证 `next.start >= prev.end`
///    的连续短事项留在同一列，绝不无故挤成阶梯三列。
/// 2. 同一水平区间内：若下一事项紧随其后，优先微缩上一卡片内边距/高度；若间隔仍小于单行可读高度，
///    则纵向紧凑顺延 `2px`，既不互相遮挡勾选框/确认按钮，也不溢出分列。
#[allow(clippy::too_many_arguments)]
pub fn layout_day_slots(
    todays: &[&query::Slot],
    date: NaiveDate,
    left: f32,
    right: f32,
    compact: bool,
    geo: &Geo,
    slot_header_h: f32,
    compact_slot_h: f32,
) -> (Vec<Rect>, f32) {
    if todays.is_empty() {
        return (Vec::new(), 0.0);
    }
    let day_start = date.and_time(chrono::NaiveTime::MIN);
    let day_end = at::add_days(date, 1).and_time(chrono::NaiveTime::MIN);

    let real_mins: Vec<(i64, i64)> = todays
        .iter()
        .map(|slot| {
            let s = at::minutes_between(day_start, slot.start.max(day_start)).clamp(0, 24 * 60);
            let e = at::minutes_between(day_start, slot.end.min(day_end)).clamp(s + 1, 24 * 60);
            (s, e)
        })
        .collect();

    let real_spans: Vec<(NaiveDateTime, NaiveDateTime)> = real_mins
        .iter()
        .map(|(s, e)| (at::at_minute(date, *s), at::at_minute(date, *e)))
        .collect();

    let lanes = query::assign_lanes(&real_spans);
    let horiz: Vec<(f32, f32)> = lanes
        .iter()
        .map(|(lane, count)| {
            let w = (right - left - 6.0) / (*count).max(1) as f32;
            let l = left + 2.0 + *lane as f32 * w;
            let r = left + 2.0 + (*lane + 1) as f32 * w - 2.0;
            (l, r.max(l + 4.0))
        })
        .collect();

    let natural_tops: Vec<f32> = real_mins.iter().map(|(s, _)| geo.y_of(*s) + 1.0).collect();
    let natural_bottoms: Vec<f32> = real_mins.iter().map(|(_, e)| geo.y_of(*e) - 1.0).collect();

    let ideal_full_h = if compact {
        compact_slot_h.max(20.0)
    } else {
        slot_header_h.max(28.0)
    };

    let mut rects: Vec<Rect> = Vec::with_capacity(todays.len());
    let mut max_bottom = geo.y_of(24 * 60);

    for i in 0..todays.len() {
        let (xl, xr) = horiz[i];
        let slot = todays[i];
        let min_readable_h = if compact {
            (compact_slot_h - 2.0).max(20.0)
        } else if slot.schedule_type.tracks_completion() && slot.needs_confirm {
            33.0
        } else {
            (compact_slot_h - 2.0).max(22.0)
        };

        let mut top = natural_tops[i];
        for (prev_idx, prev_rect) in rects.iter().enumerate() {
            let (pl, pr) = horiz[prev_idx];
            if xl < pr - 0.5 && pl < xr - 0.5 {
                top = top.max(prev_rect.bottom + 2.0);
            }
        }

        let desired_bottom = natural_bottoms[i].max(top + ideal_full_h);
        let next_top = ((i + 1)..todays.len())
            .filter(|&j| {
                let (nl, nr) = horiz[j];
                xl < nr - 0.5 && nl < xr - 0.5
            })
            .map(|j| natural_tops[j])
            .fold(None::<f32>, |acc, y| Some(acc.map_or(y, |a| a.min(y))));

        let bottom = match next_top {
            Some(ny) if ny - 2.0 < desired_bottom => desired_bottom
                .min((ny - 2.0).max(top + min_readable_h))
                .max(natural_bottoms[i])
                .max(top + min_readable_h),
            _ => desired_bottom,
        };

        max_bottom = max_bottom.max(bottom + 1.0);
        rects.push(Rect::new(xl, top, xr, bottom));
    }

    let min_content_h = (max_bottom - geo.top).max(0.0) + 16.0;
    (rects, min_content_h)
}

/// 用虚线绘制圆角卡片描边（琥珀色待确认块专用）。
pub fn dashed_rounded_border(list: &mut DrawList, r: Rect, color: u32) {
    if r.width() < 4.0 || r.height() < 4.0 {
        return;
    }
    let dash = 5.0_f32;
    let gap = 3.5_f32;
    let stroke = 1.5_f32;

    let mut x = r.left + 3.0;
    let right_limit = (r.right - 3.0).max(x);
    while x < right_limit {
        let x2 = (x + dash).min(right_limit);
        list.rect(Rect::new(x, r.top, x2, r.top + stroke), color);
        list.rect(Rect::new(x, r.bottom - stroke, x2, r.bottom), color);
        x += dash + gap;
    }

    let mut y = r.top + 3.0;
    let bottom_limit = (r.bottom - 3.0).max(y);
    while y < bottom_limit {
        let y2 = (y + dash).min(bottom_limit);
        list.rect(Rect::new(r.left, y, r.left + stroke, y2), color);
        list.rect(Rect::new(r.right - stroke, y, r.right, y2), color);
        y += dash + gap;
    }
}

#[derive(Debug, Clone)]
pub struct AiReviewItem {
    pub op_index: usize,
    pub checked: bool,
    pub op: ProposalOp,
    pub title: String,
    pub date: Option<NaiveDate>,
    pub start_min: Option<i64>,
    pub end_min: Option<i64>,
    pub all_day: bool,
}

impl AiReviewItem {
    pub fn is_timed_on(&self, date: NaiveDate) -> bool {
        !self.all_day
            && self.date == Some(date)
            && self.start_min.is_some()
            && self.end_min.is_some()
    }

    pub fn can_drag(&self) -> bool {
        self.op.collection == "entry"
            && !self.op.is_delete()
            && !self.all_day
            && self.start_min.is_some()
            && self.end_min.is_some()
    }

    pub fn badge_label(&self) -> &'static str {
        match self.op.op.as_str() {
            "create" => tr("ui.agenda.ai_review.badge_create"),
            "delete" => tr("ui.agenda.ai_review.badge_delete"),
            _ => tr("ui.agenda.ai_review.badge_update"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiReviewState {
    pub raw: Value,
    pub proposal_id: String,
    pub summary: String,
    pub items: Vec<AiReviewItem>,
}

impl AiReviewState {
    pub fn from_proposal(raw: Value, proposal: &Proposal, data: Option<&AgendaData>) -> Self {
        let proposed_task_title = |task_id: &str| -> Option<String> {
            proposal.operations.iter().find_map(|op| {
                if op.collection == "task" && op.id == task_id {
                    op.after
                        .as_ref()
                        .or(op.before.as_ref())
                        .and_then(|v| v.get("title"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                } else {
                    None
                }
            })
        };

        let items = proposal
            .operations
            .iter()
            .enumerate()
            .map(|(op_index, op)| {
                let mut title = op.summary.clone();
                let mut date = None;
                let mut start_min = None;
                let mut end_min = None;
                let mut all_day = false;

                let payload = op.after.as_ref().or(op.before.as_ref());
                if op.collection == "entry" {
                    if let Some(entry) =
                        payload.and_then(|v| serde_json::from_value::<core::Entry>(v.clone()).ok())
                    {
                        if !entry.title.trim().is_empty() {
                            title = entry.title.clone();
                        } else if let Some(tid) = entry.task_id.as_deref() {
                            if let Some(found) = proposed_task_title(tid)
                                .or_else(|| data.and_then(|d| d.title_of(tid)))
                            {
                                title = found;
                            }
                        }
                        all_day = entry.all_day;
                        if entry.all_day {
                            date = at::parse_date(&entry.start)
                                .or_else(|| at::parse_stamp(&entry.start).map(|dt| dt.date()));
                        } else if let (Some(s), Some(e)) =
                            (at::parse_stamp(&entry.start), at::parse_stamp(&entry.end))
                        {
                            date = Some(s.date());
                            let sm = at::minute_of_day(s) as i64;
                            let em = if e.date() > s.date() {
                                24 * 60
                            } else {
                                (at::minute_of_day(e) as i64).max(sm + 15)
                            };
                            start_min = Some(sm);
                            end_min = Some(em.min(24 * 60));
                        }
                    }
                } else if let Some(obj) = payload.and_then(Value::as_object) {
                    for field in ["planned_for", "due", "start", "start_date", "target_date"] {
                        if let Some(raw_date) = obj.get(field).and_then(Value::as_str) {
                            if let Some(d) = at::parse_date(raw_date)
                                .or_else(|| at::parse_stamp(raw_date).map(|dt| dt.date()))
                            {
                                date = Some(d);
                                break;
                            }
                        }
                    }
                }

                AiReviewItem {
                    op_index,
                    checked: true,
                    op: op.clone(),
                    title,
                    date,
                    start_min,
                    end_min,
                    all_day,
                }
            })
            .collect();

        Self {
            raw,
            proposal_id: proposal.id.clone(),
            summary: proposal.summary.clone(),
            items,
        }
    }

    /// 计算打开预览时应跳转的日期、是否切到周视图、以及聚焦的起始分钟。
    pub fn focus_target(&self, fallback: NaiveDate) -> (NaiveDate, bool, Option<i64>) {
        let mut dates: Vec<NaiveDate> = self.items.iter().filter_map(|i| i.date).collect();
        dates.sort();
        dates.dedup();
        let first_date = dates.first().copied().unwrap_or(fallback);
        let multi_day = dates.len() > 1;
        let earliest_min = self
            .items
            .iter()
            .filter(|i| i.date == Some(first_date) || multi_day)
            .filter_map(|i| i.start_min)
            .min();
        (first_date, multi_day, earliest_min)
    }

    pub fn toggle(&mut self, op_index: usize) {
        if let Some(item) = self.items.iter_mut().find(|i| i.op_index == op_index) {
            item.checked = !item.checked;
        }
    }

    pub fn checked_count(&self) -> usize {
        self.items.iter().filter(|i| i.checked).count()
    }

    pub fn update_span(&mut self, op_index: usize, date: NaiveDate, start: i64, end: i64) {
        if let Some(item) = self.items.iter_mut().find(|i| i.op_index == op_index) {
            if item.can_drag() {
                let s = start.clamp(0, 24 * 60 - SNAP);
                let e = end.clamp(s + SNAP, 24 * 60);
                item.date = Some(date);
                item.start_min = Some(s);
                item.end_min = Some(e);
            }
        }
    }

    /// 提取已勾选且应用了时间微调的操作列表。
    pub fn selected_operations(&self, data: Option<&AgendaData>) -> Vec<ProposalOp> {
        let selected_task_ids: HashSet<&str> = self
            .items
            .iter()
            .filter(|i| i.checked && i.op.collection == "task" && !i.op.is_delete())
            .map(|i| i.op.id.as_str())
            .collect();

        self.items
            .iter()
            .filter(|i| i.checked)
            .map(|item| {
                let mut op = item.op.clone();
                if item.can_drag() {
                    if let (Some(date), Some(sm), Some(em), Some(Value::Object(after))) =
                        (item.date, item.start_min, item.end_min, op.after.as_mut())
                    {
                        let start_dt = at::at_minute(date, sm);
                        let end_dt = at::at_minute(date, em);
                        after.insert("start".into(), json!(at::stamp(start_dt)));
                        after.insert("end".into(), json!(at::stamp(end_dt)));
                        after.insert("all_day".into(), json!(false));
                    }
                }
                if op.collection == "entry" && !op.is_delete() {
                    if let Some(Value::Object(after)) = op.after.as_mut() {
                        if let Some(tid) = after.get("task_id").and_then(Value::as_str) {
                            let exists = selected_task_ids.contains(tid)
                                || data.is_some_and(|d| d.task(tid).is_some());
                            if !exists {
                                after.remove("task_id");
                                if after
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .is_none_or(|t| t.trim().is_empty())
                                {
                                    after.insert("title".into(), json!(item.title));
                                }
                            }
                        }
                    }
                }
                op
            })
            .collect()
    }
}

/// 渲染顶部 AI 提案审阅横幅及不在当前时间轴上的待确认项开关。
pub fn paint_ai_review_banner(
    list: &mut DrawList,
    lay: &mut Layout,
    main: Rect,
    y: f32,
    review: &AiReviewState,
    visible_days: &[NaiveDate],
    c: &Colors,
    p: &Palette,
) -> f32 {
    let extra_items: Vec<&AiReviewItem> = review
        .items
        .iter()
        .filter(|item| !visible_days.iter().any(|d| item.is_timed_on(*d)))
        .collect();
    let extra_rows = extra_items.len().min(6);
    let banner_h = 40.0
        + if extra_rows > 0 {
            extra_rows as f32 * 24.0 + 8.0
        } else {
            0.0
        };
    let r = Rect::new(
        main.left + 16.0,
        y + 4.0,
        main.right - 16.0,
        y + 4.0 + banner_h,
    );
    let bg = theme::mix(c.warning, p.surface_muted, 0.08);
    list.rounded_rect(r, 8.0, bg);
    dashed_rounded_border(list, r_inset(r, 0.5), c.warning);

    let header = Rect::new(r.left, r.top, r.right, r.top + 40.0);
    list.icon_centered(
        Rect::new(
            header.left + 8.0,
            header.top,
            header.left + 28.0,
            header.bottom,
        ),
        Icon::SPARKLES,
        14.0,
        c.warning,
    );

    let checked = review.checked_count();
    let total = review.items.len();
    let mut x = header.right - 8.0;

    let dismiss_label = tr("ui.agenda.ai_review.dismiss");
    let dw = button_width(dismiss_label, None);
    button(
        list,
        lay,
        Rect::new(x - dw, header.top + 6.0, x, header.bottom - 6.0),
        dismiss_label,
        None,
        Btn::Ghost,
        Hit::AiReviewDismiss,
        p,
    );
    x -= dw + 6.0;

    let reject_label = tr("ui.agenda.ai_review.reject");
    let rw = button_width(reject_label, None);
    button(
        list,
        lay,
        Rect::new(x - rw, header.top + 6.0, x, header.bottom - 6.0),
        reject_label,
        None,
        Btn::Ghost,
        Hit::AiReviewReject,
        p,
    );
    x -= rw + 6.0;

    let apply_label = msg(
        "ui.agenda.ai_review.apply",
        &[("count", checked.to_string())],
    );
    let aw = button_width(&apply_label, Some(Icon::CHECK));
    button(
        list,
        lay,
        Rect::new(x - aw, header.top + 6.0, x, header.bottom - 6.0),
        &apply_label,
        Some(Icon::CHECK),
        Btn::Primary,
        Hit::AiReviewAccept,
        p,
    );
    x -= aw + 10.0;

    let title_text = msg(
        "ui.agenda.ai_review.banner",
        &[
            ("checked", checked.to_string()),
            ("total", total.to_string()),
        ],
    );
    let max_tw = (x - (header.left + 32.0)).max(40.0);
    list.text_aligned(
        Rect::new(header.left + 32.0, header.top, x, header.bottom),
        text::ellipsize(&title_text, TextStyle::Small, max_tw),
        TextStyle::Small,
        p.foreground,
        Align::Leading,
    );

    let mut row_y = header.bottom + 2.0;
    for item in extra_items.into_iter().take(extra_rows) {
        let row = Rect::new(r.left + 12.0, row_y, r.right - 12.0, row_y + 22.0);
        let box_r = Rect::new(
            row.left + 4.0,
            row.top + 4.0,
            row.left + 18.0,
            row.top + 18.0,
        );
        visual::check_circle(list, box_r, item.checked, c.warning, p);
        let badge = format!("[{}] ", item.badge_label());
        let line = format!("{badge}{}", item.title);
        list.text_aligned(
            Rect::new(row.left + 24.0, row.top, row.right - 4.0, row.bottom),
            text::ellipsize(&line, TextStyle::Tiny, (row.width() - 30.0).max(40.0)),
            TextStyle::Tiny,
            if item.checked { p.foreground } else { p.muted },
            Align::Leading,
        );
        lay.push(row, Hit::AiReviewToggle(item.op_index));
        row_y += 24.0;
    }

    r.bottom + 4.0
}

#[inline]
fn r_inset(r: Rect, d: f32) -> Rect {
    Rect::new(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

/// 在日/周时间轴上渲染虚线琥珀色 AI 待确认块（支持单项打勾、拖动改点、拉底边改时长）。
pub fn paint_ai_review_blocks(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    geo: &Geo,
    st: &State,
    review: &AiReviewState,
    c: &Colors,
    p: &Palette,
) {
    let dragging_idx = st
        .drag
        .as_ref()
        .filter(|d| d.moved)
        .and_then(|d| match d.kind {
            DragKind::AiReviewMove { index } | DragKind::AiReviewResize { index } => Some(index),
            _ => None,
        });

    for (date, col_l, col_r) in &geo.days {
        let day_items: Vec<&AiReviewItem> = review
            .items
            .iter()
            .filter(|i| i.is_timed_on(*date))
            .collect();
        if day_items.is_empty() {
            continue;
        }
        let spans: Vec<(NaiveDateTime, NaiveDateTime)> = day_items
            .iter()
            .map(|i| {
                let s = i.start_min.unwrap_or(0);
                let e = i.end_min.unwrap_or(s + 30).max(s + 15);
                (at::at_minute(*date, s), at::at_minute(*date, e))
            })
            .collect();
        let lanes = query::assign_lanes(&spans);

        for (item, (lane, count)) in day_items.into_iter().zip(lanes) {
            if dragging_idx == Some(item.op_index) {
                continue;
            }
            let s_min = item.start_min.unwrap_or(0);
            let e_min = item.end_min.unwrap_or(s_min + 30).max(s_min + 15);
            let w = (col_r - col_l - 6.0) / count.max(1) as f32;
            let xl = col_l + 3.0 + lane as f32 * w;
            let xr = (col_l + 3.0 + (lane + 1) as f32 * w - 2.0).max(xl + 24.0);
            let top = geo.y_of(s_min) + 1.0;
            let bottom = (geo.y_of(e_min) - 1.0).max(top + 24.0);
            let rect = Rect::new(xl, top, xr, bottom);

            let stroke_color = if item.op.is_delete() {
                c.danger
            } else if item.checked {
                c.warning
            } else {
                p.muted
            };
            let fill = theme::mix(
                stroke_color,
                p.surface_elevated,
                if item.checked { 0.14 } else { 0.05 },
            );
            list.rounded_rect_alpha(rect, 6.0, fill, 0.96);
            dashed_rounded_border(list, rect, stroke_color);

            if item.can_drag() {
                lay.push_clipped(rect, clip, Hit::AiReviewSlot(item.op_index));
                let resize_r =
                    Rect::new(rect.left, rect.bottom - 5.0, rect.right, rect.bottom + 1.0);
                lay.push_clipped(resize_r, clip, Hit::AiReviewResize(item.op_index));
            } else {
                lay.push_clipped(rect, clip, Hit::AiReviewToggle(item.op_index));
            }

            let content_clip = rect.intersect(&clip);
            list.push_clip(content_clip);

            let check_r = Rect::new(
                rect.left + 6.0,
                rect.top + 5.0,
                rect.left + 20.0,
                rect.top + 19.0,
            );
            visual::check_circle(list, check_r, item.checked, stroke_color, p);
            let check_hit = Rect::new(
                rect.left + 2.0,
                rect.top + 2.0,
                rect.left + 24.0,
                rect.top + 23.0,
            );
            lay.push_clipped(check_hit, content_clip, Hit::AiReviewToggle(item.op_index));

            let label_left = rect.left + 24.0;
            let label_w = (rect.right - 6.0 - label_left).max(0.0);
            let head_line = format!("[{}] {}", item.badge_label(), item.title);
            list.text(
                Rect::new(
                    label_left,
                    rect.top + 4.0,
                    rect.right - 4.0,
                    rect.top + 21.0,
                ),
                text::ellipsize(&head_line, TextStyle::Small, label_w),
                TextStyle::Small,
                if item.checked { p.foreground } else { p.muted },
            );
            if rect.height() >= 38.0 {
                let time_str = format!("{}–{}", super::day::clock(s_min), super::day::clock(e_min));
                list.text(
                    Rect::new(
                        label_left,
                        rect.top + 21.0,
                        rect.right - 4.0,
                        rect.bottom - 3.0,
                    ),
                    text::ellipsize(&time_str, TextStyle::Tiny, label_w),
                    TextStyle::Tiny,
                    stroke_color,
                );
            }
            list.pop_clip();
        }
    }
}

/// 渲染自动排入（AutoPlace）的虚线琥珀色待确认块，支持单项打勾跳过。
pub fn paint_auto_place_blocks(
    list: &mut DrawList,
    lay: &mut Layout,
    clip: Rect,
    geo: &Geo,
    plan: &[Placement],
    unchecked: &HashSet<usize>,
    c: &Colors,
    p: &Palette,
) {
    for (idx, placement) in plan.iter().enumerate() {
        let Some((l, r)) = geo.column(placement.start.date()) else {
            continue;
        };
        let checked = !unchecked.contains(&idx);
        let top = geo.y_of(at::minute_of_day(placement.start) as i64) + 1.0;
        let bottom = (geo.y_of(at::minute_of_day(placement.end) as i64) - 1.0).max(top + 24.0);
        let rect = Rect::new(l + 3.0, top, r - 4.0, bottom);
        let stroke = if checked { c.warning } else { p.muted };
        let fill = theme::mix(
            stroke,
            p.surface_elevated,
            if checked { 0.14 } else { 0.05 },
        );
        list.rounded_rect_alpha(rect, 6.0, fill, 0.96);
        dashed_rounded_border(list, rect, stroke);
        lay.push_clipped(rect, clip, Hit::PlanToggle(idx));

        let content_clip = rect.intersect(&clip);
        list.push_clip(content_clip);
        let check_r = Rect::new(
            rect.left + 6.0,
            rect.top + 5.0,
            rect.left + 20.0,
            rect.top + 19.0,
        );
        visual::check_circle(list, check_r, checked, stroke, p);
        let text_left = rect.left + 24.0;
        let text_w = (rect.right - 4.0 - text_left).max(0.0);
        list.text(
            Rect::new(text_left, rect.top + 3.0, rect.right - 4.0, rect.top + 20.0),
            text::ellipsize(
                &msg(
                    "ui.agenda.day.placement_suggestion",
                    &[("title", placement.title.clone())],
                ),
                TextStyle::Small,
                text_w,
            ),
            TextStyle::Small,
            if checked { p.foreground } else { p.muted },
        );
        if rect.height() >= 38.0 {
            list.text(
                Rect::new(
                    text_left,
                    rect.top + 20.0,
                    rect.right - 4.0,
                    rect.top + 36.0,
                ),
                text::ellipsize(&placement.reason, TextStyle::Tiny, text_w),
                TextStyle::Tiny,
                p.muted,
            );
        }
        list.pop_clip();
    }
}
