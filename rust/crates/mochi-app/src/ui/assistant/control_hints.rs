//! 绘制 AI 助手控件的提示信息。
use super::*;

pub(super) fn control_tooltip(hit: Hit, streaming: bool) -> Option<&'static str> {
    match hit {
        Hit::Conversations => Some(tr("ui.assistant.tooltip.conversations")),
        Hit::PreviousQuestion => Some(tr("ui.assistant.tooltip.previous_question")),
        Hit::SearchToggle => Some(tr("ui.assistant.tooltip.search")),
        Hit::NewSession => Some(tr("ui.assistant.tooltip.new_session")),
        Hit::Clear => Some(tr("ui.assistant.tooltip.clear")),
        Hit::Settings => Some(tr("ui.assistant.tooltip.customize")),
        Hit::ProviderSettings => Some(tr("ui.assistant.tooltip.provider_settings")),
        Hit::GearSettings | Hit::OpenSettings => Some(tr("ui.assistant.tooltip.ai_settings")),
        Hit::AgentConfig => Some(tr("ui.assistant.tooltip.agent_config")),
        Hit::MemoryToggle => Some("记忆库"),
        Hit::ExternalLogRefresh | Hit::ExternalFooterRefresh => Some("刷新外部日志"),
        Hit::ExternalLogSettings | Hit::ExternalFooterSettings | Hit::ExternalEmptySettings => {
            Some("外部日志路径设置")
        }
        Hit::Close => Some(tr("ui.assistant.tooltip.close")),
        Hit::Float => Some(tr("ui.assistant.tooltip.float")),
        Hit::SearchPrevious => Some(tr("ui.assistant.tooltip.search_previous")),
        Hit::SearchNext => Some(tr("ui.assistant.tooltip.search_next")),
        Hit::SearchClose => Some(tr("ui.assistant.tooltip.search_close")),
        Hit::AttachFiles => Some(tr("ui.assistant.tooltip.attach_files")),
        Hit::MountSession => Some(tr("ui.assistant.tooltip.mount_session")),
        Hit::ApproveMode => Some(tr("ui.assistant.tooltip.approve_mode")),
        Hit::AutomaticMode => Some(tr("ui.assistant.tooltip.automatic_mode")),
        Hit::AgentPicker => Some(tr("ui.assistant.tooltip.agent_picker")),
        Hit::VoiceInput => Some(tr("ui.assistant.tooltip.voice_input")),
        Hit::VoiceCancel => Some(tr("ui.assistant.tooltip.voice_cancel")),
        Hit::VoiceVisibility => Some(tr("ui.assistant.tooltip.voice_visibility")),
        Hit::DownloadVoiceModel => Some(tr("ui.assistant.tooltip.download_voice_model")),
        Hit::Send => Some(if streaming {
            tr("ui.assistant.tooltip.stop_generation")
        } else {
            tr("ui.assistant.tooltip.send")
        }),
        Hit::ScrollToBottom => Some(tr("ui.assistant.tooltip.scroll_to_bottom")),
        Hit::StarterPromptRefresh => Some(tr("ui.assistant.tooltip.starter_shuffle")),
        _ => None,
    }
}

pub(super) fn paint_control_tooltip(
    list: &mut DrawList,
    area: Rect,
    rect: Rect,
    label: &str,
    p: &Palette,
) {
    let width = (text::measure(label, TextStyle::Tiny) + 16.0).clamp(56.0, 190.0);
    let left = (rect.left + rect.width() / 2.0 - width / 2.0).clamp(
        area.left + 4.0,
        (area.right - width - 4.0).max(area.left + 4.0),
    );
    // 只有较宽的布局才在头部控件下方有空间。紧凑面板尽量把提示放在
    // 上方，避免压住搜索行和消息内容。
    let top = if rect.top - area.top >= 34.0 {
        rect.top - 30.0
    } else {
        rect.bottom + 4.0
    };
    let tooltip = Rect::new(left, top, left + width, top + 24.0);
    list.rounded_rect(tooltip, 5.0, p.surface_muted);
    list.rounded_border(tooltip, 5.0, p.border);
    list.text_aligned(tooltip, label, TextStyle::Tiny, p.foreground, Align::Center);
}

pub(super) fn paint_hovered_control_tooltips(
    list: &mut DrawList,
    area: Rect,
    s: &State,
    lay: &Layout,
    p: &Palette,
) {
    for hit in [
        Hit::Conversations,
        Hit::PreviousQuestion,
        Hit::SearchToggle,
        Hit::MemoryToggle,
        Hit::NewSession,
        Hit::Clear,
        Hit::Settings,
        Hit::ProviderSettings,
        Hit::GearSettings,
        Hit::AgentConfig,
        Hit::ExternalLogRefresh,
        Hit::ExternalLogSettings,
        Hit::Float,
        Hit::Close,
        Hit::SearchPrevious,
        Hit::SearchNext,
        Hit::SearchClose,
        Hit::AttachFiles,
        Hit::VoiceInput,
        Hit::Send,
        Hit::ScrollToBottom,
        Hit::StarterPromptRefresh,
    ] {
        if s.hover_hit != Some(hit) {
            continue;
        }
        let Some(rect) = lay.rect_of(hit) else {
            continue;
        };
        let label = if hit == Hit::VoiceInput {
            if s.voice_busy {
                tr("ui.assistant.voice.transcribing")
            } else if s.voice_recording {
                tr("ui.assistant.voice.stop_send_shortcut")
            } else {
                tr("ui.assistant.voice.input_shortcut")
            }
        } else {
            let Some(label) = control_tooltip(hit, s.is_streaming()) else {
                continue;
            };
            label
        };
        paint_control_tooltip(list, area, rect, label, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;
    use mochi_core::ai::session::AiStoredMessage;

    const AREA: Rect = Rect {
        left: 780.0,
        top: 72.0,
        right: 1200.0,
        bottom: 800.0,
    };

    fn texts(list: &DrawList) -> Vec<String> {
        list.cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hovered_controls_explain_themselves() {
        let mut s = State::default();
        s.hover_hit = Some(Hit::SearchToggle);
        let lay = layout(&s, AREA);
        let mut list = DrawList::new();
        paint(
            &mut list,
            AREA,
            &s,
            &lay,
            false,
            theme::tokens().palette(false),
        );
        assert!(texts(&list).iter().any(|text| text == "搜索会话内容"));
        assert!(list.finish().is_ok());
    }

    #[test]
    fn in_session_search_highlights_matched_words_inline_without_whole_message_box() {
        let mut s = State::default();
        s.active = Some(AiConversation {
            id: "kw-highlight".into(),
            messages: vec![
                AiStoredMessage::new("user", "写个英语学习的插件"),
                AiStoredMessage::new(
                    "assistant",
                    "好。不过“英语学习插件”范围很大，我们可以先做英语词卡复习。",
                ),
            ],
            ..Default::default()
        });
        s.search_open = true;
        s.search_query.set_text("英语");
        s.search_result_index = 1;

        let lay = layout(&s, AREA);
        let occs = lay.search_occurrences("英语");
        assert_eq!(occs.len(), 3, "user 1 处 + assistant 2 处共 3 处关键词命中");
        for (msg_idx, rects) in &occs {
            assert!(!rects.is_empty());
            let msg_w = lay.messages[*msg_idx].body_width;
            for r in rects {
                assert!(
                    r.width() < msg_w * 0.6,
                    "高亮块应当只包裹匹配字词而非整条消息: {r:?} vs width {msg_w}"
                );
            }
        }

        let mut list = DrawList::new();
        let p = theme::tokens().palette(false);
        paint(&mut list, AREA, &s, &lay, false, p);
        let rendered = texts(&list);
        assert!(rendered.iter().any(|t| t == "2 / 3"), "{rendered:?}");
        let assistant_msg = &lay.messages[1];
        let msg_top = lay.messages_rect.top + assistant_msg.top - s.scroll;
        assert!(
            !list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::RoundedBorder { rect, .. }
                    if (rect.top - msg_top).abs() < 6.0
                        && (rect.height() - assistant_msg.height).abs() < 12.0
            )),
            "不应再为命中消息绘制整条消息选中外框"
        );
        assert!(list.finish().is_ok());
    }
}
