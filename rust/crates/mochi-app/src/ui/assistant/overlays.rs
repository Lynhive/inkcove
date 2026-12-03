//! 输入框 `@` / `/` 候选弹层与内联 AI 记忆抽屉的几何布局和绘制。
//!
//! 两个浮层均挂载在正文消息裁剪之后，具备完整的视口滚动条、键盘选中跟随与防壁纸穿透材质。

use super::models::ComposerPopupState;
use super::*;
use crate::ui::interaction::ScrollState;
use crate::ui::surfaces;

const MEM_SCOPE_COUNT: usize = 4;

fn mem_scopes() -> [&'static str; MEM_SCOPE_COUNT] {
    [
        mochi_i18n::text("ui.assistant.overlays.scope.all"),
        mochi_i18n::text("ui.assistant.overlays.scope.global"),
        mochi_i18n::text("ui.assistant.overlays.scope.library"),
        mochi_i18n::text("ui.assistant.overlays.scope.document"),
    ]
}

fn memory_item_row_height(item: &MemoryDrawerItem, editing_id: Option<&str>, row_w: f32) -> f32 {
    if editing_id == Some(item.id.as_str()) {
        124.0
    } else {
        let text_w = (row_w - 20.0).max(60.0);
        let lines = crate::ui::cloud_sync::wrap(&item.content, TextStyle::Caption, text_w);
        let line_count = lines.len().clamp(1, 3) as f32;
        32.0 + line_count * 18.0 + 10.0
    }
}

pub(super) fn layout_overlays(
    s: &State,
    area: Rect,
    head_bottom: f32,
    body_top: f32,
    chat_left: f32,
    chat_right: f32,
    out: &mut Layout,
) {
    // ── 1. 内联 AI 记忆抽屉（支持滚轮滚动全部条目 + 原位多行 TextField 光标编辑） ──
    if s.show_memory_drawer && !out.external_read_only {
        let top = head_bottom + 4.0;
        let right = (chat_right - 8.0).max(chat_left + 120.0);
        let left = (right - 384.0).max(chat_left + 8.0);
        let inner_w = (right - left - 16.0).max(80.0);
        let editing_id = s.memory_editing.as_ref().map(|(id, _)| id.as_str());

        let body_content_h = if s.memory_items.is_empty() {
            64.0
        } else {
            let mut total = 0.0_f32;
            for (i, item) in s.memory_items.iter().enumerate() {
                if i > 0 {
                    total += 6.0;
                }
                total += memory_item_row_height(item, editing_id, inner_w);
            }
            total
        };

        let max_drawer_h = (area.bottom - top - 12.0).clamp(168.0, 420.0);
        let drawer_h = (80.0 + body_content_h).min(max_drawer_h);
        let drawer = Rect::new(left, top, right, top + drawer_h);
        out.memory_drawer_rect = Some(drawer);
        out.entries.push((drawer, Hit::PopoverInside));

        let close_r = Rect::new(
            drawer.right - 34.0,
            drawer.top + 6.0,
            drawer.right - 8.0,
            drawer.top + 32.0,
        );
        let page_w = text::measure(
            mochi_i18n::text("ui.assistant.overlays.open_page"),
            TextStyle::Tiny,
        ) + 18.0;
        let page_r = Rect::new(
            (close_r.left - 4.0 - page_w).max(drawer.left + 88.0),
            drawer.top + 6.0,
            close_r.left - 4.0,
            drawer.top + 32.0,
        );
        out.entries.push((page_r, Hit::MemoryOpenPage));
        out.entries.push((close_r, Hit::MemoryClose));

        let track = Rect::new(
            drawer.left + 10.0,
            drawer.top + 38.0,
            drawer.right - 10.0,
            drawer.top + 66.0,
        );
        let seg_w = (track.width() - 4.0) / MEM_SCOPE_COUNT as f32;
        for idx in 0..MEM_SCOPE_COUNT {
            let sx = track.left + 2.0 + idx as f32 * seg_w;
            out.entries.push((
                Rect::new(sx, track.top + 2.0, sx + seg_w, track.bottom - 2.0),
                Hit::MemoryScope(idx),
            ));
        }

        let viewport = Rect::new(
            drawer.left + 8.0,
            drawer.top + 72.0,
            drawer.right - 8.0,
            drawer.bottom - 8.0,
        );
        let max_scroll = ScrollState::new(body_content_h, viewport.height()).max_offset();
        let scroll = ScrollState::from_max(max_scroll).clamp(s.memory_scroll);
        out.memory_drawer_viewport = Some(viewport);
        out.memory_drawer_max_scroll = max_scroll;

        let row_right = viewport.right - if max_scroll > 0.0 { 6.0 } else { 0.0 };
        let row_w = (row_right - viewport.left).max(60.0);
        let mut ry = viewport.top - scroll;
        for (idx, item) in s.memory_items.iter().enumerate() {
            let rh = memory_item_row_height(item, editing_id, row_w);
            let row = Rect::new(viewport.left, ry, row_right, ry + rh);
            let visible = row.intersect(&viewport);
            if visible.height() > 0.0 {
                out.memory_drawer_rows.push((idx, row));
                if editing_id == Some(item.id.as_str()) {
                    let cancel_r = Rect::new(
                        row.right - 8.0 - 48.0,
                        row.top + 6.0,
                        row.right - 8.0,
                        row.top + 28.0,
                    )
                    .intersect(&viewport);
                    let save_r = Rect::new(
                        row.right - 8.0 - 48.0 - 4.0 - 48.0,
                        row.top + 6.0,
                        row.right - 8.0 - 48.0 - 4.0,
                        row.top + 28.0,
                    )
                    .intersect(&viewport);
                    let input_r = Rect::new(
                        row.left + 8.0,
                        row.top + 34.0,
                        row.right - 8.0,
                        row.bottom - 8.0,
                    )
                    .intersect(&viewport);
                    if !save_r.is_empty() {
                        out.entries.push((save_r, Hit::MemoryEditSave));
                    }
                    if !cancel_r.is_empty() {
                        out.entries.push((cancel_r, Hit::MemoryEditCancel));
                    }
                    if !input_r.is_empty() {
                        out.entries.push((input_r, Hit::MemoryEditInput));
                    }
                } else {
                    let del_r = Rect::new(
                        row.right - 8.0 - 40.0,
                        row.top + 6.0,
                        row.right - 8.0,
                        row.top + 26.0,
                    )
                    .intersect(&viewport);
                    let edit_r = Rect::new(
                        row.right - 8.0 - 40.0 - 4.0 - 40.0,
                        row.top + 6.0,
                        row.right - 8.0 - 40.0 - 4.0,
                        row.top + 26.0,
                    )
                    .intersect(&viewport);
                    let pin_w = if item.pinned { 54.0 } else { 40.0 };
                    let pin_r = Rect::new(
                        row.right - 8.0 - 84.0 - 4.0 - pin_w,
                        row.top + 6.0,
                        row.right - 8.0 - 84.0 - 4.0,
                        row.top + 26.0,
                    )
                    .intersect(&viewport);
                    if !pin_r.is_empty() {
                        out.entries.push((pin_r, Hit::MemoryPin(idx)));
                    }
                    if !edit_r.is_empty() {
                        out.entries.push((edit_r, Hit::MemoryEdit(idx)));
                    }
                    if !del_r.is_empty() {
                        out.entries.push((del_r, Hit::MemoryDelete(idx)));
                    }
                }
            }
            ry += rh + 6.0;
        }
    }

    // 2. `@` 引用与 `/` 命令的候选列表。
    if s.composer_popup.is_open() && !out.external_read_only {
        if let Some(wrapper) = out.composer_rect {
            let row_h = ComposerPopupState::ROW_H;
            let total_h = s.composer_popup.items.len() as f32 * row_h;
            let pop_bottom = wrapper.top - 6.0;
            let preferred_top = body_top + 4.0;
            let min_top = area.top + 4.0;
            let top_bound = if pop_bottom - preferred_top >= row_h + 8.0 {
                preferred_top
            } else {
                min_top.min(pop_bottom)
            };
            let avail_h = (pop_bottom - top_bound).max(0.0);
            if avail_h >= 20.0 {
                let max_outer_h =
                    (ComposerPopupState::MAX_VISIBLE_ROWS as f32 * row_h + 8.0).min(avail_h);
                let outer_h = (total_h + 8.0).min(max_outer_h);
                let pop = Rect::new(
                    wrapper.left,
                    pop_bottom - outer_h,
                    wrapper.right,
                    pop_bottom,
                );
                let viewport = Rect::new(
                    pop.left + 4.0,
                    pop.top + 4.0,
                    pop.right - 4.0,
                    pop.bottom - 4.0,
                );
                let max_scroll = ScrollState::new(total_h, viewport.height()).max_offset();
                let scroll = ScrollState::from_max(max_scroll).clamp(s.composer_popup.scroll);

                out.composer_popup_rect = Some(pop);
                out.composer_popup_viewport = Some(viewport);
                out.composer_popup_max_scroll = max_scroll;
                out.entries.push((pop, Hit::PopoverInside));

                let row_right = viewport.right - if max_scroll > 0.0 { 6.0 } else { 0.0 };
                for idx in 0..s.composer_popup.items.len() {
                    let y0 = viewport.top + idx as f32 * row_h - scroll;
                    let row = Rect::new(viewport.left, y0, row_right, y0 + row_h);
                    let visible = row.intersect(&viewport);
                    if visible.height() > 0.0 {
                        out.composer_popup_rows.push((idx, row));
                        out.entries.push((visible, Hit::ComposerPopupItem(idx)));
                    }
                }
            }
        }
    }
}

fn paint_scrollbar(list: &mut DrawList, viewport: Rect, scroll: f32, max_scroll: f32, p: &Palette) {
    if max_scroll <= 0.0 || viewport.height() <= 8.0 {
        return;
    }
    let thumb_h = (viewport.height() * viewport.height() / (viewport.height() + max_scroll))
        .max(18.0)
        .min(viewport.height());
    let thumb_top = viewport.top
        + (viewport.height() - thumb_h)
            * (ScrollState::from_max(max_scroll).clamp(scroll) / max_scroll);
    list.rounded_rect(
        Rect::new(
            viewport.right - 3.0,
            thumb_top,
            viewport.right,
            thumb_top + thumb_h,
        ),
        1.5,
        theme::mix(p.muted, p.border, 0.5),
    );
}

pub(super) fn paint(list: &mut DrawList, s: &State, lay: &Layout, base_p: &Palette) {
    let p = surfaces::material_palette(base_p);

    // ── 1. 内联 AI 记忆抽屉 ──
    if s.show_memory_drawer && s.external_read_only.is_none() {
        if let Some(drawer) = lay.memory_drawer_rect {
            surfaces::solid_card(list, drawer, theme::RADIUS_CONTROL, &p);
            list.icon_centered(
                Rect::new(
                    drawer.left + 12.0,
                    drawer.top + 8.0,
                    drawer.left + 28.0,
                    drawer.top + 30.0,
                ),
                Icon::TAG,
                14.0,
                p.accent_text(),
            );
            list.text_run(
                Rect::new(
                    drawer.left + 32.0,
                    drawer.top + 6.0,
                    drawer.right - 110.0,
                    drawer.top + 32.0,
                ),
                mochi_i18n::message(
                    "ui.assistant.overlays.memory_title",
                    &[("count", s.memory_items.len().to_string())],
                ),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            if let Some(page_r) = lay.rect_of(Hit::MemoryOpenPage) {
                let hovered = s.hover_hit == Some(Hit::MemoryOpenPage);
                if hovered {
                    list.hover_fill(page_r, theme::RADIUS_CONTROL, &p);
                }
                list.text_aligned(
                    page_r,
                    mochi_i18n::text("ui.assistant.overlays.open_page"),
                    TextStyle::Tiny,
                    if hovered { p.accent_text() } else { p.muted },
                    Align::Center,
                );
            }
            if let Some(close_r) = lay.rect_of(Hit::MemoryClose) {
                let hovered = s.hover_hit == Some(Hit::MemoryClose);
                if hovered {
                    list.hover_fill(close_r, theme::RADIUS_CONTROL, &p);
                }
                list.icon_centered(
                    close_r,
                    Icon::X,
                    13.0,
                    if hovered { p.foreground } else { p.muted },
                );
            }

            let track = Rect::new(
                drawer.left + 10.0,
                drawer.top + 38.0,
                drawer.right - 10.0,
                drawer.top + 66.0,
            );
            surfaces::segmented_track(list, track, &p);
            for (idx, label) in mem_scopes().iter().enumerate() {
                if let Some(seg) = lay.rect_of(Hit::MemoryScope(idx)) {
                    surfaces::segmented_item(
                        list,
                        seg,
                        None,
                        label,
                        s.memory_scope_filter == idx,
                        s.hover_hit == Some(Hit::MemoryScope(idx)),
                        false,
                        TextStyle::Caption,
                        &p,
                    );
                }
            }

            let viewport = lay.memory_drawer_viewport.unwrap_or(drawer);
            list.push_clip(viewport);
            if s.memory_items.is_empty() {
                list.text_aligned(
                    viewport,
                    mochi_i18n::text("ui.assistant.overlays.memory_empty"),
                    TextStyle::Caption,
                    p.muted,
                    Align::Center,
                );
            } else {
                for &(idx, row) in &lay.memory_drawer_rows {
                    let Some(item) = s.memory_items.get(idx) else {
                        continue;
                    };
                    let editing_field = s
                        .memory_editing
                        .as_ref()
                        .and_then(|(id, f)| (id == &item.id).then_some(f));
                    list.rounded_rect(row, theme::RADIUS_CONTROL, p.surface);
                    list.rounded_border(
                        row,
                        theme::RADIUS_CONTROL,
                        if editing_field.is_some() {
                            p.selection_border()
                        } else if item.pinned {
                            theme::mix(p.accent, p.border, 0.40)
                        } else {
                            p.border
                        },
                    );

                    // 顶部范围徽章 + 标题
                    let scope_text = if item.pinned {
                        format!("★ {}", item.scope)
                    } else {
                        item.scope.clone()
                    };
                    let badge_w = (text::measure(&scope_text, TextStyle::Tiny) + 12.0).min(84.0);
                    let badge = Rect::new(
                        row.left + 8.0,
                        row.top + 7.0,
                        row.left + 8.0 + badge_w,
                        row.top + 25.0,
                    );
                    list.rounded_rect(
                        badge,
                        theme::RADIUS_CONTROL,
                        if item.pinned {
                            theme::mix(p.accent, p.surface, 0.16)
                        } else {
                            p.surface_muted
                        },
                    );
                    list.text_aligned(
                        badge,
                        &scope_text,
                        TextStyle::Tiny,
                        if item.pinned {
                            p.accent_text()
                        } else {
                            p.muted
                        },
                        Align::Center,
                    );

                    if let Some(field) = editing_field {
                        let save_r = Rect::new(
                            row.right - 8.0 - 48.0 - 4.0 - 48.0,
                            row.top + 6.0,
                            row.right - 8.0 - 48.0 - 4.0,
                            row.top + 28.0,
                        );
                        let cancel_r = Rect::new(
                            row.right - 8.0 - 48.0,
                            row.top + 6.0,
                            row.right - 8.0,
                            row.top + 28.0,
                        );
                        crate::ui::workspace_ui::button(
                            list,
                            save_r,
                            mochi_i18n::text("ui.assistant.overlays.save"),
                            None,
                            true,
                            s.hover_hit == Some(Hit::MemoryEditSave),
                            &p,
                        );
                        crate::ui::workspace_ui::button(
                            list,
                            cancel_r,
                            mochi_i18n::text("ui.assistant.overlays.cancel"),
                            None,
                            false,
                            s.hover_hit == Some(Hit::MemoryEditCancel),
                            &p,
                        );
                        let input_r = Rect::new(
                            row.left + 8.0,
                            row.top + 34.0,
                            row.right - 8.0,
                            row.bottom - 8.0,
                        );
                        let mut f = field.clone();
                        f.paint_multiline(list, input_r, s.memory_edit_focused, &p);
                    } else {
                        let pin_w = if item.pinned { 54.0 } else { 40.0 };
                        let actions_left = row.right - 8.0 - 84.0 - 4.0 - pin_w - 6.0;
                        if actions_left > badge.right + 12.0 && !item.title.is_empty() {
                            list.text_run(
                                Rect::new(
                                    badge.right + 6.0,
                                    row.top + 6.0,
                                    actions_left,
                                    row.top + 26.0,
                                ),
                                text::ellipsize(
                                    &item.title,
                                    TextStyle::Caption,
                                    (actions_left - badge.right - 6.0).max(20.0),
                                ),
                                TextStyle::Caption,
                                p.foreground,
                                Align::Leading,
                                Emphasis::Bold,
                            );
                        }
                        for (btn_r, hit, label, danger) in [
                            (
                                Rect::new(
                                    row.right - 8.0 - 84.0 - 4.0 - pin_w,
                                    row.top + 6.0,
                                    row.right - 8.0 - 84.0 - 4.0,
                                    row.top + 26.0,
                                ),
                                Hit::MemoryPin(idx),
                                if item.pinned {
                                    mochi_i18n::text("ui.assistant.overlays.unpin")
                                } else {
                                    mochi_i18n::text("ui.assistant.overlays.pin")
                                },
                                false,
                            ),
                            (
                                Rect::new(
                                    row.right - 8.0 - 40.0 - 4.0 - 40.0,
                                    row.top + 6.0,
                                    row.right - 8.0 - 40.0 - 4.0,
                                    row.top + 26.0,
                                ),
                                Hit::MemoryEdit(idx),
                                mochi_i18n::text("ui.assistant.overlays.edit"),
                                false,
                            ),
                            (
                                Rect::new(
                                    row.right - 8.0 - 40.0,
                                    row.top + 6.0,
                                    row.right - 8.0,
                                    row.top + 26.0,
                                ),
                                Hit::MemoryDelete(idx),
                                mochi_i18n::text("ui.assistant.overlays.delete"),
                                true,
                            ),
                        ] {
                            let hovered = s.hover_hit == Some(hit);
                            if hovered {
                                list.hover_fill(btn_r, theme::RADIUS_CONTROL, &p);
                            }
                            list.text_aligned(
                                btn_r,
                                label,
                                TextStyle::Tiny,
                                if hovered && danger {
                                    p.danger
                                } else if hovered {
                                    p.foreground
                                } else {
                                    p.muted
                                },
                                Align::Center,
                            );
                        }

                        let text_w = (row.width() - 20.0).max(60.0);
                        let lines =
                            crate::ui::cloud_sync::wrap(&item.content, TextStyle::Caption, text_w);
                        let mut ly = row.top + 32.0;
                        for (li, line) in lines.iter().take(3).enumerate() {
                            let display = if li == 2 && lines.len() > 3 {
                                format!("{line}…")
                            } else {
                                line.clone()
                            };
                            list.text(
                                Rect::new(row.left + 10.0, ly, row.right - 10.0, ly + 18.0),
                                display,
                                TextStyle::Caption,
                                p.foreground,
                            );
                            ly += 18.0;
                        }
                    }
                }
            }
            paint_scrollbar(
                list,
                viewport,
                s.memory_scroll,
                lay.memory_drawer_max_scroll,
                &p,
            );
            list.pop_clip();
        }
    }

    // ── 2. `@` / `/` 候选弹层 ──
    if s.composer_popup.is_open() && s.external_read_only.is_none() {
        if let Some(pop) = lay.composer_popup_rect {
            surfaces::solid_card(list, pop, theme::RADIUS_CONTROL, &p);
            let viewport = lay.composer_popup_viewport.unwrap_or(pop);
            list.push_clip(viewport);
            for &(idx, row) in &lay.composer_popup_rows {
                let Some(item) = s.composer_popup.items.get(idx) else {
                    continue;
                };
                let is_selected = idx == s.composer_popup.selected;
                let is_hovered = s.hover_hit == Some(Hit::ComposerPopupItem(idx));
                if is_selected {
                    list.rounded_rect(
                        row,
                        theme::RADIUS_CONTROL,
                        theme::mix(p.accent, p.surface_elevated, 0.16),
                    );
                } else if is_hovered {
                    list.hover_fill(row, theme::RADIUS_CONTROL, &p);
                }
                let label_w =
                    text::measure(&item.label, TextStyle::Caption).min(row.width() * 0.55);
                list.text(
                    Rect::new(
                        row.left + 10.0,
                        row.top + 6.0,
                        row.left + 12.0 + label_w,
                        row.bottom - 4.0,
                    ),
                    text::ellipsize(&item.label, TextStyle::Caption, label_w + 4.0),
                    TextStyle::Caption,
                    if is_selected {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                );
                let detail = text::ellipsize(
                    &item.detail,
                    TextStyle::Caption,
                    (row.right - (row.left + 20.0 + label_w)).max(24.0),
                );
                list.text(
                    Rect::new(
                        row.left + 18.0 + label_w,
                        row.top + 6.0,
                        row.right - 8.0,
                        row.bottom - 4.0,
                    ),
                    &detail,
                    TextStyle::Caption,
                    p.muted,
                );
            }
            paint_scrollbar(
                list,
                viewport,
                s.composer_popup.scroll,
                lay.composer_popup_max_scroll,
                &p,
            );
            list.pop_clip();
        }
    }
}
