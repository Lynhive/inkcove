use super::*;
use crate::ui::draw::DrawCmd;
use mochi_core::ai::session::AiStoredMessage;

#[path = "tests/voice.rs"]
mod voice;

const AREA: Rect = Rect {
    left: 780.0,
    top: 72.0,
    right: 1200.0,
    bottom: 800.0,
};

struct ResetSettings {
    _directory: tempfile::TempDir,
}

impl Drop for ResetSettings {
    fn drop(&mut self) {
        crate::ui::settings_values::reset();
    }
}

fn load_test_settings(values: &[(&str, mochi_core::app_settings::SettingValue)]) -> ResetSettings {
    use mochi_core::{app_settings::AppSettings, settings::SettingsService};
    use std::sync::Arc;

    let path_dir = tempfile::tempdir().unwrap();
    let path = path_dir.path().join("fixture.json");
    let settings = AppSettings::new(Arc::new(SettingsService::new(Some(path.clone()))));
    for (key, value) in values {
        let descriptor = mochi_core::app_settings::descriptor(key)
            .unwrap_or_else(|| panic!("missing test setting {key}"));
        settings.write(descriptor, value);
    }
    crate::ui::settings_values::load(&settings);
    ResetSettings {
        _directory: path_dir,
    }
}

#[test]
fn composer_attachment_controls_take_priority_over_input_background() {
    for standalone in [false, true] {
        for width in [360.0, 800.0, 1500.0] {
            let mut state = State::default();
            state.standalone = standalone;
            state.pending_files = vec!["notes/document.md".into(); 8];
            state.pending_images.push("image.png".into());
            state.pending_selections.push(
                context::selection_from_document("notes/a.md", None, "selected text", (0, 8))
                    .unwrap()
                    .to_value(),
            );
            let area = Rect::from_size(0.0, 0.0, width, 900.0);
            let initial = layout(&state, area);
            for scroll in [0.0, initial.files_max_scroll] {
                state.files_scroll = scroll;
                let lay = layout(&state, area);
                let mut file_removals = 0;
                for (rect, hit) in &lay.entries {
                    if matches!(
                        hit,
                        Hit::OpenFile(_)
                            | Hit::RemoveFile(_)
                            | Hit::RemoveImage(_)
                            | Hit::PendingSelectionLocate(_)
                            | Hit::PendingSelectionRemove(_)
                            | Hit::FilesBack
                            | Hit::FilesForward
                    ) {
                        if matches!(hit, Hit::RemoveFile(_)) {
                            file_removals += 1;
                        }
                        // 选区移除按钮和所属小片重叠。
                        let x = if matches!(hit, Hit::PendingSelectionLocate(_)) {
                            rect.left + 2.0
                        } else {
                            (rect.left + rect.right) / 2.0
                        };
                        assert_eq!(lay.hit(x, (rect.top + rect.bottom) / 2.0), Some(*hit));
                    }
                }
                assert!(file_removals > 0);
                let input = lay.rect_of(Hit::Input).unwrap();
                assert_eq!(lay.hit(input.left + 2.0, input.top + 2.0), Some(Hit::Input));
                let wrapper = lay.composer_rect.unwrap();
                assert_eq!(
                    lay.hit(wrapper.left + 1.0, wrapper.top + 1.0),
                    Some(Hit::Input)
                );
            }
        }
    }
}

#[test]
fn offscreen_follow_up_buttons_cannot_intercept_the_composer() {
    let content = (0..18)
        .map(|index| format!("第 {index} 段回答内容，继续补充上下文以让追问按钮落到消息视口之外。"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut answer = AiStoredMessage::new("assistant", &content);
    answer.set("id", serde_json::json!("answer-1"));
    mochi_core::ai::follow_up::set_message_follow_up(
        &mut answer,
        mochi_core::ai::FollowUpState::new_ready(
            &mochi_core::ai::compute_response_revision("answer-1", &content),
            vec!["追问一".into(), "追问二".into(), "追问三".into()],
        ),
    );
    let mut state = State::default();
    state.follow_up_frequency = mochi_core::ai::FollowUpFrequency::High;
    state.active = Some(AiConversation {
        id: "follow-up-hit-boundary".into(),
        messages: vec![answer],
        ..Default::default()
    });

    // 新增长回复后，旧滚动位置可以还没跟上 content_height；可见的命中区域
    // 仍必须和绘制用的 messages clip 一致，不能落到下方输入框上。
    let area = Rect::from_size(0.0, 0.0, 460.0, 520.0);
    let lay = layout(&state, area);
    let input = lay.rect_of(Hit::Input).unwrap();
    for (rect, hit) in &lay.entries {
        if matches!(hit, Hit::FollowUpQuestion(_, _)) {
            assert!(
                rect.left >= lay.messages_rect.left
                    && rect.right <= lay.messages_rect.right
                    && rect.top >= lay.messages_rect.top
                    && rect.bottom <= lay.messages_rect.bottom,
                "follow-up hit must stay inside messages clip: {rect:?}"
            );
        }
    }
    assert_eq!(
        lay.hit(
            (input.left + input.right) * 0.5,
            (input.top + input.bottom) * 0.5
        ),
        Some(Hit::Input)
    );
}

#[test]
fn follow_up_buttons_remain_hit_testable_after_scrolling_a_long_conversation() {
    let mut messages = Vec::new();
    for turn in 0..12 {
        let user_content = format!("问题 {turn}：请给出详细说明和可执行步骤。 ");
        let mut user = AiStoredMessage::new("user", &user_content);
        user.set("id", serde_json::json!(format!("user-{turn}")));
        messages.push(user);

        let answer_content = format!("第 {turn} 轮答复包含完整背景、分析过程和结论。 ");
        let mut answer = AiStoredMessage::new("assistant", &answer_content);
        answer.set("id", serde_json::json!(format!("answer-{turn}")));
        messages.push(answer);
    }
    let last_answer = messages.last_mut().unwrap();
    let answer_id = last_answer.id().unwrap().to_owned();
    let answer_content = last_answer.content().to_owned();
    mochi_core::ai::follow_up::set_message_follow_up(
        last_answer,
        mochi_core::ai::FollowUpState::new_ready(
            &mochi_core::ai::compute_response_revision(&answer_id, &answer_content),
            vec!["展开说明".into(), "给出示例".into(), "比较方案".into()],
        ),
    );

    let mut state = State::default();
    state.follow_up_frequency = mochi_core::ai::FollowUpFrequency::High;
    state.active = Some(AiConversation {
        id: "long-follow-up-hit".into(),
        messages,
        ..Default::default()
    });
    let area = Rect::from_size(0.0, 0.0, 460.0, 520.0);
    let top = layout(&state, area);
    let last_message = top.messages.len() - 1;
    assert!(top.max_scroll() > top.messages_rect.height());
    assert!(top
        .rect_of(Hit::FollowUpQuestion(last_message, 0))
        .is_none());

    // This is the production sentinel used while the panel follows new output.
    state.scroll = f32::MAX;
    let bottom = layout(&state, area);
    for question in 0..3 {
        let expected = Hit::FollowUpQuestion(last_message, question);
        let button = bottom.rect_of(expected).expect("visible follow-up button");
        assert!(
            button.top >= bottom.messages_rect.top && button.bottom <= bottom.messages_rect.bottom
        );
        assert_eq!(
            bottom.hit(
                (button.left + button.right) * 0.5,
                (button.top + button.bottom) * 0.5,
            ),
            Some(expected),
        );
    }
}

#[test]
fn offscreen_temporary_document_actions_cannot_intercept_the_composer() {
    let content = (0..18)
        .map(|index| format!("第 {index} 段草稿说明，扩展正文以让临时文档卡片滚出消息视口。"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut draft = AiStoredMessage::new("assistant", &content);
    draft.set("id", serde_json::json!("draft-card-1"));
    draft.set(
        "temporaryDocument",
        serde_json::json!({
            "draftId":"draft0001",
            "title":"临时草稿",
            "preview":"草稿预览",
            "status":"draft"
        }),
    );
    let mut state = State::default();
    state.active = Some(AiConversation {
        id: "temporary-document-hit-boundary".into(),
        messages: vec![draft],
        ..Default::default()
    });
    let area = Rect::from_size(0.0, 0.0, 460.0, 520.0);
    let lay = layout(&state, area);
    let input = lay.rect_of(Hit::Input).unwrap();
    for (rect, hit) in &lay.entries {
        if matches!(
            hit,
            Hit::TemporaryDocumentOpen(_)
                | Hit::TemporaryDocumentAdopt(_)
                | Hit::TemporaryDocumentDiscard(_)
        ) {
            assert!(
                rect.left >= lay.messages_rect.left
                    && rect.right <= lay.messages_rect.right
                    && rect.top >= lay.messages_rect.top
                    && rect.bottom <= lay.messages_rect.bottom,
                "temporary-document hit must stay inside messages clip: {rect:?}"
            );
        }
    }
    assert_eq!(
        lay.hit(
            (input.left + input.right) * 0.5,
            (input.top + input.bottom) * 0.5
        ),
        Some(Hit::Input)
    );
}

#[test]
fn conversation_history_scroll_reaches_oldest_and_clips_hit_targets() {
    let mut state = State::default();
    state.show_conversations = true;
    state.sessions = (0..25)
        .map(|i| AiSessionMeta {
            id: format!("session-{i}"),
            updated_at: 25 - i,
            ..Default::default()
        })
        .collect();
    for height in [360.0, 728.0] {
        let area = Rect::from_size(780.0, 72.0, 420.0, height);
        state.conversations_scroll = 0.0;
        let initial = layout(&state, area);
        assert!(initial.conversations_max_scroll > 0.0);
        assert!(initial.popover.unwrap().bottom <= area.bottom);
        assert!(initial.rect_of(Hit::Session(0)).is_some());
        assert!(initial.rect_of(Hit::Session(24)).is_none());
        state.conversations_scroll = initial.conversations_max_scroll + 100.0;
        let end = layout(&state, area);
        assert!(end.rect_of(Hit::Session(0)).is_none());
        let last = end.rect_of(Hit::Session(24)).unwrap();
        assert_eq!(
            end.hit(last.left + 12.0, last.top + 24.0),
            Some(Hit::Session(24))
        );
        let delete = end.rect_of(Hit::SessionDelete(24)).unwrap();
        assert_eq!(
            end.hit(delete.left + 2.0, delete.top + 2.0),
            Some(Hit::SessionDelete(24))
        );
        let viewport = end.conversations_viewport.unwrap();
        for (rect, hit) in &end.entries {
            if matches!(hit, Hit::Session(_) | Hit::SessionDelete(_)) {
                assert!(rect.top >= viewport.top && rect.bottom <= viewport.bottom);
            }
        }
        state.sessions.truncate(1);
        assert_eq!(layout(&state, area).conversations_max_scroll, 0.0);
        state.sessions = (0..25)
            .map(|i| AiSessionMeta {
                id: format!("session-{i}"),
                updated_at: 25 - i,
                ..Default::default()
            })
            .collect();
    }
}

#[test]
fn standalone_settings_and_agent_entry_keep_order_and_chat_readable() {
    for width in [360.0, 440.0, 800.0, 1500.0] {
        let mut state = State::default();
        state.standalone = true;
        state.active = Some(conversation());
        let lay = layout(&state, Rect::from_size(0.0, 0.0, width, 900.0));
        let settings = lay.rect_of(Hit::Settings).unwrap();
        let agents = lay.rect_of(Hit::AgentConfig).unwrap();
        let attach = lay.rect_of(Hit::AttachFiles).unwrap();
        assert!(settings.left >= attach.right && settings.top == attach.top - 1.0);
        assert!(agents.right < width);
        assert!(lay.rect_of(Hit::Close).is_none());
        assert!(lay.messages_rect.width() <= 1040.0);
        let composer = lay.composer_rect.unwrap();
        assert_eq!(composer.left, lay.messages_rect.left + INPUT_PAD_X);
        assert_eq!(composer.right, lay.messages_rect.right - INPUT_PAD_X);
        if let Some(navigation) = lay.navigation_rect {
            assert!(lay.messages_rect.right < navigation.left);
            assert_eq!(navigation.width(), NAV_W);
        }
    }
}

fn conversation() -> AiConversation {
    AiConversation {
        id: "c1".into(),
        title: "测试".into(),
        created_at: 0,
        updated_at: 0,
        messages: vec![
            AiStoredMessage::new("user", "进程和线程的区别？"),
            AiStoredMessage::new(
                "assistant",
                "**进程**拥有独立地址空间。\n\n线程共享进程资源。",
            ),
            {
                let mut m = AiStoredMessage::new("tool", "{\"ok\":true}");
                m.set("hidden", serde_json::json!(true));
                m
            },
        ],
    }
}

#[test]
fn user_bubble_shrinks_to_short_content_and_keeps_the_wrapping_cap() {
    let max_width = 304.0;
    let compact = user_message_body_width("正文字体大小了，改大一些", max_width, false);
    let long = user_message_body_width(
        &"这是一段需要自动换行的用户消息。".repeat(20),
        max_width,
        false,
    );

    assert!(compact >= 40.0 && compact < max_width * 0.75);
    assert!(long > max_width - 24.0 && long <= max_width);

    let mut state = State::default();
    state.active = Some(AiConversation {
        id: "compact-user-bubble".into(),
        messages: vec![AiStoredMessage::new("user", "改大一些")],
        ..Default::default()
    });
    let laid_out = layout(&state, AREA);
    let message = &laid_out.messages[0];
    let bubble = message.bubble.expect("user message bubble");
    assert!(message.body_width < max_width * 0.5);
    assert_eq!(bubble.right, laid_out.messages_rect.right - MSG_PAD_X - 2.0);
}

#[test]
fn chat_spacing_padding_and_user_bubble_color_follow_settings() {
    use mochi_core::app_settings::SettingValue;

    let _settings = load_test_settings(&[
        ("assistant.messageSpacing", SettingValue::Number(8.0)),
        ("assistant.messagePadding", SettingValue::Number(18.0)),
        ("assistant.messageRadius", SettingValue::Number(16.0)),
        (
            "assistant.userBubbleColor",
            SettingValue::Text("#123456".into()),
        ),
    ]);
    let mut state = State::default();
    state.active = Some(AiConversation {
        id: "custom-chat-surface".into(),
        messages: vec![
            AiStoredMessage::new("user", "你好"),
            AiStoredMessage::new("assistant", "收到。"),
        ],
        ..Default::default()
    });
    let area = Rect::from_size(0.0, 0.0, 720.0, 680.0);
    let layout = layout(&state, area);
    let user = &layout.messages[0];
    let next = &layout.messages[1];
    let bubble = user.bubble.unwrap();
    assert_eq!(next.top, user.top + user.height + 8.0);
    assert_eq!(bubble.left, user.body_left - 18.0);

    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &state,
        &layout,
        false,
        theme::tokens().palette(false),
    );
    assert!(list.cmds().iter().any(|command| matches!(
        command,
        DrawCmd::Surface { radius, color, .. }
            if *radius == 16.0 && *color == 0x123456
    )));
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn trace_plain_text_reserves_explicit_line_breaks_without_overpainting() {
    let source = "The user wants me to write into the table. Let me\nfirst check the current schema and state of the file.\n\n思考后再调用工具。";
    let width = 190.0;
    let style = TextStyle::Small;
    let lines = wrapped_plain_lines(source, width, style);
    assert!(lines.len() >= source.split('\n').count());
    assert!(lines.iter().all(|line| !line.contains(['\n', '\r'])));
    assert!(
        lines.iter().any(String::is_empty),
        "blank paragraph must keep its vertical space"
    );
    assert_eq!(
        wrapped_height(source, width, style, None),
        lines.len() as f32 * style.line_height()
    );

    let mut list = DrawList::new();
    paint_wrapped_text(
        &mut list,
        source,
        Rect::new(0.0, 0.0, width, 1_000.0),
        style,
        0xFFFFFF,
        None,
    );
    let painted = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { rect, text, .. } => Some((*rect, text)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let expected_painted = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .collect::<Vec<_>>();
    assert_eq!(painted.len(), expected_painted.len());
    assert!(painted.iter().all(|(_, text)| !text.contains(['\n', '\r'])));
    for ((rect, text), (line_index, expected)) in painted.iter().zip(expected_painted) {
        assert_eq!(*text, expected);
        assert_eq!(rect.top, line_index as f32 * style.line_height());
        assert_eq!(rect.bottom, rect.top + style.line_height());
    }
}

#[test]
fn hidden_and_tool_messages_are_not_visible() {
    let mut s = State::default();
    s.active = Some(conversation());
    let v = s.visible_messages();
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].0, "user");
}

#[test]
fn the_header_has_the_five_actions_and_the_input_sits_at_the_bottom() {
    let s = State::default();
    let lay = layout(&s, AREA);
    for h in [Hit::Conversations, Hit::NewSession, Hit::Clear, Hit::Close] {
        let r = lay.rect_of(h).unwrap();
        assert_eq!(r.height(), 32.0);
        assert!(r.top >= AREA.top && r.bottom <= AREA.top + HEADER_H);
    }
    let close = lay.rect_of(Hit::Close).unwrap();
    assert_eq!(close.right, AREA.right - 16.0);
    let input = lay.rect_of(Hit::Input).unwrap();
    assert!(input.bottom <= AREA.bottom - INPUT_PAD_BOTTOM);
    let send = lay.rect_of(Hit::Send).unwrap();
    assert_eq!(send.width(), 28.0);
    assert!(send.top >= input.bottom);
    assert_eq!(lay.messages_rect.top, AREA.top + HEADER_H);
    let composer = lay.composer_rect.unwrap();
    assert_eq!(composer.bottom, AREA.bottom - INPUT_PAD_BOTTOM);
    assert_eq!(lay.messages_rect.bottom, composer.top - 8.0);
}

#[test]
fn composer_repaints_keep_text_and_caret_stationary() {
    let long_input = "内容\n".repeat(20);
    for standalone in [false, true] {
        for source in [
            "",
            "你可以执行工作流",
            "hello",
            "第一行\n第二行",
            &long_input,
        ] {
            let mut state = State::default();
            state.standalone = standalone;
            state.input.set_text(source);
            let mut previous = None;
            for frame in 0..8 {
                let lay = layout(&state, AREA);
                let input = lay.rect_of(Hit::Input).unwrap();
                // 与两种应用界面保持一致：先同步持久字段，再绘制其克隆。
                state.input.sync_multiline_scroll(input);
                let mut list = DrawList::new();
                paint(
                    &mut list,
                    AREA,
                    &state,
                    &lay,
                    true,
                    theme::tokens().palette(false),
                );
                list.set_caret_visible(frame % 2 == 0);
                let caret = list.caret_rect().unwrap();
                assert_eq!(
                    caret,
                    state.input.multiline_caret(input),
                    "paint must use the same scroll as input hit testing"
                );
                let text_rects: Vec<_> = list
                    .cmds()
                    .iter()
                    .filter_map(|cmd| match cmd {
                        DrawCmd::Text { rect, .. }
                            if rect.top >= input.top && rect.bottom <= input.bottom =>
                        {
                            Some(*rect)
                        }
                        _ => None,
                    })
                    .collect();
                let geometry = (caret, text_rects);
                if let Some(previous) = &previous {
                    assert_eq!(&geometry, previous, "frame {frame}, source {source:?}");
                }
                previous = Some(geometry);
            }
        }
    }
}

#[test]
fn composer_grows_to_fit_wrapped_text_before_scrolling() {
    for standalone in [false, true] {
        for width in [360.0, 640.0, 1200.0] {
            let area = Rect::from_size(0.0, 0.0, width, 800.0);
            let mut state = State::default();
            state.standalone = standalone;
            let input = layout(&state, area).rect_of(Hit::Input).unwrap();
            // 取旧高度估算所用宽度与实际文本视口的中间值。
            let count =
                ((input.width() - 12.0) / text::measure("中", state.input.style)).ceil() as usize;
            state.input.set_text(&"中".repeat(count));
            for composing in [false, true] {
                if composing {
                    state.input.buffer.set_composition("wen", 3);
                }
                let input = layout(&state, area).rect_of(Hit::Input).unwrap();
                assert!(input.height() < 140.0);
                let unscrolled = state.input.multiline_caret(input);
                state.input.sync_multiline_scroll(input);
                assert_eq!(
                    state.input.multiline_caret(input),
                    unscrolled,
                    "short wrapped text should fit without scrolling"
                );
            }
        }
    }
}

#[test]
fn messages_are_laid_out_top_to_bottom_with_the_streaming_one_last() {
    let mut s = State::default();
    s.active = Some(conversation());
    s.streaming = Some(Streaming {
        status: "正在思考…".into(),
        content: "线程".into(),
        tools: vec![("file_read".into(), Some(true), Some("a.md".into()))],
        ..Default::default()
    });
    let lay = layout(&s, AREA);
    assert_eq!(lay.messages.len(), 3);
    assert!(lay.messages[0].top < lay.messages[1].top && lay.messages[1].top < lay.messages[2].top);
    assert!(lay.messages[2].streaming);
    assert_eq!(lay.messages[2].tools.len(), 1);
    // 粗体标记不原样画出来
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        true,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.iter().any(|x| x == "进程"), "{t:?}");
    assert!(!t.iter().any(|x| x.contains("**")));
    assert!(t.iter().any(|x| x.contains("file_read")));
    assert!(list.finish().is_ok());
}

#[test]
fn streaming_without_reasoning_keeps_spinner_and_final_answer_visible() {
    let mut s = State::default();
    s.streaming = Some(Streaming {
        status: "正在生成".into(),
        content: "最终正文".into(),
        animation_phase: 1,
        ..Default::default()
    });
    let lay = layout(&s, AREA);
    let message = &lay.messages[0];
    assert!(message.streaming);
    assert!(message.streaming_reasoning.is_none());
    assert!(!message
        .trace
        .iter()
        .any(|value| trace_kind(value) == Some("thinking")));

    let mut first = DrawList::new();
    paint(
        &mut first,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&first).iter().any(|text| text.contains("最终正文")));
    let first_alpha = first
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::RoundedRectAlpha { alpha, .. } => Some(*alpha),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(first_alpha.len(), 8, "status spinner must have eight dots");

    s.streaming.as_mut().unwrap().animation_phase = 2;
    let next = layout(&s, AREA);
    let mut second = DrawList::new();
    paint(
        &mut second,
        AREA,
        &s,
        &next,
        false,
        theme::tokens().palette(false),
    );
    let second_alpha = second
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::RoundedRectAlpha { alpha, .. } => Some(*alpha),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_ne!(first_alpha, second_alpha, "status spinner must animate");
    assert!(first.finish().is_ok());
    assert!(second.finish().is_ok());
}

#[test]
fn an_empty_conversation_shows_the_hint_and_no_provider_shows_the_settings_button() {
    let mut s = State::default();
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &layout(&s, AREA),
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&"开始与 AI 对话".to_owned()));
    s.provider_missing = true;
    let lay = layout(&s, AREA);
    assert!(lay.rect_of(Hit::OpenSettings).is_some());
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&"还没有配置 AI 提供商".to_owned()));
}

#[test]
fn saved_conversation_stays_readable_offline_and_toolbar_does_not_overlap_messages() {
    let s = State {
        active: Some(conversation()),
        provider_missing: true,
        ..Default::default()
    };
    let lay = layout(&s, AREA);
    assert!(lay.rect_of(Hit::OpenSettings).is_none());
    assert!(lay.rect_of(Hit::AgentPicker).is_none());
    assert!(lay.rect_of(Hit::ApproveMode).is_none());
    assert!(lay.rect_of(Hit::AutomaticMode).is_none());
    assert!(lay.rect_of(Hit::VoiceInput).is_none());
    {
        let hit = Hit::MountSession;
        let r = lay.rect_of(hit).unwrap();
        assert!(r.top >= lay.messages_rect.bottom);
        assert!(r.top >= lay.rect_of(Hit::Input).unwrap().bottom);
    }
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|s| s.contains("进程和线程")));
    assert!(!texts(&list).iter().any(|s| s.contains("还没有配置")));

    let gear_state = State {
        active: Some(conversation()),
        show_gear: true,
        question_answer_mode: true,
        ..Default::default()
    };
    let gear = layout(&gear_state, AREA);
    assert!(gear.gear_menu.is_some());
    assert_eq!(
        gear.hit(
            gear.rect_of(Hit::QuestionAnswerMode).unwrap().left + 2.0,
            gear.rect_of(Hit::QuestionAnswerMode).unwrap().top + 2.0,
        ),
        Some(Hit::QuestionAnswerMode)
    );
    for hit in [
        Hit::AgentPicker,
        Hit::ApproveMode,
        Hit::AutomaticMode,
        Hit::QuestionAnswerMode,
        Hit::AgentMode,
        Hit::VoiceVisibility,
        Hit::DownloadVoiceModel,
        Hit::GearSettings,
    ] {
        let r = gear.rect_of(hit).unwrap();
        assert!(gear.gear_menu.unwrap().contains(r.left, r.top));
    }
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &gear_state,
        &gear,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|text| text == "助手自定义"));
    assert!(texts(&list).iter().any(|text| text == "更多 AI 设置"));

    let voice_state = State {
        voice_enabled: true,
        ..gear_state
    };
    let voice = layout(&voice_state, AREA);
    let mic = voice.rect_of(Hit::VoiceInput).unwrap();
    let send = voice.rect_of(Hit::Send).unwrap();
    assert!(mic.right < send.left);
    assert_eq!(
        voice.hit((mic.left + mic.right) / 2.0, (mic.top + mic.bottom) / 2.0),
        Some(Hit::VoiceInput)
    );
    let recording_state = State {
        voice_recording: true,
        ..voice_state
    };
    let recording = layout(&recording_state, AREA);
    let cancel = recording.rect_of(Hit::VoiceCancel).unwrap();
    assert!(cancel.right < recording.rect_of(Hit::VoiceInput).unwrap().left);
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &recording_state,
        &recording,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|text| text == "取消"));

    let busy_state = State {
        show_gear: true,
        voice_enabled: true,
        voice_busy: true,
        ..recording_state
    };
    let busy = layout(&busy_state, AREA);
    let toggle = busy.rect_of(Hit::VoiceVisibility).unwrap();
    assert_eq!(
        busy.hit(toggle.left + 2.0, toggle.top + 2.0),
        Some(Hit::PopoverInside),
        "voice visibility cannot change while recognition is in progress"
    );
}

#[test]
fn persisted_plan_uses_electron_trace_shape_and_is_visible_on_reopen() {
    let plan = AgentTraceStep::Plan {
        steps: vec![serde_json::json!({"title":"复核计划","status":"done"})],
        note: None,
    };
    let value = serde_json::to_value(vec![plan]).unwrap();
    assert_eq!(value[0]["kind"], "plan");
    assert!(value[0].get("note").is_none());
    let mut c = conversation();
    c.messages[1].set("trace", value);
    let s = State {
        active: Some(c),
        ..Default::default()
    };
    assert!(s.visible_messages()[1].1.contains("✓ 复核计划"));
    let tool = serde_json::to_value(AgentTraceStep::Tool {
        name: "file_read".into(),
        summary: None,
        ok: true,
        duration_ms: 5,
        result_preview: None,
    })
    .unwrap();
    assert_eq!(tool["durationMs"], 5);
    assert!(tool.get("duration_ms").is_none());
}

#[test]
fn the_conversations_popover_lists_sessions_newest_first_and_wins_hit_testing() {
    let mut s = State::default();
    s.sessions = vec![
        AiSessionMeta {
            id: "a".into(),
            title: "旧".into(),
            updated_at: 1,
            ..Default::default()
        },
        AiSessionMeta {
            id: "b".into(),
            title: "新".into(),
            updated_at: 2,
            ..Default::default()
        },
    ];
    s.show_conversations = true;
    let lay = layout(&s, AREA);
    let pop = lay.popover.unwrap();
    let first = lay.rect_of(Hit::Session(0)).unwrap();
    assert!(first.top > pop.top);
    assert_eq!(s.sorted_sessions()[0].title, "新");
    assert_eq!(
        lay.hit(first.left + 40.0, first.top + 10.0),
        Some(Hit::Session(0))
    );
    let del = lay.rect_of(Hit::SessionDelete(0)).unwrap();
    assert_eq!(
        lay.hit(del.left + 4.0, del.top + 4.0),
        Some(Hit::SessionDelete(0))
    );
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&"新".to_owned()));
}

#[test]
fn long_replies_scroll() {
    let mut s = State::default();
    let mut c = conversation();
    for _ in 0..40 {
        c.messages
            .push(AiStoredMessage::new("assistant", "一行\n两行\n三行"));
    }
    s.active = Some(c);
    let lay = layout(&s, AREA);
    assert!(lay.max_scroll() > 0.0);
}

#[test]
fn pending_edit_message_has_stable_card_actions_and_height() {
    let mut message = AiStoredMessage::new("assistant", "建议修改：润色第二段");
    message.set("id", serde_json::json!("pending-message"));
    message.set(
        "pendingEdit",
        serde_json::json!({
            "id": "edit-1",
            "inboxId": "inbox-1",
            "path": "知识库/笔记.md",
            "startLine": 2,
            "endLine": 3,
            "summary": "润色第二段",
            "status": "pending"
        }),
    );
    let mut s = State::default();
    s.active = Some(AiConversation {
        id: "session".into(),
        messages: vec![message],
        ..Default::default()
    });
    let lay = layout(&s, AREA);
    assert!(lay.messages[0].pending_edit.is_some());
    assert!(lay.messages[0].height > lay.messages[0].body.height);
    let buttons = lay.pending_edit_group_buttons(0, 0.0);
    assert_eq!(buttons.len(), 2);
    for (rect, hit) in buttons {
        assert!(rect.top >= lay.messages_rect.top + lay.messages[0].pending_top);
        assert_eq!(
            lay.message_hit(
                0.0,
                (rect.left + rect.right) / 2.0,
                (rect.top + rect.bottom) / 2.0
            ),
            Some(hit)
        );
    }
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|text| text == "建议修改"));
    assert!(texts(&list).iter().any(|text| text == "批准修改"));
    assert!(list.finish().is_ok());
}

#[test]
fn adjacent_pending_edit_cards_share_one_compact_action_block() {
    let mut messages = Vec::new();
    for index in 0..37 {
        let mut message = AiStoredMessage::new("assistant", &format!("建议修改：第 {index} 项"));
        message.set("id", serde_json::json!(format!("edit-message-{index}")));
        let status = match index {
            0 => "applied",
            1 => "error",
            _ => "pending",
        };
        message.set(
            "pendingEdit",
            serde_json::json!({
                "inboxId": format!("inbox-{index}"),
                "path": format!("notes/file-{}.md", index % 4),
                "startLine": index * 4 + 1,
                "endLine": index * 4 + 2,
                "summary": format!("第 {index} 项局部调整"),
                "status": status,
                "error": if index == 1 { "提案与文档内容不匹配" } else { "" },
            }),
        );
        messages.push(message);
    }
    let mut state = State::default();
    state.active = Some(AiConversation {
        id: "approval-group".into(),
        messages,
        ..Default::default()
    });

    for width in [260.0, 420.0] {
        let area = Rect::from_size(0.0, 0.0, width, 760.0);
        let lay = layout(&state, area);
        let group_message = &lay.messages[0];
        let group = group_message.pending_edit_group.as_ref().unwrap();
        assert_eq!(group.items.len(), 37);
        assert_eq!(group.pending_count(), 35);
        assert_eq!(group.applied_count(), 1);
        assert_eq!(group.failed_count(), 1);
        assert!(lay.messages[1..]
            .iter()
            .all(|message| { message.pending_edit_collapsed && message.height == 0.0 }));
        let approve = lay
            .pending_edit_group_buttons(0, 0.0)
            .into_iter()
            .find(|(_, hit)| matches!(hit, Hit::PendingEditApproveGroup(0)))
            .unwrap()
            .0;
        let card_right = group_message.body_left + group_message.body_width;
        assert!(approve.right <= card_right - 12.0);
        assert!(approve.top < lay.messages_rect.top + group_message.pending_top + 36.0);
        assert!(approve.left > group_message.body_left + 32.0);
        assert_eq!(
            lay.hit(
                (approve.left + approve.right) / 2.0,
                (approve.top + approve.bottom) / 2.0
            ),
            Some(Hit::PendingEditApproveGroup(0))
        );
        let mut list = DrawList::new();
        paint(
            &mut list,
            area,
            &state,
            &lay,
            false,
            theme::tokens().palette(false),
        );
        let rendered = texts(&list);
        assert!(rendered.iter().any(|text| text.contains("已应用 1 项")));
        assert!(rendered.iter().any(|text| text.contains("失败 1 项")));
        assert!(rendered
            .iter()
            .any(|text| text.contains("失败原因：提案与文档内容不匹配")));
        assert!(rendered.iter().any(|text| text == "批准剩余 35 项"));
        assert!(list.finish().is_ok());

        if width == 260.0 {
            if let Some(output) = std::env::var_os("MOCHI_APPROVAL_SNAPSHOT_OUTPUT") {
                use windows::Win32::Foundation::HWND;
                // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
                let _com = mochi_platform::com::ComGuard::sta().ok();
                let mut renderer = crate::gfx::Renderer::new().unwrap();
                let snapshot = renderer.prepare_snapshot(width as u32, 760, 96.0).unwrap();
                renderer
                    .present(
                        HWND::default(),
                        theme::tokens().palette(false).background,
                        &list,
                    )
                    .unwrap();
                let output = std::path::PathBuf::from(output);
                if let Some(parent) = output
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                {
                    std::fs::create_dir_all(parent).unwrap();
                }
                renderer.save_snapshot(&snapshot, &output).unwrap();
            }
        }
    }

    state.expanded_pending_edit_groups.insert(0);
    let expanded = layout(&state, Rect::from_size(0.0, 0.0, 260.0, 760.0));
    assert!(expanded.messages[0].pending_edit_group_expanded);
    assert!(expanded.messages[0].pending_edit_height > PENDING_EDIT_GROUP_CARD_H);
    assert!(expanded
        .pending_edit_group_buttons(0, 0.0)
        .iter()
        .any(|(_, hit)| *hit == Hit::PendingEditGroupToggle(0)));

    if let Some(conversation) = state.active.as_mut() {
        for (index, message) in conversation.messages.iter_mut().enumerate() {
            let mut edit = message.get("pendingEdit").cloned().unwrap();
            edit["status"] = serde_json::json!(if index == 0 { "applied" } else { "error" });
            if index > 0 {
                edit["error"] = serde_json::json!("提案与当前内容不匹配");
            }
            message.set("pendingEdit", edit);
        }
    }
    let terminal = layout(&state, Rect::from_size(0.0, 0.0, 260.0, 760.0));
    let group = terminal.messages[0].pending_edit_group.as_ref().unwrap();
    assert_eq!(group.applied_count(), 1);
    assert_eq!(group.failed_count(), 36);
    assert_eq!(group.pending_count(), 0);
    assert!(!terminal
        .pending_edit_group_buttons(0, 0.0)
        .iter()
        .any(|(_, hit)| matches!(hit, Hit::PendingEditApproveGroup(_))));
    let mut list = DrawList::new();
    paint(
        &mut list,
        Rect::from_size(0.0, 0.0, 260.0, 760.0),
        &state,
        &terminal,
        false,
        theme::tokens().palette(false),
    );
    let rendered = texts(&list);
    assert!(rendered.iter().any(|text| text.contains("已应用 1 项")));
    assert!(rendered.iter().any(|text| text.contains("失败 36 项")));
    assert!(!rendered.iter().any(|text| text.starts_with("批准剩余")));
}

mod trace;

#[test]
fn search_navigation_and_narrow_header_are_geometry_safe() {
    let mut s = State::default();
    s.active = Some(AiConversation {
        id: "search-session".into(),
        messages: vec![
            AiStoredMessage::new("user", "alpha question"),
            AiStoredMessage::new("assistant", "Beta answer"),
        ],
        ..Default::default()
    });
    s.search_open = true;
    s.search_query.set_text("beta");
    let wide = layout(&s, AREA);
    assert_eq!(s.search_results(), vec![1]);
    let search_input = wide.rect_of(Hit::SearchInput).expect("narrow search input");
    assert!(search_input.width() < AREA.width());
    assert_eq!(
        wide.hit(search_input.left + 4.0, search_input.top + 4.0),
        Some(Hit::SearchInput)
    );
    assert!(wide.rect_of(Hit::SearchNext).is_some());
    assert!(wide.rect_of(Hit::SearchPrevious).is_some());
    assert!(wide.rect_of(Hit::SearchClose).is_some());

    let narrow = Rect::from_size(0.0, 0.0, 340.0, 650.0);
    let compact = layout(&State::default(), narrow);
    assert!(compact.rect_of(Hit::PreviousQuestion).is_none());
    assert!(compact.rect_of(Hit::SearchToggle).is_none());
    let actions = [
        Hit::Close,
        Hit::Float,
        Hit::Settings,
        Hit::Clear,
        Hit::NewSession,
    ]
    .into_iter()
    .map(|hit| compact.rect_of(hit).unwrap())
    .collect::<Vec<_>>();
    for (i, left) in actions.iter().enumerate() {
        for right in actions.iter().skip(i + 1) {
            assert!(
                left.intersect(right).is_empty(),
                "header actions overlap: {left:?} {right:?}"
            );
        }
    }
}

#[test]
fn standalone_navigation_reserves_chat_width_and_scroll_pill_is_visible() {
    let mut s = State::default();
    s.standalone = true;
    s.stick_to_bottom = false;
    let mut c = conversation();
    for _ in 0..40 {
        c.messages
            .push(AiStoredMessage::new("assistant", "长回复\n长回复\n长回复"));
    }
    s.active = Some(c);
    let area = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
    let lay = layout(&s, area);
    assert_eq!(lay.navigation_rect.unwrap().left, area.right - NAV_W);
    assert!(lay.messages_rect.right < lay.navigation_rect.unwrap().left);
    assert!(lay.rect_of(Hit::NavigateMessage(0)).is_some());
    assert!(lay.navigation_max_scroll > 0.0);
    assert!(lay.rect_of(Hit::ScrollToBottom).is_some());
    let input = lay.rect_of(Hit::Input).unwrap();
    assert!(input.right <= lay.messages_rect.right);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &s,
        &lay,
        false,
        theme::tokens().palette(false),
    );
    assert!(!texts(&list).iter().any(|text| text == "对话导航"));
    assert!(texts(&list).iter().any(|text| text == "回到底部"));
    assert!(list.finish().is_ok());

    // 导航器可独立滚动：即使最后一条消息放不进固定标题行下方，
    // 也要能滚动到它。
    s.navigation_scroll = lay.navigation_max_scroll;
    let bottom = layout(&s, area);
    let last = bottom
        .rect_of(Hit::NavigateMessage(41))
        .expect("last navigation row");
    assert_eq!(
        bottom.hit(
            (last.left + last.right) / 2.0,
            (last.top + last.bottom) / 2.0
        ),
        Some(Hit::NavigateMessage(41))
    );
    assert_eq!(bottom.navigation_rect.unwrap().width(), 32.0);
    s.navigation_scroll = 0.0;
    s.hover_hit = Some(Hit::NavigateMessage(0));
    let hovered = layout(&s, area);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &s,
        &hovered,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|text| text == "你"));
    s.scroll = bottom.max_scroll();
    assert!(
        layout(&s, area).rect_of(Hit::ScrollToBottom).is_none(),
        "the latest message's controls must not be covered by a redundant scroll button"
    );
}
