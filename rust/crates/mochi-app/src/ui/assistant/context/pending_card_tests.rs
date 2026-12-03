use super::*;
use crate::ui::{assistant, draw::DrawCmd};

fn schedule_proposal(count: usize, status: &str) -> Value {
    serde_json::json!({
        "id":"schedule-layout", "title":"日程变更", "summary":format!("{count} 项日程变更"), "status":status,
        "operations":(0..count).map(|index| serde_json::json!({
            "type":"update", "collection":"task", "id":format!("task-{index}"),
            "summary":format!("修改任务「学习 {index}」"), "after":{"title":format!("学习 {index}")},
        })).collect::<Vec<_>>()
    })
}

#[test]
fn schedule_card_collapses_after_five_rows_and_expands_every_preserved_operation() {
    let raw = schedule_proposal(16, "pending");
    let mut card = pending_card_from_value(
        "pendingScheduleDiff",
        PendingCardKind::ScheduleDiff,
        raw.clone(),
        None,
    )
    .unwrap();
    let collapsed_height = pending_card_height(&card, 340.0);
    let rect = Rect::from_size(10.0, 20.0, 340.0, collapsed_height);
    let actions = pending_card_actions(&card, rect, 2);
    assert_eq!(
        actions
            .iter()
            .filter(|(_, hit)| matches!(hit, assistant::Hit::ScheduleChangeLocate(..)))
            .count(),
        5
    );
    assert!(actions
        .iter()
        .any(|(_, hit)| *hit == assistant::Hit::ScheduleChangesToggle(2)));
    let review = pending_card_review_rect(&card, rect).unwrap();
    assert!(actions
        .iter()
        .filter(|(_, hit)| *hit != assistant::Hit::PendingCardReview(2))
        .all(|(row, _)| row.bottom <= review.top));
    card.schedule_expanded = true;
    let expanded_height = pending_card_height(&card, 340.0);
    assert_eq!(expanded_height - collapsed_height, 11.0 * 32.0);
    assert!(expanded_height > PENDING_CARD_MAX_HEIGHT);
    let expanded_rect = Rect::from_size(10.0, 20.0, 340.0, expanded_height);
    let expanded = pending_card_actions(&card, expanded_rect, 2);
    assert_eq!(
        expanded
            .iter()
            .filter(|(_, hit)| matches!(hit, assistant::Hit::ScheduleChangeLocate(..)))
            .count(),
        16
    );
    assert_eq!(
        card.raw, raw,
        "expansion must preserve IDs, snapshots and pending state"
    );
    let mut list = DrawList::new();
    paint_pending_card_interactive(
        &mut list,
        expanded_rect,
        &card,
        2,
        Some(assistant::Hit::ScheduleChangeLocate(2, 15)),
        theme::tokens().palette(false),
    );
    let text = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(text.iter().any(|text| text.contains("学习 15")));
    assert!(text.iter().any(|text| text.contains("收起")));
    assert!(list.finish().is_ok());
}

#[test]
fn short_schedule_cards_have_no_collapse_control_for_pending_and_applied_statuses() {
    for status in ["pending", "applied"] {
        let card = pending_card_from_value(
            "pendingScheduleDiff",
            PendingCardKind::ScheduleDiff,
            schedule_proposal(5, status),
            None,
        )
        .unwrap();
        let rect = Rect::from_size(0.0, 0.0, 320.0, pending_card_height(&card, 320.0));
        let actions = pending_card_actions(&card, rect, 0);
        assert_eq!(
            actions
                .iter()
                .filter(|(_, hit)| matches!(hit, assistant::Hit::ScheduleChangeLocate(..)))
                .count(),
            5
        );
        assert!(!actions
            .iter()
            .any(|(_, hit)| matches!(hit, assistant::Hit::ScheduleChangesToggle(_))));
        assert_eq!(
            pending_card_review_rect(&card, rect).is_some(),
            status == "pending"
        );
    }
}

#[test]
fn schedule_card_layout_hits_only_visible_rows_and_toggles_without_losing_payload() {
    use mochi_core::ai::session::AiConversation;
    let raw = schedule_proposal(8, "applied");
    let preview = mochi_core::agenda::Proposal::from_value(&raw)
        .unwrap()
        .preview_markdown();
    let mut message = AiStoredMessage::new("assistant", &format!("8 项日程变更\n\n{preview}"));
    message.set("pendingScheduleDiff", raw.clone());
    let mut state = assistant::State::default();
    state.active = Some(AiConversation {
        id: "schedule-hit".into(),
        title: "日程卡片".into(),
        created_at: 0,
        updated_at: 0,
        messages: vec![message, AiStoredMessage::new("assistant", "后续说明")],
    });
    let area = Rect::from_size(0.0, 0.0, 420.0, 950.0);
    let collapsed = assistant::layout(&state, area);
    assert_eq!(
        collapsed.messages[0].body.height, 0.0,
        "generated duplicate body should be rendered by the card"
    );
    for operation in 0..5 {
        let row = collapsed
            .rect_of(assistant::Hit::ScheduleChangeLocate(0, operation))
            .unwrap();
        assert_eq!(
            collapsed.hit(row.left + 10.0, (row.top + row.bottom) / 2.0),
            Some(assistant::Hit::ScheduleChangeLocate(0, operation))
        );
    }
    assert!(collapsed
        .rect_of(assistant::Hit::ScheduleChangeLocate(0, 5))
        .is_none());
    let toggle = collapsed
        .rect_of(assistant::Hit::ScheduleChangesToggle(0))
        .unwrap();
    assert_eq!(
        collapsed.hit(toggle.left + 10.0, toggle.top + 10.0),
        Some(assistant::Hit::ScheduleChangesToggle(0))
    );
    state.expanded_schedule_changes.insert(0);
    let expanded = assistant::layout(&state, area);
    let row = expanded
        .rect_of(assistant::Hit::ScheduleChangeLocate(0, 7))
        .unwrap();
    assert_eq!(
        expanded.hit(row.left + 10.0, row.top + 10.0),
        Some(assistant::Hit::ScheduleChangeLocate(0, 7))
    );
    assert!(
        expanded.messages[0].pending_card_top + expanded.messages[0].pending_card_height
            < expanded.messages[1].top
    );
    assert_eq!(
        state.active.as_ref().unwrap().messages[0].get("pendingScheduleDiff"),
        Some(&raw)
    );
}

fn script() -> String {
    (0..45)
        .map(|index| format!("print('图片引用检查 {index}：中文内容')\n"))
        .collect()
}

fn proposal(status: &str) -> Value {
    serde_json::json!({
        "id": "layout-only", "requestId": "layout-only", "status": status,
        "program": "python", "kind": "script", "command": script(),
        "script": {"code": script(), "intent": "inspect"},
        "summary": "只读检查图片引用。\n保留文档和资源的原始内容。",
        "runtime": "D:/应用程序/墨池/runtime/python/python.exe",
        "cwd": "D:/知识库/墨池"
    })
}

#[test]
fn multiline_approval_card_emits_only_single_visual_lines() {
    let card = pending_card_from_value(
        "pendingShellCommand",
        PendingCardKind::ShellCommand,
        proposal("pending"),
        None,
    )
    .unwrap();
    let rect = Rect::from_size(16.0, 100.0, 420.0, pending_card_height(&card, 420.0));
    let mut list = DrawList::new();
    let review =
        paint_pending_card(&mut list, rect, &card, theme::tokens().palette(false)).unwrap();
    for cmd in list.cmds() {
        if let DrawCmd::Text {
            text,
            rect: line,
            style,
            ..
        } = cmd
        {
            assert!(
                !text.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{85}']),
                "multiline text leaked into a single row: {text:?}"
            );
            assert!(line.top >= rect.top && line.bottom <= rect.bottom);
            assert!(
                line.height() >= style.line_height(),
                "row must reserve its actual font height"
            );
            if text != card.review_label() {
                assert!(line.bottom <= review.top);
            }
        }
    }
    assert_eq!(
        card.raw["command"],
        script(),
        "rendering must preserve the complete approval payload"
    );
    assert!(list.finish().is_ok());
}

#[test]
#[cfg(debug_assertions)]
fn multiline_approval_card_native_rendering_keeps_neighboring_messages_separate() {
    use mochi_core::ai::session::AiConversation;
    use windows::Win32::Foundation::HWND;
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = crate::gfx::Renderer::new().unwrap();
    for (width, dpi, dark) in [
        (420.0, 144.0, false),
        (280.0, 192.0, true),
        (640.0, 96.0, false),
    ] {
        let snapshot = renderer
            .prepare_snapshot(
                (width * dpi / 96.0) as u32,
                (950.0 * dpi / 96.0) as u32,
                dpi,
            )
            .unwrap();
        let mut request = AiStoredMessage::new(
            "assistant",
            "已准备只读检查脚本，可在审批窗口查看完整内容。",
        );
        request.set("pendingShellCommand", proposal("pending"));
        let mut state = assistant::State::default();
        state.active = Some(AiConversation {
            id: "layout-only".into(), title: "图片引用检查".into(), created_at: 0, updated_at: 0,
            messages: vec![
                AiStoredMessage::new("assistant", "文档中的中文、图片引用和代码应当清晰可读。\n\n审批卡片会显示脚本预览，完整脚本保留在审批窗口中。"),
                request,
                AiStoredMessage::new("assistant", "这条后续消息应与审批卡片保持间距，文字不会互相覆盖。")
            ],
        });
        let area = Rect::from_size(0.0, 0.0, width, 950.0);
        let layout = assistant::layout(&state, area);
        let mut list = DrawList::new();
        let p = theme::tokens().palette(dark);
        assistant::paint(&mut list, area, &state, &layout, false, p);
        assert!(list.finish().is_ok());
        renderer
            .present(HWND::default(), p.background, &list)
            .unwrap();
        if let Some(output) = std::env::var_os("MOCHI_AI_CARD_QA_DIR") {
            let output = std::path::PathBuf::from(output);
            std::fs::create_dir_all(&output).unwrap();
            renderer
                .save_snapshot(
                    &snapshot,
                    &output.join(format!("ai-approval-{width}-{dpi}.png")),
                )
                .unwrap();
        }
        let message = &layout.messages[1];
        assert!(message.pending_card_top + message.pending_card_height < layout.messages[2].top);
        let review = layout
            .rect_of(assistant::Hit::PendingCardReview(1))
            .unwrap();
        assert_eq!(
            layout.hit(review.left + 10.0, review.top + 10.0),
            Some(assistant::Hit::PendingCardReview(1))
        );
        for cmd in list.cmds() {
            if let DrawCmd::Text { text, .. } = cmd {
                assert!(
                    !text.contains(['\n', '\r']),
                    "approval text must be laid out before painting"
                );
            }
        }
    }
}

#[test]
fn multiline_approval_card_bounds_hold_for_long_titles_errors_and_completed_results() {
    let p = theme::tokens().palette(false);
    for width in [180.0, 280.0, 420.0] {
        for status in ["pending", "applied", "error"] {
            let mut card = pending_card_from_value(
                "pendingShellCommand",
                PendingCardKind::ShellCommand,
                proposal(status),
                None,
            )
            .unwrap();
            card.title = "很长的脚本标题\r\n第二行标题\u{2028}第三行".repeat(12);
            card.summary = "第一行摘要\r\n第二行摘要\r第三行\u{85}第四行\u{2029}第五行".into();
            card.error = Some("脚本错误：中文路径和 emoji 🖼️\n详细错误\n更多信息".repeat(40));
            card.details
                .push(("标准输出".into(), "多行结果\n".repeat(200)));
            let rect = Rect::from_size(10.0, 20.0, width, pending_card_height(&card, width));
            assert!(rect.height() <= PENDING_CARD_MAX_HEIGHT);
            let mut list = DrawList::new();
            let review = paint_pending_card(&mut list, rect, &card, p);
            assert_eq!(review.is_some(), status == "pending");
            let mut text_rects: Vec<Rect> = Vec::new();
            let mut has_error = false;
            let mut truncated = false;
            for cmd in list.cmds() {
                if let DrawCmd::Text {
                    text,
                    rect: row,
                    color,
                    ..
                } = cmd
                {
                    assert!(!text.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']));
                    assert!(row.top >= rect.top && row.bottom <= rect.bottom);
                    assert!(row.left >= rect.left && row.right <= rect.right);
                    assert!(
                        text_rects.iter().all(|previous| previous.bottom <= row.top
                            || previous.top >= row.bottom
                            || previous.right <= row.left
                            || previous.left >= row.right),
                        "preview rows must not overlap"
                    );
                    text_rects.push(*row);
                    has_error |= *color == p.danger;
                    truncated |= text.ends_with('…');
                }
            }
            assert!(
                has_error && truncated,
                "errors stay visible within bounded previews"
            );
            assert!(list.finish().is_ok());
        }
    }
}

#[test]
fn multiline_approval_card_fixed_height_labels_flatten_breaks_without_touching_payloads() {
    let label = "中文 🖼️\r\n第二行\r第三行\u{2028}第四行\u{85}第五行";
    assert_eq!(
        single_line_preview(label, TextStyle::Small, 2000.0),
        "中文 🖼️ 第二行 第三行 第四行 第五行"
    );
    assert_eq!(
        single_line_preview("路径 C:\\new\\notes", TextStyle::Small, 2000.0),
        "路径 C:\\new\\notes"
    );
}
