use super::*;
use mochi_core::ai::session::{AiConversation, AiStoredMessage};

fn state() -> super::super::State {
    let mut state = super::super::State::default();
    state.active = Some(AiConversation {
        id: "thinking".into(),
        ..Default::default()
    });
    let mut streaming = Streaming::default();
    streaming.append_reasoning(&"一行可回看的思考内容\n".repeat(80));
    state.streaming = Some(streaming);
    state
}

fn area() -> Rect {
    Rect::from_size(0.0, 0.0, 420.0, 800.0)
}
fn process(layout: &Layout) -> &ProcessLayout {
    layout
        .messages
        .last()
        .unwrap()
        .process_layout
        .as_ref()
        .unwrap()
}
fn point(layout: &Layout, scroll: f32) -> (f32, f32) {
    let rect = process(layout)
        .screen_rect(layout, scroll)
        .intersect(&layout.messages_rect);
    (rect.left + 12.0, rect.top + 10.0)
}

#[test]
fn narrow_trace_header_and_rows_keep_text_inside_their_layout_regions() {
    let cases = [
        (
            390.0,
            "思考过程",
            "2 · 调用工具 2 次 · 1 次失败 · 用时 6.8s，以及后续执行说明",
        ),
        (
            250.0,
            "思考过程",
            "2 · 调用工具 2 次 · 1 次失败 · 用时 6.8s，以及后续执行说明",
        ),
        (
            210.0,
            "Thinking Process",
            "2 thinking · 2 tool calls · 1 failed · 6.8s with a longer status",
        ),
        (
            160.0,
            "Thinking Process",
            "2 thinking · 2 tool calls · 1 failed · 6.8s with a longer status",
        ),
    ];
    for (width, title, summary) in cases {
        let card = Rect::from_size(0.0, 0.0, width, TRACE_HEADER_H);
        let (title_rect, summary_rect) = trace_header_text_rects(card, title, summary);
        let title_preview =
            context::single_line_preview(title, TextStyle::Small, title_rect.width());
        assert!(text::measure(&title_preview, TextStyle::Small) <= title_rect.width() + 1.0);
        if let Some(summary_rect) = summary_rect {
            assert!(title_rect.right <= summary_rect.left);
            let summary_preview =
                context::single_line_preview(summary, TextStyle::Tiny, summary_rect.width());
            assert!(text::measure(&summary_preview, TextStyle::Tiny) <= summary_rect.width() + 1.0);
        }

        let content_width = (width - SCROLLBAR_W).max(0.0);
        let row = trace_row_rect(8.0, 8.0 + width, 40.0, 30.0);
        assert!((row.width() - trace_row_width(content_width)).abs() < 0.01);
        assert!(row.right <= 8.0 + width - SCROLLBAR_W - TRACE_PAD_X + 0.01);
    }
}

#[test]
fn growth_is_bounded_and_tail_follows_until_the_reader_scrolls_up() {
    let mut state = state();
    let first = layout(&state, area());
    assert!(process(&first).bounded);
    assert_eq!(process(&first).offset, process(&first).max_scroll());
    assert!(first.messages[0].activity_height <= MAX_HEIGHT);
    assert_eq!(
        state.streaming.as_ref().unwrap().reasoning.lines().count(),
        80
    );
    let body_top = first.messages[0].body_top;
    state.thinking_scroll.sync(&first);
    state
        .streaming
        .as_mut()
        .unwrap()
        .append_reasoning(&"新的思考\n".repeat(20));
    let grown = layout(&state, area());
    assert_eq!(grown.messages[0].body_top, body_top);
    assert_eq!(grown.content_height, first.content_height);
    assert_eq!(process(&grown).offset, process(&grown).max_scroll());
    let (x, y) = point(&grown, 0.0);
    assert!(state.thinking_scroll.wheel(&grown, 0.0, x, y, -80.0));
    let reading = layout(&state, area());
    let offset = process(&reading).offset;
    state
        .streaming
        .as_mut()
        .unwrap()
        .append_reasoning("再追加一行\n");
    let appended = layout(&state, area());
    assert_eq!(process(&appended).offset, offset);
    assert!(state.thinking_scroll.wheel(&appended, 0.0, x, y, f32::MAX));
    let bottom = layout(&state, area());
    state
        .streaming
        .as_mut()
        .unwrap()
        .append_reasoning("继续自动尾随\n");
    let following = layout(&state, area());
    assert_eq!(process(&following).offset, process(&following).max_scroll());
    assert!(process(&following).offset > process(&bottom).offset);
    for pixels in [f32::MAX, -f32::MAX, -120.0] {
        assert!(state.thinking_scroll.wheel(&following, 0.0, x, y, pixels));
    }
    assert_eq!(state.scroll, 0.0);
}

#[test]
fn collapse_retains_reading_and_completed_trace_stays_bounded_without_capping_the_answer() {
    let mut state = state();
    let bounded = layout(&state, area());
    let (x, y) = point(&bounded, 0.0);
    assert!(state.thinking_scroll.wheel(&bounded, 0.0, x, y, -80.0));
    let reading_offset = process(&layout(&state, area())).offset;
    state.streaming_reasoning_expanded = false;
    let collapsed = layout(&state, area());
    state.thinking_scroll.sync(&collapsed);
    assert!(collapsed.messages[0].process_layout.is_none());
    assert_eq!(collapsed.messages[0].activity_height, TRACE_HEADER_H);
    assert!(!state.thinking_scroll.wheel(&collapsed, 0.0, x, y, 80.0));
    state.streaming_reasoning_expanded = true;
    state
        .streaming
        .as_mut()
        .unwrap()
        .append_content(&"最终回答完整保留。\n\n".repeat(80));
    let content = layout(&state, area());
    assert!(process(&content).bounded);
    assert_eq!(process(&content).offset, reading_offset);
    assert_eq!(content.messages[0].body_top, bounded.messages[0].body_top);
    assert!(content.messages[0].body.height > MAX_HEIGHT);
    let streaming = state.streaming.take().unwrap();
    let mut answer = AiStoredMessage::new("assistant", &streaming.content);
    answer.set("trace", serde_json::json!([
        {"kind":"plan", "steps": (0..40).map(|i| serde_json::json!({"title":format!("计划 {i}"),"status":"done"})).collect::<Vec<_>>()},
        {"kind":"thinking", "text":streaming.reasoning},
        {"kind":"tool", "name":"file_read", "ok":true,"resultPreview":"完整工具结果\n".repeat(100)}
    ]));
    state.active.as_mut().unwrap().messages.push(answer);
    state.expanded_traces.insert(0);
    state.expanded_trace_steps.extend([(0, 1), (0, 2)]);
    let completed = layout(&state, area());
    assert!(process(&completed).bounded);
    assert_eq!(process(&completed).offset, 0.0);
    assert!(completed.messages[0].trace_height <= MAX_HEIGHT);
    assert!(completed.messages[0].body.height > MAX_HEIGHT);
    assert!(process(&completed).content_height > 1000.0);
    let (x, y) = point(&completed, 0.0);
    assert!(state.thinking_scroll.wheel(&completed, 0.0, x, y, 90.0));
    state.expanded_traces.remove(&0);
    let collapsed = layout(&state, area());
    state.thinking_scroll.sync(&collapsed);
    state.expanded_traces.insert(0);
    assert_eq!(process(&layout(&state, area())).offset, 90.0);
}

#[test]
fn accumulated_tools_and_plan_share_one_cap_even_without_live_reasoning() {
    for kind in ["plan", "tool", "thinking", "mixed"] {
        let mut state = state();
        let streaming = state.streaming.as_mut().unwrap();
        streaming.clear_reasoning();
        for i in 0..40 {
            match kind {
                "plan" => streaming.plan.push(format!("□ 计划步骤 {i}")),
                "tool" => {
                    streaming
                        .tools
                        .push((format!("tool_{i}"), Some(true), Some("结果".into())))
                }
                _ => streaming.trace.push(AgentTraceStep::Thinking {
                    text: "思考内容\n".repeat(5),
                    duration_ms: None,
                }),
            }
        }
        if kind == "mixed" {
            streaming.trace.push(AgentTraceStep::Plan {
                steps: (0..30)
                    .map(
                        |i| serde_json::json!({"title":format!("当前计划 {i}"),"status":"pending"}),
                    )
                    .collect(),
                note: None,
            });
            streaming.trace.push(AgentTraceStep::Tool {
                name: "completed_tool".into(),
                ok: true,
                summary: Some("完成".into()),
                duration_ms: 100,
                result_preview: Some("工具输出\n".repeat(50)),
            });
            streaming.tools.push(("active_tool".into(), None, None));
            streaming.append_reasoning(&"正在思考\n".repeat(50));
        }
        let lay = layout(&state, area());
        assert!(process(&lay).bounded, "{kind}");
        assert!(lay.messages[0].activity_height <= MAX_HEIGHT, "{kind}");
        assert!(
            lay.rect_of(Hit::StreamingReasoningToggle).is_some(),
            "{kind}"
        );
    }
    // 小窗口仍保留同一个视口上限，而不会扩大过程卡。
    let state = state();
    let compact = layout(&state, Rect::from_size(0.0, 0.0, 340.0, 480.0));
    assert!(compact.messages[0].activity_height <= MAX_HEIGHT);
}

#[test]
fn history_scrolls_independently_and_clips_step_hits_away_from_the_answer() {
    let mut state = state();
    state.streaming = None;
    for id in ["first", "second"] {
        let mut answer = AiStoredMessage::new("assistant", "最终回答中的 $x^2$。");
        answer.set("id", serde_json::json!(id));
        answer.set("trace", serde_json::json!((0..20).map(|i| serde_json::json!({"kind":"tool","name":format!("tool_{i}"),"ok":true,"summary":"摘要"})).collect::<Vec<_>>()));
        state.active.as_mut().unwrap().messages.push(answer);
    }
    state.expanded_traces.extend([0, 1]);
    let first = layout(&state, area());
    let region = first.messages[0].process_layout.as_ref().unwrap();
    let rect = region.screen_rect(&first, 0.0);
    assert!(state
        .thinking_scroll
        .wheel(&first, 0.0, rect.left + 20.0, rect.top + 20.0, 80.0));
    let scrolled = layout(&state, area());
    assert_eq!(
        scrolled.messages[0].process_layout.as_ref().unwrap().offset,
        80.0
    );
    assert_eq!(
        scrolled.messages[1].process_layout.as_ref().unwrap().offset,
        0.0
    );
    for (rect, hit) in &scrolled.entries {
        if let Hit::TraceStep(index, _) = hit {
            let viewport = scrolled.messages[*index]
                .process_layout
                .as_ref()
                .unwrap()
                .screen_rect(&scrolled, 0.0);
            assert_eq!(*rect, rect.intersect(&viewport));
        }
    }
    let body = scrolled.body_origin(0, 0.0).unwrap();
    assert!(scrolled
        .text_point_at(0.0, body.0 + 2.0, body.1 + 2.0)
        .is_some());
    assert!(!matches!(
        scrolled.hit(body.0 + 2.0, body.1 + 2.0),
        Some(Hit::TraceStep(_, _))
    ));
    assert!(scrolled
        .text_point_at(0.0, rect.left + 20.0, rect.top + 20.0)
        .is_none());
    let (copy, target, _) = scrolled.messages[0].body.copy_targets().next().unwrap();
    let copy_point = (
        body.0 + (target.left + target.right) * 0.5,
        body.1 + (target.top + target.bottom) * 0.5,
    );
    assert_eq!(
        scrolled.content_at(0.0, copy_point.0, copy_point.1, false),
        Some((0, copy))
    );
    assert_eq!(scrolled.content_copy(&state, 0, copy).unwrap().text, "x^2");
    assert!(scrolled
        .content_at(0.0, rect.left + 20.0, rect.top + 20.0, false)
        .is_none());
}

#[test]
fn scrollbar_clipping_and_run_keys_are_independent() {
    let mut state = state();
    let lay = layout(&state, area());
    state.thinking_scroll.sync(&lay);
    let region = process(&lay);
    let rect = region.screen_rect(&lay, 0.0);
    let thumb = region.thumb(region.offset);
    let x = thumb.left + 1.0;
    let y = thumb.top + lay.messages_rect.top + 1.0;
    assert!(state.thinking_scroll.click(&lay, 0.0, x, y));
    assert!(state.thinking_scroll.dragging());
    assert!(state.thinking_scroll.drag_to(&lay, 0.0, -1000.0));
    assert_eq!(process(&layout(&state, area())).offset, 0.0);
    state.thinking_scroll.end_drag();
    assert!(!state.thinking_scroll.drag_to(&lay, 0.0, 1000.0));
    assert!(!state.thinking_scroll.wheel(
        &lay,
        0.0,
        rect.left + 2.0,
        lay.messages_rect.bottom + 1.0,
        80.0
    ));
    let mut popover = lay.clone();
    popover.popover = Some(rect);
    assert!(!state
        .thinking_scroll
        .wheel(&popover, 0.0, rect.left + 2.0, rect.top + 2.0, 80.0));
    // 同一 run 的后续模型/工具步骤保留阅读；新的 run 独立尾随。
    state.streaming.as_mut().unwrap().clear_reasoning();
    state
        .streaming
        .as_mut()
        .unwrap()
        .append_reasoning(&"下一段思考\n".repeat(60));
    assert_eq!(process(&layout(&state, area())).offset, 0.0);
    state.streaming.as_mut().unwrap().started_at_ms += 1;
    let next = layout(&state, area());
    assert_eq!(process(&next).offset, process(&next).max_scroll());
    state.active.as_mut().unwrap().id = "another-session".into();
    let changed = layout(&state, area());
    assert_eq!(process(&changed).offset, process(&changed).max_scroll());
    let mut list = DrawList::new();
    paint(
        &mut list,
        area(),
        &state,
        &changed,
        false,
        theme::tokens().palette(false),
    );
    assert!(list.finish().is_ok(), "nested clips must balance");
}
