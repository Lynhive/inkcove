//! 角色模板与新建对话界面。
//! 1. 零预设引导与角色模板总览；
//! 2. 右侧联动完整 OC 角色模板工作室（18 维性格声纹 + 7 项语癖锚点 + 初始条件规格定义）；
//! 3. 创建对话时填写初始条件，创建后锁定。

use crate::ui::draw::{Align, DrawList, Elevation, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::surfaces::{self, ButtonTone};
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};

use super::chat_paint::wrap_lines;
use super::{
    clean_status_label, format_short_time, oc_studio_paint, paint_avatar_badge, paint_icon_badge,
    paint_pill_badge, paint_section_band, paint_thin_scrollbar, paint_well_singleline, MainHit,
    MainLayout, PersonaConfigForm, RightDrawer, ViewContext,
};

#[allow(clippy::too_many_arguments)]
pub fn paint_roles_page(
    list: &mut DrawList,
    area: Rect,
    mut config_form: Option<&mut PersonaConfigForm>,
    focused_config_slot: Option<usize>,
    ctx: &ViewContext<'_>,
    now_ms: i64,
    p: &Palette,
    out: &mut MainLayout,
) {
    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.background);

    // 若右侧打开了模板编辑工作室（且当前不是实例化弹窗态），切出右侧 440px
    let mut main_col = area;
    let is_instantiating = config_form
        .as_deref()
        .is_some_and(|f| f.instantiating_modal);

    if !is_instantiating && ctx.drawer == RightDrawer::PersonaConfig && area.width() > 640.0 {
        let dw = 440.0f32.min(area.width() * 0.48);
        let drawer_rect = Rect::new(area.right - dw, area.top, area.right, area.bottom);
        main_col.right = drawer_rect.left;
        out.drawer_area = drawer_rect;
        if let Some(form) = config_form.as_deref_mut() {
            oc_studio_paint::paint_persona_drawer(
                list,
                drawer_rect,
                form,
                focused_config_slot,
                ctx,
                p,
                out,
            );
        }
    }

    // 1. 零预设空状态引导页
    if ctx.agents.is_empty() {
        paint_zero_blueprints_empty(list, main_col, ctx, p, out);
        list.pop_clip();
        return;
    }

    // 绘制新建对话的初始条件表单。
    if is_instantiating {
        if let Some(form) = config_form {
            paint_instantiation_ceremony(list, main_col, form, focused_config_slot, ctx, p, out);
            list.pop_clip();
            return;
        }
    }

    // 3. 顶部工作台标题栏
    let header_h = 54.0;
    let header = Rect::new(
        main_col.left,
        main_col.top,
        main_col.right,
        main_col.top + header_h,
    );
    list.rect(header, p.surface_elevated);
    list.hline(header.left, header.right, header.bottom - 1.0, p.border);

    let h_pad = 22.0;
    let badge_r = Rect::from_size(header.left + h_pad, header.top + 13.0, 28.0, 28.0);
    paint_icon_badge(list, badge_r, Icon::USER_ROUND, 15.0, p.accent, p);

    let header_title = mochi_i18n::pick("角色模板", "Character Blueprints");
    let title_x = badge_r.right + 10.0;
    let title_w = text::measure(header_title, TextStyle::Body16) + 4.0;
    list.text_run(
        Rect::new(
            title_x,
            header.top + 13.0,
            title_x + title_w + 4.0,
            header.top + 41.0,
        ),
        header_title,
        TextStyle::Body16,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let count_label = format!(
        "{} {}",
        ctx.agents.len(),
        mochi_i18n::pick("个模板", "blueprints")
    );
    let count_w = text::measure(&count_label, TextStyle::Tiny) + 14.0;
    let count_x = title_x + title_w + 8.0;

    let compact_header = main_col.width() < 360.0;
    let create_w = if compact_header { 32.0 } else { 104.0 };
    let create_btn = Rect::from_size(
        header.right - h_pad - create_w,
        header.top + 12.0,
        create_w,
        30.0,
    );

    if count_x + count_w < create_btn.left - 10.0 {
        paint_pill_badge(
            list,
            Rect::from_size(count_x, header.top + 18.0, count_w, 19.0),
            &count_label,
            false,
            p,
        );
    }

    surfaces::button(
        list,
        create_btn,
        Some(Icon::PLUS),
        if compact_header {
            ""
        } else {
            mochi_i18n::pick("新建模板", "New")
        },
        ButtonTone::Primary,
        ctx.hovered_hit == Some(&MainHit::CreateBlueprint),
        false,
        p,
    );
    out.entries.push((create_btn, MainHit::CreateBlueprint));

    // 4. 中间可滚动角色详情与已实例化对话区
    let body = Rect::new(
        main_col.left,
        header.bottom,
        main_col.right,
        main_col.bottom,
    );
    out.messages_area = body;
    list.push_clip(body);

    let Some(bp) = ctx
        .active_blueprint_id
        .and_then(|id| ctx.agent_map.get(id))
        .or_else(|| ctx.agents.first())
    else {
        list.pop_clip();
        list.pop_clip();
        return;
    };

    let instances: Vec<_> = ctx
        .conversations
        .iter()
        .filter(|c| c.blueprint_agent_id == bp.id || c.member_agent_ids.first() == Some(&bp.id))
        .collect();

    let col_w = (body.width() - 48.0).clamp(280.0, 740.0);
    let col_x = body.left + (body.width() - col_w) * 0.5;
    let mut y = body.top + 24.0 - ctx.roles_scroll;

    // 根据简介、性格指标、条件标签和操作栏计算角色卡片高度。
    let card_pad = 22.0;
    let inner_w = (col_w - card_pad * 2.0).max(180.0);
    let prompt_preview = if bp.bio.trim().is_empty() {
        bp.persona_prompt.as_str()
    } else {
        bp.bio.as_str()
    };
    let bio_w = (inner_w - 82.0).max(120.0);
    let bio_lines: Vec<String> = wrap_lines(prompt_preview, TextStyle::Caption, bio_w)
        .into_iter()
        .take(3)
        .collect();
    let bio_h = (bio_lines.len() as f32 * 19.0).max(20.0);
    let header_block_h = (34.0 + bio_h).max(66.0);

    // 4 维核心人格快照条高度（宽屏 4 列，窄屏 2x2）
    let traits_cols = if inner_w >= 460.0 { 4 } else { 2 };
    let traits_rows = if traits_cols == 4 { 1 } else { 2 };
    let traits_block_h = traits_rows as f32 * 40.0 + if traits_rows == 2 { 8.0 } else { 0.0 };

    // 初始条件规格胶囊布局预计算
    let chip_items: Vec<(String, bool)> = bp
        .condition_schema
        .iter()
        .map(|s| {
            let lbl = if s.required {
                format!("{} *", s.label)
            } else {
                s.label.clone()
            };
            (lbl, s.required)
        })
        .collect();
    let mut chip_rows = 1usize;
    let mut cx_sim = 0.0f32;
    for (lbl, _) in &chip_items {
        let cw = (text::measure(lbl, TextStyle::Tiny) + 18.0).min(inner_w);
        if cx_sim > 0.0 && cx_sim + cw > inner_w {
            chip_rows += 1;
            cx_sim = 0.0;
        }
        cx_sim += cw + 6.0;
    }
    let schema_block_h = if chip_items.is_empty() {
        0.0
    } else {
        chip_rows as f32 * 26.0
    };

    let stack_footer_btns = inner_w < 430.0;
    let footer_bar_h = if stack_footer_btns { 96.0 } else { 58.0 };

    let hero_h = 3.0 // top accent bar
        + 20.0 // top padding
        + header_block_h
        + 22.0 // divider gap
        + traits_block_h
        + if schema_block_h > 0.0 { 16.0 + schema_block_h } else { 0.0 }
        + 18.0 // bottom padding before footer
        + footer_bar_h;

    let hero = Rect::from_size(col_x, y, col_w, hero_h);
    surfaces::solid_card(list, hero, surfaces::SECTION_RADIUS, p);

    let mut cy = hero.top + 20.0;
    let inner_l = hero.left + card_pad;
    let inner_r = hero.right - card_pad;

    // 头像 + 标题 + 右上角管理操作
    paint_avatar_badge(
        list,
        Rect::from_size(inner_l, cy, 64.0, 64.0),
        &bp.avatar_preset,
        bp.accent_color,
        None,
        p,
    );

    let del_btn = Rect::from_size(inner_r - 30.0, cy, 30.0, 30.0);
    let compact_edit = inner_w < 380.0;
    let edit_w = if compact_edit { 66.0 } else { 94.0 };
    let edit_btn = Rect::from_size(del_btn.left - 8.0 - edit_w, cy, edit_w, 30.0);

    let edit_active = ctx.drawer == RightDrawer::PersonaConfig;
    let edit_hover = ctx
        .hovered_hit
        .is_some_and(|h| matches!(h, MainHit::OpenBlueprintEditor(id) if id == &bp.id));
    surfaces::button(
        list,
        edit_btn,
        Some(Icon::SLIDERS_HORIZONTAL),
        if compact_edit {
            mochi_i18n::pick("编辑", "Edit")
        } else {
            mochi_i18n::pick("编辑模板", "Edit")
        },
        if edit_active {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        },
        edit_hover,
        false,
        p,
    );
    push_clipped_hit(
        out,
        body,
        edit_btn,
        MainHit::OpenBlueprintEditor(bp.id.clone()),
    );

    let del_hover = ctx
        .hovered_hit
        .is_some_and(|h| matches!(h, MainHit::DeleteBlueprint(id) if id == &bp.id));
    surfaces::button(
        list,
        del_btn,
        Some(Icon::TRASH2),
        "",
        ButtonTone::DangerSoft,
        del_hover,
        false,
        p,
    );
    push_clipped_hit(out, body, del_btn, MainHit::DeleteBlueprint(bp.id.clone()));

    let text_l = inner_l + 80.0;
    let title_max_r = (edit_btn.left - 12.0).max(text_l + 60.0);
    let shown_title = text::ellipsize(&bp.role_tag, TextStyle::Large, title_max_r - text_l);
    let shown_title_w = text::measure(&shown_title, TextStyle::Large);
    list.text_run(
        Rect::new(text_l, cy - 1.0, title_max_r, cy + 27.0),
        shown_title,
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    // 标题旁状态胶囊
    let inst_badge = if instances.is_empty() {
        mochi_i18n::pick("角色模板", "Blueprint").to_owned()
    } else {
        format!("{} 个对话", instances.len())
    };
    let badge_w = text::measure(&inst_badge, TextStyle::Tiny) + 14.0;
    let badge_l = text_l + shown_title_w + 10.0;
    if badge_l + badge_w <= title_max_r {
        paint_pill_badge(
            list,
            Rect::from_size(badge_l, cy + 4.0, badge_w, 19.0),
            &inst_badge,
            !instances.is_empty(),
            p,
        );
    }

    let mut py = cy + 32.0;
    for line in &bio_lines {
        list.text(
            Rect::new(text_l, py, inner_r, py + 19.0),
            line,
            TextStyle::Caption,
            p.muted,
        );
        py += 19.0;
    }

    cy += header_block_h + 10.0;
    list.hline(inner_l, inner_r, cy, p.border);
    cy += 12.0;

    // 4 维核心性格声纹速览
    let dna_items = [
        (
            mochi_i18n::pick("社交能量", "Social"),
            bp.personality.social_energy,
            p.accent,
        ),
        (
            mochi_i18n::pick("共情温度", "Warmth"),
            bp.personality.warmth,
            0xEC4899,
        ),
        (
            mochi_i18n::pick("语言锋芒", "Sharpness"),
            bp.personality.sharpness,
            0xF59E0B,
        ),
        (
            mochi_i18n::pick("较真程度", "Rigor"),
            bp.personality.rigor,
            0x10B981,
        ),
    ];
    let gap_x = 12.0;
    let cell_w = (inner_w - gap_x * (traits_cols as f32 - 1.0)) / traits_cols as f32;
    for (idx, (label, val, col)) in dna_items.iter().enumerate() {
        let r = idx / traits_cols;
        let c = idx % traits_cols;
        let tx = inner_l + c as f32 * (cell_w + gap_x);
        let ty = cy + r as f32 * 48.0;
        let box_r = Rect::from_size(tx, ty, cell_w, 40.0);
        let dark = theme::is_dark(p);
        list.rounded_rect_alpha(
            box_r,
            4.0,
            if dark { 0x000000 } else { p.foreground },
            if dark { 0.18 } else { 0.03 },
        );
        list.rounded_border(box_r, 4.0, p.border);
        list.text(
            Rect::new(
                box_r.left + 9.0,
                box_r.top + 5.0,
                box_r.right - 36.0,
                box_r.top + 22.0,
            ),
            *label,
            TextStyle::Tiny,
            p.muted,
        );
        list.text_aligned(
            Rect::new(
                box_r.right - 38.0,
                box_r.top + 5.0,
                box_r.right - 9.0,
                box_r.top + 22.0,
            ),
            format!("{:.0}%", val.clamp(0.0, 1.0) * 100.0),
            TextStyle::Tiny,
            p.foreground,
            Align::Trailing,
        );
        let bar_bg = Rect::new(
            box_r.left + 9.0,
            box_r.bottom - 11.0,
            box_r.right - 9.0,
            box_r.bottom - 7.0,
        );
        list.rounded_rect_alpha(bar_bg, 2.0, p.foreground, if dark { 0.14 } else { 0.08 });
        let fill_w = (bar_bg.width() * val.clamp(0.0, 1.0)).max(3.0);
        list.rounded_rect(
            Rect::from_size(bar_bg.left, bar_bg.top, fill_w, bar_bg.height()),
            2.0,
            *col,
        );
    }
    cy += traits_block_h;

    // 实例化必填条件规格胶囊
    if !chip_items.is_empty() {
        cy += 16.0;

        let mut cx = inner_l;
        for (lbl, req) in &chip_items {
            let cw = (text::measure(lbl, TextStyle::Tiny) + 18.0).min(inner_w);
            if cx > inner_l && cx + cw > inner_r {
                cx = inner_l;
                cy += 26.0;
            }
            paint_pill_badge(list, Rect::from_size(cx, cy, cw, 21.0), lbl, *req, p);
            cx += cw + 6.0;
        }
    }

    // 卡片底部操作区（微沉底色 + 明确主次按钮；裁切为底部同心圆角避免顶破卡片弧度）
    let footer_r = Rect::new(
        hero.left + 1.0,
        hero.bottom - footer_bar_h,
        hero.right - 1.0,
        hero.bottom - 1.0,
    );
    let dark = theme::is_dark(p);
    let footer_rad = (surfaces::SECTION_RADIUS - 1.0).max(0.0);
    list.push_clip(footer_r);
    list.rounded_rect_alpha(
        Rect::new(
            footer_r.left,
            footer_r.top - 48.0,
            footer_r.right,
            footer_r.bottom,
        ),
        footer_rad,
        if dark { 0x000000 } else { p.foreground },
        if dark { 0.16 } else { 0.025 },
    );
    list.pop_clip();
    list.hline(hero.left + 1.0, hero.right - 1.0, footer_r.top, p.border);

    let inst_label = mochi_i18n::pick("开启对话", "Start Conversation");
    let log_label = mochi_i18n::pick("导入聊天记录提取人格", "Import Chat Log");
    let inst_hover = ctx
        .hovered_hit
        .is_some_and(|h| matches!(h, MainHit::OpenInstantiateModal(id) if id == &bp.id));
    let log_hover = ctx.hovered_hit == Some(&MainHit::ImportChatLogPersona);

    if stack_footer_btns {
        let inst_btn = Rect::new(inner_l, footer_r.top + 10.0, inner_r, footer_r.top + 46.0);
        let log_btn = Rect::new(
            inner_l,
            inst_btn.bottom + 8.0,
            inner_r,
            inst_btn.bottom + 42.0,
        );
        surfaces::page_button(
            list,
            inst_btn,
            Some(Icon::SPARKLES),
            inst_label,
            ButtonTone::SolidAccent,
            inst_hover,
            false,
            p,
        );
        push_clipped_hit(
            out,
            body,
            inst_btn,
            MainHit::OpenInstantiateModal(bp.id.clone()),
        );
        surfaces::page_button(
            list,
            log_btn,
            Some(Icon::UPLOAD),
            log_label,
            ButtonTone::Secondary,
            log_hover,
            false,
            p,
        );
        push_clipped_hit(out, body, log_btn, MainHit::ImportChatLogPersona);
    } else {
        let inst_w = (text::measure(inst_label, TextStyle::Label) + 46.0).clamp(186.0, 232.0);
        let log_w = (text::measure(log_label, TextStyle::Label) + 44.0)
            .clamp(164.0, (inner_w - inst_w - 10.0).max(140.0));
        let inst_btn = Rect::from_size(inner_l, footer_r.top + 11.0, inst_w, 36.0);
        let log_btn = Rect::from_size(inst_btn.right + 10.0, footer_r.top + 11.0, log_w, 36.0);

        surfaces::page_button(
            list,
            inst_btn,
            Some(Icon::SPARKLES),
            inst_label,
            ButtonTone::SolidAccent,
            inst_hover,
            false,
            p,
        );
        push_clipped_hit(
            out,
            body,
            inst_btn,
            MainHit::OpenInstantiateModal(bp.id.clone()),
        );

        surfaces::page_button(
            list,
            log_btn,
            Some(Icon::UPLOAD),
            log_label,
            ButtonTone::Secondary,
            log_hover,
            false,
            p,
        );
        push_clipped_hit(out, body, log_btn, MainHit::ImportChatLogPersona);
    }

    y = hero.bottom + 26.0;

    // ── 4.2 已实例化的对话列表 ──
    paint_section_band(
        list,
        col_x,
        col_x + col_w,
        y,
        Icon::MESSAGE_SQUARE,
        mochi_i18n::pick("伙伴对话", "Conversations"),
        Some(instances.len()),
        None,
        p,
    );
    y += 32.0;

    if instances.is_empty() {
        let empty_r = Rect::from_size(col_x, y, col_w, 88.0);
        let empty_hover = ctx
            .hovered_hit
            .is_some_and(|h| matches!(h, MainHit::OpenInstantiateModal(id) if id == &bp.id));
        surfaces::card_box(
            list,
            empty_r,
            surfaces::SECTION_RADIUS,
            empty_hover,
            false,
            p,
        );

        let ic_box = Rect::from_size(
            empty_r.left + (empty_r.width() - 34.0) * 0.5,
            empty_r.top + 16.0,
            34.0,
            34.0,
        );
        paint_icon_badge(list, ic_box, Icon::SPARKLES, 16.0, p.accent, p);
        list.text_run(
            Rect::new(
                empty_r.left + 20.0,
                ic_box.bottom + 8.0,
                empty_r.right - 20.0,
                ic_box.bottom + 28.0,
            ),
            mochi_i18n::pick("暂无对话", "No conversations yet"),
            TextStyle::Label,
            p.foreground,
            Align::Center,
            Emphasis::Bold,
        );
        push_clipped_hit(
            out,
            body,
            empty_r,
            MainHit::OpenInstantiateModal(bp.id.clone()),
        );
        y += 102.0;
    } else {
        for inst in instances {
            let row = Rect::from_size(col_x, y, col_w, 76.0);
            if row.bottom > body.top && row.top < body.bottom {
                let row_hover = ctx.hovered_hit.is_some_and(
                    |h| matches!(h, MainHit::SelectConversationFromRole(id) if id == &inst.id),
                );
                surfaces::card_box(list, row, surfaces::SECTION_RADIUS, row_hover, false, p);

                let av_preset = if !inst.instance_avatar.trim().is_empty() {
                    inst.instance_avatar.as_str()
                } else {
                    bp.avatar_preset.as_str()
                };
                paint_avatar_badge(
                    list,
                    Rect::from_size(row.left + 16.0, row.top + 16.0, 44.0, 44.0),
                    av_preset,
                    bp.accent_color,
                    Some(!bp.status_badge.contains("睡")),
                    p,
                );

                let jump_btn = Rect::from_size(row.right - 106.0, row.top + 23.0, 90.0, 30.0);
                let title_l = row.left + 72.0;
                let time_str = format_short_time(inst.last_active_at, now_ms);
                let time_w = if time_str.is_empty() {
                    0.0
                } else {
                    text::measure(&time_str, TextStyle::Tiny) + 10.0
                };
                let title_r = (jump_btn.left - 12.0 - time_w).max(title_l + 60.0);
                list.text_run(
                    Rect::new(title_l, row.top + 14.0, title_r, row.top + 35.0),
                    text::ellipsize(&inst.title, TextStyle::Label, title_r - title_l),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                if !time_str.is_empty() {
                    list.text_aligned(
                        Rect::new(
                            title_r + 4.0,
                            row.top + 16.0,
                            jump_btn.left - 12.0,
                            row.top + 34.0,
                        ),
                        time_str,
                        TextStyle::Tiny,
                        p.muted,
                        Align::Trailing,
                    );
                }

                let cond_summary = if inst.initial_conditions.is_empty() {
                    clean_status_label(&bp.status_badge).to_owned()
                } else {
                    inst.initial_conditions
                        .iter()
                        .map(|c| format!("{}: {}", c.label, c.value))
                        .collect::<Vec<_>>()
                        .join("  ·  ")
                };
                list.icon_centered(
                    Rect::from_size(title_l, row.top + 42.0, 14.0, 14.0),
                    Icon::LOCK,
                    11.0,
                    p.muted,
                );
                list.text(
                    Rect::new(
                        title_l + 18.0,
                        row.top + 39.0,
                        jump_btn.left - 12.0,
                        row.bottom - 12.0,
                    ),
                    text::ellipsize(
                        &cond_summary,
                        TextStyle::Caption,
                        (jump_btn.left - title_l - 30.0).max(40.0),
                    ),
                    TextStyle::Caption,
                    p.muted,
                );

                surfaces::button(
                    list,
                    jump_btn,
                    Some(Icon::ARROW_RIGHT),
                    mochi_i18n::pick("进入对话", "Open"),
                    if row_hover {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    },
                    row_hover,
                    false,
                    p,
                );
                push_clipped_hit(
                    out,
                    body,
                    row,
                    MainHit::SelectConversationFromRole(inst.id.clone()),
                );
            }
            y += 86.0;
        }
    }

    out.messages_content_height = (y + ctx.roles_scroll - body.top + 24.0).max(0.0);
    paint_thin_scrollbar(
        list,
        body.right,
        body,
        ctx.roles_scroll,
        out.messages_content_height,
        p,
    );

    list.pop_clip();
    list.pop_clip();
}

mod empty_state;
use empty_state::{paint_zero_blueprints_empty, push_clipped_hit};

fn paint_instantiation_ceremony(
    list: &mut DrawList,
    area: Rect,
    form: &mut PersonaConfigForm,
    focused_slot: Option<usize>,
    ctx: &ViewContext<'_>,
    p: &Palette,
    out: &mut MainLayout,
) {
    let card_w = (area.width() - 48.0).clamp(360.0, 700.0);
    let card_h = (area.height() - 36.0).clamp(360.0, 720.0);
    let card = Rect::from_size(
        area.left + (area.width() - card_w) * 0.5,
        area.top + ((area.height() - card_h) * 0.5).max(16.0),
        card_w,
        card_h,
    );

    list.elevation(card, surfaces::SECTION_RADIUS, Elevation::Dialog, p);
    surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
    out.drawer_area = card;

    let left = card.left + 24.0;
    let right = card.right - 24.0;
    let content_w = (right - left).max(200.0);

    // ── 顶部标题栏 ──
    let mut hy = card.top + 18.0;
    let icon_r = Rect::from_size(left, hy + 2.0, 32.0, 32.0);
    paint_icon_badge(list, icon_r, Icon::SPARKLES, 16.0, p.accent, p);

    let close_r = Rect::from_size(right - 28.0, hy + 2.0, 28.0, 28.0);
    let close_hover = ctx.hovered_hit == Some(&MainHit::CancelInstantiate);
    if close_hover {
        list.hover_fill(close_r, 4.0, p);
    }
    list.icon_centered(
        close_r,
        Icon::X,
        15.0,
        if close_hover { p.foreground } else { p.muted },
    );
    out.entries.push((close_r, MainHit::CancelInstantiate));

    list.text_run(
        Rect::new(icon_r.right + 12.0, hy, close_r.left - 8.0, hy + 22.0),
        mochi_i18n::pick("新建对话", "New Conversation"),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    hy += 40.0;

    // 不可变锁定提示条（完整换行不截断）
    let warn_text = mochi_i18n::pick(
        "开启对话后，初始条件将无法修改。",
        "Initial conditions cannot be changed after starting the conversation.",
    );
    let warn_lines = wrap_lines(warn_text, TextStyle::Tiny, content_w - 44.0);
    let warn_h = (warn_lines.len().min(2) as f32 * 17.0 + 14.0).max(36.0);
    let warn_r = Rect::new(left, hy, right, hy + warn_h);
    let dark = theme::is_dark(p);
    let warn_tint = 0xD97706u32;
    list.rounded_rect_alpha(
        warn_r,
        theme::RADIUS_CONTROL,
        theme::mix(
            warn_tint,
            if dark { p.surface_elevated } else { 0xFFFFFF },
            if dark { 0.22 } else { 0.10 },
        ),
        0.95,
    );
    list.rounded_border(
        warn_r,
        theme::RADIUS_CONTROL,
        theme::mix(warn_tint, p.border, 0.45),
    );
    list.rounded_rect(
        Rect::new(
            warn_r.left + 4.0,
            warn_r.top + 6.0,
            warn_r.left + 7.0,
            warn_r.bottom - 6.0,
        ),
        1.5,
        warn_tint,
    );
    list.icon_centered(
        Rect::from_size(
            warn_r.left + 11.0,
            warn_r.top + (warn_h - 16.0) * 0.5,
            16.0,
            16.0,
        ),
        Icon::LOCK,
        13.0,
        if dark { 0xFBBF24 } else { 0xB45309 },
    );
    let mut wy = warn_r.top + 7.0;
    for line in warn_lines.into_iter().take(2) {
        list.text(
            Rect::new(warn_r.left + 32.0, wy, warn_r.right - 10.0, wy + 17.0),
            line,
            TextStyle::Tiny,
            p.foreground,
        );
        wy += 17.0;
    }
    hy = warn_r.bottom + 14.0;
    list.hline(card.left, card.right, hy, p.border);

    // ── 可滚动表单主体 ──
    let footer_h = 62.0;
    let footer_top = card.bottom - footer_h;
    let body_rect = Rect::new(card.left, hy + 1.0, card.right, footer_top);
    out.drawer_body_area = body_rect;
    list.push_clip(body_rect);

    let clip_hit = |r: Rect| -> Option<Rect> {
        if r.bottom > body_rect.top && r.top < body_rect.bottom {
            Some(Rect::new(
                r.left,
                r.top.max(body_rect.top),
                r.right,
                r.bottom.min(body_rect.bottom),
            ))
        } else {
            None
        }
    };

    let mut y = body_rect.top + 16.0 - ctx.drawer_scroll;

    // ── Section 1: 头像与名称 ──
    paint_section_band(
        list,
        left,
        right,
        y,
        Icon::USER_ROUND,
        mochi_i18n::pick("身份与头像", "Identity & Avatar"),
        None,
        None,
        p,
    );
    y += 28.0;

    let mut ax = left;
    for (av_id, av_label) in mochi_core::peers::PRESET_AVATARS {
        let cell_w = 56.0;
        if ax > left && ax + cell_w > right {
            ax = left;
            y += 66.0;
        }
        let av_r = Rect::from_size(ax + 6.0, y + 3.0, 44.0, 44.0);
        let selected = form.selected_avatar == *av_id;
        let hovered = ctx
            .hovered_hit
            .is_some_and(|h| matches!(h, MainHit::PickAvatarPreset(id) if id == *av_id));
        if selected || hovered {
            let ring = Rect::from_size(ax + 2.0, y - 1.0, 52.0, 52.0);
            list.rounded_rect_alpha(
                ring,
                6.0,
                if selected { p.accent } else { p.foreground },
                if selected { 0.14 } else { 0.06 },
            );
            list.rounded_border(ring, 6.0, if selected { p.accent } else { p.border });
        }
        paint_avatar_badge(list, av_r, av_id, 0x2563EB, None, p);
        if selected {
            let chk = Rect::from_size(av_r.right - 13.0, av_r.top - 2.0, 15.0, 15.0);
            list.rounded_rect(chk, 3.0, p.accent);
            list.icon_centered(chk, Icon::CHECK, 10.0, surfaces::on_accent_color(p));
        }
        list.text_aligned(
            Rect::from_size(ax, y + 49.0, cell_w, 15.0),
            *av_label,
            TextStyle::Tiny,
            if selected { p.accent_text() } else { p.muted },
            Align::Center,
        );
        if let Some(cr) = clip_hit(Rect::from_size(ax, y - 1.0, cell_w, 64.0)) {
            out.entries
                .push((cr, MainHit::PickAvatarPreset((*av_id).to_owned())));
        }
        ax += cell_w + 4.0;
    }
    let mut custom_wrapped = false;
    if ax > left && ax + 88.0 > right {
        ax = left;
        y += 68.0;
        custom_wrapped = true;
    }
    let custom_btn = Rect::from_size(
        ax + 4.0,
        y + if custom_wrapped { 2.0 } else { 8.0 },
        86.0,
        32.0,
    );
    let is_custom = form.selected_avatar.starts_with("custom:");
    surfaces::button(
        list,
        custom_btn,
        Some(Icon::IMAGE),
        mochi_i18n::pick("本地图", "Image"),
        if is_custom {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        },
        ctx.hovered_hit == Some(&MainHit::PickCustomAvatarFile),
        false,
        p,
    );
    if let Some(cr) = clip_hit(custom_btn) {
        out.entries.push((cr, MainHit::PickCustomAvatarFile));
    }
    y += if custom_wrapped { 50.0 } else { 72.0 };

    // 伙伴名称（Slot 17）
    let name_lbl = mochi_i18n::pick("伙伴名称", "Companion's Name");
    let name_lbl_w = text::measure(name_lbl, TextStyle::Caption) + 4.0;
    list.text_run(
        Rect::new(left, y, left + name_lbl_w + 8.0, y + 19.0),
        name_lbl,
        TextStyle::Caption,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    paint_pill_badge(
        list,
        Rect::from_size(left + name_lbl_w + 6.0, y + 1.0, 36.0, 17.0),
        mochi_i18n::pick("必填", "Req"),
        true,
        p,
    );
    y += 23.0;
    let r_title = Rect::new(left, y, right, y + 34.0);
    paint_well_singleline(
        list,
        &mut form.fields[17],
        r_title,
        focused_slot == Some(17),
        ctx.hovered_hit == Some(&MainHit::ConfigField(17)),
        false,
        p,
    );
    out.config_field_rects[17] = r_title;
    if let Some(cr) = clip_hit(r_title) {
        out.entries.push((cr, MainHit::ConfigField(17)));
    }
    y += 48.0;

    // ── Section 2: 初始锁定条件 ──
    paint_section_band(
        list,
        left,
        right,
        y,
        Icon::LOCK,
        mochi_i18n::pick("初始锁定条件", "Initial Conditions"),
        None,
        Some(mochi_i18n::pick(
            "可点选预设档位或自定义输入",
            "Pick a preset or type custom",
        )),
        p,
    );
    y += 28.0;

    let cond_count = form.condition_specs.len().clamp(1, 5);
    for idx in 0..cond_count {
        let slot = 18 + idx;
        let spec_label = form.condition_specs[idx].label.clone();
        let spec_req = form.condition_specs[idx].required;
        let spec_opts = form.condition_specs[idx].options.clone();
        let cur_val = form.fields[slot].text().trim().to_owned();

        let lbl_w = text::measure(&spec_label, TextStyle::Caption) + 4.0;
        list.text_run(
            Rect::new(left, y, (left + lbl_w + 8.0).min(right - 46.0), y + 19.0),
            &spec_label,
            TextStyle::Caption,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        let tag_x = (left + lbl_w + 6.0).min(right - 40.0);
        paint_pill_badge(
            list,
            Rect::from_size(tag_x, y + 1.0, 36.0, 17.0),
            if spec_req {
                mochi_i18n::pick("必填", "Req")
            } else {
                mochi_i18n::pick("选填", "Opt")
            },
            spec_req,
            p,
        );
        y += 23.0;

        if !spec_opts.is_empty() {
            let mut cx = left;
            for (opt_idx, opt) in spec_opts.iter().enumerate() {
                let disp = text::ellipsize(opt, TextStyle::Tiny, content_w - 22.0);
                let pw = (text::measure(&disp, TextStyle::Tiny) + 20.0).min(content_w);
                if cx > left && cx + pw > right {
                    cx = left;
                    y += 30.0;
                }
                let pill = Rect::from_size(cx, y, pw, 25.0);
                let selected = cur_val == opt.trim();
                let hovered = ctx.hovered_hit == Some(&MainHit::PickConditionOption(idx, opt_idx));
                surfaces::button(
                    list,
                    pill,
                    None,
                    &disp,
                    if selected {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    },
                    hovered,
                    false,
                    p,
                );
                if let Some(cr) = clip_hit(pill) {
                    out.entries
                        .push((cr, MainHit::PickConditionOption(idx, opt_idx)));
                }
                cx += pw + 6.0;
            }
            y += 31.0;
        }

        let rf = Rect::new(left, y, right, y + 34.0);
        paint_well_singleline(
            list,
            &mut form.fields[slot],
            rf,
            focused_slot == Some(slot),
            ctx.hovered_hit == Some(&MainHit::ConfigField(slot)),
            false,
            p,
        );
        out.config_field_rects[slot] = rf;
        if let Some(cr) = clip_hit(rf) {
            out.entries.push((cr, MainHit::ConfigField(slot)));
        }
        y += 44.0;
    }

    // 知识库和日程读取权限。
    y += 4.0;
    paint_section_band(
        list,
        left,
        right,
        y,
        Icon::SHIELD,
        mochi_i18n::pick("权限", "Data Permissions"),
        None,
        None,
        p,
    );
    y += 28.0;

    let inst_title = {
        let t = form.fields[17].text().trim();
        if t.is_empty() {
            "TA"
        } else {
            t
        }
    };
    let lib_box = Rect::new(left, y, right, y + 54.0);
    let lib_on = form.create_parallel_library;
    let lib_hover = ctx.hovered_hit == Some(&MainHit::ToggleCreateParallelLib);
    surfaces::card_box(
        list,
        lib_box,
        surfaces::CONTROL_RADIUS,
        lib_hover,
        lib_on,
        p,
    );
    surfaces::accent_checkbox(
        list,
        Rect::from_size(lib_box.left + 12.0, lib_box.top + 19.0, 16.0, 16.0),
        lib_on,
        lib_hover,
        p,
    );
    list.icon_centered(
        Rect::from_size(lib_box.left + 36.0, lib_box.top + 10.0, 16.0, 16.0),
        Icon::BOOK_OPEN,
        14.0,
        if lib_on { p.accent_text() } else { p.muted },
    );
    list.text_run(
        Rect::new(
            lib_box.left + 56.0,
            lib_box.top + 8.0,
            lib_box.right - 12.0,
            lib_box.top + 27.0,
        ),
        text::ellipsize(
            &format!("为 TA 创建独立的左侧平行知识库〈{}的408笔记〉", inst_title),
            TextStyle::Caption,
            lib_box.width() - 68.0,
        ),
        TextStyle::Caption,
        if lib_on {
            p.accent_text()
        } else {
            p.foreground
        },
        Align::Leading,
        Emphasis::Bold,
    );
    list.text(
        Rect::new(
            lib_box.left + 36.0,
            lib_box.top + 29.0,
            lib_box.right - 12.0,
            lib_box.bottom - 6.0,
        ),
        mochi_i18n::pick(
            "学习笔记写入伙伴自己的笔记库，章节按日历推进。",
            "Study notes are saved in the companion’s notebook. Chapters advance by date.",
        ),
        TextStyle::Tiny,
        p.muted,
    );
    if let Some(cr) = clip_hit(lib_box) {
        out.entries.push((cr, MainHit::ToggleCreateParallelLib));
    }
    y += 62.0;

    // 日程授权开关
    let ag_row = Rect::new(left, y, right, y + 38.0);
    let ag_hover = ctx.hovered_hit == Some(&MainHit::ToggleInstAgenda);
    surfaces::card_box(
        list,
        ag_row,
        surfaces::CONTROL_RADIUS,
        ag_hover,
        form.mount_agenda,
        p,
    );
    surfaces::accent_checkbox(
        list,
        Rect::from_size(ag_row.left + 12.0, ag_row.top + 11.0, 16.0, 16.0),
        form.mount_agenda,
        ag_hover,
        p,
    );
    list.icon_centered(
        Rect::from_size(ag_row.left + 36.0, ag_row.top + 11.0, 16.0, 16.0),
        Icon::CALENDAR,
        14.0,
        if form.mount_agenda {
            p.accent_text()
        } else {
            p.muted
        },
    );
    list.text(
        Rect::new(
            ag_row.left + 56.0,
            ag_row.top + 9.0,
            ag_row.right - 12.0,
            ag_row.bottom - 9.0,
        ),
        mochi_i18n::pick("读取和同步我的日程", "Allow reading & syncing my schedule"),
        TextStyle::Caption,
        if form.mount_agenda {
            p.accent_text()
        } else {
            p.foreground
        },
    );
    if let Some(cr) = clip_hit(ag_row) {
        out.entries.push((cr, MainHit::ToggleInstAgenda));
    }
    y += 46.0;

    // 个人知识库只读授权开关
    let kb_row = Rect::new(left, y, right, y + 38.0);
    let kb_hover = ctx.hovered_hit == Some(&MainHit::ToggleInstKb);
    surfaces::card_box(
        list,
        kb_row,
        surfaces::CONTROL_RADIUS,
        kb_hover,
        form.mount_kb,
        p,
    );
    surfaces::accent_checkbox(
        list,
        Rect::from_size(kb_row.left + 12.0, kb_row.top + 11.0, 16.0, 16.0),
        form.mount_kb,
        kb_hover,
        p,
    );
    list.icon_centered(
        Rect::from_size(kb_row.left + 36.0, kb_row.top + 11.0, 16.0, 16.0),
        Icon::FOLDER,
        14.0,
        if form.mount_kb {
            p.accent_text()
        } else {
            p.muted
        },
    );
    list.text(
        Rect::new(
            kb_row.left + 56.0,
            kb_row.top + 9.0,
            kb_row.right - 12.0,
            kb_row.bottom - 9.0,
        ),
        mochi_i18n::pick(
            "只读访问所选知识库",
            "Allow read-only access to selected vaults",
        ),
        TextStyle::Caption,
        if form.mount_kb {
            p.accent_text()
        } else {
            p.foreground
        },
    );
    if let Some(cr) = clip_hit(kb_row) {
        out.entries.push((cr, MainHit::ToggleInstKb));
    }
    y += 44.0;

    if form.mount_kb {
        if ctx.user_libraries.is_empty() {
            list.text(
                Rect::new(left + 12.0, y, right, y + 20.0),
                mochi_i18n::pick(
                    "当前工作区暂无可勾选的个人知识库，进入对话后可随时在右侧勾选",
                    "No personal vaults found in current workspace yet",
                ),
                TextStyle::Tiny,
                p.muted,
            );
            y += 24.0;
        } else {
            let mut lx = left + 4.0;
            for (lib_name, lib_path) in ctx.user_libraries {
                let checked = form.selected_kb_paths.iter().any(|k| k == lib_path);
                let pw = (text::measure(lib_name, TextStyle::Tiny) + 36.0).min(content_w - 8.0);
                if lx > left + 4.0 && lx + pw > right {
                    lx = left + 4.0;
                    y += 30.0;
                }
                let pill = Rect::from_size(lx, y, pw, 25.0);
                let hovered = ctx.hovered_hit.is_some_and(
                    |h| matches!(h, MainHit::ToggleInstKbLibrary(kp) if kp == lib_path),
                );
                surfaces::button(
                    list,
                    pill,
                    Some(if checked { Icon::CHECK } else { Icon::FOLDER }),
                    lib_name,
                    if checked {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    },
                    hovered,
                    false,
                    p,
                );
                if let Some(cr) = clip_hit(pill) {
                    out.entries
                        .push((cr, MainHit::ToggleInstKbLibrary(lib_path.clone())));
                }
                lx += pw + 6.0;
            }
            y += 34.0;
        }
    }

    out.drawer_content_height = (y + ctx.drawer_scroll - body_rect.top + 16.0).max(0.0);
    paint_thin_scrollbar(
        list,
        card.right,
        body_rect,
        ctx.drawer_scroll,
        out.drawer_content_height,
        p,
    );
    list.pop_clip();

    // ── 底部固定确认栏 ──
    list.hline(card.left, card.right, footer_top, p.border);
    if !form.instantiation_error.is_empty() {
        list.icon_centered(
            Rect::from_size(left, footer_top + 22.0, 16.0, 16.0),
            Icon::ALERT_CIRCLE,
            14.0,
            p.danger,
        );
        list.text(
            Rect::new(
                left + 20.0,
                footer_top + 20.0,
                right - 262.0,
                card.bottom - 14.0,
            ),
            text::ellipsize(
                &form.instantiation_error,
                TextStyle::Tiny,
                (content_w - 282.0).max(40.0),
            ),
            TextStyle::Tiny,
            p.danger,
        );
    }

    let ok_btn = Rect::from_size(right - 160.0, card.bottom - 48.0, 160.0, 36.0);
    let cancel_btn = Rect::from_size(ok_btn.left - 10.0 - 86.0, card.bottom - 48.0, 86.0, 36.0);

    surfaces::page_button(
        list,
        cancel_btn,
        None,
        mochi_i18n::pick("取消", "Cancel"),
        ButtonTone::Secondary,
        ctx.hovered_hit == Some(&MainHit::CancelInstantiate),
        false,
        p,
    );
    out.entries.push((cancel_btn, MainHit::CancelInstantiate));

    surfaces::page_button(
        list,
        ok_btn,
        Some(Icon::LOCK),
        mochi_i18n::pick("锁定并开启对话", "Lock & Start"),
        ButtonTone::SolidAccent,
        ctx.hovered_hit == Some(&MainHit::ConfirmInstantiate),
        false,
        p,
    );
    out.entries.push((ok_btn, MainHit::ConfirmInstantiate));
}
