use super::*;

pub(super) fn push_clipped_hit(out: &mut MainLayout, body: Rect, r: Rect, hit: MainHit) {
    if r.bottom > body.top && r.top < body.bottom {
        out.entries.push((
            Rect::new(
                r.left,
                r.top.max(body.top),
                r.right,
                r.bottom.min(body.bottom),
            ),
            hit,
        ));
    }
}

pub(super) fn paint_zero_blueprints_empty(
    list: &mut DrawList,
    main_col: Rect,
    ctx: &ViewContext<'_>,
    p: &Palette,
    out: &mut MainLayout,
) {
    let card_w = (main_col.width() - 64.0).clamp(300.0, 520.0);
    let card_h = 210.0;
    let card = Rect::from_size(
        main_col.left + (main_col.width() - card_w) * 0.5,
        main_col.top + (main_col.height() - card_h) * 0.42,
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
    paint_icon_badge(list, icon_r, Icon::SPARKLES, 20.0, p.accent, p);

    list.text_run(
        Rect::new(
            card.left + 24.0,
            icon_r.bottom + 14.0,
            card.right - 24.0,
            icon_r.bottom + 42.0,
        ),
        mochi_i18n::pick("创建伙伴", "Create a Companion"),
        TextStyle::Large,
        p.foreground,
        Align::Center,
        Emphasis::Bold,
    );
    let btn_w = ((card_w - 60.0) * 0.5).clamp(130.0, 204.0);
    let create_btn = Rect::from_size(
        card.left + (card_w - btn_w * 2.0 - 12.0) * 0.5,
        card.bottom - 58.0,
        btn_w,
        36.0,
    );
    surfaces::page_button(
        list,
        create_btn,
        Some(Icon::PLUS),
        mochi_i18n::pick("新建角色模板", "New Blueprint"),
        ButtonTone::SolidAccent,
        ctx.hovered_hit == Some(&MainHit::CreateBlueprint),
        false,
        p,
    );
    out.entries.push((create_btn, MainHit::CreateBlueprint));

    let import_btn = Rect::from_size(create_btn.right + 12.0, card.bottom - 58.0, btn_w, 36.0);
    surfaces::page_button(
        list,
        import_btn,
        Some(Icon::UPLOAD),
        mochi_i18n::pick("导入聊天记录", "Import Chat Log"),
        ButtonTone::Secondary,
        ctx.hovered_hit == Some(&MainHit::ImportChatLogPersona),
        false,
        p,
    );
    out.entries
        .push((import_btn, MainHit::ImportChatLogPersona));
}
