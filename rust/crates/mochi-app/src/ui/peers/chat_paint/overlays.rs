use super::*;

pub(super) fn paint_doc_picker_overlay(
    list: &mut DrawList,
    chat_area: Rect,
    header_bottom: f32,
    comp_top: f32,
    ctx: &ViewContext<'_>,
    p: &Palette,
    out: &mut MainLayout,
) {
    let pw = 388.0f32.min(chat_area.width() - 28.0);
    let ph = 256.0;
    let pop = Rect::from_size(
        chat_area.left + 64.0,
        (comp_top - ph - 8.0).max(header_bottom + 8.0),
        pw,
        ph,
    );
    list.popover_surface(pop, 8.0, p);
    list.push_clip(pop);

    list.icon_centered(
        Rect::from_size(pop.left + 12.0, pop.top + 12.0, 16.0, 16.0),
        Icon::FILE_TEXT,
        13.0,
        p.accent_text(),
    );
    list.text_run(
        Rect::new(
            pop.left + 32.0,
            pop.top + 10.0,
            pop.right - 14.0,
            pop.top + 30.0,
        ),
        mochi_i18n::pick(
            "发送工作区文档卡片（也可输入 [[文档名]]）",
            "Send Inkcove File Card",
        ),
        TextStyle::Caption,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.hline(pop.left + 1.0, pop.right - 1.0, pop.top + 36.0, p.border);

    if ctx.workspace_docs.is_empty() {
        list.text_aligned(
            Rect::new(
                pop.left + 16.0,
                pop.top + 104.0,
                pop.right - 16.0,
                pop.top + 136.0,
            ),
            mochi_i18n::pick(
                "当前尚未打开墨池工作区或工作区暂无文档",
                "Open a workspace first to browse Inkcove documents",
            ),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    } else {
        let mut dy = pop.top + 42.0;
        for (idx, doc) in ctx.workspace_docs.iter().take(6).enumerate() {
            let row = Rect::new(pop.left + 10.0, dy, pop.right - 10.0, dy + 32.0);
            let hovered = ctx.hovered_hit == Some(&MainHit::SendWorkspaceDocCard(idx));
            if hovered {
                list.hover_fill(row, 4.0, p);
            }
            list.icon_centered(
                Rect::from_size(row.left + 8.0, row.top + 8.0, 16.0, 16.0),
                Icon::FILE_TEXT,
                13.0,
                if hovered { p.accent_text() } else { p.muted },
            );
            list.text(
                Rect::new(
                    row.left + 28.0,
                    row.top + 6.0,
                    row.right - 8.0,
                    row.bottom - 6.0,
                ),
                text::ellipsize(
                    &format!("{}  ·  {}", doc.title, doc.rel_path),
                    TextStyle::Caption,
                    row.width() - 36.0,
                ),
                TextStyle::Caption,
                p.foreground,
            );
            out.entries.push((row, MainHit::SendWorkspaceDocCard(idx)));
            dy += 34.0;
        }
    }
    list.pop_clip();
}

pub(super) fn avatar_slot_rect(msg_area: Rect, y: f32, is_user: bool) -> Rect {
    if is_user {
        Rect::from_size(msg_area.right - 48.0, y, 36.0, 36.0)
    } else {
        Rect::from_size(msg_area.left + 12.0, y, 36.0, 36.0)
    }
}

pub(super) fn paint_message_avatar(
    list: &mut DrawList,
    rect: Rect,
    is_user: bool,
    agent: Option<&mochi_core::peers::PeerAgent>,
    p: &Palette,
    out: &mut MainLayout,
) {
    if is_user {
        paint_avatar_badge(list, rect, "user_self", p.accent, None, p);
    } else if let Some(ag) = agent {
        paint_avatar_badge(list, rect, &ag.avatar_preset, ag.accent_color, None, p);
        out.entries.push((rect, MainHit::NudgeAgent(ag.id.clone())));
    } else {
        paint_avatar_badge(list, rect, "study_headphones", 0x64748B, None, p);
    }
}

pub(super) fn paint_bubble_quick_actions(
    _list: &mut DrawList,
    bubble: Rect,
    _is_user: bool,
    msg_id: &str,
    _hovered_hit: Option<&MainHit>,
    _p: &Palette,
    out: &mut MainLayout,
) {
    out.bubble_context_rects.push((bubble, msg_id.to_owned()));
}
