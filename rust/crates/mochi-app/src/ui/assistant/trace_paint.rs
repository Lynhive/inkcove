//! 绘制 AI 执行计划、步骤摘要和工具调用记录。
use super::*;

pub(super) fn paint_wrapped_text(
    list: &mut DrawList,
    source: &str,
    rect: Rect,
    style: TextStyle,
    color: u32,
    max_lines: Option<usize>,
) {
    let lines = wrapped_plain_lines(source, rect.width(), style);
    let line_height = style.line_height();
    for (index, line) in lines.into_iter().enumerate() {
        if max_lines.is_some_and(|limit| index >= limit) {
            break;
        }
        let y = rect.top + index as f32 * line_height;
        if y >= rect.bottom {
            break;
        }
        list.text(
            Rect::new(rect.left, y, rect.right, y + line_height),
            line,
            style,
            color,
        );
    }
}

fn tool_label(name: &str) -> String {
    match name {
        "canvas_get" => return tr("ui.assistant.trace.tool.canvas_get").into(),
        "canvas_draw" => return tr("ui.assistant.trace.tool.canvas_draw").into(),
        "canvas_add_cards" => return tr("ui.assistant.trace.tool.canvas_add_cards").into(),
        "canvas_move_card" => return tr("ui.assistant.trace.tool.canvas_move_card").into(),
        _ => {}
    }
    name.strip_prefix("mcp__")
        .map(|value| {
            msg(
                "ui.assistant.trace.tool.mcp",
                &[("name", value.replace("__", " / "))],
            )
        })
        .unwrap_or_else(|| name.to_owned())
}

fn trace_summary_parts(trace: &[serde_json::Value]) -> (usize, usize, usize, Option<u64>) {
    let thinking = trace
        .iter()
        .filter(|value| trace_kind(value) == Some("thinking"))
        .count();
    let tools = trace
        .iter()
        .filter(|value| trace_kind(value) == Some("tool"))
        .count();
    let failed = trace
        .iter()
        .filter(|value| {
            trace_kind(value) == Some("tool")
                && value.get("ok").and_then(|v| v.as_bool()) == Some(false)
        })
        .count();
    let duration = trace
        .iter()
        .filter(|value| trace_kind(value) != Some("plan"))
        .filter_map(trace_duration)
        .sum::<u64>();
    (thinking, tools, failed, (duration > 0).then_some(duration))
}

fn trace_summary_text(trace: &[serde_json::Value]) -> String {
    let (thinking, tools, failed, duration) = trace_summary_parts(trace);
    let mut parts = Vec::new();
    if thinking > 0 {
        parts.push(msg(
            "ui.assistant.trace.summary.thinking",
            &[("count", thinking.to_string())],
        ));
    }
    if tools > 0 {
        parts.push(if failed > 0 {
            msg(
                "ui.assistant.trace.summary.tools_failed",
                &[("count", tools.to_string()), ("failed", failed.to_string())],
            )
        } else {
            msg(
                "ui.assistant.trace.summary.tools",
                &[("count", tools.to_string())],
            )
        });
    }
    if let Some(duration) = format_duration(duration) {
        parts.push(duration);
    }
    parts.join(" · ")
}

fn paint_plan(list: &mut DrawList, rect: Rect, value: &serde_json::Value, p: &Palette) {
    let radius = super::card_radius();
    list.rounded_rect(rect, radius, theme::mix(p.accent, p.surface, 0.04));
    list.rounded_border(rect, radius, p.border);
    list.icon_centered(
        Rect::new(
            rect.left + 10.0,
            rect.top + 8.0,
            rect.left + 26.0,
            rect.top + 24.0,
        ),
        Icon("ListChecks"),
        13.0,
        p.accent,
    );
    list.text(
        Rect::new(
            rect.left + 31.0,
            rect.top + 6.0,
            rect.right - 45.0,
            rect.top + 26.0,
        ),
        tr("ui.assistant.trace.plan"),
        TextStyle::Small,
        p.accent,
    );
    let steps = plan_steps(value);
    let done = steps
        .iter()
        .filter(|step| step.get("status").and_then(|v| v.as_str()) == Some("done"))
        .count();
    list.text_aligned(
        Rect::new(
            rect.right - 44.0,
            rect.top + 6.0,
            rect.right - 10.0,
            rect.top + 26.0,
        ),
        format!("{done}/{}", steps.len()),
        TextStyle::Tiny,
        p.muted,
        Align::Trailing,
    );
    let mut y = rect.top + 31.0;
    for step in steps {
        let status = step
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("pending");
        let icon = match status {
            "done" => Icon::CHECK,
            "in_progress" => Icon("Loader2"),
            "skipped" => Icon::MINUS,
            _ => Icon("CircleDashed"),
        };
        let color = match status {
            "done" => theme::mix(0x2E8B57, p.muted, 0.92),
            "in_progress" => p.accent,
            _ => p.muted,
        };
        list.icon_centered(
            Rect::new(rect.left + 11.0, y, rect.left + 25.0, y + 18.0),
            icon,
            12.0,
            color,
        );
        let title = step.get("title").and_then(|v| v.as_str()).unwrap_or("");
        let title_color = if status == "done" {
            p.muted
        } else {
            p.foreground
        };
        let title_h = wrapped_height(
            title,
            (rect.width() - 43.0).max(1.0),
            TextStyle::Small,
            None,
        )
        .max(18.0);
        paint_wrapped_text(
            list,
            title,
            Rect::new(rect.left + 31.0, y, rect.right - 12.0, y + title_h),
            TextStyle::Small,
            title_color,
            None,
        );
        y += title_h + 5.0;
    }
    if let Some(note) = value
        .get("note")
        .and_then(|v| v.as_str())
        .filter(|note| !note.is_empty())
    {
        paint_wrapped_text(
            list,
            note,
            Rect::new(rect.left + 12.0, y, rect.right - 12.0, rect.bottom - 6.0),
            TextStyle::Tiny,
            p.muted,
            None,
        );
    }
}

fn paint_trace_step(
    list: &mut DrawList,
    rect: Rect,
    value: &serde_json::Value,
    expanded: bool,
    p: &Palette,
) {
    match trace_kind(value) {
        Some("thinking") => {
            list.icon_centered(
                Rect::new(rect.left, rect.top + 1.0, rect.left + 20.0, rect.top + 21.0),
                Icon("Brain"),
                13.0,
                p.muted,
            );
            let title = format_duration(trace_duration(value)).map_or_else(
                || tr("ui.assistant.trace.thinking").to_owned(),
                |duration| {
                    msg(
                        "ui.assistant.trace.thinking_duration",
                        &[("duration", duration)],
                    )
                },
            );
            list.text(
                Rect::new(rect.left + 28.0, rect.top, rect.right, rect.top + 20.0),
                title,
                TextStyle::Small,
                p.foreground,
            );
            let source = json_string(value, "text").unwrap_or_default();
            let shown = if expanded {
                source
            } else {
                mochi_core::text_util::truncate_with_ellipsis(
                    &source,
                    TRACE_MAX_COLLAPSED_CHARS,
                    "…",
                )
            };
            paint_wrapped_text(
                list,
                &shown,
                Rect::new(rect.left + 28.0, rect.top + 21.0, rect.right, rect.bottom),
                TextStyle::Small,
                p.muted,
                None,
            );
        }
        Some("tool") => {
            let ok = value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            list.icon_centered(
                Rect::new(rect.left, rect.top + 1.0, rect.left + 20.0, rect.top + 21.0),
                if ok { Icon::CHECK } else { Icon::X },
                13.0,
                if ok { p.accent } else { p.danger },
            );
            list.icon_centered(
                Rect::new(
                    rect.left + 24.0,
                    rect.top + 3.0,
                    rect.left + 38.0,
                    rect.top + 19.0,
                ),
                Icon("Wrench"),
                11.0,
                p.muted,
            );
            let name = tool_label(
                json_string(value, "name")
                    .as_deref()
                    .unwrap_or(tr("ui.assistant.trace.tool.unknown")),
            );
            let duration = format_duration(trace_duration(value));
            let suffix = duration.map_or_else(String::new, |duration| format!(" · {duration}"));
            let title = format!("{name}{suffix}");
            list.text(
                Rect::new(
                    rect.left + 44.0,
                    rect.top,
                    rect.right - 10.0,
                    rect.top + 20.0,
                ),
                context::single_line_preview(
                    &title,
                    TextStyle::Small,
                    (rect.width() - 54.0).max(1.0),
                ),
                TextStyle::Small,
                p.foreground,
            );
            if let Some(summary) = json_string(value, "summary") {
                list.text(
                    Rect::new(
                        rect.left + 44.0,
                        rect.top + 20.0,
                        rect.right - 10.0,
                        rect.top + 39.0,
                    ),
                    context::single_line_preview(
                        &summary,
                        TextStyle::Tiny,
                        (rect.width() - 54.0).max(1.0),
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
            if expanded {
                if let Some(preview) = json_string(value, "resultPreview")
                    .or_else(|| json_string(value, "result_preview"))
                {
                    paint_wrapped_text(
                        list,
                        &preview,
                        Rect::new(
                            rect.left + 28.0,
                            rect.top + 42.0,
                            rect.right - 8.0,
                            rect.bottom,
                        ),
                        TextStyle::Tiny,
                        if ok { p.muted } else { p.danger },
                        None,
                    );
                }
            }
        }
        _ => {}
    }
}

fn paint_process_header(list: &mut DrawList, message: &LaidMessage, rect: Rect, p: &Palette) {
    let radius = super::card_radius();
    list.rounded_rect(rect, radius, theme::mix(p.accent, p.surface, 0.03));
    list.rounded_border(rect, radius, p.border);
    let toggle = Rect::new(rect.left, rect.top, rect.right, rect.top + TRACE_HEADER_H);
    list.icon_centered(
        Rect::new(
            toggle.left + 9.0,
            toggle.top + 7.0,
            toggle.left + 22.0,
            toggle.top + 22.0,
        ),
        if message.trace_expanded {
            Icon::CHEVRON_DOWN
        } else {
            Icon::CHEVRON_RIGHT
        },
        12.0,
        p.muted,
    );
    list.icon_centered(
        Rect::new(
            toggle.left + 27.0,
            toggle.top + 7.0,
            toggle.left + 42.0,
            toggle.top + 22.0,
        ),
        Icon("Brain"),
        13.0,
        p.muted,
    );
    let title = tr("ui.assistant.trace.thinking_process");
    let summary = trace_summary_text(&message.trace);
    let (title_rect, summary_rect) = trace_header_text_rects(toggle, title, &summary);
    list.text(
        title_rect,
        context::single_line_preview(title, TextStyle::Small, title_rect.width()),
        TextStyle::Small,
        p.muted,
    );
    if let Some(summary_rect) = summary_rect {
        list.text_aligned(
            summary_rect,
            context::single_line_preview(&summary, TextStyle::Tiny, summary_rect.width()),
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );
    }
}

pub(super) fn paint_trace_card(
    list: &mut DrawList,
    message: &LaidMessage,
    rect: Rect,
    s: &State,
    p: &Palette,
    index: usize,
) {
    paint_process_header(list, message, rect, p);
    if !message.trace_expanded {
        return;
    }
    let Some(process) = &message.process_layout else {
        return;
    };
    let viewport = Rect::new(
        rect.left,
        rect.top + TRACE_HEADER_H,
        rect.right,
        rect.bottom,
    );
    list.hline(rect.left, rect.right, viewport.top, p.border);
    list.push_clip(viewport);
    let row_width = trace_row_width((rect.width() - thinking_scroll::SCROLLBAR_W).max(0.0));
    let mut y = viewport.top + TRACE_PAD_Y - process.offset;
    for (step_index, value) in message.trace.iter().enumerate() {
        let h = match trace_kind(value) {
            Some("plan") => plan_height(value, row_width),
            Some("thinking") => thinking_height(
                value,
                row_width,
                s.expanded_trace_steps.contains(&(index, step_index)),
            ),
            Some("tool") => tool_height(
                value,
                row_width,
                s.expanded_trace_steps.contains(&(index, step_index)),
            ),
            _ => 0.0,
        };
        if h <= 0.0 {
            continue;
        }
        let row = trace_row_rect(rect.left, rect.right, y, h);
        match trace_kind(value) {
            Some("plan") => paint_plan(list, row, value, p),
            Some("thinking") | Some("tool") => paint_trace_step(
                list,
                row,
                value,
                s.expanded_trace_steps.contains(&(index, step_index)),
                p,
            ),
            _ => {}
        }
        y += h + TRACE_ROW_GAP;
    }
    list.pop_clip();
    paint_process_scrollbar(list, process, viewport, s, p);
}

fn paint_process_scrollbar(
    list: &mut DrawList,
    process: &ProcessLayout,
    viewport: Rect,
    s: &State,
    p: &Palette,
) {
    if !process.bounded {
        return;
    }
    let thumb = process.thumb(process.offset);
    let shift = viewport.top - process.viewport.top;
    list.rounded_rect(
        Rect::new(
            thumb.left,
            thumb.top + shift,
            thumb.right,
            thumb.bottom + shift,
        ),
        3.0,
        theme::mix(
            p.muted,
            p.surface,
            if s.thinking_scroll.hovered(process) {
                0.70
            } else {
                0.35
            },
        ),
    );
}

pub(super) fn paint_activity(
    list: &mut DrawList,
    message: &LaidMessage,
    rect: Rect,
    s: &State,
    p: &Palette,
) {
    paint_process_header(list, message, rect, p);
    let Some(process) = &message.process_layout else {
        return;
    };
    let viewport = Rect::new(
        rect.left,
        rect.top + TRACE_HEADER_H,
        rect.right,
        rect.bottom,
    );
    list.hline(rect.left, rect.right, viewport.top, p.border);
    list.push_clip(viewport);
    let top = viewport.top - process.offset;
    paint_activity_content(
        list,
        message,
        Rect::new(
            rect.left,
            top,
            rect.right - thinking_scroll::SCROLLBAR_W,
            top + process.content_height,
        ),
        s,
        p,
    );
    list.pop_clip();
    paint_process_scrollbar(list, process, viewport, s, p);
}

fn paint_activity_content(
    list: &mut DrawList,
    message: &LaidMessage,
    rect: Rect,
    s: &State,
    p: &Palette,
) {
    let mut y = rect.top;
    if let Some(plan) = &message.live_plan {
        let h = plan_height(plan, rect.width());
        paint_plan(list, Rect::new(rect.left, y, rect.right, y + h), plan, p);
        y += h + 8.0;
    }
    let timeline = Rect::new(rect.left, y, rect.right, rect.bottom);
    let has_timeline = message
        .trace
        .iter()
        .any(|value| matches!(trace_kind(value), Some("thinking" | "tool")))
        || message.streaming_reasoning.is_some()
        || message.active_tool.is_some()
        || message.streaming_status.is_some();
    if !has_timeline {
        return;
    }
    let radius = super::card_radius();
    list.rounded_rect(timeline, radius, theme::mix(p.accent, p.surface, 0.04));
    list.rounded_border(timeline, radius, p.border);
    let inner = Rect::new(
        timeline.left + TRACE_PAD_X,
        timeline.top + TRACE_PAD_Y,
        timeline.right - TRACE_PAD_X,
        timeline.bottom - TRACE_PAD_Y,
    );
    let mut row_y = inner.top;
    for value in &message.trace {
        if trace_kind(value) == Some("plan") {
            continue;
        }
        // 固定标题负责折叠整轮过程，展开后保留全部思考和工具结果。
        let expanded = true;
        let h = match trace_kind(value) {
            Some("thinking") => thinking_height(value, inner.width(), expanded),
            Some("tool") => tool_height(value, inner.width(), expanded),
            _ => 0.0,
        };
        if h <= 0.0 {
            continue;
        }
        let row = Rect::new(inner.left, row_y, inner.right, row_y + h);
        paint_trace_step(list, row, value, expanded, p);
        row_y += h + TRACE_ROW_GAP;
    }
    if let Some(reasoning) = message
        .streaming_reasoning
        .as_deref()
        .filter(|text| !text.is_empty())
    {
        let shown = streaming_reasoning_text(reasoning, true);
        let h = 22.0
            + wrapped_height(
                &shown,
                (inner.width() - 28.0).max(1.0),
                TextStyle::Small,
                None,
            );
        let row = Rect::new(inner.left, row_y, inner.right, row_y + h);
        list.icon_centered(
            Rect::new(row.left, row.top + 1.0, row.left + 20.0, row.top + 21.0),
            Icon("Brain"),
            13.0,
            p.accent,
        );
        list.text(
            Rect::new(row.left + 28.0, row.top, row.right - 20.0, row.top + 20.0),
            if s.streaming
                .as_ref()
                .is_some_and(|streaming| streaming.reasoning_active)
            {
                tr("ui.assistant.trace.thinking_now")
            } else {
                tr("ui.assistant.trace.thinking_process")
            },
            TextStyle::Small,
            p.accent,
        );
        paint_wrapped_text(
            list,
            &shown,
            Rect::new(row.left + 28.0, row.top + 21.0, row.right, row.bottom),
            TextStyle::Small,
            p.muted,
            None,
        );
        row_y += h + TRACE_ROW_GAP;
    }
    if let Some((name, summary)) = &message.active_tool {
        let row = Rect::new(inner.left, row_y, inner.right, row_y + 24.0);
        let spinner = Rect::new(row.left, row.top + 1.0, row.left + 20.0, row.top + 21.0);
        list.spinner(
            spinner,
            s.streaming
                .as_ref()
                .map_or(0, |streaming| streaming.animation_phase),
            p.accent,
        );
        list.icon_centered(
            Rect::new(
                row.left + 24.0,
                row.top + 3.0,
                row.left + 38.0,
                row.top + 19.0,
            ),
            Icon("Wrench"),
            11.0,
            p.muted,
        );
        list.text(
            Rect::new(row.left + 44.0, row.top, row.right - 10.0, row.bottom),
            context::single_line_preview(
                &format!(
                    "{}{}",
                    tool_label(name),
                    summary
                        .as_ref()
                        .map_or(String::new(), |summary| format!(" · {summary}"))
                ),
                TextStyle::Small,
                (row.width() - 54.0).max(1.0),
            ),
            TextStyle::Small,
            p.foreground,
        );
        row_y += 24.0 + TRACE_ROW_GAP;
    }
    if row_y <= inner.top + 1.0 {
        if let Some(status) = message
            .streaming_status
            .as_deref()
            .filter(|status| !status.is_empty())
        {
            list.spinner(
                Rect::new(inner.left, row_y, inner.left + 20.0, row_y + 20.0),
                s.streaming
                    .as_ref()
                    .map_or(0, |streaming| streaming.animation_phase),
                p.accent,
            );
            list.text(
                Rect::new(inner.left + 28.0, row_y, inner.right, row_y + 20.0),
                status,
                TextStyle::Small,
                p.muted,
            );
        }
    }
}
