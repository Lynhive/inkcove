//! 主会话窗绘制：
//! 支持短句多气泡流、网页链接卡片、墨池文件跳转卡片、日程联动卡片、记忆沉淀提示条、
//! 消息撤回与「重新编辑」、以及工作区墨池文档卡片选择器。

use std::path::Path;

use mochi_core::peers::{ConversationKind, PeerMessageType};

use crate::ui::draw::{Align, DrawList, Elevation, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::surfaces::{self, ButtonTone};
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::TextField;

use super::{
    clean_status_label, format_short_time, oc_studio_paint, paint_avatar_badge, paint_icon_badge,
    paint_pill_badge, paint_thin_scrollbar, paint_well_multiline, paint_well_singleline,
    panels_paint, roles_paint, MainHit, MainLayout, PersonaConfigForm, RightDrawer, SidebarTab,
    ViewContext,
};

pub fn wrap_lines(content: &str, style: TextStyle, max_width: f32) -> Vec<String> {
    let limit = max_width.max(48.0);
    let mut lines = Vec::new();
    for raw_para in content.split('\n') {
        if raw_para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for ch in raw_para.chars() {
            let is_closing_punct = matches!(
                ch,
                '，' | '。'
                    | '？'
                    | '！'
                    | '、'
                    | '；'
                    | '：'
                    | '）'
                    | '】'
                    | '」'
                    | ','
                    | '.'
                    | '?'
                    | '!'
                    | ')'
            );
            current.push(ch);
            let allowance = if is_closing_punct {
                limit + 10.0
            } else {
                limit
            };
            if text::measure(&current, style) > allowance && current.chars().count() > 1 {
                let popped = current.pop().unwrap();
                lines.push(std::mem::take(&mut current));
                current.push(popped);
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[allow(clippy::too_many_arguments)]
pub fn paint_main_view(
    list: &mut DrawList,
    area: Rect,
    composer: &mut TextField,
    composer_focused: bool,
    sticker_search: &mut TextField,
    sticker_search_focused: bool,
    config_form: Option<&mut PersonaConfigForm>,
    focused_config_slot: Option<usize>,
    ctx: &ViewContext<'_>,
    now_ms: i64,
    p: &Palette,
) -> MainLayout {
    let mut out = MainLayout::default();
    if area.is_empty() {
        return out;
    }

    match ctx.tab {
        SidebarTab::Contacts => {
            roles_paint::paint_roles_page(
                list,
                area,
                config_form,
                focused_config_slot,
                ctx,
                now_ms,
                p,
                &mut out,
            );
            return out;
        }
        SidebarTab::Moments => {
            panels_paint::paint_moments_page(list, area, ctx, now_ms, p, &mut out);
            return out;
        }
        SidebarTab::Simulator => {
            panels_paint::paint_simulator_page(list, area, ctx, p, &mut out);
            return out;
        }
        SidebarTab::Chats => {}
    }

    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.background);

    // 无实例化对话时的引导界面
    let Some(conv) = ctx
        .active_conv_id
        .and_then(|id| ctx.conversations.iter().find(|c| c.id == id))
        .or_else(|| ctx.conversations.first())
    else {
        let card_w = (area.width() - 64.0).clamp(300.0, 500.0);
        let card_h = 210.0;
        let card = Rect::from_size(
            area.left + (area.width() - card_w) * 0.5,
            area.top + (area.height() - card_h) * 0.42,
            card_w,
            card_h,
        );
        surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
        let icon_r = Rect::from_size(
            card.left + (card_w - 44.0) * 0.5,
            card.top + 26.0,
            44.0,
            44.0,
        );
        paint_icon_badge(list, icon_r, Icon::MESSAGE_SQUARE, 20.0, p.accent, p);
        list.text_run(
            Rect::new(
                card.left + 20.0,
                icon_r.bottom + 14.0,
                card.right - 20.0,
                icon_r.bottom + 40.0,
            ),
            mochi_i18n::pick("暂无对话", "No Conversations"),
            TextStyle::Large,
            p.foreground,
            Align::Center,
            Emphasis::Bold,
        );
        let go_btn = Rect::from_size(
            card.left + (card_w - 232.0) * 0.5,
            card.bottom - 56.0,
            232.0,
            36.0,
        );
        surfaces::page_button(
            list,
            go_btn,
            Some(Icon::ARROW_RIGHT),
            mochi_i18n::pick("去「角色」页开启对话", "Go to Characters"),
            ButtonTone::SolidAccent,
            ctx.hovered_hit == Some(&MainHit::SwitchToRolesTab),
            false,
            p,
        );
        out.entries.push((go_btn, MainHit::SwitchToRolesTab));
        list.pop_clip();
        return out;
    };

    // 若右侧拉出了「记忆与书桌」或「实例微调」，切出右侧独立抽屉列
    let mut chat_area = area;
    if ctx.drawer != RightDrawer::None && area.width() > 620.0 {
        let target_w = if ctx.drawer == RightDrawer::PersonaConfig {
            428.0f32.min(area.width() * 0.48)
        } else {
            372.0f32.min(area.width() * 0.44)
        };
        let drawer_rect = Rect::new(area.right - target_w, area.top, area.right, area.bottom);
        chat_area.right = drawer_rect.left;
        out.drawer_area = drawer_rect;
        match ctx.drawer {
            RightDrawer::SideDesk => {
                panels_paint::paint_side_desk(list, drawer_rect, ctx, p, &mut out);
            }
            RightDrawer::PersonaConfig => {
                if let Some(form) = config_form {
                    oc_studio_paint::paint_persona_drawer(
                        list,
                        drawer_rect,
                        form,
                        focused_config_slot,
                        ctx,
                        p,
                        &mut out,
                    );
                }
            }
            RightDrawer::None => {}
        }
    }

    // ── 1. 顶部会话栏（56px）──
    let header = Rect::new(
        chat_area.left,
        chat_area.top,
        chat_area.right,
        chat_area.top + 56.0,
    );
    list.rect(header, p.surface_elevated);
    list.hline(header.left, header.right, header.bottom - 1.0, p.border);

    let raw_primary = ctx.agent_map.get(&conv.blueprint_agent_id).or_else(|| {
        conv.member_agent_ids
            .first()
            .and_then(|id| ctx.agent_map.get(id))
    });
    let eff_holder = raw_primary.map(|bp| conv.effective_agent(bp));
    let primary_agent = eff_holder.as_ref();

    let header_av = Rect::from_size(header.left + 16.0, header.top + 11.0, 34.0, 34.0);
    let (h_av, h_col, h_awake) = if conv.kind == ConversationKind::Group {
        ("group_squad", 0x6366F1, None)
    } else if let Some(ag) = primary_agent {
        let av = if !conv.instance_avatar.trim().is_empty() {
            conv.instance_avatar.as_str()
        } else {
            ag.avatar_preset.as_str()
        };
        (av, ag.accent_color, Some(!ag.status_badge.contains("睡")))
    } else {
        (conv.instance_avatar.as_str(), p.accent, Some(true))
    };
    paint_avatar_badge(list, header_av, h_av, h_col, h_awake, p);

    let title_x = header_av.right + 12.0;
    let btns_left = (header.right - 196.0).max(title_x + 80.0);
    list.text_run(
        Rect::new(
            title_x,
            header.top + 8.0,
            btns_left - 8.0,
            header.top + 30.0,
        ),
        text::ellipsize(
            &conv.title,
            TextStyle::Body16,
            (btns_left - title_x - 8.0).max(40.0),
        ),
        TextStyle::Body16,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let (sub_text, sub_color) = if let Some(typing_name) = ctx.typing_agent_name {
        (
            if conv.kind == ConversationKind::Group {
                format!(
                    "{} {}",
                    typing_name,
                    mochi_i18n::text("ui.peers.header.typing")
                )
            } else {
                mochi_i18n::text("ui.peers.header.typing").to_owned()
            },
            0x10B981,
        )
    } else if ctx.debouncing_listen {
        (
            mochi_i18n::text("ui.peers.header.listening").to_owned(),
            p.accent_text(),
        )
    } else if conv.kind == ConversationKind::Group {
        (
            mochi_i18n::message(
                "ui.peers.header.group_members",
                &[("count", (conv.member_agent_ids.len() + 1).to_string())],
            ),
            p.muted,
        )
    } else if let Some(ag) = primary_agent {
        let status = clean_status_label(&ag.status_badge);
        let cond_tag = conv
            .initial_conditions
            .first()
            .map(|c| format!(" · {}: {}", c.label, c.value))
            .unwrap_or_default();
        (format!("{}{}", status, cond_tag), p.muted)
    } else {
        (String::new(), p.muted)
    };
    list.text(
        Rect::new(
            title_x,
            header.top + 31.0,
            btns_left - 8.0,
            header.bottom - 6.0,
        ),
        text::ellipsize(
            &sub_text,
            TextStyle::Tiny,
            (btns_left - title_x - 8.0).max(40.0),
        ),
        TextStyle::Tiny,
        sub_color,
    );

    let mut bx = header.right - 14.0;
    let header_btns: &[(Icon, &str, MainHit, bool)] = &[
        (
            Icon::SLIDERS_HORIZONTAL,
            mochi_i18n::text("ui.peers.action.persona_card"),
            MainHit::TogglePersonaDrawer,
            ctx.drawer == RightDrawer::PersonaConfig,
        ),
        (
            Icon::COLUMNS,
            mochi_i18n::text("ui.peers.action.side_desk"),
            MainHit::ToggleSideDesk,
            ctx.drawer == RightDrawer::SideDesk,
        ),
        (
            Icon::SPARKLES,
            mochi_i18n::text("ui.peers.action.proactive_poke"),
            MainHit::TriggerCruiser,
            false,
        ),
        (
            Icon::BELL,
            if conv.is_muted {
                mochi_i18n::text("ui.peers.action.unmute")
            } else {
                mochi_i18n::text("ui.peers.action.mute")
            },
            MainHit::ToggleMute,
            conv.is_muted,
        ),
        (
            Icon::PIN,
            if conv.is_pinned {
                mochi_i18n::text("ui.peers.action.unpin")
            } else {
                mochi_i18n::text("ui.peers.action.pin")
            },
            MainHit::TogglePin,
            conv.is_pinned,
        ),
    ];
    for (icon, _tip, hit, active) in header_btns {
        let btn = Rect::from_size(bx - 30.0, header.top + 13.0, 30.0, 30.0);
        let hovered = ctx.hovered_hit == Some(hit);
        if *active {
            surfaces::button(
                list,
                btn,
                Some(*icon),
                "",
                ButtonTone::Primary,
                hovered,
                false,
                p,
            );
        } else {
            if hovered {
                list.hover_fill(btn, 4.0, p);
            }
            list.icon_centered(
                btn,
                *icon,
                15.0,
                if hovered { p.foreground } else { p.muted },
            );
        }
        out.entries.push((btn, hit.clone()));
        bx -= 34.0;
    }

    // ── 2. 底部输入撰写区几何 ──
    let quote_h = if ctx.quote_msg.is_some() { 30.0 } else { 0.0 };
    let comp_h = 128.0 + quote_h;
    let comp_box = Rect::new(
        chat_area.left,
        (chat_area.bottom - comp_h).max(header.bottom),
        chat_area.right,
        chat_area.bottom,
    );

    // ── 3. 中间气泡与富媒体卡片流 ──
    let msg_area = Rect::new(chat_area.left, header.bottom, chat_area.right, comp_box.top);
    out.messages_area = msg_area;
    list.push_clip(msg_area);
    list.surface(msg_area, p.background);

    let max_bubble_w = (msg_area.width() * 0.64).clamp(190.0, 480.0);
    let mut my = msg_area.top + 16.0 - ctx.messages_scroll;
    let mut prev_ts = 0i64;
    let dark = theme::is_dark(p);

    for msg in ctx.messages {
        if msg.created_at - prev_ts > 6 * 60_000 {
            let ts_label = format_short_time(msg.created_at, now_ms);
            if !ts_label.is_empty() {
                let tw = text::measure(&ts_label, TextStyle::Tiny) + 18.0;
                let tr =
                    Rect::from_size(msg_area.left + (msg_area.width() - tw) * 0.5, my, tw, 20.0);
                if tr.bottom > msg_area.top && tr.top < msg_area.bottom {
                    list.rounded_rect_alpha(tr, 4.0, p.foreground, if dark { 0.09 } else { 0.05 });
                    list.text_aligned(tr, ts_label, TextStyle::Tiny, p.muted, Align::Center);
                }
                my += 30.0;
            }
            prev_ts = msg.created_at;
        }

        // 记忆沉淀微胶囊提示条（点击直达记忆抽屉）
        if !msg.is_recalled && msg.msg_type == PeerMessageType::MemoryNotice {
            let mw =
                (text::measure(&msg.content, TextStyle::Tiny) + 38.0).min(msg_area.width() - 36.0);
            let mr = Rect::from_size(msg_area.left + (msg_area.width() - mw) * 0.5, my, mw, 24.0);
            if mr.bottom > msg_area.top && mr.top < msg_area.bottom {
                list.rounded_rect_alpha(
                    mr,
                    4.0,
                    theme::mix(
                        p.accent,
                        if dark { p.surface_elevated } else { 0xFFFFFF },
                        if dark { 0.20 } else { 0.10 },
                    ),
                    0.95,
                );
                list.rounded_border(mr, 4.0, theme::mix(p.accent, p.border, 0.45));
                list.icon_centered(
                    Rect::from_size(mr.left + 8.0, mr.top + 4.0, 14.0, 16.0),
                    Icon::SPARKLES,
                    11.0,
                    p.accent_text(),
                );
                list.text(
                    Rect::new(
                        mr.left + 25.0,
                        mr.top + 3.0,
                        mr.right - 8.0,
                        mr.bottom - 3.0,
                    ),
                    text::ellipsize(&msg.content, TextStyle::Tiny, (mw - 33.0).max(20.0)),
                    TextStyle::Tiny,
                    p.accent_text(),
                );
                out.entries.push((mr, MainHit::ToggleSideDesk));
            }
            my += 32.0;
            continue;
        }

        // 撤回态与系统提示条
        if msg.is_recalled || msg.msg_type == PeerMessageType::SystemNudge {
            if msg.is_recalled && msg.sender_id == "user" && !msg.content.trim().is_empty() {
                let base_txt = mochi_i18n::text("ui.peers.msg.recalled_self");
                let reedit_txt = mochi_i18n::text("ui.peers.action.reedit");
                let w1 = text::measure(base_txt, TextStyle::Tiny);
                let w2 = text::measure(reedit_txt, TextStyle::Tiny);
                let total_w = w1 + w2 + 30.0;
                let sr = Rect::from_size(
                    msg_area.left + (msg_area.width() - total_w) * 0.5,
                    my,
                    total_w,
                    24.0,
                );
                if sr.bottom > msg_area.top && sr.top < msg_area.bottom {
                    list.rounded_rect_alpha(sr, 4.0, p.foreground, 0.05);
                    list.text(
                        Rect::new(sr.left + 10.0, sr.top + 3.0, sr.left + 12.0 + w1, sr.bottom),
                        base_txt,
                        TextStyle::Tiny,
                        p.muted,
                    );
                    let re_rect = Rect::new(
                        sr.left + 16.0 + w1,
                        sr.top + 2.0,
                        sr.right - 8.0,
                        sr.bottom - 2.0,
                    );
                    list.text(re_rect, reedit_txt, TextStyle::Tiny, p.accent_text());
                    out.entries
                        .push((re_rect, MainHit::ReeditMessage(msg.id.clone())));
                }
                my += 30.0;
                continue;
            }

            let sys_txt = if msg.is_recalled {
                let name = ctx
                    .agent_map
                    .get(&msg.sender_id)
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| conv.title.clone());
                mochi_i18n::message("ui.peers.msg.recalled_peer", &[("name", name)])
            } else {
                msg.content.clone()
            };
            let sw = (text::measure(&sys_txt, TextStyle::Tiny) + 24.0).min(msg_area.width() - 32.0);
            let sr = Rect::from_size(msg_area.left + (msg_area.width() - sw) * 0.5, my, sw, 22.0);
            if sr.bottom > msg_area.top && sr.top < msg_area.bottom {
                list.rounded_rect_alpha(sr, 4.0, p.foreground, 0.05);
                list.text_aligned(
                    sr,
                    text::ellipsize(&sys_txt, TextStyle::Tiny, sw - 16.0),
                    TextStyle::Tiny,
                    p.muted,
                    Align::Center,
                );
            }
            my += 30.0;
            continue;
        }

        let is_user = msg.sender_id == "user";
        let sender_agent = if conv.kind == ConversationKind::Direct {
            primary_agent.or_else(|| ctx.agent_map.get(&msg.sender_id))
        } else {
            ctx.agent_map.get(&msg.sender_id).or(primary_agent)
        };
        let show_sender_label = !is_user && conv.kind == ConversationKind::Group;
        let label_offset = if show_sender_label { 18.0 } else { 0.0 };

        let quoted = msg
            .reply_to_msg_id
            .as_ref()
            .and_then(|qid| ctx.messages.iter().find(|m| &m.id == qid));
        let quote_extra_h = if quoted.is_some() { 26.0 } else { 0.0 };

        match msg.msg_type {
            PeerMessageType::Sticker => {
                let stk = msg
                    .sticker_id
                    .as_ref()
                    .and_then(|id| ctx.sticker_map.get(id));
                let card_w = 132.0;
                let card_h = 98.0;
                let bx = if is_user {
                    msg_area.right - 58.0 - card_w
                } else {
                    msg_area.left + 58.0
                };
                let av_rect = avatar_slot_rect(msg_area, my, is_user);
                let card_rect = Rect::from_size(bx, my + label_offset, card_w, card_h);

                if card_rect.bottom > msg_area.top && av_rect.top < msg_area.bottom {
                    paint_message_avatar(list, av_rect, is_user, sender_agent, p, &mut out);
                    if let Some(stk) = stk {
                        if let Some(img_path) = stk
                            .image_path
                            .as_deref()
                            .filter(|path| Path::new(path).exists())
                        {
                            surfaces::solid_card(list, card_rect, 8.0, p);
                            list.image(
                                Rect::new(
                                    card_rect.left + 4.0,
                                    card_rect.top + 4.0,
                                    card_rect.right - 4.0,
                                    card_rect.bottom - 4.0,
                                ),
                                img_path,
                                &stk.title,
                            );
                        } else {
                            let bg = theme::mix(
                                stk.tint_color,
                                if dark { p.surface_elevated } else { 0xFFFFFF },
                                if dark { 0.22 } else { 0.14 },
                            );
                            list.elevation(card_rect, 8.0, Elevation::Card, p);
                            list.rounded_rect_alpha(card_rect, 8.0, bg, 0.96);
                            list.rounded_border(
                                card_rect,
                                8.0,
                                theme::mix(stk.tint_color, p.border, 0.45),
                            );
                            list.text_aligned(
                                Rect::new(
                                    card_rect.left,
                                    card_rect.top + 10.0,
                                    card_rect.right,
                                    card_rect.top + 54.0,
                                ),
                                &stk.glyph,
                                TextStyle::Display,
                                p.foreground,
                                Align::Center,
                            );
                            list.text_aligned(
                                Rect::new(
                                    card_rect.left + 6.0,
                                    card_rect.top + 58.0,
                                    card_rect.right - 6.0,
                                    card_rect.bottom - 6.0,
                                ),
                                &stk.caption,
                                TextStyle::Caption,
                                p.foreground,
                                Align::Center,
                            );
                        }
                    }
                    paint_bubble_quick_actions(
                        list,
                        card_rect,
                        is_user,
                        &msg.id,
                        ctx.hovered_hit,
                        p,
                        &mut out,
                    );
                }
                my += label_offset + card_h + 14.0;
            }
            PeerMessageType::LinkCard => {
                let card_w = max_bubble_w.min(368.0);
                let card_h = 100.0;
                let bx = if is_user {
                    msg_area.right - 58.0 - card_w
                } else {
                    msg_area.left + 58.0
                };
                let av_rect = avatar_slot_rect(msg_area, my, is_user);
                let card_rect = Rect::from_size(bx, my + label_offset, card_w, card_h);
                if card_rect.bottom > msg_area.top && av_rect.top < msg_area.bottom {
                    paint_message_avatar(list, av_rect, is_user, sender_agent, p, &mut out);
                    let hovered = msg.link_card.as_ref().is_some_and(|m| {
                        ctx.hovered_hit == Some(&MainHit::OpenLinkUrl(m.url.clone()))
                    });
                    surfaces::card_box(list, card_rect, 8.0, hovered, false, p);
                    list.rounded_rect(
                        Rect::new(
                            card_rect.left + 4.0,
                            card_rect.top + 10.0,
                            card_rect.left + 7.0,
                            card_rect.bottom - 10.0,
                        ),
                        1.5,
                        p.accent,
                    );
                    if let Some(meta) = &msg.link_card {
                        list.icon_centered(
                            Rect::from_size(
                                card_rect.left + 12.0,
                                card_rect.top + 10.0,
                                14.0,
                                14.0,
                            ),
                            Icon::GLOBE,
                            12.0,
                            p.accent_text(),
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 30.0,
                                card_rect.top + 8.0,
                                card_rect.right - 72.0,
                                card_rect.top + 25.0,
                            ),
                            text::ellipsize(&meta.source_name, TextStyle::Tiny, card_w - 104.0),
                            TextStyle::Tiny,
                            p.accent_text(),
                        );
                        list.icon_centered(
                            Rect::from_size(
                                card_rect.right - 24.0,
                                card_rect.top + 10.0,
                                14.0,
                                14.0,
                            ),
                            Icon::EXTERNAL_LINK,
                            12.0,
                            p.muted,
                        );
                        list.text_run(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 30.0,
                                card_rect.right - 12.0,
                                card_rect.top + 52.0,
                            ),
                            text::ellipsize(&meta.title, TextStyle::Label, card_w - 24.0),
                            TextStyle::Label,
                            p.foreground,
                            Align::Leading,
                            Emphasis::Bold,
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 54.0,
                                card_rect.right - 12.0,
                                card_rect.bottom - 8.0,
                            ),
                            text::ellipsize(&meta.summary, TextStyle::Caption, card_w - 24.0),
                            TextStyle::Caption,
                            p.muted,
                        );
                        out.entries
                            .push((card_rect, MainHit::OpenLinkUrl(meta.url.clone())));
                    }
                    paint_bubble_quick_actions(
                        list,
                        card_rect,
                        is_user,
                        &msg.id,
                        ctx.hovered_hit,
                        p,
                        &mut out,
                    );
                }
                my += label_offset + card_h + 14.0;
            }
            PeerMessageType::WorkspaceFileCard => {
                let card_w = max_bubble_w.min(378.0);
                let card_h = 104.0;
                let bx = if is_user {
                    msg_area.right - 58.0 - card_w
                } else {
                    msg_area.left + 58.0
                };
                let av_rect = avatar_slot_rect(msg_area, my, is_user);
                let card_rect = Rect::from_size(bx, my + label_offset, card_w, card_h);
                if card_rect.bottom > msg_area.top && av_rect.top < msg_area.bottom {
                    paint_message_avatar(list, av_rect, is_user, sender_agent, p, &mut out);
                    let hovered = msg.file_card.as_ref().is_some_and(|fc| {
                        ctx.hovered_hit == Some(&MainHit::OpenWorkspaceNote(fc.abs_path.clone()))
                    });
                    surfaces::card_box(list, card_rect, 8.0, hovered, false, p);
                    list.rounded_rect(
                        Rect::new(
                            card_rect.left + 4.0,
                            card_rect.top + 10.0,
                            card_rect.left + 7.0,
                            card_rect.bottom - 10.0,
                        ),
                        1.5,
                        p.accent,
                    );
                    if let Some(fc) = &msg.file_card {
                        list.icon_centered(
                            Rect::from_size(
                                card_rect.left + 12.0,
                                card_rect.top + 10.0,
                                14.0,
                                14.0,
                            ),
                            Icon::FILE_TEXT,
                            12.0,
                            p.accent_text(),
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 30.0,
                                card_rect.top + 8.0,
                                card_rect.right - 92.0,
                                card_rect.top + 25.0,
                            ),
                            text::ellipsize(
                                &format!("{} · {}", fc.file_kind, fc.rel_path),
                                TextStyle::Tiny,
                                card_w - 126.0,
                            ),
                            TextStyle::Tiny,
                            p.accent_text(),
                        );
                        paint_pill_badge(
                            list,
                            Rect::from_size(
                                card_rect.right - 84.0,
                                card_rect.top + 8.0,
                                72.0,
                                20.0,
                            ),
                            mochi_i18n::pick("跳转文档", "Open Doc"),
                            true,
                            p,
                        );
                        list.text_run(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 32.0,
                                card_rect.right - 12.0,
                                card_rect.top + 54.0,
                            ),
                            text::ellipsize(&fc.title, TextStyle::Label, card_w - 24.0),
                            TextStyle::Label,
                            p.foreground,
                            Align::Leading,
                            Emphasis::Bold,
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 56.0,
                                card_rect.right - 12.0,
                                card_rect.bottom - 8.0,
                            ),
                            text::ellipsize(&fc.excerpt, TextStyle::Caption, card_w - 24.0),
                            TextStyle::Caption,
                            p.muted,
                        );
                        out.entries
                            .push((card_rect, MainHit::OpenWorkspaceNote(fc.abs_path.clone())));
                    }
                    paint_bubble_quick_actions(
                        list,
                        card_rect,
                        is_user,
                        &msg.id,
                        ctx.hovered_hit,
                        p,
                        &mut out,
                    );
                }
                my += label_offset + card_h + 14.0;
            }
            PeerMessageType::ScheduleCard => {
                let card_w = max_bubble_w.min(350.0);
                let card_h = 88.0;
                let bx = if is_user {
                    msg_area.right - 58.0 - card_w
                } else {
                    msg_area.left + 58.0
                };
                let av_rect = avatar_slot_rect(msg_area, my, is_user);
                let card_rect = Rect::from_size(bx, my + label_offset, card_w, card_h);
                if card_rect.bottom > msg_area.top && av_rect.top < msg_area.bottom {
                    paint_message_avatar(list, av_rect, is_user, sender_agent, p, &mut out);
                    let hovered = ctx.hovered_hit == Some(&MainHit::JumpToSchedule);
                    surfaces::card_box(list, card_rect, 8.0, hovered, false, p);
                    list.rounded_rect(
                        Rect::new(
                            card_rect.left + 4.0,
                            card_rect.top + 10.0,
                            card_rect.left + 7.0,
                            card_rect.bottom - 10.0,
                        ),
                        1.5,
                        0x10B981,
                    );
                    if let Some(sc) = &msg.schedule_card {
                        list.icon_centered(
                            Rect::from_size(
                                card_rect.left + 12.0,
                                card_rect.top + 10.0,
                                14.0,
                                14.0,
                            ),
                            Icon::CALENDAR,
                            12.0,
                            0x10B981,
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 30.0,
                                card_rect.top + 8.0,
                                card_rect.right - 84.0,
                                card_rect.top + 25.0,
                            ),
                            mochi_i18n::pick("墨池日程同步", "Schedule Sync"),
                            TextStyle::Tiny,
                            0x10B981,
                        );
                        list.text_aligned(
                            Rect::new(
                                card_rect.right - 84.0,
                                card_rect.top + 8.0,
                                card_rect.right - 12.0,
                                card_rect.top + 25.0,
                            ),
                            mochi_i18n::pick("查看日程", "View"),
                            TextStyle::Tiny,
                            p.accent_text(),
                            Align::Trailing,
                        );
                        list.text_run(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 31.0,
                                card_rect.right - 12.0,
                                card_rect.top + 53.0,
                            ),
                            text::ellipsize(&sc.title, TextStyle::Label, card_w - 24.0),
                            TextStyle::Label,
                            p.foreground,
                            Align::Leading,
                            Emphasis::Bold,
                        );
                        list.text(
                            Rect::new(
                                card_rect.left + 12.0,
                                card_rect.top + 55.0,
                                card_rect.right - 12.0,
                                card_rect.bottom - 6.0,
                            ),
                            text::ellipsize(&sc.note, TextStyle::Tiny, card_w - 24.0),
                            TextStyle::Tiny,
                            p.muted,
                        );
                    }
                    out.entries.push((card_rect, MainHit::JumpToSchedule));
                    paint_bubble_quick_actions(
                        list,
                        card_rect,
                        is_user,
                        &msg.id,
                        ctx.hovered_hit,
                        p,
                        &mut out,
                    );
                }
                my += label_offset + card_h + 14.0;
            }
            _ => {
                let lines = wrap_lines(&msg.content, TextStyle::Body, max_bubble_w - 28.0);
                let line_h = TextStyle::Body.line_height().max(21.0);
                let text_w = lines
                    .iter()
                    .map(|l| text::measure(l, TextStyle::Body))
                    .fold(32.0f32, f32::max);
                let quote_w = quoted
                    .map(|qm| text::measure(&qm.content, TextStyle::Tiny).min(240.0) + 32.0)
                    .unwrap_or(0.0);
                let bubble_w = (text_w + 28.0).max(quote_w).min(max_bubble_w);
                let bubble_h = (lines.len() as f32 * line_h + 18.0 + quote_extra_h).max(38.0);

                let bx = if is_user {
                    msg_area.right - 58.0 - bubble_w
                } else {
                    msg_area.left + 58.0
                };
                let av_rect = avatar_slot_rect(msg_area, my, is_user);
                let bubble_rect = Rect::from_size(bx, my + label_offset, bubble_w, bubble_h);

                if bubble_rect.bottom > msg_area.top && av_rect.top < msg_area.bottom {
                    paint_message_avatar(list, av_rect, is_user, sender_agent, p, &mut out);
                    if show_sender_label {
                        if let Some(ag) = sender_agent {
                            list.text(
                                Rect::new(bx, my, bx + 240.0, my + 17.0),
                                format!("{} · {}", ag.name, ag.role_tag),
                                TextStyle::Tiny,
                                p.muted,
                            );
                        }
                    }

                    let fg_col = if is_user {
                        list.elevation(bubble_rect, 8.0, Elevation::Card, p);
                        list.rounded_rect_alpha(bubble_rect, 8.0, p.accent, 0.96);
                        list.rounded_border(bubble_rect, 8.0, theme::mix(0x000000, p.accent, 0.14));
                        surfaces::on_accent_color(p)
                    } else {
                        surfaces::solid_card(list, bubble_rect, 8.0, p);
                        p.foreground
                    };

                    let mut ty = bubble_rect.top + 9.0;
                    if let Some(qm) = quoted {
                        let qr = Rect::new(
                            bubble_rect.left + 12.0,
                            ty,
                            bubble_rect.right - 12.0,
                            ty + 21.0,
                        );
                        list.rounded_rect_alpha(
                            qr,
                            3.0,
                            if is_user { 0xFFFFFF } else { p.foreground },
                            if is_user { 0.16 } else { 0.055 },
                        );
                        let q_sender = if qm.sender_id == "user" {
                            "我"
                        } else {
                            ctx.agent_map
                                .get(&qm.sender_id)
                                .map(|a| a.name.as_str())
                                .unwrap_or(conv.title.as_str())
                        };
                        let q_str = format!("{}：{}", q_sender, qm.content);
                        list.text(
                            Rect::new(qr.left + 7.0, qr.top + 2.0, qr.right - 7.0, qr.bottom),
                            text::ellipsize(&q_str, TextStyle::Tiny, qr.width() - 14.0),
                            TextStyle::Tiny,
                            if is_user { fg_col } else { p.muted },
                        );
                        ty += 25.0;
                    }

                    for line in &lines {
                        list.text(
                            Rect::new(
                                bubble_rect.left + 14.0,
                                ty,
                                bubble_rect.right - 14.0,
                                ty + line_h,
                            ),
                            line,
                            TextStyle::Body,
                            fg_col,
                        );
                        ty += line_h;
                    }

                    paint_bubble_quick_actions(
                        list,
                        bubble_rect,
                        is_user,
                        &msg.id,
                        ctx.hovered_hit,
                        p,
                        &mut out,
                    );
                }
                my += label_offset + bubble_h + 12.0;
            }
        }
    }

    out.messages_content_height = (my + ctx.messages_scroll - msg_area.top + 18.0).max(0.0);
    paint_thin_scrollbar(
        list,
        msg_area.right,
        msg_area,
        ctx.messages_scroll,
        out.messages_content_height,
        p,
    );
    list.pop_clip();

    // ── 4. 底部工具条与撰写框 ──
    list.rect(comp_box, p.surface_elevated);
    list.hline(comp_box.left, comp_box.right, comp_box.top, p.border);

    let mut cy = comp_box.top + 8.0;
    if let Some(qm) = ctx.quote_msg {
        let qbar = Rect::new(comp_box.left + 14.0, cy, comp_box.right - 14.0, cy + 24.0);
        list.rounded_rect_alpha(
            qbar,
            theme::RADIUS_SMALL,
            p.foreground,
            if dark { 0.08 } else { 0.045 },
        );
        list.rounded_rect(
            Rect::new(
                qbar.left + 3.0,
                qbar.top + 4.0,
                qbar.left + 6.0,
                qbar.bottom - 4.0,
            ),
            1.5,
            p.accent,
        );
        list.icon_centered(
            Rect::from_size(qbar.left + 8.0, qbar.top + 4.0, 14.0, 16.0),
            Icon::REPLY,
            11.0,
            p.accent_text(),
        );
        let q_preview = format!("引用：{}", qm.content);
        list.text(
            Rect::new(
                qbar.left + 26.0,
                qbar.top + 2.0,
                qbar.right - 28.0,
                qbar.bottom,
            ),
            text::ellipsize(&q_preview, TextStyle::Tiny, qbar.width() - 56.0),
            TextStyle::Tiny,
            p.muted,
        );
        let close_q = Rect::from_size(qbar.right - 22.0, qbar.top + 3.0, 18.0, 18.0);
        list.icon_centered(close_q, Icon::X, 12.0, p.muted);
        out.entries.push((close_q, MainHit::ClearQuote));
        cy += 30.0;
    }

    let target_agent_id = if !conv.blueprint_agent_id.is_empty() {
        conv.blueprint_agent_id.clone()
    } else {
        conv.member_agent_ids.first().cloned().unwrap_or_default()
    };

    let mut tx = comp_box.left + 14.0;
    let tools: &[(Icon, &str, MainHit, bool)] = &[
        (
            Icon::SMILE,
            mochi_i18n::text("ui.peers.action.sticker"),
            MainHit::ToggleStickerPicker,
            ctx.sticker_picker_open,
        ),
        (
            Icon::FILE_TEXT,
            mochi_i18n::text("ui.peers.action.send_doc_card"),
            MainHit::ToggleDocPicker,
            ctx.doc_picker_open,
        ),
        (
            Icon::IMAGE,
            mochi_i18n::text("ui.peers.action.steal_clipboard"),
            MainHit::StealClipboardSticker,
            false,
        ),
        (
            Icon::ZAP,
            mochi_i18n::text("ui.peers.action.nudge"),
            MainHit::NudgeAgent(target_agent_id),
            false,
        ),
        (
            Icon::HISTORY,
            mochi_i18n::text("ui.peers.action.sediment_memory"),
            MainHit::TriggerMemorySediment,
            false,
        ),
    ];
    for (icon, label, hit, active) in tools {
        let w = text::measure(label, TextStyle::Tiny) + 30.0;
        if tx + w > comp_box.right - 14.0 {
            break;
        }
        let btn = Rect::from_size(tx, cy, w, 25.0);
        let hovered = ctx.hovered_hit == Some(hit);
        if *active {
            surfaces::button(
                list,
                btn,
                Some(*icon),
                label,
                ButtonTone::Primary,
                hovered,
                false,
                p,
            );
        } else {
            if hovered {
                list.hover_fill(btn, 4.0, p);
            }
            list.icon_centered(
                Rect::from_size(btn.left + 6.0, btn.top + 4.0, 16.0, 17.0),
                *icon,
                13.0,
                if hovered { p.foreground } else { p.muted },
            );
            list.text(
                Rect::new(
                    btn.left + 24.0,
                    btn.top + 3.0,
                    btn.right - 4.0,
                    btn.bottom - 2.0,
                ),
                *label,
                TextStyle::Tiny,
                if hovered { p.foreground } else { p.muted },
            );
        }
        out.entries.push((btn, hit.clone()));
        tx += w + 6.0;
    }
    cy += 31.0;

    let send_w = 84.0;
    let input_rect = Rect::new(
        comp_box.left + 14.0,
        cy,
        comp_box.right - send_w - 24.0,
        comp_box.bottom - 12.0,
    );
    paint_well_multiline(
        list,
        composer,
        input_rect,
        composer_focused,
        ctx.hovered_hit == Some(&MainHit::ComposerField),
        p,
    );
    out.composer_rect = input_rect;
    out.entries.push((input_rect, MainHit::ComposerField));

    let send_btn = Rect::new(
        comp_box.right - send_w - 14.0,
        comp_box.bottom - 48.0,
        comp_box.right - 14.0,
        comp_box.bottom - 12.0,
    );
    let can_send = !composer.text().trim().is_empty();
    if can_send {
        surfaces::page_button(
            list,
            send_btn,
            Some(Icon::SEND),
            mochi_i18n::text("ui.peers.action.send"),
            ButtonTone::SolidAccent,
            ctx.hovered_hit == Some(&MainHit::SendButton),
            false,
            p,
        );
    } else {
        list.rounded_rect_alpha(
            send_btn,
            surfaces::CONTROL_RADIUS,
            if dark {
                p.surface_elevated
            } else {
                p.surface_muted
            },
            0.85,
        );
        list.rounded_border(
            send_btn,
            surfaces::CONTROL_RADIUS,
            surfaces::card_border_color(p),
        );
        let label = mochi_i18n::text("ui.peers.action.send");
        let total_w = 19.0 + text::measure(label, TextStyle::Label);
        let sx = send_btn.left + ((send_btn.width() - total_w) * 0.5).max(6.0);
        list.icon_centered(
            Rect::from_size(
                sx,
                send_btn.top + (send_btn.height() - 16.0) * 0.5,
                15.0,
                16.0,
            ),
            Icon::SEND,
            14.0,
            p.muted,
        );
        list.text(
            Rect::new(
                sx + 19.0,
                send_btn.top,
                send_btn.right - 5.0,
                send_btn.bottom,
            ),
            label,
            TextStyle::Label,
            p.muted,
        );
    }
    out.entries.push((send_btn, MainHit::SendButton));

    // ── 5. 表情选择器浮层 ──
    if ctx.sticker_picker_open {
        let pw = 392.0f32.min(chat_area.width() - 28.0);
        let ph = 306.0;
        let pop = Rect::from_size(
            chat_area.left + 14.0,
            (comp_box.top - ph - 8.0).max(header.bottom + 8.0),
            pw,
            ph,
        );
        list.popover_surface(pop, 8.0, p);
        list.push_clip(pop);

        let search_r = Rect::new(
            pop.left + 12.0,
            pop.top + 12.0,
            pop.right - 92.0,
            pop.top + 42.0,
        );
        paint_well_singleline(
            list,
            sticker_search,
            search_r,
            sticker_search_focused,
            ctx.hovered_hit == Some(&MainHit::StickerSearchField),
            false,
            p,
        );
        out.sticker_search_rect = search_r;
        out.entries.push((search_r, MainHit::StickerSearchField));

        let sbtn = Rect::new(
            search_r.right + 8.0,
            pop.top + 12.0,
            pop.right - 12.0,
            pop.top + 42.0,
        );
        surfaces::button(
            list,
            sbtn,
            None,
            if ctx.sticker_searching {
                mochi_i18n::pick("搜图中…", "Searching…")
            } else {
                mochi_i18n::pick("联网搜图", "Search")
            },
            if ctx.sticker_searching {
                ButtonTone::Muted
            } else {
                ButtonTone::SolidAccent
            },
            ctx.hovered_hit == Some(&MainHit::StickerSearchSubmit),
            false,
            p,
        );
        out.entries.push((sbtn, MainHit::StickerSearchSubmit));

        let cols = 4usize;
        let cell_w = (pop.width() - 24.0) / cols as f32;
        let cell_h = 61.0;
        let mut ordered_stickers: Vec<&mochi_core::peers::StickerItem> =
            ctx.stickers.iter().collect();
        ordered_stickers.sort_by_key(|s| {
            let has_img = s
                .image_path
                .as_deref()
                .is_some_and(|path| Path::new(path).is_file());
            (!has_img, std::cmp::Reverse(s.last_used_at))
        });

        for (i, stk) in ordered_stickers.into_iter().take(16).enumerate() {
            let col = i % cols;
            let row = i / cols;
            let cell = Rect::from_size(
                pop.left + 12.0 + col as f32 * cell_w + 2.0,
                pop.top + 50.0 + row as f32 * cell_h + 2.0,
                cell_w - 4.0,
                cell_h - 4.0,
            );
            let hovered = ctx
                .hovered_hit
                .is_some_and(|h| matches!(h, MainHit::SendSticker(id) if id == &stk.id));
            if let Some(img_path) = stk
                .image_path
                .as_deref()
                .filter(|path| Path::new(path).is_file())
            {
                surfaces::card_box(list, cell, 4.0, hovered, false, p);
                list.image(
                    Rect::new(
                        cell.left + 3.0,
                        cell.top + 3.0,
                        cell.right - 3.0,
                        cell.bottom - 16.0,
                    ),
                    img_path,
                    &stk.title,
                );
                list.text_aligned(
                    Rect::new(
                        cell.left + 2.0,
                        cell.bottom - 15.0,
                        cell.right - 2.0,
                        cell.bottom - 1.0,
                    ),
                    text::ellipsize(&stk.title, TextStyle::Tiny, cell.width() - 4.0),
                    TextStyle::Tiny,
                    p.muted,
                    Align::Center,
                );
            } else {
                let bg = theme::mix(
                    stk.tint_color,
                    if dark { p.surface_elevated } else { 0xFFFFFF },
                    if hovered { 0.22 } else { 0.12 },
                );
                list.rounded_rect_alpha(cell, 4.0, bg, 0.94);
                list.rounded_border(cell, 4.0, if hovered { p.accent } else { p.border });
                list.text_aligned(
                    Rect::new(cell.left, cell.top + 4.0, cell.right, cell.top + 33.0),
                    &stk.glyph,
                    TextStyle::Large,
                    p.foreground,
                    Align::Center,
                );
                list.text_aligned(
                    Rect::new(
                        cell.left + 2.0,
                        cell.top + 35.0,
                        cell.right - 2.0,
                        cell.bottom - 2.0,
                    ),
                    text::ellipsize(&stk.title, TextStyle::Tiny, cell.width() - 4.0),
                    TextStyle::Tiny,
                    p.muted,
                    Align::Center,
                );
            }
            out.entries
                .push((cell, MainHit::SendSticker(stk.id.clone())));
        }
        list.pop_clip();
    }

    // ── 6. 墨池工作区文档卡片选择器浮层 ──
    if ctx.doc_picker_open {
        overlays::paint_doc_picker_overlay(
            list,
            chat_area,
            header.bottom,
            comp_box.top,
            ctx,
            p,
            &mut out,
        );
    }

    list.pop_clip();
    out
}

mod overlays;
use overlays::{avatar_slot_rect, paint_bubble_quick_actions, paint_message_avatar};
