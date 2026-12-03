//! 扩展视图与抽屉绘制：日常动态、一周作息节奏预览、以及「初始锁定条件 + 结构化记忆沉淀 + 关联墨池文档」抽屉。

use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::surfaces::{self, ButtonTone};
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};

use super::chat_paint::wrap_lines;
use super::{
    format_short_time, paint_avatar_badge, paint_icon_badge, paint_pill_badge,
    paint_thin_scrollbar, MainHit, MainLayout, ViewContext,
};

pub fn paint_moments_page(
    list: &mut DrawList,
    area: Rect,
    ctx: &ViewContext<'_>,
    now_ms: i64,
    p: &Palette,
    out: &mut MainLayout,
) {
    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.background);

    let header = Rect::new(area.left, area.top, area.right, area.top + 64.0);
    list.rect(header, p.surface_elevated);
    list.hline(header.left, header.right, header.bottom - 1.0, p.border);

    let badge_r = Rect::from_size(header.left + 22.0, header.top + 16.0, 32.0, 32.0);
    paint_icon_badge(list, badge_r, Icon::SPARKLES, 16.0, p.accent, p);

    let right_limit = if ctx.agents.is_empty() {
        header.right - 22.0
    } else {
        header.right - 154.0
    };
    list.text_run(
        Rect::new(
            badge_r.right + 12.0,
            header.top + 20.0,
            right_limit,
            header.top + 44.0,
        ),
        mochi_i18n::text("ui.peers.moments.title"),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    if !ctx.agents.is_empty() {
        let poke_btn = Rect::from_size(header.right - 138.0, header.top + 16.0, 116.0, 32.0);
        surfaces::page_button(
            list,
            poke_btn,
            Some(Icon::REFRESH_CW),
            mochi_i18n::text("ui.peers.action.proactive_poke"),
            ButtonTone::SolidAccent,
            ctx.hovered_hit == Some(&MainHit::TriggerCruiser),
            false,
            p,
        );
        out.entries.push((poke_btn, MainHit::TriggerCruiser));
    }

    let feed_area = Rect::new(area.left, header.bottom, area.right, area.bottom);
    out.messages_area = feed_area;
    list.push_clip(feed_area);

    let col_w = (feed_area.width() - 48.0).clamp(280.0, 680.0);
    let col_x = feed_area.left + (feed_area.width() - col_w) * 0.5;
    let mut y = feed_area.top + 22.0 - ctx.moments_scroll;

    if ctx.moments.is_empty() {
        let empty_card = Rect::from_size(col_x, y + 24.0, col_w, 168.0);
        surfaces::solid_card(list, empty_card, surfaces::SECTION_RADIUS, p);
        let ic = Rect::from_size(
            empty_card.left + (col_w - 40.0) * 0.5,
            empty_card.top + 28.0,
            40.0,
            40.0,
        );
        paint_icon_badge(list, ic, Icon::SPARKLES, 18.0, p.accent, p);
        list.text_run(
            Rect::new(
                empty_card.left + 20.0,
                ic.bottom + 14.0,
                empty_card.right - 20.0,
                ic.bottom + 36.0,
            ),
            mochi_i18n::pick("暂无伙伴动态", "No Feed Posts Yet"),
            TextStyle::Label,
            p.foreground,
            Align::Center,
            Emphasis::Bold,
        );
        list.text_aligned(
            Rect::new(
                empty_card.left + 24.0,
                ic.bottom + 40.0,
                empty_card.right - 24.0,
                empty_card.bottom - 14.0,
            ),
            mochi_i18n::text("ui.peers.moments.empty"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    }

    let dark = theme::is_dark(p);
    for post in ctx.moments {
        let ag = ctx.agent_map.get(&post.agent_id);
        let lines = wrap_lines(&post.content, TextStyle::Body, col_w - 92.0);
        let line_h = TextStyle::Body.line_height().max(22.0);
        let card_extra = if post.link_card.is_some() { 60.0 } else { 0.0 };
        let comments_extra = if post.comments.is_empty() {
            0.0
        } else {
            post.comments.len() as f32 * 22.0 + 16.0
        };
        let total_h = 48.0 + lines.len() as f32 * line_h + card_extra + comments_extra + 42.0;
        let card = Rect::from_size(col_x, y, col_w, total_h);

        if card.bottom > feed_area.top && card.top < feed_area.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);

            let av = Rect::from_size(card.left + 18.0, card.top + 16.0, 42.0, 42.0);
            if let Some(a) = ag {
                paint_avatar_badge(list, av, &a.avatar_preset, a.accent_color, None, p);
                list.text_run(
                    Rect::new(
                        av.right + 12.0,
                        card.top + 14.0,
                        card.right - 96.0,
                        card.top + 36.0,
                    ),
                    &a.role_tag,
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
            }
            list.text_aligned(
                Rect::new(
                    card.right - 96.0,
                    card.top + 16.0,
                    card.right - 18.0,
                    card.top + 34.0,
                ),
                format_short_time(post.created_at, now_ms),
                TextStyle::Tiny,
                p.muted,
                Align::Trailing,
            );

            let mut cy = card.top + 42.0;
            for line in &lines {
                list.text(
                    Rect::new(av.right + 12.0, cy, card.right - 18.0, cy + line_h),
                    line,
                    TextStyle::Body,
                    p.foreground,
                );
                cy += line_h;
            }
            cy += 8.0;

            if let Some(link) = &post.link_card {
                let lr = Rect::new(av.right + 12.0, cy, card.right - 18.0, cy + 50.0);
                let l_hover = ctx
                    .hovered_hit
                    .is_some_and(|h| matches!(h, MainHit::OpenLinkUrl(u) if u == &link.url));
                surfaces::card_box(list, lr, 4.0, l_hover, false, p);
                list.icon_centered(
                    Rect::from_size(lr.left + 10.0, lr.top + 9.0, 14.0, 14.0),
                    Icon::LINK,
                    12.0,
                    p.accent_text(),
                );
                list.text_run(
                    Rect::new(lr.left + 28.0, lr.top + 6.0, lr.right - 10.0, lr.top + 26.0),
                    text::ellipsize(&link.title, TextStyle::Caption, lr.width() - 38.0),
                    TextStyle::Caption,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                list.text(
                    Rect::new(
                        lr.left + 28.0,
                        lr.top + 27.0,
                        lr.right - 10.0,
                        lr.bottom - 5.0,
                    ),
                    text::ellipsize(&link.source_name, TextStyle::Tiny, lr.width() - 38.0),
                    TextStyle::Tiny,
                    p.muted,
                );
                out.entries
                    .push((lr, MainHit::OpenLinkUrl(link.url.clone())));
                cy += 58.0;
            }

            let like_count = post.liked_agent_ids.len() + usize::from(post.liked_by_user);
            let like_btn = Rect::from_size(av.right + 12.0, cy, 68.0, 26.0);
            let like_hover = ctx
                .hovered_hit
                .is_some_and(|h| matches!(h, MainHit::LikeMoment(id) if id == &post.id));
            surfaces::button(
                list,
                like_btn,
                Some(Icon::STAR),
                &like_count.to_string(),
                if post.liked_by_user {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Secondary
                },
                like_hover,
                false,
                p,
            );
            out.entries
                .push((like_btn, MainHit::LikeMoment(post.id.clone())));

            let chat_btn = Rect::from_size(like_btn.right + 8.0, cy, 98.0, 26.0);
            let chat_hover = ctx
                .hovered_hit
                .is_some_and(|h| matches!(h, MainHit::CommentMomentToChat(id) if id == &post.id));
            surfaces::button(
                list,
                chat_btn,
                Some(Icon::MESSAGE_SQUARE),
                mochi_i18n::text("ui.peers.moments.comment"),
                ButtonTone::Secondary,
                chat_hover,
                false,
                p,
            );
            out.entries
                .push((chat_btn, MainHit::CommentMomentToChat(post.id.clone())));
            cy += 34.0;

            if !post.comments.is_empty() {
                let cbox = Rect::new(
                    av.right + 12.0,
                    cy,
                    card.right - 18.0,
                    cy + post.comments.len() as f32 * 22.0 + 10.0,
                );
                list.rounded_rect_alpha(
                    cbox,
                    4.0,
                    if dark { 0x000000 } else { p.foreground },
                    if dark { 0.20 } else { 0.035 },
                );
                list.rounded_border(cbox, 4.0, p.border);
                for (i, cm) in post.comments.iter().enumerate() {
                    let cr = Rect::from_size(
                        cbox.left + 10.0,
                        cbox.top + 5.0 + i as f32 * 22.0,
                        cbox.width() - 20.0,
                        20.0,
                    );
                    list.text(
                        cr,
                        text::ellipsize(
                            &format!("{}：{}", cm.sender_name, cm.content),
                            TextStyle::Caption,
                            cr.width(),
                        ),
                        TextStyle::Caption,
                        p.foreground,
                    );
                }
            }
        }
        y += total_h + 14.0;
    }

    out.messages_content_height = (y + ctx.moments_scroll - feed_area.top + 24.0).max(0.0);
    paint_thin_scrollbar(
        list,
        feed_area.right,
        feed_area,
        ctx.moments_scroll,
        out.messages_content_height,
        p,
    );
    list.pop_clip();
    list.pop_clip();
}

pub fn paint_simulator_page(
    list: &mut DrawList,
    area: Rect,
    ctx: &ViewContext<'_>,
    p: &Palette,
    out: &mut MainLayout,
) {
    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.background);

    // 顶部栏
    let header = Rect::new(area.left, area.top, area.right, area.top + 56.0);
    list.rect(header, p.surface_elevated);
    list.hline(header.left, header.right, header.bottom - 1.0, p.border);

    let pad = 24.0;
    let badge_r = Rect::from_size(area.left + pad, header.top + 13.0, 30.0, 30.0);
    paint_icon_badge(list, badge_r, Icon::ACTIVITY, 15.0, p.accent, p);
    list.text_run(
        Rect::new(
            badge_r.right + 12.0,
            header.top + 13.0,
            area.right - 156.0,
            header.top + 43.0,
        ),
        mochi_i18n::text("ui.peers.sim.title"),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    if ctx.agents.is_empty() {
        let card_w = (area.width() - 64.0).clamp(300.0, 520.0);
        let card = Rect::from_size(
            area.left + (area.width() - card_w) * 0.5,
            header.bottom + 72.0,
            card_w,
            156.0,
        );
        surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
        let ic = Rect::from_size(
            card.left + (card_w - 40.0) * 0.5,
            card.top + 24.0,
            40.0,
            40.0,
        );
        paint_icon_badge(list, ic, Icon::ACTIVITY, 18.0, p.accent, p);
        list.text_aligned(
            Rect::new(card.left + 24.0, ic.bottom + 16.0, card.right - 24.0, card.bottom - 18.0),
            mochi_i18n::pick(
                "创建角色模板后，可在此实时预览其一周作息与主动找你聊天的分布曲线",
                "Create a character blueprint first to preview its weekly routine & reach-out curve",
            ),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        list.pop_clip();
        return;
    }

    let rerun_btn = Rect::from_size(area.right - pad - 118.0, header.top + 12.0, 118.0, 32.0);
    surfaces::page_button(
        list,
        rerun_btn,
        Some(Icon::REFRESH_CW),
        mochi_i18n::text("ui.peers.sim.rerun"),
        ButtonTone::SolidAccent,
        ctx.hovered_hit == Some(&MainHit::RerunSimulation),
        false,
        p,
    );
    out.entries.push((rerun_btn, MainHit::RerunSimulation));

    let mut y = header.bottom + 18.0;

    // 角色切换胶囊条
    let mut ax = area.left + pad;
    let active_sim_id = ctx.sim_report.map(|r| r.agent_id.as_str());
    for ag in ctx.agents {
        let label = if ag.role_tag.trim().is_empty() {
            ag.name.as_str()
        } else {
            ag.role_tag.as_str()
        };
        let w = (text::measure(label, TextStyle::Caption) + 28.0).min(area.width() - pad * 2.0);
        if ax > area.left + pad && ax + w > area.right - pad {
            ax = area.left + pad;
            y += 34.0;
        }
        let pill = Rect::from_size(ax, y, w, 28.0);
        let active = active_sim_id == Some(ag.id.as_str());
        let hovered = ctx
            .hovered_hit
            .is_some_and(|h| matches!(h, MainHit::SelectSimAgent(id) if id == &ag.id));
        surfaces::button(
            list,
            pill,
            None,
            label,
            if active {
                ButtonTone::Primary
            } else {
                ButtonTone::Secondary
            },
            hovered,
            false,
            p,
        );
        out.entries
            .push((pill, MainHit::SelectSimAgent(ag.id.clone())));
        ax += w + 8.0;
    }
    y += 42.0;

    let Some(report) = ctx.sim_report else {
        list.pop_clip();
        return;
    };

    // 4 格核心指标卡片
    let metrics = [
        (
            mochi_i18n::pick("预计周主动私聊", "Est. Weekly DMs"),
            format!("{} {}", report.total_dms, mochi_i18n::pick("次", "")),
            0x10B981u32,
        ),
        (
            mochi_i18n::pick("日常动态分享", "Weekly Feed Posts"),
            format!("{} {}", report.total_moments, mochi_i18n::pick("条", "")),
            0x0EA5E9,
        ),
        (
            mochi_i18n::pick("休息时段活动", "Rest-Hour Activity"),
            format!(
                "{} {}",
                report.sleep_hours_triggers,
                mochi_i18n::pick("次", "")
            ),
            0x16A34A,
        ),
        (
            mochi_i18n::pick("未回复时最多连发", "Max Consecutive Unanswered Messages"),
            format!(
                "{} {}",
                report.max_unanswered_streak_observed,
                mochi_i18n::pick("次", "")
            ),
            0x8B5CF6,
        ),
    ];
    let card_w = ((area.width() - pad * 2.0 - 36.0) / 4.0).max(112.0);
    for (i, (label, val, col)) in metrics.iter().enumerate() {
        let r = Rect::from_size(
            area.left + pad + i as f32 * (card_w + 12.0),
            y,
            card_w,
            76.0,
        );
        surfaces::solid_card(list, r, surfaces::SECTION_RADIUS, p);
        list.circle(r.left + 17.0, r.top + 20.0, 3.2, *col);
        list.text(
            Rect::new(r.left + 25.0, r.top + 11.0, r.right - 10.0, r.top + 29.0),
            text::ellipsize(label, TextStyle::Tiny, r.width() - 35.0),
            TextStyle::Tiny,
            p.muted,
        );
        list.text_run(
            Rect::new(r.left + 14.0, r.top + 34.0, r.right - 10.0, r.bottom - 8.0),
            val.trim(),
            TextStyle::Metric,
            *col,
            Align::Leading,
            Emphasis::Bold,
        );
    }
    y += 92.0;

    // 曲线图 1：一周主动聊天意愿曲线
    let chart1 = Rect::new(
        area.left + pad,
        y,
        area.right - pad,
        (y + (area.height() - y - 34.0) * 0.54).max(y + 148.0),
    );
    surfaces::solid_card(list, chart1, surfaces::SECTION_RADIUS, p);
    list.text_run(
        Rect::new(
            chart1.left + 16.0,
            chart1.top + 10.0,
            chart1.right - 180.0,
            chart1.top + 30.0,
        ),
        mochi_i18n::pick("一周主动找你聊天意愿曲线", "7-Day Proactive Chat Rhythm"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    // 图例圆点
    paint_chart_legend(
        list,
        chart1.right - 16.0,
        chart1.top + 12.0,
        &[
            (0xEF4444, mochi_i18n::pick("主动私聊", "DM")),
            (0x0EA5E9, mochi_i18n::pick("日常动态", "Feed")),
        ],
        p,
    );

    let plot1 = Rect::new(
        chart1.left + 18.0,
        chart1.top + 38.0,
        chart1.right - 18.0,
        chart1.bottom - 26.0,
    );
    paint_chart_grid(list, plot1, p);
    if !report.samples.is_empty() && plot1.width() > 40.0 && plot1.height() > 30.0 {
        let n = report.samples.len().max(2) as f32;
        let mut pts = Vec::with_capacity(report.samples.len());
        for s in &report.samples {
            let px = plot1.left + (s.hour_index as f32 / (n - 1.0)) * plot1.width();
            let norm = (s.intensity / 1.5).clamp(0.0, 1.0);
            let py = plot1.bottom - norm * plot1.height();
            pts.push((px, py));
        }
        list.polyline(pts, p.accent, 2.0);
        for s in &report.samples {
            let px = plot1.left + (s.hour_index as f32 / (n - 1.0)) * plot1.width();
            let norm = (s.intensity / 1.5).clamp(0.0, 1.0);
            let py = plot1.bottom - norm * plot1.height();
            if s.triggered_dm {
                list.circle(px, py, 4.2, 0xEF4444);
                list.circle(px, py, 1.8, 0xFFFFFF);
            } else if s.triggered_moment {
                list.circle(px, py, 3.6, 0x0EA5E9);
                list.circle(px, py, 1.4, 0xFFFFFF);
            }
        }
    }
    y = chart1.bottom + 14.0;

    // 曲线图 2：一周心情与精力起伏
    let chart2 = Rect::new(
        area.left + pad,
        y,
        area.right - pad,
        (area.bottom - 18.0).max(y + 116.0),
    );
    surfaces::solid_card(list, chart2, surfaces::SECTION_RADIUS, p);
    list.text_run(
        Rect::new(
            chart2.left + 16.0,
            chart2.top + 10.0,
            chart2.right - 180.0,
            chart2.top + 30.0,
        ),
        mochi_i18n::pick("一周心情与精力起伏", "7-Day Mood & Energy"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    paint_chart_legend(
        list,
        chart2.right - 16.0,
        chart2.top + 12.0,
        &[
            (0xEC4899, mochi_i18n::pick("心情温度", "Mood")),
            (0x0EA5E9, mochi_i18n::pick("聊天精力", "Energy")),
        ],
        p,
    );
    let plot2 = Rect::new(
        chart2.left + 18.0,
        chart2.top + 36.0,
        chart2.right - 18.0,
        chart2.bottom - 24.0,
    );
    paint_chart_grid(list, plot2, p);
    if !report.samples.is_empty() && plot2.width() > 40.0 && plot2.height() > 24.0 {
        let n = report.samples.len().max(2) as f32;
        let p_pts: Vec<(f32, f32)> = report
            .samples
            .iter()
            .map(|s| {
                let px = plot2.left + (s.hour_index as f32 / (n - 1.0)) * plot2.width();
                let py = plot2.bottom - ((s.pleasure + 1.0) * 0.5).clamp(0.0, 1.0) * plot2.height();
                (px, py)
            })
            .collect();
        let a_pts: Vec<(f32, f32)> = report
            .samples
            .iter()
            .map(|s| {
                let px = plot2.left + (s.hour_index as f32 / (n - 1.0)) * plot2.width();
                let py = plot2.bottom - ((s.arousal + 1.0) * 0.5).clamp(0.0, 1.0) * plot2.height();
                (px, py)
            })
            .collect();
        list.polyline(p_pts, 0xEC4899, 1.8);
        list.polyline(a_pts, 0x0EA5E9, 1.8);
    }

    list.pop_clip();
}

fn paint_chart_legend(list: &mut DrawList, right: f32, y: f32, items: &[(u32, &str)], p: &Palette) {
    let mut rx = right;
    for (col, label) in items.iter().rev() {
        let lw = text::measure(label, TextStyle::Tiny) + 4.0;
        list.text_aligned(
            Rect::new(rx - lw, y, rx, y + 18.0),
            *label,
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );
        list.circle(rx - lw - 7.0, y + 9.0, 3.5, *col);
        rx -= lw + 22.0;
    }
}

fn paint_chart_grid(list: &mut DrawList, plot: Rect, p: &Palette) {
    if plot.width() < 40.0 || plot.height() < 24.0 {
        return;
    }
    let grid_col = theme::mix(p.border, p.surface, 0.55);
    for step in 0..=3 {
        let gy = plot.top + plot.height() * (step as f32 / 3.0);
        list.hline(plot.left, plot.right, gy, grid_col);
    }
    let days = ["D1", "D2", "D3", "D4", "D5", "D6", "D7"];
    let seg_w = plot.width() / 7.0;
    for (i, d) in days.iter().enumerate() {
        let dx = plot.left + i as f32 * seg_w;
        if i > 0 {
            list.vline(dx, plot.top, plot.bottom, grid_col);
        }
        list.text_aligned(
            Rect::from_size(dx, plot.bottom + 4.0, seg_w, 16.0),
            *d,
            TextStyle::Tiny,
            p.muted,
            Align::Center,
        );
    }
}

fn push_desk_hit(out: &mut MainLayout, body: Rect, rect: Rect, hit: MainHit) {
    let top = rect.top.max(body.top);
    let bottom = rect.bottom.min(body.bottom);
    if bottom > top + 2.0 {
        out.entries
            .push((Rect::new(rect.left, top, rect.right, bottom), hit));
    }
}

fn paint_desk_card_header(
    list: &mut DrawList,
    card: Rect,
    icon: Icon,
    title: &str,
    right_reserve: f32,
    p: &Palette,
) -> f32 {
    let pad = 12.0;
    list.icon_centered(
        Rect::from_size(card.left + pad, card.top + 10.0, 16.0, 16.0),
        icon,
        14.0,
        p.accent_text(),
    );
    let title_r = (card.right - pad - right_reserve).max(card.left + pad + 40.0);
    list.text_run(
        Rect::new(
            card.left + pad + 20.0,
            card.top + 7.0,
            title_r,
            card.top + 29.0,
        ),
        text::ellipsize(
            title,
            TextStyle::Caption,
            (title_r - card.left - pad - 20.0).max(20.0),
        ),
        TextStyle::Caption,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.hline(card.left + 1.0, card.right - 1.0, card.top + 36.0, p.border);
    card.top + 44.0
}

pub fn paint_side_desk(
    list: &mut DrawList,
    area: Rect,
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
    let header = Rect::new(area.left, area.top, area.right, area.top + header_h);
    list.rect(header, p.surface_elevated);
    list.hline(area.left, area.right, header.bottom - 1.0, p.border);

    let badge_r = Rect::from_size(area.left + pad, area.top + 13.0, 28.0, 28.0);
    paint_icon_badge(list, badge_r, Icon::COLUMNS, 14.0, p.accent, p);

    let close_r = Rect::from_size(area.right - pad - 28.0, area.top + 13.0, 28.0, 28.0);
    let close_hover = ctx.hovered_hit == Some(&MainHit::ToggleSideDesk);
    if close_hover {
        list.hover_fill(close_r, 4.0, p);
    }
    list.icon_centered(
        close_r,
        Icon::X,
        15.0,
        if close_hover { p.foreground } else { p.muted },
    );
    out.entries.push((close_r, MainHit::ToggleSideDesk));

    list.text_run(
        Rect::new(
            badge_r.right + 10.0,
            area.top + 13.0,
            close_r.left - 8.0,
            area.top + 41.0,
        ),
        mochi_i18n::text("ui.peers.desk.title"),
        TextStyle::Body16,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let body = Rect::new(area.left, header.bottom, area.right, area.bottom);
    out.drawer_body_area = body;
    list.push_clip(body);

    let card_l = area.left + pad;
    let card_r = area.right - pad - 4.0;
    let card_w = (card_r - card_l).max(160.0);
    let in_l = card_l + 12.0;
    let in_r = card_r - 12.0;
    let in_w = (in_r - in_l).max(120.0);
    let mut y = body.top + 12.0 - ctx.drawer_scroll;

    let active_conv = ctx
        .active_conv_id
        .and_then(|id| ctx.conversations.iter().find(|c| c.id == id));

    // ── 0. 实时数据读取权限管控 ──
    if let Some(conv) = active_conv {
        let eff_mounts = conv
            .instance_mounts
            .clone()
            .or_else(|| {
                ctx.agent_map
                    .get(&conv.blueprint_agent_id)
                    .map(|a| a.mounts.clone())
            })
            .unwrap_or_default();

        let mut lib_rows_h = 0.0f32;
        if eff_mounts.mount_workspace_kb && !ctx.user_libraries.is_empty() {
            let mut lx = 0.0f32;
            let mut rows = 1usize;
            for (lib_name, _) in ctx.user_libraries {
                let pw = (text::measure(lib_name, TextStyle::Tiny) + 32.0).min(in_w);
                if lx > 0.0 && lx + pw > in_w {
                    rows += 1;
                    lx = 0.0;
                }
                lx += pw + 6.0;
            }
            lib_rows_h = 6.0 + rows as f32 * 28.0;
        }
        let card_h = 44.0 + 3.0 * 32.0 + lib_rows_h + 10.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let mut cy = paint_desk_card_header(
                list,
                card,
                Icon::SHIELD,
                mochi_i18n::pick("读取权限", "Access Permissions"),
                0.0,
                p,
            );
            let perm_rows = [
                (
                    mochi_i18n::pick("联网搜索资料与表情包", "Web Search & Memes"),
                    eff_mounts.enable_web_search,
                    MainHit::ToggleLiveWebSearch,
                ),
                (
                    mochi_i18n::pick("读取与同步我的日程表", "Read & Sync Schedule"),
                    eff_mounts.mount_agenda,
                    MainHit::ToggleLiveAgenda,
                ),
                (
                    mochi_i18n::pick("只读翻阅我勾选的知识库", "Read-Only Selected Vaults"),
                    eff_mounts.mount_workspace_kb,
                    MainHit::ToggleLiveKb,
                ),
            ];
            for (i, (lbl, on, hit)) in perm_rows.into_iter().enumerate() {
                let row = Rect::from_size(in_l, cy, in_w, 32.0);
                if ctx.hovered_hit == Some(&hit) {
                    list.hover_fill(row, 4.0, p);
                }
                list.text(
                    Rect::new(
                        row.left + 2.0,
                        row.top + 6.0,
                        row.right - 42.0,
                        row.bottom - 6.0,
                    ),
                    text::ellipsize(lbl, TextStyle::Tiny, (row.width() - 46.0).max(20.0)),
                    TextStyle::Tiny,
                    p.foreground,
                );
                let sw = Rect::from_size(row.right - 36.0, row.top + 6.0, 34.0, 20.0);
                list.toggle_switch(sw, on, p);
                if i < 2 {
                    list.hline(in_l, in_r, row.bottom, p.border);
                }
                push_desk_hit(out, body, row, hit);
                cy += 32.0;
            }
            if eff_mounts.mount_workspace_kb && !ctx.user_libraries.is_empty() {
                cy += 6.0;
                let mut lx = in_l;
                for (lib_name, lib_path) in ctx.user_libraries {
                    let checked = eff_mounts.kb_paths.iter().any(|k| k == lib_path);
                    let pw = (text::measure(lib_name, TextStyle::Tiny) + 32.0).min(in_w);
                    if lx > in_l && lx + pw > in_r {
                        lx = in_l;
                        cy += 28.0;
                    }
                    let pill = Rect::from_size(lx, cy, pw, 23.0);
                    let hovered = ctx.hovered_hit.is_some_and(
                        |h| matches!(h, MainHit::ToggleLiveKbLibrary(kp) if kp == lib_path),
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
                    push_desk_hit(
                        out,
                        body,
                        pill,
                        MainHit::ToggleLiveKbLibrary(lib_path.clone()),
                    );
                    lx += pw + 6.0;
                }
            }
        }
        y += card_h + 12.0;
    }

    // ── 1. 初始锁定条件（永久只读）──
    {
        let conds_len = active_conv.map(|c| c.initial_conditions.len()).unwrap_or(0);
        let content_h = if conds_len == 0 {
            24.0
        } else {
            conds_len as f32 * 22.0 + 4.0
        };
        let card_h = 44.0 + content_h + 10.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let cy = paint_desk_card_header(
                list,
                card,
                Icon::LOCK,
                mochi_i18n::text("ui.peers.desk.initial_section"),
                0.0,
                p,
            );
            if let Some(conv) = active_conv.filter(|c| !c.initial_conditions.is_empty()) {
                for (i, cond) in conv.initial_conditions.iter().enumerate() {
                    let ry = cy + i as f32 * 22.0;
                    list.text(
                        Rect::new(in_l, ry, in_r, ry + 20.0),
                        text::ellipsize(
                            &format!("{}：{}", cond.label, cond.value),
                            TextStyle::Caption,
                            in_w,
                        ),
                        TextStyle::Caption,
                        p.foreground,
                    );
                }
            } else {
                list.text(
                    Rect::new(in_l, cy, in_r, cy + 20.0),
                    mochi_i18n::pick("当前会话无初始条件记录", "No initial conditions recorded"),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
        }
        y += card_h + 12.0;
    }

    // ── 1.5 TA 的平行知识库与自习进度 ──
    if let Some(study) = active_conv
        .and_then(|c| c.study_state.as_ref())
        .filter(|s| s.enabled)
    {
        let total_nodes = mochi_core::peers::SYLLABUS_408.len().max(1);
        let cur_step = (study.current_node_index + 1).min(total_nodes);
        let card_h = 44.0 + 66.0 + 12.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let step_btn = Rect::from_size(card.right - 12.0 - 82.0, card.top + 6.0, 82.0, 24.0);
            let cy = paint_desk_card_header(
                list,
                card,
                Icon::BOOK_OPEN,
                mochi_i18n::pick("TA 的平行知识库", "Parallel Vault"),
                88.0,
                p,
            );
            surfaces::button(
                list,
                step_btn,
                Some(Icon::ARROW_RIGHT),
                mochi_i18n::pick("推进一节", "Advance one chapter"),
                ButtonTone::Primary,
                ctx.hovered_hit == Some(&MainHit::TriggerStudyStep),
                false,
                p,
            );
            push_desk_hit(out, body, step_btn, MainHit::TriggerStudyStep);

            let dash_path = std::path::Path::new(&study.peer_library_path)
                .join("00-我的考情与408总进度看板.md")
                .to_string_lossy()
                .to_string();
            let sbox = Rect::from_size(in_l, cy, in_w, 64.0);
            let s_hover = ctx.hovered_hit.is_some_and(
                |h| matches!(h, MainHit::OpenWorkspaceNote(path) if path == &dash_path),
            );
            surfaces::card_box(list, sbox, 4.0, s_hover, false, p);
            list.icon_centered(
                Rect::from_size(sbox.left + 8.0, sbox.top + 8.0, 14.0, 14.0),
                Icon::FOLDER_OPEN,
                12.0,
                p.accent_text(),
            );
            list.text_run(
                Rect::new(
                    sbox.left + 26.0,
                    sbox.top + 6.0,
                    sbox.right - 8.0,
                    sbox.top + 25.0,
                ),
                text::ellipsize(
                    &study.peer_library_name,
                    TextStyle::Caption,
                    sbox.width() - 34.0,
                ),
                TextStyle::Caption,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            list.text(
                Rect::new(
                    sbox.left + 10.0,
                    sbox.top + 26.0,
                    sbox.right - 10.0,
                    sbox.top + 44.0,
                ),
                text::ellipsize(
                    &format!(
                        "章节 {}/{} · {}",
                        cur_step, total_nodes, study.today_plan_note
                    ),
                    TextStyle::Tiny,
                    sbox.width() - 20.0,
                ),
                TextStyle::Tiny,
                p.muted,
            );
            let bar_bg = Rect::new(
                sbox.left + 10.0,
                sbox.bottom - 12.0,
                sbox.right - 10.0,
                sbox.bottom - 7.0,
            );
            list.rounded_rect_alpha(bar_bg, 2.5, p.foreground, 0.10);
            let ratio = (cur_step as f32 / total_nodes as f32).clamp(0.04, 1.0);
            list.rounded_rect(
                Rect::from_size(
                    bar_bg.left,
                    bar_bg.top,
                    bar_bg.width() * ratio,
                    bar_bg.height(),
                ),
                2.5,
                p.accent,
            );
            push_desk_hit(out, body, sbox, MainHit::OpenWorkspaceNote(dash_path));
        }
        y += card_h + 12.0;
    }

    // ── 2. 结构化长期沉淀记忆 ──
    {
        let mems_n = ctx.memories.len().min(6);
        let loops_n = ctx.open_loops.len().min(2);
        let lex_n = ctx.lexicon.len().min(2);
        let empty = mems_n == 0 && loops_n == 0 && lex_n == 0;
        let inner_h = if empty {
            28.0
        } else {
            mems_n as f32 * 28.0 + loops_n as f32 * 22.0 + lex_n as f32 * 22.0 + 4.0
        };
        let card_h = 44.0 + inner_h + 10.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let sed_btn = Rect::from_size(card.right - 12.0 - 82.0, card.top + 6.0, 82.0, 24.0);
            let mut cy = paint_desk_card_header(
                list,
                card,
                Icon::SPARKLES,
                mochi_i18n::text("ui.peers.desk.memory_section"),
                88.0,
                p,
            );
            surfaces::button(
                list,
                sed_btn,
                Some(Icon::SPARKLES),
                mochi_i18n::pick("整理记忆", "Update Memories"),
                ButtonTone::Primary,
                ctx.hovered_hit == Some(&MainHit::TriggerMemorySediment),
                false,
                p,
            );
            push_desk_hit(out, body, sed_btn, MainHit::TriggerMemorySediment);

            if empty {
                list.text(
                    Rect::new(in_l, cy, in_r, cy + 24.0),
                    mochi_i18n::pick("暂无记忆", "No memories yet"),
                    TextStyle::Tiny,
                    p.muted,
                );
            } else {
                let dark = theme::is_dark(p);
                for mem in ctx.memories.iter().take(6) {
                    let (zh_tag, en_tag) = mem.category.badge_label();
                    let row = Rect::from_size(in_l, cy, in_w, 24.0);
                    list.rounded_rect_alpha(
                        row,
                        4.0,
                        if dark { 0x000000 } else { p.foreground },
                        if dark { 0.18 } else { 0.035 },
                    );
                    let tag = mochi_i18n::pick(zh_tag, en_tag);
                    let tw = (text::measure(tag, TextStyle::Tiny) + 10.0).min(54.0);
                    paint_pill_badge(
                        list,
                        Rect::from_size(row.left + 4.0, row.top + 3.0, tw, 18.0),
                        tag,
                        true,
                        p,
                    );
                    list.text(
                        Rect::new(
                            row.left + tw + 10.0,
                            row.top + 3.0,
                            row.right - 24.0,
                            row.bottom - 3.0,
                        ),
                        text::ellipsize(
                            &mem.summary,
                            TextStyle::Tiny,
                            (row.width() - tw - 36.0).max(20.0),
                        ),
                        TextStyle::Tiny,
                        p.foreground,
                    );
                    let del_r = Rect::from_size(row.right - 20.0, row.top + 3.0, 18.0, 18.0);
                    list.icon_centered(del_r, Icon::X, 11.0, p.muted);
                    push_desk_hit(out, body, del_r, MainHit::DeleteMemory(mem.id.clone()));
                    cy += 28.0;
                }
                for hook in ctx.open_loops.iter().take(2) {
                    list.icon_centered(
                        Rect::from_size(in_l, cy + 3.0, 14.0, 14.0),
                        Icon::BELL,
                        11.0,
                        p.accent_text(),
                    );
                    list.text(
                        Rect::new(in_l + 18.0, cy, in_r, cy + 20.0),
                        text::ellipsize(
                            &format!("待跟进：{}", hook.topic_desc),
                            TextStyle::Tiny,
                            in_w - 18.0,
                        ),
                        TextStyle::Tiny,
                        p.foreground,
                    );
                    cy += 22.0;
                }
                for lex in ctx.lexicon.iter().take(2) {
                    list.icon_centered(
                        Rect::from_size(in_l, cy + 3.0, 14.0, 14.0),
                        Icon::TAG,
                        11.0,
                        p.muted,
                    );
                    list.text(
                        Rect::new(in_l + 18.0, cy, in_r, cy + 20.0),
                        text::ellipsize(
                            &format!("「{}」= {}", lex.term, lex.meaning_context),
                            TextStyle::Tiny,
                            in_w - 18.0,
                        ),
                        TextStyle::Tiny,
                        p.muted,
                    );
                    cy += 22.0;
                }
            }
        }
        y += card_h + 12.0;
    }

    // ── 3. 关联墨池文档卡片 ──
    {
        let snips_n = ctx.kb_snippets.len().min(3);
        let inner_h = if snips_n == 0 {
            24.0
        } else {
            snips_n as f32 * 66.0 - 4.0
        };
        let card_h = 44.0 + inner_h + 10.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let mut cy = paint_desk_card_header(
                list,
                card,
                Icon::FILE_TEXT,
                mochi_i18n::text("ui.peers.desk.kb_section"),
                0.0,
                p,
            );
            if ctx.kb_snippets.is_empty() {
                list.text(
                    Rect::new(in_l, cy, in_r, cy + 20.0),
                    mochi_i18n::pick(
                        "对话中检索到的墨池笔记会在此展示",
                        "Matched workspace docs appear here",
                    ),
                    TextStyle::Tiny,
                    p.muted,
                );
            } else {
                for snip in ctx.kb_snippets.iter().take(3) {
                    let row = Rect::from_size(in_l, cy, in_w, 60.0);
                    let hovered = ctx.hovered_hit.is_some_and(
                        |h| matches!(h, MainHit::OpenWorkspaceNote(path) if path == &snip.abs_path),
                    );
                    surfaces::card_box(list, row, 4.0, hovered, false, p);
                    list.icon_centered(
                        Rect::from_size(row.left + 8.0, row.top + 8.0, 14.0, 14.0),
                        Icon::FILE_TEXT,
                        12.0,
                        p.accent_text(),
                    );
                    list.text_run(
                        Rect::new(
                            row.left + 26.0,
                            row.top + 6.0,
                            row.right - 68.0,
                            row.top + 25.0,
                        ),
                        text::ellipsize(
                            &snip.title,
                            TextStyle::Caption,
                            (row.width() - 96.0).max(20.0),
                        ),
                        TextStyle::Caption,
                        p.foreground,
                        Align::Leading,
                        Emphasis::Bold,
                    );
                    paint_pill_badge(
                        list,
                        Rect::from_size(row.right - 62.0, row.top + 6.0, 54.0, 19.0),
                        mochi_i18n::text("ui.peers.desk.open_note"),
                        true,
                        p,
                    );
                    list.text(
                        Rect::new(
                            row.left + 10.0,
                            row.top + 29.0,
                            row.right - 10.0,
                            row.bottom - 6.0,
                        ),
                        text::ellipsize(&snip.excerpt, TextStyle::Tiny, row.width() - 20.0),
                        TextStyle::Tiny,
                        p.muted,
                    );
                    push_desk_hit(
                        out,
                        body,
                        row,
                        MainHit::OpenWorkspaceNote(snip.abs_path.clone()),
                    );
                    cy += 66.0;
                }
            }
        }
        y += card_h + 12.0;
    }

    // ── 4. 今日墨池日程快照 ──
    {
        let card_h = 44.0 + 36.0 + 10.0;
        let card = Rect::from_size(card_l, y, card_w, card_h);
        if card.bottom > body.top && card.top < body.bottom {
            surfaces::solid_card(list, card, surfaces::SECTION_RADIUS, p);
            let cy = paint_desk_card_header(
                list,
                card,
                Icon::CALENDAR,
                mochi_i18n::text("ui.peers.desk.agenda_section"),
                0.0,
                p,
            );
            let slot_line = ctx
                .agenda_brief
                .active_slot
                .as_deref()
                .or(ctx.agenda_brief.next_slot.as_deref())
                .unwrap_or("当前无排期块 · 点击前往日程页");
            let slot_box = Rect::from_size(in_l, cy, in_w, 34.0);
            let hovered = ctx.hovered_hit == Some(&MainHit::JumpToSchedule);
            surfaces::card_box(list, slot_box, 4.0, hovered, false, p);
            list.text(
                Rect::new(
                    slot_box.left + 10.0,
                    slot_box.top + 7.0,
                    slot_box.right - 28.0,
                    slot_box.bottom - 7.0,
                ),
                text::ellipsize(
                    slot_line,
                    TextStyle::Tiny,
                    (slot_box.width() - 38.0).max(20.0),
                ),
                TextStyle::Tiny,
                p.foreground,
            );
            list.icon_centered(
                Rect::from_size(slot_box.right - 22.0, slot_box.top + 9.0, 14.0, 16.0),
                Icon::ARROW_RIGHT,
                12.0,
                if hovered { p.accent_text() } else { p.muted },
            );
            push_desk_hit(out, body, slot_box, MainHit::JumpToSchedule);
        }
        y += card_h + 16.0;
    }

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
    list.pop_clip();
}
