use super::*;

#[test]
fn scrolled_trace_controls_cannot_intercept_header_buttons() {
    let mut answer = AiStoredMessage::new("assistant", &"正文\n".repeat(100));
    answer.set(
        "trace",
        serde_json::to_value(vec![AgentTraceStep::Thinking {
            text: "核对引用".into(),
            duration_ms: Some(12),
        }])
        .unwrap(),
    );
    let mut state = State::default();
    state.active = Some(AiConversation {
        messages: vec![answer],
        ..Default::default()
    });
    state.expanded_traces.insert(0);
    let initial = layout(&state, AREA);
    let buttons = [
        Hit::Conversations,
        Hit::NewSession,
        Hit::Clear,
        Hit::Float,
        Hit::Close,
    ];
    for target in [Hit::TraceToggle(0), Hit::TraceStep(0, 0)] {
        let row = initial.rect_of(target).unwrap();
        state.scroll = (row.top + row.bottom) * 0.5 - (AREA.top + HEADER_H * 0.5);
        let scrolled = layout(&state, AREA);
        for hit in buttons {
            let button = scrolled.rect_of(hit).unwrap();
            assert_eq!(
                scrolled.hit(
                    (button.left + button.right) * 0.5,
                    (button.top + button.bottom) * 0.5,
                ),
                Some(hit),
                "scrolled {target:?} must not cover {hit:?}"
            );
        }
        for (rect, hit) in &scrolled.entries {
            if matches!(hit, Hit::TraceToggle(_) | Hit::TraceStep(_, _)) {
                assert_eq!(*rect, rect.intersect(&scrolled.messages_rect));
            }
        }
    }
}

#[test]
fn structured_trace_keeps_collapsed_and_expanded_rows_hit_testable() {
    let thinking = AgentTraceStep::Thinking {
        text: "核对引用并整理回答依据".into(),
        duration_ms: Some(12),
    };
    let tool = AgentTraceStep::Tool {
        name: "file_read".into(),
        summary: Some("读取说明文档".into()),
        ok: true,
        duration_ms: 48,
        result_preview: Some("README.md · 18 行".into()),
    };
    let plan = AgentTraceStep::Plan {
        steps: vec![serde_json::json!({"title":"复核引用","status":"done"})],
        note: None,
    };
    let mut answer = AiStoredMessage::new("assistant", "最终回答");
    answer.set(
        "trace",
        serde_json::to_value(vec![plan, thinking, tool]).unwrap(),
    );
    answer.set("model", serde_json::json!("fixture-model"));
    answer.set("usage", serde_json::json!({"totalTokens": 42}));
    answer.set("interrupted", serde_json::json!(true));
    let mut s = State::default();
    s.active = Some(AiConversation {
        id: "trace-session".into(),
        messages: vec![answer],
        ..Default::default()
    });

    let collapsed = layout(&s, AREA);
    assert_eq!(collapsed.messages[0].trace.len(), 3);
    assert_eq!(collapsed.messages[0].trace_height, TRACE_HEADER_H);
    assert!(collapsed.rect_of(Hit::TraceToggle(0)).is_some());
    assert!(collapsed.messages[0].metadata.contains("fixture-model"));
    assert!(collapsed.messages[0].metadata.contains("42 tokens"));
    assert!(collapsed.messages[0].metadata.contains("已停止"));

    s.expanded_traces.insert(0);
    let expanded = layout(&s, AREA);
    assert!(expanded.messages[0].trace_height > collapsed.messages[0].trace_height);
    let step = expanded
        .rect_of(Hit::TraceStep(0, 1))
        .expect("thinking row hit");
    assert_eq!(
        expanded.hit(
            (step.left + step.right) / 2.0,
            (step.top + step.bottom) / 2.0
        ),
        Some(Hit::TraceStep(0, 1))
    );
    s.expanded_trace_steps.insert((0, 1));
    let detail = layout(&s, AREA);
    assert!(detail.messages[0].trace_height >= expanded.messages[0].trace_height);

    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &detail,
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    assert!(drawn.iter().any(|text| text.contains("思考")), "{drawn:?}");
    assert!(
        drawn.iter().any(|text| text.contains("file_read")),
        "{drawn:?}"
    );
    assert!(
        drawn.iter().any(|text| text.contains("已停止")),
        "{drawn:?}"
    );
    assert!(list.finish().is_ok());
}

#[test]
fn failed_empty_turn_renders_a_persisted_status() {
    let mut answer = AiStoredMessage::new("assistant", "");
    answer.set("id", serde_json::json!("failed-empty-turn"));
    answer.set("timestamp", serde_json::json!(1));
    answer.set("interrupted", serde_json::json!(true));
    answer.set("runOutcome", serde_json::json!("failed"));
    let mut state = State::default();
    state.active = Some(AiConversation {
        id: "failed-empty-session".into(),
        messages: vec![answer],
        ..Default::default()
    });

    let layout = layout(&state, AREA);

    assert_eq!(layout.messages.len(), 1);
    assert!(layout.messages[0]
        .metadata
        .contains(mochi_i18n::text("app.ai.execution.response_failed_title")));
}

#[test]
fn scrolled_trace_selection_pending_and_streaming_hits_follow_paint_origin() {
    let selection = context::selection_from_document(
        "notes.md",
        Some("Notes"),
        "first line\nsecond line",
        (0, 10),
    )
    .unwrap()
    .to_value();
    let mut user = AiStoredMessage::new("user", "请检查这段");
    user.set("selectionContexts", serde_json::json!([selection]));

    let trace = vec![
        serde_json::json!({
            "kind": "plan",
            "steps": [{"title": "先阅读上下文并给出结论", "status": "done"}]
        }),
        serde_json::json!({
            "kind": "thinking",
            "text": "这是一段足够长的思考，用来确认滚动后行命中仍与绘制位置一致。"
        }),
        serde_json::json!({
            "kind": "tool",
            "name": "file_read",
            "ok": true,
            "summary": "读取 notes.md"
        }),
    ];
    let mut traced = AiStoredMessage::new("assistant", "历史回答");
    traced.set("trace", serde_json::Value::Array(trace));

    let mut pending = AiStoredMessage::new("assistant", "需要审批");
    pending.set(
        "pendingFileOperation",
        serde_json::json!({
            "id": "operation-1",
            "operationId": "operation-1",
            "path": "notes.md",
            "summary": "写入整理后的内容",
            "status": "pending"
        }),
    );

    let mut s = State::default();
    s.active = Some(AiConversation {
        id: "scroll-geometry".into(),
        messages: vec![user, traced, pending],
        ..Default::default()
    });
    s.expanded_traces.insert(1);
    s.streaming = Some(Streaming {
        reasoning: "流式思考也必须跟随消息滚动坐标。".into(),
        content: "正在生成".into(),
        ..Default::default()
    });

    // 所有待核对控件均在消息视口内；离屏思考标题现在会裁剪命中范围。
    let area = Rect::new(AREA.left, AREA.top, AREA.right, 1400.0);
    let at_top = layout(&s, area);
    s.scroll = 37.0;
    let scrolled = layout(&s, area);
    let controls = [
        Hit::TraceToggle(1),
        Hit::TraceStep(1, 1),
        Hit::SelectionLocate(0, 0),
        Hit::PendingCardReview(2),
        Hit::StreamingReasoningToggle,
    ];
    for hit in controls {
        let before = at_top.rect_of(hit).expect("control at top");
        let after = scrolled.rect_of(hit).expect("control after scroll");
        assert!(
            (after.top - (before.top - 37.0)).abs() < 0.01,
            "{hit:?}: {before:?} -> {after:?}"
        );
        assert_eq!(
            scrolled.hit(
                (after.left + after.right) / 2.0,
                (after.top + after.bottom) / 2.0
            ),
            Some(hit),
            "scroll hit mismatch for {hit:?}"
        );
    }
}

#[test]
fn legacy_streaming_trace_does_not_duplicate_reasoning_or_pending_tools() {
    let mut s = State::default();
    s.streaming = Some(Streaming {
        model: "live-model".into(),
        usage: Some(serde_json::json!({"totalTokens": 7})),
        reasoning: "只显示一次的实时推理".into(),
        tools: vec![
            ("pending_tool".into(), None, Some("正在执行".into())),
            ("finished_tool".into(), Some(true), Some("已完成".into())),
        ],
        ..Default::default()
    });
    let lay = layout(&s, AREA);
    let message = &lay.messages[0];
    assert_eq!(message.trace.len(), 1);
    assert_eq!(message.trace[0]["name"], "finished_tool");
    assert_eq!(
        message.active_tool.as_ref().map(|(name, _)| name.as_str()),
        Some("pending_tool")
    );
    assert_eq!(
        message.streaming_reasoning.as_deref(),
        Some("只显示一次的实时推理")
    );
    assert_eq!(message.metadata, "live-model · 7 tokens");
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    assert_eq!(
        drawn
            .iter()
            .filter(|text| text.contains("只显示一次的实时推理"))
            .count(),
        1
    );
    assert!(drawn.iter().any(|text| text.contains("pending_tool")));
    assert!(drawn.iter().any(|text| text.contains("finished_tool")));
    assert!(list.finish().is_ok());
    s.streaming
        .as_mut()
        .unwrap()
        .trace
        .push(AgentTraceStep::Thinking {
            text: "上一轮已经完成的推理".into(),
            duration_ms: Some(100),
        });
    let next_round = layout(&s, AREA);
    assert_eq!(
        next_round.messages[0].streaming_reasoning.as_deref(),
        Some("只显示一次的实时推理"),
        "previous-round trace must not hide current-round reasoning"
    );
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &next_round,
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    assert!(drawn
        .iter()
        .any(|text| text.contains("上一轮已经完成的推理")));
    assert_eq!(
        drawn
            .iter()
            .filter(|text| text.contains("只显示一次的实时推理"))
            .count(),
        1
    );
}
