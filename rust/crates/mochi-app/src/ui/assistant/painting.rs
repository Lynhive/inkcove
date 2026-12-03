//! 绘制 AI 助手面板及其消息内容。
use super::voice_paint;
use super::*;
use crate::ui::interaction::ScrollState;

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, focused: bool, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    // ── 头部 ──
    let head = Rect::new(area.left, area.top, area.right, area.top + HEADER_H);
    let header_title_owned;
    let header_title: &str = if let Some(ro) = &s.external_read_only {
        header_title_owned = mochi_i18n::message(
            "ui.assistant.overlays.read_only_header",
            &[("agent", ro.agent_name.clone())],
        );
        &header_title_owned
    } else if s.standalone {
        tr("ui.assistant.title.standalone")
    } else {
        tr("ui.assistant.title.panel")
    };
    list.text_run(
        Rect::new(head.left + 16.0, head.top, head.left + 340.0, head.bottom),
        header_title,
        TextStyle::Search,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let action = |list: &mut DrawList, hit: Hit, icon: Icon, active: bool| {
        if let Some(r) = lay.rect_of(hit) {
            let hovered = s.hover_hit == Some(hit);
            if active || hovered {
                list.rounded_rect(
                    r,
                    theme::RADIUS_CONTROL,
                    if active {
                        theme::mix(p.accent, p.area_assistant_default, 0.10)
                    } else {
                        p.surface_muted
                    },
                );
            }
            let label = if r.width() > 40.0 {
                match hit {
                    Hit::Settings => Some(tr("ui.assistant.action.ai_settings")),
                    Hit::AgentConfig => Some(tr("ui.assistant.action.agent_config")),
                    Hit::MemoryToggle => Some(tr("ui.assistant.overlays.memory_button")),
                    Hit::ExternalLogSettings => Some(tr("ui.assistant.overlays.path_settings")),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(label) = label {
                list.text(
                    Rect::new(r.left + 32.0, r.top, r.right - 8.0, r.bottom),
                    label,
                    TextStyle::Caption,
                    p.foreground,
                );
            }
            list.icon_centered(
                if label.is_some() {
                    Rect::new(r.left + 8.0, r.top, r.left + 24.0, r.bottom)
                } else {
                    r
                },
                icon,
                16.0,
                if active {
                    p.accent_text()
                } else if hovered {
                    p.foreground
                } else {
                    p.muted
                },
            );
        }
    };
    action(
        list,
        Hit::Conversations,
        Icon::MESSAGE_SQUARE,
        s.show_conversations,
    );
    action(list, Hit::PreviousQuestion, Icon::ARROW_UP, false);
    action(list, Hit::SearchToggle, Icon::SEARCH, s.search_open);
    action(list, Hit::MemoryToggle, Icon::TAG, s.show_memory_drawer);
    action(list, Hit::NewSession, Icon::PLUS, false);
    action(list, Hit::Clear, Icon::TRASH2, false);
    action(list, Hit::AgentConfig, Icon::SPARKLES, false);
    action(list, Hit::ExternalLogRefresh, Icon::REFRESH_CW, false);
    action(
        list,
        Hit::ExternalLogSettings,
        Icon::SLIDERS_HORIZONTAL,
        false,
    );
    action(list, Hit::Float, Icon::MAXIMIZE2, false);
    action(list, Hit::Close, Icon::X, false);
    list.border_bottom(head, p.border);

    if let Some(bar) = lay
        .entries
        .iter()
        .find(|(_, hit)| *hit == Hit::SearchInput)
        .map(|(rect, _)| *rect)
        .filter(|rect| rect.top >= head.bottom && rect.height() >= 40.0)
    {
        list.rect(bar, p.surface);
        list.hline(bar.left, bar.right, bar.bottom - 1.0, p.border);
        if let Some(input) = lay
            .entries
            .iter()
            .find(|(rect, hit)| *hit == Hit::SearchInput && rect.height() < 40.0)
            .map(|(rect, _)| *rect)
        {
            let mut query = s.search_query.clone();
            // 结果计数要留在输入框内，且不能让长查询/光标画到它底下。
            // FieldLook 的右内边距才是实际文本视口；外边框仍覆盖整个控件。
            let mut look = FieldLook::search(p);
            look.padding_right += 74.0;
            query.paint(list, input, s.search_focused, p, look);
            let occurrences = lay.search_occurrences(query.text());
            let total_matches = if occurrences.is_empty() {
                s.search_results().len()
            } else {
                occurrences.len()
            };
            let label = if query.text().trim().is_empty() {
                String::new()
            } else if total_matches == 0 {
                tr("ui.assistant.search.no_matches").into()
            } else {
                format!(
                    "{} / {}",
                    (s.search_result_index.max(0) as usize + 1).min(total_matches),
                    total_matches
                )
            };
            if !label.is_empty() {
                list.text_aligned(
                    Rect::new(
                        input.right - 74.0,
                        input.top,
                        input.right - 8.0,
                        input.bottom,
                    ),
                    label,
                    TextStyle::Tiny,
                    p.muted,
                    Align::Trailing,
                );
            }
        }
        for (hit, icon) in [
            (Hit::SearchPrevious, Icon::CHEVRON_UP),
            (Hit::SearchNext, Icon::CHEVRON_DOWN),
            (Hit::SearchClose, Icon::X),
        ] {
            action(list, hit, icon, false);
        }
    }

    // ── 消息 ──
    let mr = lay.messages_rect;
    list.push_clip(mr);
    if let Some(ro) = &s.external_read_only {
        if lay.messages.is_empty() {
            let cy = mr.top + mr.height() / 2.0;
            let title = if ro.loading {
                mochi_i18n::text("ui.assistant.overlays.loading_logs").to_owned()
            } else if s.active.is_some() {
                mochi_i18n::text("ui.assistant.overlays.no_visible_messages").to_owned()
            } else {
                mochi_i18n::message(
                    "ui.assistant.overlays.log_viewer_title",
                    &[("agent", ro.agent_name.clone())],
                )
            };
            let subtitle = if ro.loading {
                mochi_i18n::message(
                    "ui.assistant.overlays.parsing_logs",
                    &[("agent", ro.agent_name.clone())],
                )
            } else if s.active.is_some() {
                mochi_i18n::text("ui.assistant.overlays.internal_records_only").to_owned()
            } else if ro.missing_path {
                mochi_i18n::message(
                    "ui.assistant.overlays.missing_default_logs",
                    &[("hint", ro.default_hint.clone())],
                )
            } else {
                mochi_i18n::text("ui.assistant.overlays.select_session_hint").to_owned()
            };
            list.text_aligned(
                Rect::new(mr.left + 16.0, cy - 36.0, mr.right - 16.0, cy - 4.0),
                &title,
                TextStyle::Search,
                p.foreground,
                Align::Center,
            );
            list.text_aligned(
                Rect::new(mr.left + 24.0, cy + 4.0, mr.right - 24.0, cy + 28.0),
                text::ellipsize(&subtitle, TextStyle::Caption, (mr.width() - 48.0).max(80.0)),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            if let Some(r) = lay.rect_of(Hit::ExternalEmptySettings) {
                crate::ui::workspace_ui::button(
                    list,
                    r,
                    tr("ui.ai_workspace.external.configure_path"),
                    None,
                    ro.missing_path,
                    s.hover_hit == Some(Hit::ExternalEmptySettings),
                    p,
                );
            }
        }
    }
    if s.external_read_only.is_none() && lay.messages.is_empty() {
        starter_prompts::paint_empty(list, mr, s, lay, p);
    } else {
        let lh = TextStyle::Ai {
            kind: 0,
            standalone: s.standalone,
        }
        .line_height();
        let located = s.located.as_ref().and_then(|id| {
            s.message_ids()
                .iter()
                .position(|value| value.as_ref() == Some(id))
        });
        let search_occurrences = if s.search_query.is_empty() {
            Vec::new()
        } else {
            lay.search_occurrences(s.search_query.text())
        };
        let active_occurrence = (!search_occurrences.is_empty()).then(|| {
            (s.search_result_index.max(0) as usize).min(search_occurrences.len().saturating_sub(1))
        });
        let is_dark = theme::luminance(p.background) < 0.5;
        for (i, m) in lay.messages.iter().enumerate() {
            if m.pending_edit_collapsed {
                continue;
            }
            let top = mr.top + m.top - s.scroll;
            if top > mr.bottom || top + m.height < mr.top {
                continue;
            }
            let left = m.body_left;
            let right = m.body_left + m.body_width;
            let role_left = if m.role == "user" {
                left
            } else {
                mr.left + MSG_PAD_X
            };
            let role_right = right;
            if located == Some(i) || (located == Some(i + 1) && m.role == "user") {
                let rect = Rect::new(
                    mr.left + MSG_PAD_X - 8.0,
                    top - 4.0,
                    mr.right - MSG_PAD_X + 8.0,
                    top + m.height + 4.0,
                );
                list.rounded_rect(
                    rect,
                    theme::RADIUS_CONTROL,
                    theme::mix(p.accent, p.area_assistant_default, 0.16),
                );
                list.rounded_border(
                    rect,
                    theme::RADIUS_CONTROL,
                    theme::mix(p.accent, p.area_assistant_default, 0.38),
                );
            }
            // assistant 显示头像与角色信息；用户消息只画右对齐气泡。
            if m.role == "user" {
                list.text_run(
                    Rect::new(role_left, top, role_right, top + ROLE_H),
                    tr("ui.assistant.role.user"),
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                    Emphasis::Bold,
                );
                if !m.metadata.is_empty() {
                    list.text_aligned(
                        Rect::new(role_left, top, role_right - 26.0, top + ROLE_H),
                        m.metadata.as_str(),
                        TextStyle::Tiny,
                        p.muted,
                        Align::Trailing,
                    );
                }
                if let Some(bubble) = m.bubble {
                    let b = Rect::new(
                        bubble.left,
                        mr.top + bubble.top - s.scroll,
                        bubble.right,
                        mr.top + bubble.bottom - s.scroll,
                    );
                    let bubble_color = super::user_bubble_color(p);
                    let radius = super::message_radius();
                    list.rounded_surface(b, radius, bubble_color);
                    list.rounded_border(b, radius, theme::mix(bubble_color, p.surface, 0.24));
                }
            } else {
                let avatar =
                    Rect::from_size(mr.left + MSG_PAD_X, top - 2.0, AVATAR_SIZE, AVATAR_SIZE);
                list.rounded_rect(
                    avatar,
                    theme::RADIUS_CONTROL,
                    theme::mix(p.accent, p.surface, 0.14),
                );
                list.icon_centered(avatar, Icon::BOT, 15.0, p.accent_text());
                list.text_run(
                    Rect::new(
                        role_left + AVATAR_SIZE + AVATAR_GAP,
                        top,
                        role_right,
                        top + ROLE_H,
                    ),
                    "AI",
                    TextStyle::Caption,
                    p.accent_text(),
                    Align::Leading,
                    Emphasis::Bold,
                );
                if !m.metadata.is_empty() {
                    list.text(
                        Rect::new(
                            role_left + AVATAR_SIZE + AVATAR_GAP + 22.0,
                            top,
                            role_right,
                            top + ROLE_H,
                        ),
                        m.metadata.as_str(),
                        TextStyle::Tiny,
                        p.muted,
                    );
                }
            }
            let trace_top = mr.top + m.trace_top - s.scroll;
            if !m.streaming && m.trace_height > 0.0 {
                paint_trace_card(
                    list,
                    m,
                    Rect::new(left, trace_top, right, trace_top + m.trace_height),
                    s,
                    p,
                    i,
                );
            }
            if m.streaming && m.activity_height > 0.0 {
                paint_activity(
                    list,
                    m,
                    Rect::new(left, trace_top, right, trace_top + m.activity_height),
                    s,
                    p,
                );
            }
            if !m.selection_chips.chips.is_empty() {
                context::paint_selection_chips(
                    list,
                    &m.selection_values,
                    Rect::new(left, 0.0, right, 0.0),
                    mr.top + m.selection_top - s.scroll,
                    false,
                    p,
                );
            }
            let body_top = mr.top + m.body_top - s.scroll;
            let region = s
                .horizontal
                .hover
                .as_ref()
                .filter(|(key, _)| key == &m.scroll_key)
                .map(|(_, id)| *id);
            // 原生拖拽选区画在 Markdown run 底下，保证字形清晰，
            // 高亮也能跟随换行/带样式的文本。正文裁剪同时防止
            // 超出视口的选区盖住轨迹或输入工具栏。
            let body_clip = Rect::new(left, mr.top, right, mr.bottom);
            if !search_occurrences.is_empty() {
                let mut has_msg_match = false;
                for (occ_idx, (msg_idx, rects)) in search_occurrences.iter().enumerate() {
                    if *msg_idx != i {
                        continue;
                    }
                    if !has_msg_match {
                        list.push_clip(body_clip);
                        has_msg_match = true;
                    }
                    let is_active = active_occurrence == Some(occ_idx);
                    for r in rects {
                        let hr = Rect::new(
                            left + r.left - 1.0,
                            body_top + r.top,
                            left + r.right + 1.0,
                            body_top + r.bottom,
                        );
                        if is_active {
                            list.rounded_rect_alpha(
                                hr,
                                2.0,
                                0xf59e0b,
                                if is_dark { 0.46 } else { 0.48 },
                            );
                            list.rounded_border(hr, 2.0, 0xd97706);
                        } else {
                            list.rounded_rect_alpha(
                                hr,
                                2.0,
                                0xfacc15,
                                if is_dark { 0.25 } else { 0.36 },
                            );
                        }
                    }
                }
                if has_msg_match {
                    list.pop_clip();
                }
            }
            let selection_rects = s.selection_rects(lay, i, s.scroll);
            if !selection_rects.is_empty() {
                list.push_clip(body_clip);
                for rect in selection_rects {
                    list.rect_alpha(rect, p.accent, 0.28);
                }
                list.pop_clip();
            }
            let embed_clip = Rect::new(left, mr.top, right, mr.bottom);
            if !m.body.embeds().is_empty() {
                for embed in m.body.embeds() {
                    let rect = Rect::new(
                        left + embed.rect.left,
                        body_top + embed.rect.top,
                        left + embed.rect.right,
                        body_top + embed.rect.bottom,
                    );
                    let visible = rect.intersect(&embed_clip);
                    if embed.ready && visible.width() > 0.0 && visible.height() > 0.0 {
                        let key = crate::ui::ai_embeds::Key {
                            session: lay.session_id.clone(),
                            message: m.scroll_key.clone(),
                            anchor: embed.anchor,
                        };
                        s.embeds.auto_activate(key, &embed.title, &embed.source);
                    }
                }
            }
            let embed_is_active = |anchor: usize| {
                s.embeds.is_active(&crate::ui::ai_embeds::Key {
                    session: lay.session_id.clone(),
                    message: m.scroll_key.clone(),
                    anchor,
                })
            };
            m.body.paint_scrolled_with_embeds(
                list,
                (left, body_top),
                embed_clip,
                p,
                s.hover_content
                    .filter(|(message, _)| *message == i)
                    .map(|(_, action)| action),
                s.hover_content_hit,
                Some(&m.horizontal),
                region,
                Some(&embed_is_active),
            );
            if !m.body.embeds().is_empty() {
                for embed in m.body.embeds() {
                    let key = crate::ui::ai_embeds::Key {
                        session: lay.session_id.clone(),
                        message: m.scroll_key.clone(),
                        anchor: embed.anchor,
                    };
                    let rect = Rect::new(
                        left + embed.rect.left,
                        body_top + embed.rect.top,
                        left + embed.rect.right,
                        body_top + embed.rect.bottom,
                    );
                    s.embeds.paint(&key, list, rect, embed_clip, p);
                }
            }
            for (image_rect, reference) in &m.images {
                let r = Rect::new(
                    left + image_rect.left,
                    body_top + image_rect.top,
                    left + image_rect.right,
                    body_top + image_rect.bottom,
                );
                if let Some(preview) = s.image_previews.get(reference) {
                    list.image_thumbnail(r, &preview.path, tr("ui.assistant.image"));
                } else {
                    list.text(
                        r,
                        tr("ui.assistant.image.unavailable"),
                        TextStyle::Small,
                        p.muted,
                    );
                }
                list.rounded_border(r, 8.0, p.border);
            }
            if let Some(group) = &m.pending_edit_group {
                let card_top = mr.top + m.pending_top - s.scroll;
                let card = Rect::new(left, card_top, right, card_top + m.pending_edit_height);
                let group_buttons = lay.pending_edit_group_buttons(i, s.scroll);
                super::pending_edit_paint::paint_pending_edit_group(
                    list,
                    card,
                    group,
                    m.pending_edit_group_expanded,
                    &group_buttons,
                    s.hover_hit,
                    p,
                );
            } else if let Some(edit) = &m.pending_edit {
                let card_top = mr.top + m.pending_top - s.scroll;
                let card = Rect::new(left, card_top, right, card_top + PENDING_EDIT_CARD_H);
                let status = edit["status"].as_str().unwrap_or("pending");
                let summary = edit["summary"]
                    .as_str()
                    .unwrap_or(tr("ui.assistant.pending_edit.default_summary"));
                let path = edit["path"]
                    .as_str()
                    .unwrap_or(tr("ui.assistant.pending_edit.default_path"));
                let start = edit["startLine"].as_u64().unwrap_or(0);
                let end = edit["endLine"].as_u64().unwrap_or(start);
                let radius = super::card_radius();
                list.rounded_surface(card, radius, theme::mix(p.surface_muted, p.surface, 0.5));
                list.rounded_border(card, radius, p.border);
                list.icon_centered(
                    Rect::new(
                        card.left + 10.0,
                        card.top + 9.0,
                        card.left + 26.0,
                        card.top + 25.0,
                    ),
                    Icon::PENCIL_LINE,
                    13.0,
                    p.muted,
                );
                list.text(
                    Rect::new(
                        card.left + 32.0,
                        card.top + 6.0,
                        card.right - 12.0,
                        card.top + 26.0,
                    ),
                    tr("ui.assistant.pending_edit.title"),
                    TextStyle::Label,
                    p.foreground,
                );
                list.text(
                    Rect::new(
                        card.left + 12.0,
                        card.top + 29.0,
                        card.right - 12.0,
                        card.top + 48.0,
                    ),
                    context::single_line_preview(
                        &msg(
                            "ui.assistant.pending_edit.preview",
                            &[
                                ("path", path.to_owned()),
                                ("start", start.to_string()),
                                ("end", end.to_string()),
                                ("summary", summary.to_owned()),
                            ],
                        ),
                        TextStyle::Small,
                        card.width() - 24.0,
                    ),
                    TextStyle::Small,
                    p.foreground,
                );
                let status_text = match status {
                    "applied" => tr("ui.assistant.pending_edit.status.applied"),
                    "rejected" => tr("ui.assistant.pending_edit.status.rejected"),
                    "conflict" => tr("ui.assistant.pending_edit.status.conflict"),
                    "error" => tr("ui.assistant.pending_edit.status.error"),
                    _ => tr("ui.assistant.pending_edit.status.pending"),
                };
                list.text(
                    Rect::new(
                        card.left + 12.0,
                        card.top + 49.0,
                        card.right - 12.0,
                        card.top + 68.0,
                    ),
                    status_text,
                    TextStyle::Small,
                    if status == "pending" {
                        p.muted
                    } else {
                        p.accent_text()
                    },
                );
                if status == "pending" {
                    for (button, hit) in lay.pending_edit_buttons(i, s.scroll) {
                        let approve = matches!(hit, Hit::PendingEditApprove(_));
                        if approve {
                            list.glass_button(
                                button,
                                theme::RADIUS_CONTROL,
                                p,
                                s.hover_hit == Some(hit),
                            );
                        } else {
                            list.rounded_rect(
                                button,
                                theme::RADIUS_CONTROL,
                                if s.hover_hit == Some(hit) {
                                    p.hover_background()
                                } else {
                                    p.background
                                },
                            );
                            list.rounded_border(button, theme::RADIUS_CONTROL, p.border);
                        }
                        list.text_aligned(
                            button,
                            if approve {
                                tr("ui.assistant.pending_edit.approve")
                            } else {
                                tr("ui.common.reject")
                            },
                            TextStyle::Small,
                            if approve {
                                p.button_foreground()
                            } else {
                                p.foreground
                            },
                            Align::Center,
                        );
                    }
                }
            }
            if let Some(card) = &m.pending_card {
                let card_rect = Rect::new(
                    left,
                    mr.top + m.pending_card_top - s.scroll,
                    right,
                    mr.top + m.pending_card_top + m.pending_card_height - s.scroll,
                );
                let _ = context::paint_pending_card_interactive(
                    list,
                    card_rect,
                    card,
                    i,
                    s.hover_hit,
                    p,
                );
            }
            if let Some(card) = &m.temporary_document {
                let card_rect = Rect::new(
                    left,
                    mr.top + m.temporary_document_top - s.scroll,
                    right,
                    mr.top + m.temporary_document_top + m.temporary_document_height - s.scroll,
                );
                context::paint_temporary_document(list, card_rect, card, i, s.hover_hit, p);
            }
            if !m.streaming && s.hover_message == Some(i) {
                for (r, action) in lay.message_buttons(i, s.scroll) {
                    let btn_hovered = s.hover_hit == Some(Hit::Message(i, action));
                    let disabled = action == MessageAction::Delete && s.is_streaming();
                    let fill = if btn_hovered && !disabled {
                        p.hover_background()
                    } else {
                        p.surface
                    };
                    let border = if btn_hovered && !disabled {
                        if action == MessageAction::Delete {
                            theme::mix(p.danger, p.border, 0.45)
                        } else {
                            p.selection_border()
                        }
                    } else {
                        p.border
                    };
                    list.rounded_rect(r, theme::RADIUS_CONTROL, fill);
                    list.rounded_border(r, theme::RADIUS_CONTROL, border);
                    let icon = match action {
                        MessageAction::Mount => Icon::LINK2,
                        MessageAction::Copy => Icon::COPY,
                        MessageAction::Delete => Icon::TRASH2,
                        MessageAction::Insert => Icon::CROSSHAIR,
                    };
                    let label = super::message_action_label(action);
                    let color = if disabled {
                        theme::mix(p.muted, p.surface, 0.45)
                    } else if btn_hovered && action == MessageAction::Delete {
                        p.danger
                    } else if btn_hovered {
                        p.foreground
                    } else {
                        theme::mix(p.muted, p.foreground, 0.25)
                    };
                    list.icon_centered(
                        Rect::new(r.left + 6.0, r.top, r.left + 20.0, r.bottom),
                        icon,
                        14.0,
                        color,
                    );
                    let text_rect = Rect::new(r.left + 24.0, r.top, r.right - 6.0, r.bottom);
                    if !text_rect.is_empty() {
                        list.push_clip(text_rect);
                        list.text(
                            text_rect,
                            text::ellipsize(label, TextStyle::Small, text_rect.width()),
                            TextStyle::Small,
                            color,
                        );
                        list.pop_clip();
                    }
                }
            }
            if let Some(fu) = &m.follow_up {
                let container = Rect::new(
                    left,
                    mr.top + fu.top - s.scroll,
                    right,
                    mr.top + fu.top + fu.height - s.scroll,
                );
                let radius = super::card_radius();
                list.rounded_rect(
                    container,
                    radius,
                    theme::mix(p.surface_muted, p.surface, 0.5),
                );
                list.rounded_border(container, radius, p.border);
                let title_rect = Rect::new(
                    container.left + 12.0,
                    container.top + 7.0,
                    container.right - 12.0,
                    container.top + 24.0,
                );
                list.text(
                    title_rect,
                    tr("ui.assistant.follow_up.title"),
                    TextStyle::Caption,
                    p.muted,
                );
                for (q_idx, (btn_rect, text)) in fu.buttons.iter().enumerate() {
                    let r = Rect::new(
                        container.left + 12.0 + btn_rect.left,
                        container.top + 26.0 + btn_rect.top,
                        container.left + 12.0 + btn_rect.right,
                        container.top + 26.0 + btn_rect.bottom,
                    );
                    let is_hovered = s.hover_hit == Some(Hit::FollowUpQuestion(i, q_idx));
                    let btn_bg = if is_hovered {
                        p.surface_elevated
                    } else {
                        p.surface
                    };
                    list.rounded_rect(r, theme::RADIUS_CONTROL, btn_bg);
                    list.rounded_border(
                        r,
                        theme::RADIUS_CONTROL,
                        if is_hovered { p.accent } else { p.border },
                    );
                    let text_rect =
                        Rect::new(r.left + 10.0, r.top + 5.0, r.right - 10.0, r.bottom - 5.0);
                    paint_wrapped_text(list, text, text_rect, TextStyle::Small, p.foreground, None);
                }
            }
            if m.streaming {
                let cx = (left + m.body.tail.0 + 2.0).min(right - 2.0);
                let cy = body_top + m.body.tail.1;
                list.rect(Rect::new(cx, cy + 3.0, cx + 2.0, cy + lh - 3.0), p.accent);
            }
            if i + 1 < lay.messages.len() {
                list.hline(
                    mr.left + MSG_PAD_X,
                    mr.right - MSG_PAD_X,
                    top + m.height - 1.0,
                    p.border,
                );
            }
        }
    }
    if let Some(r) = lay.rect_of(Hit::ScrollToBottom) {
        let fill = if s.hover_hit == Some(Hit::ScrollToBottom) {
            p.accent_subtle()
        } else {
            p.surface_elevated
        };
        list.rounded_rect(r, theme::RADIUS_CONTROL, fill);
        list.rounded_border(r, theme::RADIUS_CONTROL, p.border_strong());
        list.icon_centered(
            Rect::new(r.left + 8.0, r.top, r.left + 28.0, r.bottom),
            Icon::CHEVRON_DOWN,
            13.0,
            p.accent_text(),
        );
        list.text(
            Rect::new(r.left + 32.0, r.top, r.right - 8.0, r.bottom),
            tr("ui.assistant.scroll_to_bottom"),
            TextStyle::Tiny,
            p.accent_text(),
        );
    }
    list.pop_clip();

    // 独立工作区导航轨（窄面板宽度下隐藏）。每条横线对应一条可见消息；
    // 悬停预览会浮在正文上方，不为它额外压缩聊天宽度。
    if let Some(nav) = lay.navigation_rect {
        list.rect(nav, p.surface);
        list.vline(nav.left, nav.top, nav.bottom, p.border);
        let navigation_messages = s.visible_messages();
        let navigation_viewport = Rect::new(
            nav.left + 4.0,
            nav.top + 8.0,
            nav.right - 4.0,
            nav.bottom - 8.0,
        );
        list.push_clip(navigation_viewport);
        let active_nav_index = lay.entries.iter().find_map(|(_, hit)| {
            if let Hit::NavigateMessage(idx) = hit {
                if lay.messages.get(*idx).is_some_and(|m| {
                    mr.top + m.top <= mr.bottom + s.scroll
                        && mr.top + m.top + m.height >= mr.top + s.scroll
                }) {
                    return Some(*idx);
                }
            }
            None
        });
        for (r, hit) in &lay.entries {
            let Hit::NavigateMessage(index) = hit else {
                continue;
            };
            let row = *r;
            let active = Some(*index) == active_nav_index;
            let hovered = s.hover_hit == Some(*hit);
            if active || hovered {
                let fill = p.selection_background();
                list.rounded_rect(
                    row,
                    theme::RADIUS_SMALL,
                    if hovered {
                        theme::mix(p.foreground, fill, 0.04)
                    } else {
                        fill
                    },
                );
            }
            let (role, text) = navigation_messages
                .get(*index)
                .map(|(role, text)| (role.as_str(), text.as_str()))
                .unwrap_or(("assistant", ""));
            let first = text
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let width = row.width() - 8.0;
            let ratio = (first.chars().count() as f32 / 48.0).clamp(0.28, 0.95);
            let line_color = if active {
                p.accent
            } else if role == "user" {
                theme::mix(p.foreground, p.surface, 0.32)
            } else {
                p.border
            };
            let line_y = row.top + row.height() * 0.5;
            list.hline(
                row.left + 4.0,
                row.left + 4.0 + width * ratio,
                line_y,
                line_color,
            );
        }
        list.pop_clip();
        if let Some(Hit::NavigateMessage(index)) = s.hover_hit {
            if let (Some(row), Some((role, content))) = (
                lay.rect_of(Hit::NavigateMessage(index)),
                navigation_messages.get(index),
            ) {
                let preview_w = 320.0_f32.min((nav.left - area.left - 24.0).max(180.0));
                let preview_h = 104.0;
                let left = (nav.left - preview_w - 10.0).max(area.left + 8.0);
                let top = (row.top + row.height() * 0.5 - preview_h * 0.5).clamp(
                    lay.messages_rect.top + 8.0,
                    (lay.messages_rect.bottom - preview_h - 8.0).max(lay.messages_rect.top + 8.0),
                );
                let preview = Rect::from_size(left, top, preview_w, preview_h);
                list.rounded_rect(preview, theme::RADIUS_DIALOG, p.surface);
                list.rounded_border(preview, theme::RADIUS_DIALOG, p.border);
                list.text(
                    Rect::new(
                        preview.left + 12.0,
                        preview.top + 8.0,
                        preview.right - 12.0,
                        preview.top + 26.0,
                    ),
                    if role == "user" {
                        tr("ui.assistant.role.user")
                    } else {
                        tr("ui.assistant.role.assistant")
                    },
                    TextStyle::Caption,
                    p.accent_text(),
                );
                for (line_index, line) in content
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .take(3)
                    .enumerate()
                {
                    let top = preview.top + 30.0 + line_index as f32 * 19.0;
                    list.text(
                        Rect::new(preview.left + 12.0, top, preview.right - 12.0, top + 18.0),
                        context::single_line_preview(
                            line,
                            TextStyle::Caption,
                            preview.width() - 24.0,
                        ),
                        TextStyle::Caption,
                        if line_index == 0 {
                            p.foreground
                        } else {
                            p.muted
                        },
                    );
                }
            }
        }
    }

    // ── 一体化输入卡片容器（待发送附件、编辑器、底部工具栏、发送按钮） ──
    let chat_right = lay.messages_rect.right;
    let chat_area = Rect::new(lay.messages_rect.left, area.top, chat_right, area.bottom);
    let wrapper = lay.composer_rect.unwrap_or_else(|| {
        Rect::new(
            area.left + INPUT_PAD_X,
            area.bottom - 100.0,
            chat_right - INPUT_PAD_X,
            area.bottom - INPUT_PAD_BOTTOM,
        )
    });

    list.rect(
        Rect::new(area.left, wrapper.top - 6.0, chat_right, area.bottom),
        p.surface,
    );

    if let Some(ro) = &s.external_read_only {
        list.rounded_rect(wrapper, theme::RADIUS_DIALOG, p.surface_muted);
        list.rounded_border(wrapper, theme::RADIUS_DIALOG, p.border);
        list.icon_centered(
            Rect::new(
                wrapper.left + 10.0,
                wrapper.top,
                wrapper.left + 28.0,
                wrapper.bottom,
            ),
            Icon::EYE,
            14.0,
            p.accent_text(),
        );
        let buttons_left = lay
            .rect_of(Hit::ExternalFooterRefresh)
            .map_or(wrapper.right - 12.0, |r| r.left - 10.0);
        let status_text = if ro.source_summary.trim().is_empty() {
            mochi_i18n::message(
                "ui.assistant.overlays.read_only_footer_default",
                &[("agent", ro.agent_name.clone())],
            )
        } else {
            mochi_i18n::message(
                "ui.assistant.overlays.read_only_footer_source",
                &[("source", ro.source_summary.clone())],
            )
        };
        if buttons_left > wrapper.left + 36.0 {
            list.text(
                Rect::new(
                    wrapper.left + 32.0,
                    wrapper.top,
                    buttons_left,
                    wrapper.bottom,
                ),
                text::ellipsize(
                    &status_text,
                    TextStyle::Caption,
                    (buttons_left - wrapper.left - 32.0).max(40.0),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
        for (hit, icon, label) in [
            (
                Hit::ExternalFooterRefresh,
                Icon::REFRESH_CW,
                tr("ui.assistant.overlays.refresh_logs"),
            ),
            (
                Hit::ExternalFooterSettings,
                Icon::SLIDERS_HORIZONTAL,
                tr("ui.assistant.overlays.path_settings"),
            ),
        ] {
            if let Some(btn) = lay.rect_of(hit) {
                let hovered = s.hover_hit == Some(hit);
                list.rounded_rect(
                    btn,
                    theme::RADIUS_CONTROL,
                    if hovered {
                        p.hover_background()
                    } else {
                        p.surface
                    },
                );
                list.rounded_border(btn, theme::RADIUS_CONTROL, p.border);
                list.icon_centered(
                    Rect::new(btn.left + 6.0, btn.top, btn.left + 22.0, btn.bottom),
                    icon,
                    12.0,
                    if hovered { p.foreground } else { p.muted },
                );
                list.text(
                    Rect::new(btn.left + 24.0, btn.top, btn.right - 6.0, btn.bottom),
                    label,
                    TextStyle::Tiny,
                    if hovered { p.foreground } else { p.muted },
                );
            }
        }
    } else {
        list.rounded_rect(wrapper, theme::RADIUS_DIALOG, p.surface);
        // 聚焦时不画强调色选中框；边框只略微加深，配合闪烁的插入符表明焦点。
        list.rounded_border(
            wrapper,
            theme::RADIUS_DIALOG,
            if focused {
                theme::mix(p.foreground, p.border, 0.35)
            } else {
                p.border
            },
        );

        // 1. 上下文附件徽章区
        if !s.pending_selections.is_empty() {
            context::paint_selection_chips(
                list,
                &s.pending_selections,
                Rect::new(wrapper.left + 10.0, 0.0, wrapper.right - 10.0, 0.0),
                wrapper.top + 8.0,
                true,
                p,
            );
        }
        let selection_h = pending_selection_height(s, chat_area);
        let image_top = wrapper.top + 8.0 + selection_h;
        for (i, r) in pending_rects(s, chat_area, image_top)
            .into_iter()
            .enumerate()
        {
            list.push_clip(r);
            if let Some(preview) = s.image_previews.get(&s.pending_images[i]) {
                let scale = (56.0 / preview.width).max(56.0 / preview.height);
                let w = preview.width * scale;
                let h = preview.height * scale;
                list.image_thumbnail(
                    Rect::from_size(r.left + (56.0 - w) / 2.0, r.top + (56.0 - h) / 2.0, w, h),
                    &preview.path,
                    tr("ui.assistant.image"),
                );
            } else {
                list.text(r, tr("ui.assistant.image"), TextStyle::Small, p.muted);
            }
            list.pop_clip();
            list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
            if let Some(close) = lay.rect_of(Hit::RemoveImage(i)) {
                let center_x = (close.left + close.right) * 0.5;
                let center_y = (close.top + close.bottom) * 0.5;
                let visual = Rect::from_size(center_x - 9.0, center_y - 9.0, 18.0, 18.0);
                list.rounded_rect_alpha(visual, 9.0, 0, 0.55);
                list.icon_centered(visual, Icon::X, 12.0, 0xffffff);
            }
        }
        if let Some(clip) = lay.files_viewport {
            let images_h = pending_height(s, chat_area);
            let files_top = image_top + images_h;
            list.push_clip(clip);
            for (i, r) in crate::ui::ai_images::file_rects(s, chat_area, files_top)
                .into_iter()
                .enumerate()
            {
                let is_hover = s.hover_hit == Some(Hit::OpenFile(i))
                    || s.hover_hit == Some(Hit::RemoveFile(i));
                list.rounded_rect(
                    r,
                    theme::RADIUS_CONTROL,
                    if is_hover {
                        p.surface_muted
                    } else {
                        p.background
                    },
                );
                list.rounded_border(r, theme::RADIUS_CONTROL, p.border);
                let name = s.pending_files[i]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                list.text_aligned(
                    Rect::new(r.left + 10.0, r.top, r.right - 30.0, r.bottom),
                    context::single_line_preview(
                        &name,
                        TextStyle::Caption,
                        (r.width() - 40.0).max(0.0),
                    ),
                    TextStyle::Caption,
                    p.foreground,
                    Align::Leading,
                );
                list.icon_centered(
                    Rect::new(r.right - 24.0, r.top, r.right, r.bottom),
                    Icon::X,
                    14.0,
                    if s.hover_hit == Some(Hit::RemoveFile(i)) {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
            }
            list.pop_clip();
            for (hit, icon) in [
                (Hit::FilesBack, Icon::CHEVRON_LEFT),
                (Hit::FilesForward, Icon::CHEVRON_RIGHT),
            ] {
                if let Some(r) = lay.rect_of(hit) {
                    list.icon_centered(r, icon, 14.0, p.muted);
                }
            }
        }

        let has_pending = !s.pending_selections.is_empty()
            || !s.pending_images.is_empty()
            || !s.pending_files.is_empty();
        if has_pending {
            if let Some(input_r) = lay.rect_of(Hit::Input) {
                list.hline(
                    wrapper.left + 8.0,
                    wrapper.right - 8.0,
                    input_r.top - 4.0,
                    theme::mix(p.border, p.surface, 0.4),
                );
            }
        }

        // 2. 多行编辑器
        if let Some(r) = lay.rect_of(Hit::Input) {
            let mut f = s.input.clone();
            f.paint_multiline_with_look(list, r, focused, p, FieldLook::bare());
        }

        // 3. 底部集成工具栏
        if let Some(send_r) = lay.rect_of(Hit::Send) {
            list.hline(
                wrapper.left + 8.0,
                wrapper.right - 8.0,
                send_r.top - 4.0,
                theme::mix(p.border, p.surface, 0.6),
            );
        }

        if let Some(r) = lay.rect_of(Hit::AgentPicker) {
            let is_hover = s.hover_hit == Some(Hit::AgentPicker);
            if is_hover {
                list.hover_fill(r, 6.0, p);
            }
            list.text_aligned(
                Rect::new(r.left + 8.0, r.top, r.right - 20.0, r.bottom),
                context::single_line_preview(
                    displayed_agent_name(s),
                    TextStyle::Caption,
                    (r.width() - 28.0).max(0.0),
                ),
                TextStyle::Caption,
                if is_hover { p.foreground } else { p.muted },
                Align::Leading,
            );
            list.icon_centered(
                Rect::new(r.right - 18.0, r.top, r.right - 4.0, r.bottom),
                Icon::CHEVRON_DOWN,
                11.0,
                p.muted,
            );
        }

        if let (Some(r_app), Some(r_auto)) = (
            lay.rect_of(Hit::ApproveMode),
            lay.rect_of(Hit::AutomaticMode),
        ) {
            let seg_r = Rect::new(r_app.left, r_app.top, r_auto.right, r_app.bottom);
            list.rounded_rect(seg_r, 5.0, theme::mix(p.surface_muted, p.surface, 0.6));
            let is_auto = s.automatic_edits;
            let active_r = if is_auto { r_auto } else { r_app };
            list.rounded_rect(active_r, 4.0, p.surface);
            list.rounded_border(active_r, 4.0, p.border);
            list.text_aligned(
                r_app,
                tr("ui.assistant.mode.approve"),
                TextStyle::Caption,
                if !is_auto { p.foreground } else { p.muted },
                Align::Center,
            );
            list.text_aligned(
                r_auto,
                tr("ui.assistant.mode.automatic"),
                TextStyle::Caption,
                if is_auto { p.foreground } else { p.muted },
                Align::Center,
            );
        }

        if let Some(r) = lay.rect_of(Hit::AttachFiles) {
            let is_hover = s.hover_hit == Some(Hit::AttachFiles);
            if is_hover {
                list.hover_fill(r, 5.0, p);
            }
            list.icon_centered(
                r,
                Icon::PAPERCLIP,
                15.0,
                if is_hover { p.foreground } else { p.muted },
            );
        }

        action(list, Hit::Settings, Icon::SETTINGS, s.show_gear);

        if let Some(r) = lay.rect_of(Hit::MountSession) {
            let enabled = s.active.as_ref().is_some_and(|c| !c.messages.is_empty());
            let is_hover = s.hover_hit == Some(Hit::MountSession) && enabled;
            if is_hover {
                list.hover_fill(r, 5.0, p);
            }
            if r.width() >= 50.0 {
                list.text_aligned(
                    r,
                    tr("ui.assistant.action.mount_session"),
                    TextStyle::Caption,
                    if enabled {
                        if is_hover {
                            p.accent_text()
                        } else {
                            p.muted
                        }
                    } else {
                        theme::mix(p.muted, p.surface, 0.4)
                    },
                    Align::Center,
                );
            } else {
                list.icon_centered(
                    r,
                    Icon::LINK,
                    13.0,
                    if enabled {
                        if is_hover {
                            p.accent_text()
                        } else {
                            p.muted
                        }
                    } else {
                        theme::mix(p.muted, p.surface, 0.4)
                    },
                );
            }
        }

        if let (Some(r_auto), Some(send_r)) =
            (lay.rect_of(Hit::AutomaticMode), lay.rect_of(Hit::Send))
        {
            let left = lay
                .rect_of(Hit::MountSession)
                .or_else(|| lay.rect_of(Hit::AttachFiles))
                .map(|r| r.right)
                .unwrap_or(r_auto.right)
                + 8.0;
            let right = send_r.left - 8.0;
            if right > left + 30.0 && !s.loaded_skills.is_empty() {
                list.text(
                    Rect::new(left, send_r.top, right, send_r.bottom),
                    context::single_line_preview(
                        &msg(
                            "ui.assistant.skills.loaded",
                            &[("skills", s.loaded_skills.join(", "))],
                        ),
                        TextStyle::Caption,
                        right - left,
                    ),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }

        if let Some(r) = lay.rect_of(Hit::Send) {
            let enabled = !s.voice_busy
                && (s.voice_recording
                    || s.is_streaming()
                    || !s.input.text().trim().is_empty()
                    || !s.pending_images.is_empty()
                    || !s.pending_files.is_empty()
                    || !s.pending_selections.is_empty());
            let start = list.cmds().len();
            list.glass_button(r, 7.0, p, enabled && s.hover_hit == Some(Hit::Send));
            list.icon_centered(
                r,
                if s.voice_recording {
                    Icon::SEND
                } else if s.is_streaming() {
                    Icon::SQUARE
                } else {
                    Icon::SEND
                },
                14.0,
                p.button_foreground(),
            );
            if !enabled {
                list.fade_since(start, r, 0.45);
            }
        }
        voice_paint::paint_controls(list, s, lay, p);
        voice_paint::paint_status(list, s, wrapper, p);
    }

    // ── 会话弹层 ──
    if s.show_conversations && s.external_read_only.is_none() {
        if let Some(pop) = lay.popover {
            list.rounded_rect(pop, 10.0, p.surface);
            list.rounded_border(pop, 10.0, p.border);
            list.text_run(
                Rect::new(
                    pop.left + 12.0,
                    pop.top + 6.0,
                    pop.right - 48.0,
                    pop.top + 34.0,
                ),
                tr("ui.assistant.sessions.title"),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            if let Some(r) = lay.rect_of(Hit::PopoverNew) {
                list.icon_centered(r, Icon::PLUS, 14.0, p.muted);
            }
            let sessions = s.sorted_sessions();
            if sessions.is_empty() {
                list.text_aligned(
                    Rect::new(pop.left, pop.top + 44.0, pop.right, pop.top + 84.0),
                    tr("ui.assistant.sessions.empty"),
                    TextStyle::Caption,
                    p.muted,
                    Align::Center,
                );
            }
            let viewport = lay.conversations_viewport.unwrap_or(pop);
            list.push_clip(viewport);
            for &(i, r) in &lay.conversation_rows {
                let Some(meta) = sessions.get(i) else {
                    continue;
                };
                let active = s.active.as_ref().map(|c| c.id == meta.id).unwrap_or(false);
                if active {
                    list.rounded_rect(r, 6.0, p.selection_background());
                }
                list.icon_centered(
                    Rect::new(r.left + 8.0, r.top, r.left + 22.0, r.bottom),
                    Icon::MESSAGE_SQUARE,
                    14.0,
                    if active { p.accent_text() } else { p.muted },
                );
                list.text(
                    Rect::new(r.left + 30.0, r.top + 6.0, r.right - 36.0, r.top + 26.0),
                    context::single_line_preview(&meta.title, TextStyle::Label, r.width() - 70.0),
                    TextStyle::Label,
                    p.foreground,
                );
                list.text(
                    Rect::new(r.left + 30.0, r.top + 26.0, r.right - 36.0, r.top + 42.0),
                    crate::ui::panels::format_time(meta.updated_at),
                    TextStyle::Caption,
                    p.muted,
                );
                let d = Rect::new(r.right - 32.0, r.top + 12.0, r.right - 8.0, r.top + 36.0);
                list.icon_centered(d, Icon::X, 12.0, p.muted);
            }
            if lay.conversations_max_scroll > 0.0 {
                let height = (viewport.height() * viewport.height()
                    / (viewport.height() + lay.conversations_max_scroll))
                    .max(16.0)
                    .min(viewport.height());
                let top = viewport.top
                    + (viewport.height() - height)
                        * ScrollState::from_max(lay.conversations_max_scroll)
                            .clamp(s.conversations_scroll)
                        / lay.conversations_max_scroll;
                list.rounded_rect(
                    Rect::new(viewport.right - 3.0, top, viewport.right, top + height),
                    1.5,
                    p.muted,
                );
            }
            list.pop_clip();
        }
    }
    if let Some(menu) = &lay.gear_actions {
        gear_menu::paint(list, menu, s, p);
    }
    overlays::paint(list, s, lay, p);
    // tooltip 文本刻意延迟到所有面板画完之后再画，保证提示位于
    // 消息/输入裁剪之上，并跟随 root 在指针移动期间维护的同一语义命中。
    paint_hovered_control_tooltips(list, area, s, lay, p);
    list.pop_clip();
}
