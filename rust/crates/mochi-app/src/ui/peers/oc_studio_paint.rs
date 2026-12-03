//! 双模 OC 角色工作室与实例有界微调面板：
//! - 角色模板模式（`is_instance_mode = false`）：0~100% 全量编辑 18 维向量、7 项锚点、对话样本与必填初始条件规格；
//! - 对话实例模式（`is_instance_mode = true`）：只读展示永久锁定的初始条件，仅开放围绕基线 ±15% 的性格/声纹微调、工具开关与模型覆盖。

use mochi_core::peers::MAX_INSTANCE_TUNE_DELTA;

use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::surfaces::{self, ButtonTone};
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};

use super::{
    paint_icon_badge, paint_pill_badge, paint_thin_scrollbar, paint_well_multiline,
    paint_well_singleline, MainHit, MainLayout, PersonaConfigForm, ViewContext,
};

fn push_body_hit(out: &mut MainLayout, body: Rect, rect: Rect, hit: MainHit) {
    let top = rect.top.max(body.top);
    let bottom = rect.bottom.min(body.bottom);
    if bottom > top + 2.0 {
        out.entries
            .push((Rect::new(rect.left, top, rect.right, bottom), hit));
    }
}

fn paint_card_header(
    list: &mut DrawList,
    card: Rect,
    icon: Icon,
    title: &str,
    badge: Option<&str>,
    p: &Palette,
) -> f32 {
    let pad = 14.0;
    list.icon_centered(
        Rect::from_size(card.left + pad, card.top + 11.0, 16.0, 16.0),
        icon,
        14.0,
        p.accent_text(),
    );
    let badge_w = badge
        .map(|b| text::measure(b, TextStyle::Tiny) + 14.0)
        .unwrap_or(0.0);
    let title_right = if badge_w > 0.0 {
        card.right - pad - badge_w - 8.0
    } else {
        card.right - pad
    };
    list.text_run(
        Rect::new(
            card.left + pad + 22.0,
            card.top + 8.0,
            title_right.max(card.left + pad + 40.0),
            card.top + 30.0,
        ),
        text::ellipsize(
            title,
            TextStyle::Label,
            (title_right - card.left - pad - 22.0).max(20.0),
        ),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    if let Some(b) = badge {
        paint_pill_badge(
            list,
            Rect::from_size(card.right - pad - badge_w, card.top + 10.0, badge_w, 18.0),
            b,
            false,
            p,
        );
    }
    list.hline(card.left + 1.0, card.right - 1.0, card.top + 38.0, p.border);
    card.top + 48.0
}

fn paint_field_label(list: &mut DrawList, x: f32, right: f32, y: f32, label: &str, p: &Palette) {
    list.text(
        Rect::new(x, y, right, y + 17.0),
        text::ellipsize(label, TextStyle::Tiny, (right - x).max(16.0)),
        TextStyle::Tiny,
        p.muted,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_vector_slider(
    list: &mut DrawList,
    body: Rect,
    x: f32,
    right: f32,
    y: &mut f32,
    title: &str,
    left_pole: &str,
    right_pole: &str,
    val: f32,
    bounded_base: Option<f32>,
    accent: u32,
    hit: MainHit,
    hovered: bool,
    p: &Palette,
    out: &mut MainLayout,
) -> Rect {
    let clamped = val.clamp(0.0, 1.0);
    let row = Rect::new(x, *y, right, *y + 38.0);
    let pole_w = 50.0;
    let track = Rect::new(x + pole_w, *y + 24.0, right - pole_w, *y + 30.0);

    if row.bottom > body.top && row.top < body.bottom {
        list.text(
            Rect::new(x, *y, right - 94.0, *y + 18.0),
            title,
            TextStyle::Caption,
            p.foreground,
        );
        let pct_label = if let Some(base) = bounded_base {
            let diff = (clamped - base) * 100.0;
            format!("{:.0}% ({:+.0}%)", clamped * 100.0, diff)
        } else {
            format!("{:.0}%", clamped * 100.0)
        };
        list.text_aligned(
            Rect::new(right - 94.0, *y, right, *y + 18.0),
            pct_label,
            TextStyle::Tiny,
            if accent == p.accent {
                p.accent_text()
            } else {
                accent
            },
            Align::Trailing,
        );

        list.text(
            Rect::new(x, *y + 18.0, track.left - 6.0, *y + 36.0),
            text::ellipsize(left_pole, TextStyle::Tiny, pole_w - 6.0),
            TextStyle::Tiny,
            p.muted,
        );
        list.text_aligned(
            Rect::new(track.right + 6.0, *y + 18.0, right, *y + 36.0),
            text::ellipsize(right_pole, TextStyle::Tiny, pole_w - 6.0),
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );

        let dark = theme::is_dark(p);
        list.rounded_rect_alpha(
            track,
            3.0,
            if dark { 0x000000 } else { p.foreground },
            if dark { 0.34 } else { 0.085 },
        );
        // 50% 中线微刻度
        let mid_x = (track.left + track.right) * 0.5;
        list.rect_alpha(
            Rect::new(
                mid_x - 0.5,
                track.top - 1.0,
                mid_x + 0.5,
                track.bottom + 1.0,
            ),
            p.muted,
            0.35,
        );

        if let Some(base) = bounded_base {
            let lo = (base - MAX_INSTANCE_TUNE_DELTA).clamp(0.0, 1.0);
            let hi = (base + MAX_INSTANCE_TUNE_DELTA).clamp(0.0, 1.0);
            let band_l = track.left + track.width() * lo;
            let band_r = track.left + track.width() * hi;
            list.rounded_rect_alpha(
                Rect::new(band_l, track.top, band_r, track.bottom),
                3.0,
                accent,
                if dark { 0.36 } else { 0.24 },
            );
            let base_x = track.left + track.width() * base.clamp(0.0, 1.0);
            list.rect(
                Rect::new(
                    base_x - 1.0,
                    track.top - 3.0,
                    base_x + 1.0,
                    track.bottom + 3.0,
                ),
                p.muted,
            );
        } else {
            let fill_w = (track.width() * clamped).max(3.0);
            list.rounded_rect(
                Rect::from_size(track.left, track.top, fill_w, track.height()),
                3.0,
                accent,
            );
        }

        let knob_x =
            (track.left + track.width() * clamped).clamp(track.left + 4.0, track.right - 4.0);
        let knob_y = (track.top + track.bottom) * 0.5;
        if hovered {
            list.circle(knob_x, knob_y, 9.5, theme::mix(accent, p.surface, 0.28));
        }
        list.circle(knob_x, knob_y, 6.2, accent);
        list.circle(knob_x, knob_y, 3.0, 0xFFFFFF);

        let hit_zone = Rect::new(track.left - 8.0, *y + 15.0, track.right + 8.0, *y + 39.0);
        push_body_hit(out, body, hit_zone, hit);
    }

    *y += 42.0;
    track
}

pub fn paint_persona_drawer(
    list: &mut DrawList,
    area: Rect,
    form: &mut PersonaConfigForm,
    focused_slot: Option<usize>,
    ctx: &ViewContext<'_>,
    p: &Palette,
    out: &mut MainLayout,
) {
    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.background);
    list.border_left(area, p.border);

    let pad = 14.0;
    let header_h = 54.0;
    let footer_h = if form.is_instance_mode { 58.0 } else { 94.0 };

    // ── 1. 顶部固定标题栏 ──
    let header = Rect::new(area.left, area.top, area.right, area.top + header_h);
    list.rect(header, p.surface_elevated);

    let badge_r = Rect::from_size(area.left + pad, area.top + 13.0, 28.0, 28.0);
    paint_icon_badge(list, badge_r, Icon::SLIDERS_HORIZONTAL, 14.0, p.accent, p);

    let close_r = Rect::from_size(area.right - pad - 28.0, area.top + 13.0, 28.0, 28.0);
    let close_hover = ctx.hovered_hit == Some(&MainHit::TogglePersonaDrawer);
    if close_hover {
        list.hover_fill(close_r, 4.0, p);
    }
    list.icon_centered(
        close_r,
        Icon::X,
        15.0,
        if close_hover { p.foreground } else { p.muted },
    );
    out.entries.push((close_r, MainHit::TogglePersonaDrawer));

    let title_str = if form.is_instance_mode {
        mochi_i18n::text("ui.peers.config.instance_title")
    } else {
        mochi_i18n::text("ui.peers.config.title")
    };
    let mode_tag = if form.is_instance_mode {
        mochi_i18n::pick("±15%", "±15%")
    } else {
        mochi_i18n::pick("模板", "Studio")
    };
    let tag_w = text::measure(mode_tag, TextStyle::Tiny) + 14.0;
    let tag_r = Rect::from_size(close_r.left - 8.0 - tag_w, area.top + 18.0, tag_w, 19.0);
    paint_pill_badge(list, tag_r, mode_tag, true, p);

    list.text_run(
        Rect::new(
            badge_r.right + 10.0,
            area.top + 13.0,
            (tag_r.left - 8.0).max(badge_r.right + 20.0),
            area.top + 41.0,
        ),
        text::ellipsize(
            title_str,
            TextStyle::Body16,
            (tag_r.left - badge_r.right - 18.0).max(30.0),
        ),
        TextStyle::Body16,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.hline(area.left, area.right, header.bottom - 1.0, p.border);

    // ── 2. 中间可滚动分组卡片区 ──
    let footer_top = (area.bottom - footer_h).max(header.bottom + 40.0);
    let body = Rect::new(area.left, header.bottom, area.right, footer_top);
    out.drawer_body_area = body;
    list.push_clip(body);

    let card_l = area.left + pad;
    let card_r = area.right - pad - 4.0;
    let card_w = (card_r - card_l).max(160.0);
    let in_l = card_l + 14.0;
    let in_r = card_r - 14.0;
    let in_w = (in_r - in_l).max(120.0);
    let half_w = (in_w - 10.0) * 0.5;
    let mut y = body.top + 14.0 - ctx.drawer_scroll;

    if form.is_instance_mode {
        // ══ 实例锁定条件 + 显示名称卡片 ══
        let lock_rows_h = (form.locked_conditions.len().max(1) as f32 * 22.0 + 14.0).max(36.0);
        let card_h = 38.0 + 10.0 + lock_rows_h + 12.0 + 18.0 + 32.0 + 14.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let mut cy = paint_card_header(
                list,
                card,
                Icon::LOCK,
                mochi_i18n::pick("初始锁定条件", "Locked Conditions"),
                Some(mochi_i18n::pick("不可更改", "Immutable")),
                p,
            );
            let lock_box = Rect::from_size(in_l, cy, in_w, lock_rows_h);
            let dark = theme::is_dark(p);
            list.rounded_rect_alpha(
                lock_box,
                4.0,
                if dark { 0x000000 } else { p.foreground },
                if dark { 0.20 } else { 0.03 },
            );
            list.rounded_border(lock_box, 4.0, p.border);
            if form.locked_conditions.is_empty() {
                list.text(
                    Rect::new(
                        lock_box.left + 10.0,
                        lock_box.top + 7.0,
                        lock_box.right - 10.0,
                        lock_box.bottom,
                    ),
                    mochi_i18n::pick("无初始条件记录", "No locked conditions"),
                    TextStyle::Caption,
                    p.muted,
                );
            } else {
                for (i, c) in form.locked_conditions.iter().enumerate() {
                    let ry = lock_box.top + 7.0 + i as f32 * 22.0;
                    list.text(
                        Rect::new(lock_box.left + 10.0, ry, lock_box.right - 10.0, ry + 20.0),
                        text::ellipsize(
                            &format!("{}：{}", c.label, c.value),
                            TextStyle::Caption,
                            lock_box.width() - 20.0,
                        ),
                        TextStyle::Caption,
                        p.foreground,
                    );
                }
            }
            cy += lock_rows_h + 12.0;

            paint_field_label(
                list,
                in_l,
                in_r,
                cy,
                mochi_i18n::pick("对话显示名称", "Conversation Title"),
                p,
            );
            cy += 18.0;
            let r_title = Rect::new(in_l, cy, in_r, cy + 32.0);
            paint_well_singleline(
                list,
                &mut form.fields[0],
                r_title,
                focused_slot == Some(0),
                ctx.hovered_hit == Some(&MainHit::ConfigField(0)),
                false,
                p,
            );
            push_body_hit(out, body, r_title, MainHit::ConfigField(0));
            out.config_field_rects[0] = r_title;
        } else {
            let cy = card.top + 48.0 + lock_rows_h + 30.0;
            out.config_field_rects[0] = Rect::new(in_l, cy, in_r, cy + 32.0);
        }
        y += card_h + 12.0;
    } else {
        // ══ 卡片 1：一键声纹参考预设 ══
        let archetypes = [
            mochi_i18n::pick("清冷惜字", "Cool & Terse"),
            mochi_i18n::pick("毒舌损友", "Sharp Bestie"),
            mochi_i18n::pick("元气话痨", "Sunny Chatter"),
            mochi_i18n::pick("夜猫极客", "Night Geek"),
            mochi_i18n::pick("温和慢热", "Gentle Listener"),
        ];
        let mut pill_rows = 1usize;
        let mut px_sim = 0.0f32;
        for label in &archetypes {
            let pw = text::measure(label, TextStyle::Caption) + 20.0;
            if px_sim > 0.0 && px_sim + pw > in_w {
                pill_rows += 1;
                px_sim = 0.0;
            }
            px_sim += pw + 6.0;
        }
        let pills_h = pill_rows as f32 * 26.0 + (pill_rows.saturating_sub(1)) as f32 * 6.0;
        let arch_h = 38.0 + 10.0 + pills_h + 14.0;
        let arch_card = Rect::from_size(card_l, y, card_w, arch_h);
        if arch_card.bottom > body.top && arch_card.top < body.bottom {
            surfaces::solid_card(list, arch_card, surfaces::SECTION_RADIUS, p);
            let mut cy = paint_card_header(
                list,
                arch_card,
                Icon::SPARKLES,
                mochi_i18n::pick("快速声纹参考", "Voice Archetypes"),
                None,
                p,
            );
            let mut px = in_l;
            for (idx, label) in archetypes.iter().enumerate() {
                let pw = text::measure(label, TextStyle::Caption) + 20.0;
                if px > in_l && px + pw > in_r {
                    px = in_l;
                    cy += 32.0;
                }
                let pill = Rect::from_size(px, cy, pw, 26.0);
                let hovered = ctx.hovered_hit == Some(&MainHit::ApplyArchetype(idx));
                surfaces::button(
                    list,
                    pill,
                    None,
                    label,
                    if hovered {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    },
                    hovered,
                    false,
                    p,
                );
                push_body_hit(out, body, pill, MainHit::ApplyArchetype(idx));
                px += pw + 6.0;
            }
        }
        y += arch_h + 12.0;

        // ══ 卡片 2：基础档案与日常背景 ══
        let profile_h = 38.0 + 10.0 + 18.0 + 32.0 + 12.0 + 18.0 + 76.0 + 12.0 + 18.0 + 32.0 + 14.0;
        let profile_card = Rect::from_size(card_l, y, card_w, profile_h);
        let row1_y = profile_card.top + 48.0 + 18.0;
        let r_name = Rect::from_size(in_l, row1_y, half_w, 32.0);
        let r_role = Rect::from_size(r_name.right + 10.0, row1_y, half_w, 32.0);
        let r_prompt = Rect::new(
            in_l,
            r_name.bottom + 30.0,
            in_r,
            r_name.bottom + 30.0 + 76.0,
        );
        let r_life = Rect::new(
            in_l,
            r_prompt.bottom + 30.0,
            in_r,
            r_prompt.bottom + 30.0 + 32.0,
        );
        out.config_field_rects[0] = r_name;
        out.config_field_rects[1] = r_role;
        out.config_field_rects[2] = r_prompt;
        out.config_field_rects[3] = r_life;

        if profile_card.bottom > body.top && profile_card.top < body.bottom {
            surfaces::solid_card(list, profile_card, surfaces::SECTION_RADIUS, p);
            let cy = paint_card_header(
                list,
                profile_card,
                Icon::USER_ROUND,
                mochi_i18n::pick("基础档案与日常背景", "Identity & Daily Life"),
                None,
                p,
            );
            paint_field_label(
                list,
                r_name.left,
                r_name.right,
                cy,
                mochi_i18n::pick("内部代号", "Internal Name"),
                p,
            );
            paint_field_label(
                list,
                r_role.left,
                r_role.right,
                cy,
                mochi_i18n::pick("角色身份定位", "Role Tag"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[0],
                r_name,
                focused_slot == Some(0),
                ctx.hovered_hit == Some(&MainHit::ConfigField(0)),
                false,
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[1],
                r_role,
                focused_slot == Some(1),
                ctx.hovered_hit == Some(&MainHit::ConfigField(1)),
                false,
                p,
            );
            push_body_hit(out, body, r_name, MainHit::ConfigField(0));
            push_body_hit(out, body, r_role, MainHit::ConfigField(1));

            paint_field_label(
                list,
                in_l,
                in_r,
                r_name.bottom + 12.0,
                mochi_i18n::pick("性格底色与人物小传", "Personality & Backstory"),
                p,
            );
            paint_well_multiline(
                list,
                &mut form.fields[2],
                r_prompt,
                focused_slot == Some(2),
                ctx.hovered_hit == Some(&MainHit::ConfigField(2)),
                p,
            );
            push_body_hit(out, body, r_prompt, MainHit::ConfigField(2));

            paint_field_label(
                list,
                in_l,
                in_r,
                r_prompt.bottom + 12.0,
                mochi_i18n::pick("日常生活", "Daily Routine & Life Context"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[3],
                r_life,
                focused_slot == Some(3),
                ctx.hovered_hit == Some(&MainHit::ConfigField(3)),
                false,
                p,
            );
            push_body_hit(out, body, r_life, MainHit::ConfigField(3));
        }
        y += profile_h + 12.0;

        // ══ 卡片 3：实例化初始条件规格 ══
        let schema_h = 38.0 + 10.0 + 22.0 + 78.0 + 14.0;
        let schema_card = Rect::from_size(card_l, y, card_w, schema_h);
        let r_schema = Rect::new(
            in_l,
            schema_card.top + 48.0 + 22.0,
            in_r,
            schema_card.top + 48.0 + 22.0 + 78.0,
        );
        out.config_field_rects[16] = r_schema;
        if schema_card.bottom > body.top && schema_card.top < body.bottom {
            surfaces::solid_card(list, schema_card, surfaces::SECTION_RADIUS, p);
            let cy = paint_card_header(
                list,
                schema_card,
                Icon::LOCK,
                mochi_i18n::pick("初始条件", "Initial Conditions"),
                Some(mochi_i18n::pick("* 必填", "* Req")),
                p,
            );
            paint_field_label(
                list,
                in_l,
                in_r,
                cy,
                mochi_i18n::pick(
                    "每行一项，格式：条件名*：填写提示",
                    "One per line: Label*: Hint",
                ),
                p,
            );
            paint_well_multiline(
                list,
                &mut form.fields[16],
                r_schema,
                focused_slot == Some(16),
                ctx.hovered_hit == Some(&MainHit::ConfigField(16)),
                p,
            );
            push_body_hit(out, body, r_schema, MainHit::ConfigField(16));
        }
        y += schema_h + 12.0;

        // ══ 卡片 4：关系定位与语癖锚点 ══
        let anchor_h = 38.0 + 10.0 + (18.0 + 32.0 + 12.0) * 3.0 + (18.0 + 32.0) + 14.0;
        let anchor_card = Rect::from_size(card_l, y, card_w, anchor_h);
        let ay0 = anchor_card.top + 48.0;
        let r_rel = Rect::new(in_l, ay0 + 18.0, in_r, ay0 + 50.0);
        let ay1 = r_rel.bottom + 12.0;
        let r_self = Rect::from_size(in_l, ay1 + 18.0, half_w, 32.0);
        let r_addr = Rect::from_size(r_self.right + 10.0, ay1 + 18.0, half_w, 32.0);
        let ay2 = r_self.bottom + 12.0;
        let r_catch = Rect::from_size(in_l, ay2 + 18.0, half_w, 32.0);
        let r_part = Rect::from_size(r_catch.right + 10.0, ay2 + 18.0, half_w, 32.0);
        let ay3 = r_catch.bottom + 12.0;
        let r_taboo = Rect::new(in_l, ay3 + 18.0, in_r, ay3 + 50.0);
        out.config_field_rects[4] = r_rel;
        out.config_field_rects[5] = r_self;
        out.config_field_rects[6] = r_addr;
        out.config_field_rects[7] = r_catch;
        out.config_field_rects[8] = r_part;
        out.config_field_rects[9] = r_taboo;

        if anchor_card.bottom > body.top && anchor_card.top < body.bottom {
            surfaces::solid_card(list, anchor_card, surfaces::SECTION_RADIUS, p);
            let _ = paint_card_header(
                list,
                anchor_card,
                Icon::QUOTE,
                mochi_i18n::pick("关系与说话习惯", "Relationship & Speech"),
                None,
                p,
            );
            paint_field_label(
                list,
                in_l,
                in_r,
                ay0,
                mochi_i18n::pick("关系距离与相处基调", "Relationship Dynamic"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[4],
                r_rel,
                focused_slot == Some(4),
                ctx.hovered_hit == Some(&MainHit::ConfigField(4)),
                false,
                p,
            );
            push_body_hit(out, body, r_rel, MainHit::ConfigField(4));

            paint_field_label(
                list,
                r_self.left,
                r_self.right,
                ay1,
                mochi_i18n::pick("自称习惯", "Self-Ref"),
                p,
            );
            paint_field_label(
                list,
                r_addr.left,
                r_addr.right,
                ay1,
                mochi_i18n::pick("对你的称呼", "Address You"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[5],
                r_self,
                focused_slot == Some(5),
                ctx.hovered_hit == Some(&MainHit::ConfigField(5)),
                false,
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[6],
                r_addr,
                focused_slot == Some(6),
                ctx.hovered_hit == Some(&MainHit::ConfigField(6)),
                false,
                p,
            );
            push_body_hit(out, body, r_self, MainHit::ConfigField(5));
            push_body_hit(out, body, r_addr, MainHit::ConfigField(6));

            paint_field_label(
                list,
                r_catch.left,
                r_catch.right,
                ay2,
                mochi_i18n::pick("口头禅与高频词", "Catchphrases"),
                p,
            );
            paint_field_label(
                list,
                r_part.left,
                r_part.right,
                ay2,
                mochi_i18n::pick("句尾语气词", "Ending Particles"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[7],
                r_catch,
                focused_slot == Some(7),
                ctx.hovered_hit == Some(&MainHit::ConfigField(7)),
                false,
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[8],
                r_part,
                focused_slot == Some(8),
                ctx.hovered_hit == Some(&MainHit::ConfigField(8)),
                false,
                p,
            );
            push_body_hit(out, body, r_catch, MainHit::ConfigField(7));
            push_body_hit(out, body, r_part, MainHit::ConfigField(8));

            paint_field_label(
                list,
                in_l,
                in_r,
                ay3,
                mochi_i18n::pick("避免的表达", "Taboo Phrases"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[9],
                r_taboo,
                focused_slot == Some(9),
                ctx.hovered_hit == Some(&MainHit::ConfigField(9)),
                false,
                p,
            );
            push_body_hit(out, body, r_taboo, MainHit::ConfigField(9));
        }
        y += anchor_h + 12.0;
    }

    // ══ 卡片 5：8 维性格内核向量 ══
    let p_card_h = 38.0 + 10.0 + 8.0 * 42.0 + 10.0;
    let p_card = Rect::from_size(card_l, y, card_w, p_card_h);
    let p_specs: [(&str, &str, &str); 8] = [
        (
            mochi_i18n::pick("社交能量", "Social Energy"),
            "寡言",
            "话痨",
        ),
        (mochi_i18n::pick("共情温度", "Warmth"), "冷静", "护短"),
        (mochi_i18n::pick("语言锋芒", "Sharpness"), "顺毛", "毒舌"),
        (mochi_i18n::pick("情绪张力", "Volatility"), "淡定", "易燃"),
        (mochi_i18n::pick("相处气场", "Dominance"), "随和", "拿主意"),
        (mochi_i18n::pick("脑洞幽默", "Playfulness"), "务实", "玩梗"),
        (mochi_i18n::pick("分享粘人", "Attachment"), "高边界", "粘人"),
        (mochi_i18n::pick("较真程度", "Rigor"), "随性", "死磕"),
    ];
    let mut py = p_card.top + 48.0;
    if p_card.bottom > body.top && p_card.top < body.bottom {
        surfaces::solid_card(list, p_card, surfaces::SECTION_RADIUS, p);
        py = paint_card_header(
            list,
            p_card,
            Icon::SLIDERS_HORIZONTAL,
            if form.is_instance_mode {
                mochi_i18n::pick("调整性格", "Adjust Personality")
            } else {
                mochi_i18n::pick("性格", "Personality")
            },
            Some(if form.is_instance_mode {
                "±15%"
            } else {
                "8 维"
            }),
            p,
        );
    }
    for (idx, (title, l_pole, r_pole)) in p_specs.iter().enumerate() {
        out.personality_slider_rects[idx] = paint_vector_slider(
            list,
            body,
            in_l,
            in_r,
            &mut py,
            title,
            l_pole,
            r_pole,
            form.personality.get(idx),
            form.is_instance_mode
                .then(|| form.baseline_personality.get(idx)),
            p.accent,
            MainHit::PersonalitySlider(idx),
            ctx.hovered_hit == Some(&MainHit::PersonalitySlider(idx)),
            p,
            out,
        );
    }
    y += p_card_h + 12.0;

    // ══ 卡片 6：10 维语气与声纹向量 ══
    let v_card_h = 38.0 + 10.0 + 10.0 * 42.0 + 10.0;
    let v_card = Rect::from_size(card_l, y, card_w, v_card_h);
    let v_specs: [(&str, &str, &str); 10] = [
        (
            mochi_i18n::pick("单句长短", "Utterance Length"),
            "短句",
            "长句",
        ),
        (
            mochi_i18n::pick("连发断句", "Burst Splitting"),
            "整句",
            "连蹦",
        ),
        (
            mochi_i18n::pick("口语松弛", "Colloquialism"),
            "平实",
            "口语",
        ),
        (
            mochi_i18n::pick("尾音密度", "Particle Density"),
            "无尾音",
            "助词多",
        ),
        (
            mochi_i18n::pick("标点张力", "Punctuation Drive"),
            "克制",
            "拉满",
        ),
        (
            mochi_i18n::pick("反问追问", "Curiosity Hook"),
            "点到止",
            "爱追问",
        ),
        (
            mochi_i18n::pick("自嘲吐槽", "Self-Banter"),
            "端庄",
            "爱自黑",
        ),
        (
            mochi_i18n::pick("表情偏好", "Sticker Affinity"),
            "纯文字",
            "爱甩图",
        ),
        (
            mochi_i18n::pick("打字手速", "Typing Tempo"),
            "慢悠悠",
            "秒回",
        ),
        (
            mochi_i18n::pick("作息偏向", "Circadian Clock"),
            "早起鸟",
            "深夜党",
        ),
    ];
    let mut vy = v_card.top + 48.0;
    if v_card.bottom > body.top && v_card.top < body.bottom {
        surfaces::solid_card(list, v_card, surfaces::SECTION_RADIUS, p);
        vy = paint_card_header(
            list,
            v_card,
            Icon::MIC,
            if form.is_instance_mode {
                mochi_i18n::pick("调整语气", "Adjust Tone")
            } else {
                mochi_i18n::pick("语气与打字习惯", "Voice & Typing Rhythm")
            },
            Some(if form.is_instance_mode {
                "±15%"
            } else {
                "10 维"
            }),
            p,
        );
    }
    let voice_accent = 0x0EA5E9;
    for (idx, (title, l_pole, r_pole)) in v_specs.iter().enumerate() {
        out.voice_slider_rects[idx] = paint_vector_slider(
            list,
            body,
            in_l,
            in_r,
            &mut vy,
            title,
            l_pole,
            r_pole,
            form.voice.get(idx),
            form.is_instance_mode.then(|| form.baseline_voice.get(idx)),
            voice_accent,
            MainHit::VoiceSlider(idx),
            ctx.hovered_hit == Some(&MainHit::VoiceSlider(idx)),
            p,
            out,
        );
    }
    y += v_card_h + 12.0;

    if !form.is_instance_mode {
        // ══ 卡片 7：原声对话样本示范 ══
        let ex_h = 38.0 + 10.0 + 18.0 + 32.0 + 12.0 + 18.0 + 64.0 + 14.0;
        let ex_card = Rect::from_size(card_l, y, card_w, ex_h);
        let ey0 = ex_card.top + 48.0;
        let r_s_user = Rect::new(in_l, ey0 + 18.0, in_r, ey0 + 50.0);
        let r_s_reply = Rect::new(
            in_l,
            r_s_user.bottom + 30.0,
            in_r,
            r_s_user.bottom + 30.0 + 64.0,
        );
        out.config_field_rects[14] = r_s_user;
        out.config_field_rects[15] = r_s_reply;

        if ex_card.bottom > body.top && ex_card.top < body.bottom {
            surfaces::solid_card(list, ex_card, surfaces::SECTION_RADIUS, p);
            let _ = paint_card_header(
                list,
                ex_card,
                Icon::MESSAGE_SQUARE,
                mochi_i18n::pick("回复示例", "Sample Replies"),
                None,
                p,
            );
            paint_field_label(
                list,
                in_l,
                in_r,
                ey0,
                mochi_i18n::pick("当你随口说", "When you say"),
                p,
            );
            paint_well_singleline(
                list,
                &mut form.fields[14],
                r_s_user,
                focused_slot == Some(14),
                ctx.hovered_hit == Some(&MainHit::ConfigField(14)),
                false,
                p,
            );
            push_body_hit(out, body, r_s_user, MainHit::ConfigField(14));

            paint_field_label(
                list,
                in_l,
                in_r,
                r_s_user.bottom + 12.0,
                mochi_i18n::pick("TA 的回复（每行一条）", "Their reply (one bubble per line)"),
                p,
            );
            paint_well_multiline(
                list,
                &mut form.fields[15],
                r_s_reply,
                focused_slot == Some(15),
                ctx.hovered_hit == Some(&MainHit::ConfigField(15)),
                p,
            );
            push_body_hit(out, body, r_s_reply, MainHit::ConfigField(15));
        }
        y += ex_h + 12.0;
    }

    // ══ 卡片 8：AI 模型继承与覆盖（凹槽分段控制）══
    let mode_detail_h = match form.ai_mode_kind {
        0 => 36.0,
        1 => 32.0 + 10.0 + 18.0 + 32.0,
        _ => 30.0 + 10.0 + (18.0 + 32.0 + 10.0) * 2.0 + 18.0 + 32.0,
    };
    let ai_h = 38.0 + 10.0 + 32.0 + 12.0 + mode_detail_h + 14.0;
    let ai_card = Rect::from_size(card_l, y, card_w, ai_h);
    let mut my = ai_card.top + 48.0;
    let seg_r = Rect::from_size(in_l, my, in_w, 32.0);
    my = seg_r.bottom + 12.0;

    if ai_card.bottom > body.top && ai_card.top < body.bottom {
        surfaces::solid_card(list, ai_card, surfaces::SECTION_RADIUS, p);
        let _ = paint_card_header(
            list,
            ai_card,
            Icon::BOT,
            mochi_i18n::pick("模型配置", "Model Configuration"),
            None,
            p,
        );

        surfaces::segmented_track(list, seg_r, p);
        let seg_modes = [
            (0u8, mochi_i18n::pick("跟随全局", "Global")),
            (1u8, mochi_i18n::pick("选用模型", "Provider")),
            (2u8, mochi_i18n::pick("自定义", "Custom")),
        ];
        let sw = (seg_r.width() - 4.0) / 3.0;
        for (idx, (kind, lbl)) in seg_modes.iter().enumerate() {
            let item = Rect::from_size(
                seg_r.left + 2.0 + idx as f32 * sw,
                seg_r.top + 2.0,
                sw,
                seg_r.height() - 4.0,
            );
            surfaces::segmented_item(
                list,
                item,
                None,
                lbl,
                form.ai_mode_kind == *kind,
                ctx.hovered_hit == Some(&MainHit::SelectAiMode(*kind)),
                false,
                TextStyle::Tiny,
                p,
            );
            push_body_hit(out, body, item, MainHit::SelectAiMode(*kind));
        }

        match form.ai_mode_kind {
            0 => {
                let global_desc = ctx
                    .active_global_provider
                    .map(|gp| format!("{} · {}", gp.name, gp.model))
                    .unwrap_or_else(|| "尚未添加全局模型（请在设置 → AI 中配置）".into());
                let info_r = Rect::from_size(in_l, my, in_w, 36.0);
                let dark = theme::is_dark(p);
                list.rounded_rect_alpha(
                    info_r,
                    4.0,
                    theme::mix(
                        p.accent,
                        if dark { p.surface_elevated } else { 0xFFFFFF },
                        if dark { 0.18 } else { 0.08 },
                    ),
                    0.94,
                );
                list.rounded_border(info_r, 4.0, theme::mix(p.accent, p.border, 0.42));
                list.icon_centered(
                    Rect::from_size(info_r.left + 10.0, info_r.top + 10.0, 16.0, 16.0),
                    Icon::CHECK_CIRCLE2,
                    14.0,
                    p.accent_text(),
                );
                list.text(
                    Rect::new(
                        info_r.left + 32.0,
                        info_r.top + 8.0,
                        info_r.right - 10.0,
                        info_r.bottom - 8.0,
                    ),
                    text::ellipsize(&global_desc, TextStyle::Caption, info_r.width() - 42.0),
                    TextStyle::Caption,
                    p.foreground,
                );
            }
            1 => {
                let cur_name = ctx
                    .global_providers
                    .iter()
                    .find(|gp| gp.id == form.selected_provider_id)
                    .map(|gp| format!("{} ({})", gp.name, gp.model))
                    .unwrap_or_else(|| "点击切换已添加的模型服务方".into());
                let pick_r = Rect::from_size(in_l, my, in_w, 32.0);
                surfaces::button(
                    list,
                    pick_r,
                    Some(Icon::REFRESH_CW),
                    &cur_name,
                    ButtonTone::Secondary,
                    ctx.hovered_hit == Some(&MainHit::CycleSelectedProvider),
                    false,
                    p,
                );
                push_body_hit(out, body, pick_r, MainHit::CycleSelectedProvider);

                let lbl_y = pick_r.bottom + 10.0;
                paint_field_label(
                    list,
                    in_l,
                    in_r,
                    lbl_y,
                    mochi_i18n::pick(
                        "模型覆盖（留空沿用服务方默认）",
                        "Model Override (Optional)",
                    ),
                    p,
                );
                let r_model = Rect::new(in_l, lbl_y + 18.0, in_r, lbl_y + 50.0);
                paint_well_singleline(
                    list,
                    &mut form.fields[12],
                    r_model,
                    focused_slot == Some(12),
                    ctx.hovered_hit == Some(&MainHit::ConfigField(12)),
                    false,
                    p,
                );
                push_body_hit(out, body, r_model, MainHit::ConfigField(12));
                out.config_field_rects[12] = r_model;
            }
            _ => {
                let proto_r = Rect::from_size(in_l, my, in_w, 30.0);
                surfaces::button(
                    list,
                    proto_r,
                    Some(Icon::REFRESH_CW),
                    &format!("协议：{}", form.custom_protocol),
                    ButtonTone::Secondary,
                    ctx.hovered_hit == Some(&MainHit::CycleCustomProtocol),
                    false,
                    p,
                );
                push_body_hit(out, body, proto_r, MainHit::CycleCustomProtocol);

                let u_y = proto_r.bottom + 10.0;
                paint_field_label(list, in_l, in_r, u_y, "Base URL", p);
                let r_url = Rect::new(in_l, u_y + 18.0, in_r, u_y + 50.0);
                paint_well_singleline(
                    list,
                    &mut form.fields[11],
                    r_url,
                    focused_slot == Some(11),
                    ctx.hovered_hit == Some(&MainHit::ConfigField(11)),
                    false,
                    p,
                );
                push_body_hit(out, body, r_url, MainHit::ConfigField(11));
                out.config_field_rects[11] = r_url;

                let m_y = r_url.bottom + 10.0;
                paint_field_label(list, in_l, in_r, m_y, "Model ID", p);
                let r_model = Rect::new(in_l, m_y + 18.0, in_r, m_y + 50.0);
                paint_well_singleline(
                    list,
                    &mut form.fields[12],
                    r_model,
                    focused_slot == Some(12),
                    ctx.hovered_hit == Some(&MainHit::ConfigField(12)),
                    false,
                    p,
                );
                push_body_hit(out, body, r_model, MainHit::ConfigField(12));
                out.config_field_rects[12] = r_model;

                let k_y = r_model.bottom + 10.0;
                paint_field_label(list, in_l, in_r, k_y, "API Key", p);
                let r_key = Rect::new(in_l, k_y + 18.0, in_r, k_y + 50.0);
                paint_well_singleline(
                    list,
                    &mut form.fields[13],
                    r_key,
                    focused_slot == Some(13),
                    ctx.hovered_hit == Some(&MainHit::ConfigField(13)),
                    true,
                    p,
                );
                push_body_hit(out, body, r_key, MainHit::ConfigField(13));
                out.config_field_rects[13] = r_key;
            }
        }
    }
    y += ai_h + 12.0;

    // ══ 卡片 9：工具接入与上下文感知 ══
    let tools_h = 38.0 + 6.0 + 4.0 * 34.0 + 10.0 + 18.0 + 32.0 + 14.0;
    let tools_card = Rect::from_size(card_l, y, card_w, tools_h);
    let toggles = [
        (
            form.enable_web_search,
            mochi_i18n::text("ui.peers.config.tool_web_search"),
            MainHit::ToggleWebSearchTool,
        ),
        (
            form.mount_kb,
            mochi_i18n::text("ui.peers.config.mount_kb"),
            MainHit::ToggleMountKb,
        ),
        (
            form.mount_agenda,
            mochi_i18n::text("ui.peers.config.mount_agenda"),
            MainHit::ToggleMountAgenda,
        ),
        (
            form.desktop_awareness,
            mochi_i18n::text("ui.peers.config.desktop_aware"),
            MainHit::ToggleDesktopAware,
        ),
    ];
    let feeds_y = tools_card.top + 44.0 + 4.0 * 34.0 + 10.0;
    let r_feeds = Rect::new(in_l, feeds_y + 18.0, in_r, feeds_y + 50.0);
    out.config_field_rects[10] = r_feeds;

    if tools_card.bottom > body.top && tools_card.top < body.bottom {
        surfaces::solid_card(list, tools_card, surfaces::SECTION_RADIUS, p);
        let _ = paint_card_header(
            list,
            tools_card,
            Icon::ZAP,
            mochi_i18n::pick("工具接入与上下文感知", "Agent Tools & Context"),
            None,
            p,
        );
        let mut ty = tools_card.top + 44.0;
        for (i, (on, label, hit)) in toggles.into_iter().enumerate() {
            let row = Rect::new(in_l, ty, in_r, ty + 34.0);
            if ctx.hovered_hit == Some(&hit) {
                list.hover_fill(row, 4.0, p);
            }
            let sw = Rect::from_size(row.right - 38.0, row.top + 7.0, 36.0, 20.0);
            list.toggle_switch(sw, on, p);
            list.text(
                Rect::new(
                    row.left + 2.0,
                    row.top + 7.0,
                    sw.left - 8.0,
                    row.bottom - 7.0,
                ),
                text::ellipsize(
                    label,
                    TextStyle::Caption,
                    (sw.left - row.left - 10.0).max(20.0),
                ),
                TextStyle::Caption,
                p.foreground,
            );
            if i < 3 {
                list.hline(in_l, in_r, row.bottom, p.border);
            }
            push_body_hit(out, body, row, hit);
            ty += 34.0;
        }
        paint_field_label(
            list,
            in_l,
            in_r,
            feeds_y,
            mochi_i18n::pick(
                "RSS / Atom 订阅源（逗号分隔，选填）",
                "RSS / Atom Feeds (Optional)",
            ),
            p,
        );
        paint_well_singleline(
            list,
            &mut form.fields[10],
            r_feeds,
            focused_slot == Some(10),
            ctx.hovered_hit == Some(&MainHit::ConfigField(10)),
            false,
            p,
        );
        push_body_hit(out, body, r_feeds, MainHit::ConfigField(10));
    }
    y += tools_h + 16.0;

    out.drawer_content_height = (y + ctx.drawer_scroll - body.top).max(0.0);
    paint_thin_scrollbar(
        list,
        area.right,
        body,
        ctx.drawer_scroll,
        out.drawer_content_height,
        p,
    );
    list.pop_clip();

    // ── 3. 底部固定保存栏 ──
    let footer = Rect::new(area.left, footer_top, area.right, area.bottom);
    list.rect(footer, p.surface_elevated);
    list.hline(area.left, area.right, footer.top, p.border);

    let save_btn = Rect::new(
        area.left + pad,
        footer.top + 11.0,
        area.right - pad,
        footer.top + 47.0,
    );
    surfaces::page_button(
        list,
        save_btn,
        Some(Icon::SAVE),
        if form.is_instance_mode {
            mochi_i18n::text("ui.peers.config.save_instance")
        } else {
            mochi_i18n::text("ui.peers.config.save")
        },
        ButtonTone::SolidAccent,
        ctx.hovered_hit == Some(&MainHit::SavePersonaConfig),
        false,
        p,
    );
    out.entries.push((save_btn, MainHit::SavePersonaConfig));

    if !form.is_instance_mode {
        let btn_half = (area.width() - pad * 2.0 - 8.0) * 0.5;
        let exp_btn = Rect::from_size(area.left + pad, save_btn.bottom + 8.0, btn_half, 28.0);
        surfaces::button(
            list,
            exp_btn,
            Some(Icon::DOWNLOAD),
            mochi_i18n::text("ui.peers.config.export_card"),
            ButtonTone::Secondary,
            ctx.hovered_hit == Some(&MainHit::ExportPersonaJson),
            false,
            p,
        );
        out.entries.push((exp_btn, MainHit::ExportPersonaJson));

        let imp_btn = Rect::from_size(exp_btn.right + 8.0, save_btn.bottom + 8.0, btn_half, 28.0);
        surfaces::button(
            list,
            imp_btn,
            Some(Icon::UPLOAD),
            mochi_i18n::text("ui.peers.config.import_card"),
            ButtonTone::Secondary,
            ctx.hovered_hit == Some(&MainHit::ImportPersonaJson),
            false,
            p,
        );
        out.entries.push((imp_btn, MainHit::ImportPersonaJson));
    }

    list.pop_clip();
}
