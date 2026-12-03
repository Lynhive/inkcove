use super::*;

#[test]
fn live_events_keep_the_entire_process_bounded_on_content_tool_or_completed_thinking() {
    for ending in [
        RunEvent::Content("开始输出正文".into()),
        RunEvent::Tool {
            name: "file_read".into(),
            ok: None,
            summary: None,
        },
        RunEvent::Trace(mochi_core::ai::agent_runner::AgentTraceStep::Thinking {
            text: "已完成的一段思考".into(),
            duration_ms: Some(100),
        }),
    ] {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.state.view = WorkspaceView::MochiAi;
        app.ai.panel.streaming = Some(assistant::Streaming::default());
        let (tx, rx) = channel();
        app.ai.run = Some(RunHandle {
            rx,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        tx.send(RunEvent::ModelStart).unwrap();
        tx.send(RunEvent::Reasoning("持续增加的思考内容\n".repeat(60)))
            .unwrap();
        app.take_ai_events();
        let sequence = app.ai.panel.streaming.as_ref().unwrap().reasoning_sequence;
        assert!(app.ai.panel.streaming.as_ref().unwrap().reasoning_active);
        let area = Rect::from_size(0.0, 0.0, 420.0, 800.0);
        let bounded = assistant::layout(&app.ai.panel, area);
        assert!(bounded.messages[0].process_layout.as_ref().unwrap().bounded);
        app.ai.panel.thinking_scroll.sync(&bounded);
        tx.send(ending).unwrap();
        app.take_ai_events();
        assert!(!app.ai.panel.streaming.as_ref().unwrap().reasoning_active);
        let restored = assistant::layout(&app.ai.panel, area);
        app.ai.panel.thinking_scroll.sync(&restored);
        assert!(restored.messages[0].activity_height <= 160.0);
        assert!(restored.messages[0]
            .process_layout
            .as_ref()
            .is_some_and(|process| { process.viewport.height() + 30.0 <= 160.0 }));
        // 同一 run 的后续模型仍在同一个过程视口内，停留底部时继续尾随。
        tx.send(RunEvent::ModelStart).unwrap();
        tx.send(RunEvent::Reasoning("下一轮模型的思考\n".repeat(60)))
            .unwrap();
        app.take_ai_events();
        let next_streaming = app.ai.panel.streaming.as_ref().unwrap();
        assert!(next_streaming.reasoning_active && next_streaming.reasoning_sequence > sequence);
        let next = assistant::layout(&app.ai.panel, area);
        let next_reasoning = next.messages[0].process_layout.as_ref().unwrap();
        assert!(next_reasoning.bounded);
        assert_eq!(next_reasoning.offset, next_reasoning.max_scroll());
    }
}
