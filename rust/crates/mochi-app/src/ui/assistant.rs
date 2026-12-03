//! Provider 配置走设置页，不在助手面板内嵌。

mod composer;
mod control_hints;
mod gear_menu;
mod geometry;
mod models;
mod overlays;
mod painting;
mod pending_edit_paint;
mod starter_prompts;
mod thinking_scroll;
mod trace_layout;
mod trace_paint;
mod voice_paint;

pub use composer::HEADER_H;
#[allow(unused_imports)]
pub use composer::INPUT_H;
use composer::{
    composer_text_height, pending_selection_height, user_message_body_width, AVATAR_GAP,
    AVATAR_SIZE, COMPOSER_FOOTER_H, INPUT_PAD_BOTTOM, INPUT_PAD_X, MSG_PAD_X, MSG_PAD_Y, NAV_W,
    PENDING_EDIT_CARD_H, PENDING_EDIT_GROUP_CARD_H, PENDING_EDIT_GROUP_ERROR_H, ROLE_H,
    SCROLL_BOTTOM_H, SCROLL_BOTTOM_W, STREAMING_REASONING_TAIL_CHARS, TRACE_HEADER_H,
    TRACE_MAX_COLLAPSED_CHARS, TRACE_PAD_X, TRACE_PAD_Y, TRACE_ROW_GAP,
};
use control_hints::paint_hovered_control_tooltips;
pub use geometry::layout;
#[allow(unused_imports)]
pub use models::TextSelection;
pub use models::{ComposerItemKind, ComposerPopupItem, ComposerPopupMode, MemoryDrawerItem};
pub use models::{
    ExternalReadOnlyBanner, Hit, LaidFollowUp, LaidMessage, Layout, MessageAction, State,
    Streaming, TemporaryDocumentCard,
};
pub use painting::paint;
pub use thinking_scroll::{ProcessLayout, State as ThinkingScrollState};
use trace_layout::{
    activity_height, format_duration, json_string, legacy_streaming_trace, persisted_trace,
    plan_height, plan_steps, streaming_reasoning_text, thinking_height, tool_height,
    trace_duration, trace_header_text_rects, trace_height, trace_kind, trace_row_rect,
    trace_row_width, wrapped_height, wrapped_plain_lines,
};
pub use trace_layout::{plan_lines, trace_summary};
use trace_paint::{paint_activity, paint_trace_card, paint_wrapped_text};

use mochi_core::ai::agent_runner::AgentTraceStep;
use mochi_core::ai::session::{AiConversation, AiSessionMeta};
use std::collections::HashSet;

pub(super) use mochi_i18n::{message as msg, text as tr};

use super::ai_images::{image_layout, pending_height, pending_rects, ImagePreview};
use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

pub(super) fn displayed_agent_name(s: &State) -> &str {
    if s.agent_name.trim().is_empty() {
        tr("ui.assistant.agent.general")
    } else {
        &s.agent_name
    }
}

pub(super) fn message_spacing() -> f32 {
    crate::ui::settings_values::number("assistant.messageSpacing", 26.0).clamp(0.0, 64.0)
}

pub(super) fn message_padding() -> f32 {
    crate::ui::settings_values::number("assistant.messagePadding", 10.0).clamp(4.0, 32.0)
}

pub(super) fn message_radius() -> f32 {
    crate::ui::settings_values::number("assistant.messageRadius", 8.0).clamp(0.0, 24.0)
}

pub(super) fn card_radius() -> f32 {
    crate::ui::settings_values::number("assistant.cardRadius", 9.0).clamp(0.0, 24.0)
}

pub(super) fn message_action_label(action: MessageAction) -> &'static str {
    match action {
        MessageAction::Mount => tr("ui.assistant.message_action.mount"),
        MessageAction::Copy => tr("ui.assistant.message_action.copy"),
        MessageAction::Delete => tr("ui.assistant.message_action.delete"),
        MessageAction::Insert => tr("ui.assistant.message_action.insert"),
    }
}

pub(super) fn message_action_layout(
    standalone: bool,
    body_left: f32,
    top: f32,
    body_width: f32,
) -> (Vec<(Rect, MessageAction)>, f32) {
    message_action_layout_with_mode(standalone, false, body_left, top, body_width)
}

pub(super) fn message_action_layout_with_mode(
    standalone: bool,
    read_only: bool,
    body_left: f32,
    top: f32,
    body_width: f32,
) -> (Vec<(Rect, MessageAction)>, f32) {
    let available = body_width.max(36.0);
    let btn_h = 28.0_f32;
    let gap = 6.0_f32;
    let actions: &[MessageAction] = if read_only {
        &[MessageAction::Copy]
    } else if standalone {
        &[
            MessageAction::Mount,
            MessageAction::Copy,
            MessageAction::Delete,
        ]
    } else {
        &[
            MessageAction::Mount,
            MessageAction::Copy,
            MessageAction::Delete,
            MessageAction::Insert,
        ]
    };
    let mut cur_x = 0.0_f32;
    let mut cur_y = 0.0_f32;
    let mut out = Vec::with_capacity(actions.len());
    for &action in actions {
        let label = message_action_label(action);
        let desired = (24.0 + text::measure(label, TextStyle::Small) + 10.0).ceil();
        let width = desired.min(available).max(28.0);
        if cur_x > 0.0 && cur_x + width > available {
            cur_x = 0.0;
            cur_y += btn_h + gap;
        }
        out.push((
            Rect::from_size(body_left + cur_x, top + cur_y, width, btn_h),
            action,
        ));
        cur_x += width + gap;
    }
    (out, cur_y + btn_h + 10.0)
}

pub(super) fn user_bubble_color(p: &Palette) -> u32 {
    crate::ui::settings_values::color(
        "assistant.userBubbleColor",
        theme::mix(p.accent, p.surface, 0.10),
    )
}

/// 文档选区与已持久化评审卡片的协议/绘制辅助。
/// 副作用归 App 层；本面板只负责几何与外观。
pub(crate) mod context;

#[cfg(test)]
mod message_action_tests;

#[cfg(test)]
mod tests;
