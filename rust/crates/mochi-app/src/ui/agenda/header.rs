//! 响应式日程顶栏工具条与快速添加输入框。
use super::*;

pub(super) fn paint_header(
    list: &mut DrawList,
    area: Rect,
    st: &mut State,
    lay: &mut Layout,
    focus: Option<Focused>,
    p: &Palette,
) -> f32 {
    if st.is_read_only() {
        return paint_read_only_header(list, area, st, lay, focus, p);
    }
    let top = area.top;
    let pad = 16.0;
    // 第一行：动作从右往左排，标题占剩下的宽度。窄时按钮只留图标。
    let compact = area.width() < 820.0;
    let y = top + 12.0;
    let mut right = area.right - pad;
    let mode_rect = Rect::new(right - 28.0, y, right, y + 28.0);
    button(
        list,
        lay,
        mode_rect,
        "",
        Some(if st.write_mode {
            Icon::PENCIL
        } else {
            Icon::BOOK_OPEN
        }),
        Btn::Toggle(st.write_mode),
        Hit::ToggleWriteMode,
        p,
    );
    right -= 36.0;
    let mut place = |label: &str, icon: Option<Icon>| {
        let w = button_width(label, icon);
        let r = Rect::new(right - w, y, right, y + 28.0);
        right -= w + 8.0;
        r
    };
    let short = |label: &'static str| if compact { "" } else { label };
    match st.view {
        View::WeekPlan => {
            let label = short(tr("ui.agenda.experience.summary_week"));
            let icon = Some(Icon::FILE_TEXT);
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Ghost, Hit::Summarize, p);
            let label = short(tr("ui.agenda.header.add_plan"));
            let icon = Some(Icon::PLUS);
            let r = place(label, icon);
            button(
                list,
                lay,
                r,
                label,
                icon,
                Btn::Ghost,
                Hit::WeekNew(st.date),
                p,
            );
        }
        View::Day => {
            let (label, icon) = (short(tr("ui.agenda.header.auto_schedule")), Some(Icon::ZAP));
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Ghost, Hit::AutoPlace, p);
            let label = short(tr(if st.week {
                "ui.agenda.experience.summary_week"
            } else {
                "ui.agenda.experience.summary_day"
            }));
            let icon = Some(Icon::FILE_TEXT);
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Ghost, Hit::Summarize, p);
            let (label, icon) = (short(tr("ui.agenda.header.ai_plan")), Some(Icon::SPARKLES));
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Primary, Hit::AiPlan, p);
            let options = [
                (tr("ui.agenda.header.day"), !st.week, Hit::SetWeek(false)),
                (tr("ui.agenda.header.week"), st.week, Hit::SetWeek(true)),
            ];
            right = segmented(list, lay, right, y, &options, p) - 8.0;
        }
        View::Month => {
            let label = short(tr("ui.agenda.experience.summary_month"));
            let icon = Some(Icon::FILE_TEXT);
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Ghost, Hit::Summarize, p);
        }
        View::Todos => {
            let tiny = area.width() < 420.0;
            let label = if tiny {
                ""
            } else {
                match (compact, st.show_done) {
                    (true, _) => tr("ui.agenda.header.all_completed"),
                    (false, true) => tr("ui.agenda.header.hide_completed"),
                    (false, false) => tr("ui.agenda.header.show_completed"),
                }
            };
            let icon = tiny.then_some(Icon::CHECK_CIRCLE2);
            let r = place(label, icon);
            button(
                list,
                lay,
                r,
                label,
                icon,
                Btn::Toggle(st.show_done),
                Hit::ToggleShowDone,
                p,
            );
            let options = [
                (
                    tr("ui.agenda.header.timeline"),
                    !st.todo_month,
                    Hit::SetTodoMonth(false),
                ),
                (
                    tr("ui.agenda.header.month_calendar"),
                    st.todo_month,
                    Hit::SetTodoMonth(true),
                ),
            ];
            if tiny {
                for (icon, active, hit) in [
                    (Icon::CALENDAR_DAYS, st.todo_month, Hit::SetTodoMonth(true)),
                    (Icon::LIST_TODO, !st.todo_month, Hit::SetTodoMonth(false)),
                ] {
                    let r = place("", Some(icon));
                    button(list, lay, r, "", Some(icon), Btn::Toggle(active), hit, p);
                }
            } else {
                right = segmented(list, lay, right, y, &options, p) - 8.0;
            }
        }
        View::Confirm
            if st
                .data
                .as_ref()
                .is_some_and(|d| !query::confirm_queue(d, st.now).is_empty()) =>
        {
            let (label, icon) = (short(tr("ui.agenda.header.confirm_all")), Some(Icon::CHECK));
            let r = place(label, icon);
            button(list, lay, r, label, icon, Btn::Ghost, Hit::ConfirmAll, p);
        }
        View::Confirm => {}
        View::Countdowns => {
            let label = short(tr("ui.agenda.header.new_countdown"));
            let r = place(label, Some(Icon::PLUS));
            button(
                list,
                lay,
                r,
                label,
                Some(Icon::PLUS),
                Btn::Primary,
                Hit::New(Kind::Countdown),
                p,
            );
            let (all_count, upcoming_count, elapsed_count) = st
                .data
                .as_ref()
                .map(|data| countdown::counts(data, st.today()))
                .unwrap_or_default();
            let all_label = if compact {
                tr("ui.agenda.countdown.filter.all_short").to_owned()
            } else {
                msg(
                    "ui.agenda.countdown.filter.all",
                    &[("count", all_count.to_string())],
                )
            };
            let upcoming_label = if compact {
                tr("ui.agenda.countdown.filter.upcoming_short").to_owned()
            } else {
                msg(
                    "ui.agenda.countdown.filter.upcoming",
                    &[("count", upcoming_count.to_string())],
                )
            };
            let elapsed_label = if compact {
                tr("ui.agenda.countdown.filter.elapsed_short").to_owned()
            } else {
                msg(
                    "ui.agenda.countdown.filter.elapsed",
                    &[("count", elapsed_count.to_string())],
                )
            };
            let options = [
                (
                    all_label.as_str(),
                    st.countdown_filter == countdown::Filter::All,
                    Hit::SetCountdownFilter(countdown::Filter::All),
                ),
                (
                    upcoming_label.as_str(),
                    st.countdown_filter == countdown::Filter::Upcoming,
                    Hit::SetCountdownFilter(countdown::Filter::Upcoming),
                ),
                (
                    elapsed_label.as_str(),
                    st.countdown_filter == countdown::Filter::Elapsed,
                    Hit::SetCountdownFilter(countdown::Filter::Elapsed),
                ),
            ];
            right = segmented(list, lay, right, y, &options, p) - 8.0;
        }
        View::Goals | View::Wishes => {
            let (open_count, completed_count) = st
                .data
                .as_ref()
                .map(|data| completion_counts(data, st.view))
                .unwrap_or_default();
            let (label, kind) = if st.view == View::Goals {
                (short(tr("ui.agenda.header.new_goal")), Kind::Goal)
            } else {
                (short(tr("ui.agenda.header.new_wish")), Kind::Wish)
            };
            let r = place(label, Some(Icon::PLUS));
            button(
                list,
                lay,
                r,
                label,
                Some(Icon::PLUS),
                Btn::Ghost,
                Hit::New(kind),
                p,
            );

            let compact_count = |count: usize| {
                if count > 999 {
                    "999+".to_owned()
                } else {
                    count.to_string()
                }
            };
            let open_label = msg(
                "ui.agenda.header.open_count",
                &[("count", compact_count(open_count))],
            );
            let completed_label = msg(
                "ui.agenda.header.completed_count",
                &[("count", compact_count(completed_count))],
            );
            let options = [
                (
                    open_label.as_str(),
                    !st.completed_only,
                    Hit::SetCompletion(false),
                ),
                (
                    completed_label.as_str(),
                    st.completed_only,
                    Hit::SetCompletion(true),
                ),
            ];
            right = segmented(list, lay, right, y, &options, p) - 8.0;
        }
        View::Routines => {
            let label = short(tr("ui.agenda.header.new_routine"));
            let r = place(label, Some(Icon::PLUS));
            button(
                list,
                lay,
                r,
                label,
                Some(Icon::PLUS),
                Btn::Ghost,
                Hit::New(Kind::Routine),
                p,
            );
        }
        View::Projects => {
            let label = tr("ui.agenda.header.new_project");
            let r = place(label, Some(Icon::PLUS));
            button(
                list,
                lay,
                r,
                label,
                Some(Icon::PLUS),
                Btn::Ghost,
                Hit::New(Kind::Project),
                p,
            );
        }
        _ => {}
    }

    let navigable = matches!(st.view, View::Day | View::Month | View::WeekPlan)
        || (st.view == View::Todos && st.todo_month);
    let action_right = right;
    let mut navigation_extra = 0.0;
    if navigable {
        let today_label = if st.view == View::WeekPlan {
            tr("ui.agenda.header.this_week")
        } else {
            tr("ui.agenda.header.today")
        };
        let navigation_width = 100.0 + button_width(today_label, None);
        if right - area.left - pad < navigation_width {
            right = area.right - pad;
            navigation_extra = 36.0;
        }
        let y = y + navigation_extra;
        let r = Rect::new(right - 28.0, y, right, y + 28.0);
        button(
            list,
            lay,
            r,
            "",
            Some(Icon::CHEVRON_RIGHT),
            Btn::Ghost,
            Hit::Next,
            p,
        );
        right -= 32.0;
        let today_label = if st.view == View::WeekPlan {
            tr("ui.agenda.header.this_week")
        } else {
            tr("ui.agenda.header.today")
        };
        let w = button_width(today_label, None);
        let r = Rect::new(right - w, y, right, y + 28.0);
        button(list, lay, r, today_label, None, Btn::Ghost, Hit::Today, p);
        right -= w + 4.0;
        let r = Rect::new(right - 28.0, y, right, y + 28.0);
        button(
            list,
            lay,
            r,
            "",
            Some(Icon::CHEVRON_LEFT),
            Btn::Ghost,
            Hit::Prev,
            p,
        );
        right -= 36.0;
    }
    let title_right = if navigation_extra > 0.0 {
        action_right
    } else {
        right
    };
    let title_w = title_right - (area.left + pad);
    if title_w > 40.0 {
        let title_height = TextStyle::Large.line_height().max(28.0);
        let diary_btn =
            matches!(st.view, View::Day | View::WeekPlan | View::Month) && title_w > 168.0;
        let diary_label = tr("ui.agenda.action.daily_note");
        let diary_w = if diary_btn {
            button_width(diary_label, Some(Icon::BOOK_OPEN))
        } else {
            0.0
        };
        let avail_title_w = if diary_btn {
            (title_w - diary_w - 10.0).max(40.0)
        } else {
            title_w
        };
        let shown_title = text::ellipsize(&st.title(), TextStyle::Large, avail_title_w);
        let measured_w = text::measure(&shown_title, TextStyle::Large).min(avail_title_w);
        let title_hit_rect = Rect::new(
            area.left + pad,
            top + 12.0,
            area.left + pad + measured_w + 4.0,
            top + 12.0 + title_height,
        );
        list.text(
            Rect::new(
                area.left + pad,
                top + 12.0,
                area.left + pad + avail_title_w,
                top + 12.0 + title_height,
            ),
            shown_title,
            TextStyle::Large,
            p.foreground,
        );
        if st.view == View::Day && !st.week {
            lay.push_clipped(title_hit_rect, area, Hit::OpenDailyNote(st.date));
        }
        if diary_btn {
            let btn_x = (title_hit_rect.right + 8.0).min(title_right - diary_w);
            let btn_y = top + 12.0 + (title_height - 28.0) * 0.5;
            button(
                list,
                lay,
                Rect::new(btn_x, btn_y, btn_x + diary_w, btn_y + 28.0),
                diary_label,
                Some(Icon::BOOK_OPEN),
                Btn::Ghost,
                Hit::OpenDailyNote(st.date),
                p,
            );
        }
    }
    // 第二行：一句话添加 + 搜索。
    let y = top + row1_height() + navigation_extra + 4.0;
    let query_w = 220.0_f32.min(area.width() * 0.3);
    let query = Rect::new(area.right - pad - query_w, y, area.right - pad, y + 32.0);
    let quick = Rect::new(area.left + pad, y, query.left - 10.0, y + 32.0);
    lay.quick = quick;
    lay.query = query;
    st.quick.style = TextStyle::Small;
    st.query.style = TextStyle::Small;
    match st.view {
        View::Goals => st
            .quick
            .set_localized_placeholder("ui.agenda.placeholder.quick.goals"),
        View::Wishes => st
            .quick
            .set_localized_placeholder("ui.agenda.placeholder.quick.wishes"),
        View::WeekPlan => st.quick.set_localized_placeholder_message(
            "ui.agenda.placeholder.quick.week_plan",
            &[("date", st.date.format("%m.%d").to_string())],
        ),
        View::Countdowns => st
            .quick
            .set_localized_placeholder("ui.agenda.placeholder.quick.countdowns"),
        _ => st
            .quick
            .set_localized_placeholder("ui.agenda.placeholder.quick.default"),
    }
    st.query
        .set_localized_placeholder("ui.agenda.placeholder.search_all");
    let quick_focus = focus == Some(Focused::Quick);
    paint_input_surface(
        list,
        quick,
        quick_focus,
        lay.hovered == Some(Hit::QuickInput),
        p,
    );
    list.icon_centered(
        Rect::new(quick.left + 6.0, quick.top, quick.left + 30.0, quick.bottom),
        Icon::PLUS,
        14.0,
        p.muted,
    );
    let field_r = Rect::new(
        quick.left + 32.0,
        quick.top,
        quick.right - 64.0,
        quick.bottom,
    );
    st.quick
        .paint(list, field_r, quick_focus, p, FieldLook::bare());
    lay.push(quick, Hit::QuickInput);
    if !st.quick.is_empty() {
        let r = Rect::new(
            quick.right - 58.0,
            quick.top + 4.0,
            quick.right - 4.0,
            quick.bottom - 4.0,
        );
        button(
            list,
            lay,
            r,
            tr("ui.agenda.header.add"),
            None,
            Btn::Primary,
            Hit::QuickSubmit,
            p,
        );
    }
    let query_focus = focus == Some(Focused::Query);
    paint_input_surface(list, query, query_focus, lay.hovered == Some(Hit::Query), p);
    list.icon_centered(
        Rect::new(query.left + 6.0, query.top, query.left + 28.0, query.bottom),
        Icon::SEARCH,
        13.0,
        p.muted,
    );
    let qf = Rect::new(
        query.left + 30.0,
        query.top,
        query.right - 28.0,
        query.bottom,
    );
    st.query.paint(list, qf, query_focus, p, FieldLook::bare());
    if st.query.is_empty() && !query_focus {
        list.text_aligned(
            Rect::new(
                query.right - 24.0,
                query.top,
                query.right - 8.0,
                query.bottom,
            ),
            "/",
            TextStyle::Small,
            p.muted,
            Align::Trailing,
        );
    }
    lay.push(query, Hit::Query);
    if !st.query.is_empty() {
        let r = Rect::new(
            query.right - 26.0,
            query.top + 4.0,
            query.right - 4.0,
            query.bottom - 4.0,
        );
        button(
            list,
            lay,
            r,
            "",
            Some(Icon::X),
            Btn::Toggle(false),
            Hit::ClearQuery,
            p,
        );
    }
    let mut bottom = top + row1_height() + navigation_extra + ROW2;
    if !st.quick.is_empty() {
        let parse = st.parse_quick_input(st.today());
        let summary = core::parse::summarize(&parse);
        list.text(
            Rect::new(
                area.left + pad + 32.0,
                bottom - 6.0,
                area.right - pad,
                bottom + 16.0,
            ),
            text::ellipsize(
                &msg("ui.agenda.header.creating_preview", &[("summary", summary)]),
                TextStyle::Caption,
                area.width() - 80.0,
            ),
            TextStyle::Caption,
            p.accent,
        );
        bottom += 22.0;
    }
    list.hline(area.left, area.right, bottom - 0.5, p.border);
    bottom
}

/// Read-only files keep date navigation, filters and search available. The
/// quick-add buffer is deliberately left untouched until a compatible reload.
fn paint_read_only_header(
    list: &mut DrawList,
    area: Rect,
    st: &mut State,
    lay: &mut Layout,
    focus: Option<Focused>,
    p: &Palette,
) -> f32 {
    let pad = 12.0_f32.min(area.width().max(0.0) / 8.0);
    let left = area.left + pad;
    let right = area.right - pad;
    list.push_clip(area);
    let mut y = area.top + 10.0;
    list.text(
        Rect::new(left, y, right, y + TextStyle::Large.line_height()),
        text::ellipsize(&st.title(), TextStyle::Large, (right - left).max(0.0)),
        TextStyle::Large,
        p.foreground,
    );
    y += TextStyle::Large.line_height().max(28.0) + 8.0;
    let navigable = matches!(st.view, View::Day | View::Month | View::WeekPlan)
        || (st.view == View::Todos && st.todo_month);
    if navigable {
        let prev = Rect::new(left, y, (left + 28.0).min(right), y + 28.0);
        button(
            list,
            lay,
            prev,
            "",
            Some(Icon::CHEVRON_LEFT),
            Btn::Ghost,
            Hit::Prev,
            p,
        );
        let today = tr(if st.view == View::WeekPlan {
            "ui.agenda.header.this_week"
        } else {
            "ui.agenda.header.today"
        });
        let width = button_width(today, None).min((right - left - 64.0).max(0.0));
        let center = Rect::new(left + 32.0, y, left + 32.0 + width, y + 28.0);
        button(list, lay, center, today, None, Btn::Ghost, Hit::Today, p);
        let next = Rect::new(
            center.right + 4.0,
            y,
            (center.right + 32.0).min(right),
            y + 28.0,
        );
        button(
            list,
            lay,
            next,
            "",
            Some(Icon::CHEVRON_RIGHT),
            Btn::Ghost,
            Hit::Next,
            p,
        );
        y += 34.0;
    }
    let options: Vec<(&str, bool, Hit)> = match st.view {
        View::Day => vec![
            (tr("ui.agenda.header.day"), !st.week, Hit::SetWeek(false)),
            (tr("ui.agenda.header.week"), st.week, Hit::SetWeek(true)),
        ],
        View::Todos => vec![
            (
                tr("ui.agenda.header.timeline"),
                !st.todo_month,
                Hit::SetTodoMonth(false),
            ),
            (
                tr("ui.agenda.header.month_calendar"),
                st.todo_month,
                Hit::SetTodoMonth(true),
            ),
        ],
        View::Countdowns => vec![
            (
                tr("ui.agenda.countdown.filter.all_short"),
                st.countdown_filter == countdown::Filter::All,
                Hit::SetCountdownFilter(countdown::Filter::All),
            ),
            (
                tr("ui.agenda.countdown.filter.upcoming_short"),
                st.countdown_filter == countdown::Filter::Upcoming,
                Hit::SetCountdownFilter(countdown::Filter::Upcoming),
            ),
            (
                tr("ui.agenda.countdown.filter.elapsed_short"),
                st.countdown_filter == countdown::Filter::Elapsed,
                Hit::SetCountdownFilter(countdown::Filter::Elapsed),
            ),
        ],
        _ => Vec::new(),
    };
    if !options.is_empty() {
        let total = options
            .iter()
            .map(|(label, _, _)| text::measure(label, TextStyle::Small) + 20.0)
            .sum::<f32>()
            + 4.0;
        segmented(list, lay, (left + total).min(right), y, &options, p);
        y += 34.0;
    }
    if matches!(st.view, View::Todos | View::Goals | View::Wishes) {
        let (label, active, hit) = if st.view == View::Todos {
            (
                tr("ui.agenda.header.show_completed"),
                st.show_done,
                Hit::ToggleShowDone,
            )
        } else {
            (
                tr("ui.agenda.header.all_completed"),
                st.completed_only,
                Hit::SetCompletion(!st.completed_only),
            )
        };
        let rect = Rect::new(
            left,
            y,
            (left + button_width(label, None)).min(right),
            y + 28.0,
        );
        button(list, lay, rect, label, None, Btn::Toggle(active), hit, p);
        y += 34.0;
    }
    let query = Rect::new(left, y, right, y + 32.0);
    lay.query = query;
    st.query.style = TextStyle::Small;
    st.query
        .set_localized_placeholder("ui.agenda.placeholder.search_all");
    let focused = focus == Some(Focused::Query);
    paint_input_surface(list, query, focused, lay.hovered == Some(Hit::Query), p);
    list.icon_centered(
        Rect::new(query.left + 6.0, query.top, query.left + 28.0, query.bottom),
        Icon::SEARCH,
        13.0,
        p.muted,
    );
    st.query.paint(
        list,
        Rect::new(
            query.left + 30.0,
            query.top,
            (query.right - 28.0).max(query.left + 30.0),
            query.bottom,
        ),
        focused,
        p,
        FieldLook::bare(),
    );
    lay.push_clipped(query, area, Hit::Query);
    if !st.query.is_empty() {
        let rect = Rect::new(
            query.right - 26.0,
            query.top + 4.0,
            query.right - 4.0,
            query.bottom - 4.0,
        );
        button(
            list,
            lay,
            rect,
            "",
            Some(Icon::X),
            Btn::Toggle(false),
            Hit::ClearQuery,
            p,
        );
    }
    let bottom = y + 42.0;
    list.hline(area.left, area.right, bottom - 0.5, p.border);
    list.pop_clip();
    for (rect, _) in &mut lay.entries {
        *rect = rect.intersect(&area);
    }
    bottom.min(area.bottom)
}
