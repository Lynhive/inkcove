use super::*;

pub(super) fn toolbar_bg(list: &mut DrawList, area: Rect, p: &Palette) {
    let bar = Rect::new(area.left, area.top, area.right, area.top + TOOLBAR_H);
    list.rect(bar, p.surface);
    list.hline(bar.left, bar.right, bar.bottom - 1.0, p.border);
}

pub(super) fn paint_image(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    s: &ImageState,
    m: &Model,
    p: &Palette,
) {
    toolbar_bg(list, area, p);
    for (r, hit) in &lay.entries {
        let icon = match hit {
            Hit::ZoomIn => Icon::ZOOM_IN,
            Hit::ZoomOut => Icon::ZOOM_OUT,
            Hit::Rotate => Icon::ROTATE_CW,
            Hit::Reset => Icon::MAXIMIZE2,
            _ => continue,
        };
        if m.hover == Some(*hit) {
            list.rounded_rect(*r, 4.0, p.selection_background_on(p.surface));
        }
        list.icon_centered(*r, icon, 16.0, p.foreground);
    }
    // 缩放百分比：最后一个按钮之后 px-3
    let last_right = lay
        .entries
        .iter()
        .filter(|(_, h)| *h == Hit::Reset)
        .map(|(r, _)| r.right)
        .next()
        .unwrap_or(area.left);
    let bar_row = Rect::new(
        last_right + 12.0,
        area.top + 8.0,
        last_right + 120.0,
        area.top + 40.0,
    );
    list.text(
        bar_row,
        format!("{}%", (s.scale * 100.0).round() as i32),
        TextStyle::Label,
        p.muted,
    );
    // 右侧：尺寸与文件大小，gap-4
    if let Some((w, h)) = s.natural {
        let info = format!("{w} × {h}");
        let size = format_size(s.file_size);
        let size_w = text::measure(&size, TextStyle::Label);
        let info_w = text::measure(&info, TextStyle::Label);
        let right = area.right - 8.0;
        list.text(
            Rect::new(right - size_w, area.top + 8.0, right, area.top + 40.0),
            size,
            TextStyle::Label,
            p.muted,
        );
        list.text(
            Rect::new(
                right - size_w - 16.0 - info_w,
                area.top + 8.0,
                right - size_w - 16.0,
                area.top + 40.0,
            ),
            info,
            TextStyle::Label,
            p.muted,
        );
    }
    // 画布：`bg-muted/20`
    let body = lay.body;
    list.push_clip(body);
    list.rect(body, theme::mix(p.surface_muted, p.background, 0.2));
    if let Some((w, h)) = s.natural {
        // 初始按「适应」：大图缩到画布里（CSS 里 `max-w-full max-h-full object-contain`），再乘用户缩放
        let fit = (body.width() / w as f32)
            .min(body.height() / h as f32)
            .min(1.0);
        let (dw, dh) = (w as f32 * fit * s.scale, h as f32 * fit * s.scale);
        let cx = (body.left + body.right) / 2.0 + s.offset.0;
        let cy = (body.top + body.bottom) / 2.0 + s.offset.1;
        let rect = Rect::new(cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0);
        list.image_rotated(rect, m.image_src.to_owned(), String::new(), s.rotation);
    } else {
        list.text_aligned(
            body,
            mochi_i18n::text("ui.viewer.failed_load_image"),
            TextStyle::Body,
            0xDC2626,
            Align::Center,
        );
    }
    list.pop_clip();
}

pub(super) fn paint_primary_icon_button(
    list: &mut DrawList,
    r: Rect,
    hovered: bool,
    icon: Icon,
    label: &str,
    p: &Palette,
) {
    list.glass_button(r, 6.0, p, hovered);
    list.icon_centered(
        Rect::new(r.left + 16.0, r.top, r.left + 32.0, r.bottom),
        icon,
        16.0,
        p.button_foreground(),
    );
    list.text(
        Rect::new(r.left + 40.0, r.top, r.right, r.bottom),
        label,
        TextStyle::Label,
        p.button_foreground(),
    );
}

pub(super) fn paint_code(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    c: &CodeState,
    m: &Model,
    p: &Palette,
) {
    toolbar_bg(list, area, p);
    let mut x = area.left + 8.0;
    let row = Rect::new(x, area.top + 8.0, area.right, area.top + 40.0);
    // 语言（首字母大写）、行数、只读标记，gap-4
    let lang = {
        let mut cs = c.language.chars();
        match cs.next() {
            Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
            None => String::new(),
        }
    };
    let lines_label = mochi_i18n::message(
        "ui.viewer.lines_count",
        &[("count", c.lines.len().to_string())],
    );
    for label in [lang, lines_label] {
        let w = text::measure(&label, TextStyle::Label);
        list.text(
            Rect::new(x, row.top, x + w, row.bottom),
            label,
            TextStyle::Label,
            p.muted,
        );
        x += w + 16.0;
    }
    let read_only = mochi_i18n::text("ui.viewer.read_only");
    let ro_w = text::measure(read_only, TextStyle::Caption) + 14.0;
    let badge = Rect::new(x, row.top + 4.0, x + ro_w, row.bottom - 4.0);
    let (badge_bg, badge_fg) = if theme::is_dark(p) {
        (theme::mix(0x713F12, p.surface, 0.3), 0xFEF08A)
    } else {
        (0xFEF9C3, 0x854D0E)
    };
    list.rounded_rect(badge, 4.0, badge_bg);
    list.text_aligned(
        badge,
        read_only,
        TextStyle::Caption,
        badge_fg,
        Align::Center,
    );
    if let Some((r, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::Copy) {
        if m.hover == Some(Hit::Copy) {
            list.rounded_rect(*r, 4.0, p.selection_background_on(p.surface));
        }
        let copied = c.copied_until.map(|t| m.now_ms < t).unwrap_or(false);
        let (icon, label, color) = if copied {
            (Icon::CHECK, mochi_i18n::text("ui.viewer.copied"), 0x16A34A)
        } else {
            (Icon::COPY, mochi_i18n::text("ui.viewer.copy"), p.foreground)
        };
        list.icon_centered(
            Rect::new(r.left + 12.0, r.top, r.left + 28.0, r.bottom),
            icon,
            16.0,
            color,
        );
        list.text(
            Rect::new(r.left + 36.0, r.top, r.right, r.bottom),
            label,
            TextStyle::Label,
            p.foreground,
        );
    }
    // 正文：行号列 + 代码
    let body = lay.body;
    list.push_clip(body);
    let digits = c.lines.len().max(1).to_string().len();
    let gutter_w = 16.0 + text::measure(&"8".repeat(digits), TextStyle::Mono) + 16.0;
    list.rect(
        Rect::new(body.left, body.top, body.left + gutter_w, body.bottom),
        theme::mix(p.surface_muted, p.background, 0.3),
    );
    let top = body.top + 16.0 - c.scroll;
    for (i, line) in c.lines.iter().enumerate() {
        let y = top + i as f32 * CODE_LINE_H;
        if y + CODE_LINE_H < body.top || y > body.bottom {
            continue;
        }
        list.text_aligned(
            Rect::new(
                body.left + 16.0,
                y,
                body.left + gutter_w - 16.0,
                y + CODE_LINE_H,
            ),
            (i + 1).to_string(),
            TextStyle::Mono,
            p.muted,
            Align::Trailing,
        );
        let mut cx = body.left + gutter_w + 16.0;
        let mut pos = 0usize;
        let mut segments: Vec<(usize, usize, Option<highlight::Token>)> = Vec::new();
        for s in c.tokens.get(i).map(Vec::as_slice).unwrap_or(&[]) {
            if s.start > pos {
                segments.push((pos, s.start, None));
            }
            segments.push((s.start, s.end.min(line.len()), Some(s.kind)));
            pos = s.end.min(line.len());
        }
        if pos < line.len() {
            segments.push((pos, line.len(), None));
        }
        let dark = theme::is_dark(p);
        for (a, b, kind) in segments {
            let Some(piece) = line.get(a..b) else {
                continue;
            };
            if piece.is_empty() {
                continue;
            }
            let w = text::measure(piece, TextStyle::Mono);
            let color = kind
                .map(|k| highlight::color(k, dark))
                .unwrap_or(p.foreground);
            let emphasis = if kind.map(highlight::italic).unwrap_or(false) {
                Emphasis::Italic
            } else {
                Emphasis::Code
            };
            list.text_run(
                Rect::new(cx, y, body.right, y + CODE_LINE_H),
                piece.to_owned(),
                TextStyle::Mono,
                color,
                Align::Leading,
                emphasis,
            );
            cx += w;
            if cx > body.right {
                break;
            }
        }
    }
    list.pop_clip();
}

pub(super) fn paint_link(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    l: &LinkState,
    m: &Model,
    p: &Palette,
) {
    let inner_w = 768.0f32.min(area.width() - 48.0);
    let left = area.left + (area.width() - inner_w) / 2.0;
    let card_bottom = lay.body.top - 1.0;
    list.rect(
        Rect::new(area.left, area.top, area.right, card_bottom),
        p.surface,
    );
    list.hline(area.left, area.right, card_bottom, p.border);
    // favicon 位：40px 圆角底 + 地球图标
    let icon_box = Rect::new(
        left,
        area.top + 24.0 + 4.0,
        left + 40.0,
        area.top + 24.0 + 44.0,
    );
    list.rounded_rect(icon_box, 4.0, p.surface_muted);
    list.icon_centered(icon_box, Icon::GLOBE, 20.0, p.muted);
    let text_left = left + 56.0;
    let mut y = area.top + 24.0;
    let title_height = TextStyle::Display.line_height().max(36.0);
    list.text_run(
        Rect::new(text_left, y, left + inner_w, y + title_height),
        l.title.clone(),
        TextStyle::Display,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    y += (title_height + 4.0).max(40.0);
    if !l.description.is_empty() {
        list.text(
            Rect::new(text_left, y, left + inner_w, y + 24.0),
            l.description.clone(),
            TextStyle::Body16,
            p.muted,
        );
        y += 24.0 + 16.0;
    }
    list.text(
        Rect::new(text_left, y, left + inner_w, y + 20.0),
        l.url.clone(),
        TextStyle::Label,
        p.muted,
    );
    y += 20.0 + 16.0;
    for (r, hit) in &lay.entries {
        match hit {
            Hit::OpenLink => paint_primary_icon_button(
                list,
                *r,
                m.hover == Some(*hit),
                Icon::EXTERNAL_LINK,
                mochi_i18n::text("ui.viewer.open_in_browser"),
                p,
            ),
            Hit::RefreshCache => {
                if m.hover == Some(*hit) {
                    list.rounded_rect(*r, 6.0, p.selection_background_on(p.surface));
                }
                list.rounded_border(*r, 6.0, p.border);
                list.icon_centered(
                    Rect::new(r.left + 16.0, r.top, r.left + 32.0, r.bottom),
                    Icon::REFRESH_CW,
                    16.0,
                    p.foreground,
                );
                list.text(
                    Rect::new(r.left + 40.0, r.top, r.right, r.bottom),
                    mochi_i18n::text(link_cache_key(l)),
                    TextStyle::Label,
                    p.foreground,
                );
            }
            _ => {}
        }
    }
    if l.cached {
        let after = lay
            .entries
            .iter()
            .filter(|(_, h)| *h == Hit::RefreshCache)
            .map(|(r, _)| r.right)
            .next()
            .unwrap_or(text_left);
        list.icon_centered(
            Rect::new(after + 8.0, y + 12.0, after + 24.0, y + 28.0),
            Icon::CHECK,
            16.0,
            0x16A34A,
        );
        let cached_label = mochi_i18n::text("ui.viewer.cached");
        let cached_w = text::measure(cached_label, TextStyle::Label) + 8.0;
        list.text(
            Rect::from_size(after + 28.0, y + 10.0, cached_w, 20.0),
            cached_label,
            TextStyle::Label,
            p.muted,
        );
    }
    y += 40.0;
    if let Some(at) = &l.cached_at {
        list.text(
            Rect::new(text_left, y + 8.0, left + inner_w, y + 24.0),
            mochi_i18n::message("ui.viewer.last_cached", &[("at", at.clone())]),
            TextStyle::Caption,
            p.muted,
        );
    }
    // 没有缓存内容：主体居中提示
    let body = lay.body;
    if !l.content.is_empty() {
        list.push_clip(body);
        let width = (body.width() - 48.0).clamp(40.0, 768.0);
        let left = body.left + (body.width() - width) / 2.0;
        let mut y = body.top + 24.0 - l.scroll;
        for runs in text::wrap_runs(&[text::Run::plain(&l.content)], TextStyle::Body, width) {
            let value = runs.iter().map(|r| r.text.as_str()).collect::<String>();
            list.text(
                Rect::new(left, y, left + width, y + TextStyle::Body.line_height()),
                value,
                TextStyle::Body,
                p.foreground,
            );
            y += TextStyle::Body.line_height();
        }
        list.pop_clip();
        return;
    }
    let msg = mochi_i18n::text(if l.cached {
        "ui.viewer.cached_empty"
    } else {
        "ui.viewer.no_cached_content"
    });
    list.text_aligned(
        Rect::new(
            body.left,
            (body.top + body.bottom) / 2.0 - 12.0,
            body.right,
            (body.top + body.bottom) / 2.0 + 12.0,
        ),
        msg,
        TextStyle::Body,
        p.muted,
        Align::Center,
    );
}

pub(super) fn paint_pdf(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    s: &PdfState,
    m: &Model,
    p: &Palette,
) {
    // 工具栏：文件名在左（FileText 图标 + text-sm），右侧按钮
    let bar = Rect::new(area.left, area.top, area.right, lay.body.top);
    list.rect(bar, p.surface);
    list.hline(bar.left, bar.right, bar.bottom - 1.0, p.border);
    list.icon_centered(
        Rect::new(bar.left + 12.0, bar.top, bar.left + 28.0, bar.top + 40.0),
        Icon::FILE_TEXT,
        16.0,
        p.muted,
    );
    let name = m
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name_right = lay
        .entries
        .iter()
        .filter(|(_, h)| *h == Hit::PdfPrev)
        .map(|(r, _)| r.left - 16.0)
        .next()
        .unwrap_or(bar.right - 200.0);
    list.push_clip(Rect::new(
        bar.left + 36.0,
        bar.top,
        name_right.max(bar.left + 36.0),
        bar.top + 40.0,
    ));
    list.text(
        Rect::new(
            bar.left + 36.0,
            bar.top,
            name_right.max(bar.left + 36.0),
            bar.top + 40.0,
        ),
        text::ellipsize(
            &name,
            TextStyle::Label,
            (name_right - bar.left - 36.0).max(0.0),
        ),
        TextStyle::Label,
        p.foreground,
    );
    list.pop_clip();
    for (r, hit) in &lay.entries {
        let icon = match hit {
            Hit::PdfOpenExternal => Icon::EXTERNAL_LINK,
            Hit::PdfShowInFolder => Icon::FOLDER_OPEN,
            Hit::PdfReload => Icon::REFRESH_CW,
            Hit::PdfTool("surfaces.pdf.tool.select") => Icon::MOUSE_POINTER2,
            Hit::PdfTool("surfaces.pdf.tool.circle") => Icon::CIRCLE,
            Hit::PdfTool("surfaces.pdf.tool.rect") => Icon::SQUARE,
            Hit::PdfTool("surfaces.pdf.tool.text") => Icon::TYPE,
            Hit::PdfTool(_) => Icon::TRASH2,
            Hit::PdfEditText => Icon::PENCIL,
            Hit::PdfPrev => Icon::CHEVRON_LEFT,
            Hit::PdfNext => Icon::CHEVRON_RIGHT,
            _ => continue,
        };
        if m.hover == Some(*hit) {
            list.rounded_rect(*r, 4.0, p.background);
        }
        let active = match hit {
            Hit::PdfTool(label) => {
                crate::ui::pdf_annotations::Tool::from_label(label) == Some(s.annotations.tool)
            }
            _ => false,
        };
        if active {
            list.rounded_rect(*r, 4.0, p.selection_background_on(p.surface));
        }
        let color = if *hit == Hit::PdfTool("surfaces.pdf.tool.delete")
            && s.annotations.selected.is_none()
        {
            theme::mix(p.muted, p.surface, 0.5)
        } else if active {
            p.accent
        } else {
            p.muted
        };
        list.icon_centered(*r, icon, 16.0, color);
    }
    // 分隔线（mx-1 h-5 border-l）
    if let Some((reload, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::PdfReload) {
        list.rect(
            Rect::new(
                reload.left - 8.0 - 1.0,
                reload.top + 6.0,
                reload.left - 8.0,
                reload.top + 26.0,
            ),
            p.border,
        );
    }
    // 页码 `current / count`
    if let (Some((prev, _)), Some((next, _))) = (
        lay.entries.iter().find(|(_, h)| *h == Hit::PdfPrev),
        lay.entries.iter().find(|(_, h)| *h == Hit::PdfNext),
    ) {
        if s.page_count() > 0 {
            let label = format!("{} / {}", pdf_current_page(lay.body, s), s.page_count());
            list.text_aligned(
                Rect::new(prev.right, prev.top, next.left, prev.bottom),
                label,
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
    }

    // 页面列
    let body = lay.body;
    list.push_clip(body);
    list.rect(body, p.background);
    if let Some(err) = &s.error {
        let card = Rect::new(
            (body.left + body.right) / 2.0 - 224.0,
            (body.top + body.bottom) / 2.0 - 40.0,
            (body.left + body.right) / 2.0 + 224.0,
            (body.top + body.bottom) / 2.0 + 40.0,
        );
        list.rounded_rect(card, 4.0, p.surface);
        list.rounded_border(card, 4.0, p.border);
        list.icon_centered(
            Rect::new(
                card.left + 16.0,
                card.top + 16.0,
                card.left + 36.0,
                card.top + 36.0,
            ),
            Icon::ALERT_CIRCLE,
            20.0,
            0xEF4444,
        );
        list.text_run(
            Rect::new(
                card.left + 48.0,
                card.top + 14.0,
                card.right - 16.0,
                card.top + 34.0,
            ),
            mochi_i18n::text("surfaces.pdf.failed"),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        list.text(
            Rect::new(
                card.left + 48.0,
                card.top + 38.0,
                card.right - 16.0,
                card.top + 58.0,
            ),
            err.clone(),
            TextStyle::Label,
            p.muted,
        );
    } else if s.loading {
        list.text_aligned(
            body,
            mochi_i18n::text("surfaces.pdf.loading"),
            TextStyle::Body,
            p.muted,
            Align::Center,
        );
    } else {
        for (i, r) in pdf_page_rects(body, s).into_iter().enumerate() {
            let page = Rect::new(r.left, r.top - s.scroll, r.right, r.bottom - s.scroll);
            if page.bottom < body.top || page.top > body.bottom {
                continue;
            }
            list.text_aligned(
                Rect::new(
                    page.left,
                    page.top - PDF_LABEL_H,
                    page.right,
                    page.top - 4.0,
                ),
                mochi_i18n::message("surfaces.pdf.page", &[("number", (i + 1).to_string())]),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            // 纸面：白底 + 边框 + 一点阴影感
            list.rect(
                Rect::new(
                    page.left + 1.0,
                    page.top + 2.0,
                    page.right + 1.0,
                    page.bottom + 2.0,
                ),
                theme::mix(p.foreground, p.background, 0.06),
            );
            list.rect(page, 0xFFFFFF);
            list.rounded_border(page, 0.0, p.border);
            if s.ready.get(i).copied().flatten().is_some() {
                list.image_rotated(page, PdfState::page_key(m.path, i), String::new(), 0);
            } else {
                list.text_aligned(
                    page,
                    mochi_i18n::text("surfaces.pdf.rendering"),
                    TextStyle::Caption,
                    p.muted,
                    Align::Center,
                );
            }
            if crate::ui::settings_values::boolean("editorLayout.annotationsVisible", true) {
                crate::ui::pdf_annotations::paint_page(list, page, i as i64 + 1, &s.annotations);
            }
        }
    }
    list.pop_clip();
}

pub(super) fn paint_unsupported(
    list: &mut DrawList,
    area: Rect,
    lay: &Layout,
    m: &Model,
    p: &Palette,
) {
    let cx = (area.left + area.right) / 2.0;
    let cy = (area.top + area.bottom - 41.0) / 2.0;
    let top = cy - 106.0;
    list.icon_centered(
        Rect::new(cx - 40.0, top, cx + 40.0, top + 80.0),
        Icon::FILE,
        80.0,
        theme::mix(p.muted, p.background, 0.5),
    );
    list.text_aligned(
        Rect::new(area.left, top + 96.0, area.right, top + 124.0),
        mochi_i18n::text("ui.viewer.unsupported_title"),
        TextStyle::Large,
        p.foreground,
        Align::Center,
    );
    list.text_aligned(
        Rect::new(area.left, top + 132.0, area.right, top + 156.0),
        mochi_i18n::text("ui.viewer.unsupported_subtitle"),
        TextStyle::Body16,
        p.muted,
        Align::Center,
    );
    if let Some((r, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::OpenExternal) {
        paint_primary_icon_button(
            list,
            *r,
            m.hover == Some(Hit::OpenExternal),
            Icon::EXTERNAL_LINK,
            mochi_i18n::text("ui.viewer.open_external"),
            p,
        );
    }
    // 底部路径条 `border-t p-2 text-xs bg-card`
    let footer = Rect::new(area.left, area.bottom - 41.0, area.right, area.bottom);
    list.rect(footer, p.surface);
    list.hline(footer.left, footer.right, footer.top, p.border);
    list.text(
        Rect::new(
            footer.left + 8.0,
            footer.top + 8.0,
            footer.right - 8.0,
            footer.bottom - 8.0,
        ),
        m.path.to_string_lossy().into_owned(),
        TextStyle::Caption,
        p.muted,
    );
}
