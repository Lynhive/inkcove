//! 绘制首页各区块，以及悬停、键盘焦点和图表说明。
use super::*;

/// Home shares the same workspace surface as documents. The frame owns wallpaper painting.
pub fn paint_background(
    list: &mut DrawList,
    area: Rect,
    p: &Palette,
    _wallpaper: Option<(&str, (u32, u32), Rect)>,
) {
    list.surface(area, p.background);
}

/// 画首页。`scroll` 是已滚过的像素。
pub fn paint(list: &mut DrawList, area: Rect, page: &Layout, scroll: f32, p: &Palette) {
    paint_interactive(list, area, page, scroll, p, None, None, None);
}

#[allow(clippy::too_many_arguments)]
pub fn paint_interactive(
    list: &mut DrawList,
    area: Rect,
    page: &Layout,
    scroll: f32,
    p: &Palette,
    hover: Option<usize>,
    focus: Option<usize>,
    inspect: Option<&Inspect>,
) {
    if area.is_empty() {
        return;
    }
    let p = &crate::ui::surfaces::material_palette(p);
    list.push_clip(area);
    let dy = -scroll;

    for (index, block) in page.blocks.iter().enumerate() {
        let r = shift(block_rect(block), dy);
        // 跳过视口之外的块以减少首页数十个块与数百个热力格的绘制开销。
        if r.bottom < area.top - 8.0 || r.top > area.bottom + 8.0 {
            continue;
        }
        let hovered = hover == Some(index);
        let inspected = inspect.filter(|i| i.block == index).map(|i| i.item);
        paint_block(list, block, r, dy, p, hovered, inspected);
        if focus == Some(index) {
            focus_ring(list, r, block_radius(block), p);
        }
    }
    if let Some(inspect) = inspect {
        tooltip(
            list,
            area,
            shift(inspect.anchor, dy),
            &inspect.title,
            &inspect.detail,
            p,
        );
    }
    list.pop_clip();
}

fn block_radius(block: &Block) -> f32 {
    match block {
        Block::Resume { .. } | Block::Journal { .. } | Block::Discover { .. } => CARD_RADIUS,
        Block::Chip { rect, .. } => rect.height() * 0.5,
        _ => CONTROL_RADIUS,
    }
}

/// 键盘焦点：2px 焦点色外描边，与控件同圆角。
fn focus_ring(list: &mut DrawList, r: Rect, radius: f32, p: &Palette) {
    let ring = p.focus_ring();
    list.rounded_border(r.inset(Edges::xy(-2.0, -2.0)), radius + 2.0, ring);
    list.rounded_border(r.inset(Edges::xy(-3.0, -3.0)), radius + 3.0, ring);
}

/// 页面内卡片：防壁纸穿透磨砂底板 + 自适应细边框与柔和投影。
fn card_surface(list: &mut DrawList, r: Rect, p: &Palette, hovered: bool) {
    crate::ui::surfaces::card_box(list, r, CARD_RADIUS, hovered, false, p);
}

fn caption_h() -> f32 {
    TextStyle::Caption.line_height()
}

fn text_line(list: &mut DrawList, r: Rect, text: &str, style: TextStyle, color: u32) {
    if r.width() <= 4.0 {
        return;
    }
    list.text(r, text::ellipsize(text, style, r.width()), style, color);
}

fn text_right(list: &mut DrawList, r: Rect, text: &str, style: TextStyle, color: u32) {
    list.text_aligned(
        r,
        text::ellipsize(text, style, r.width()),
        style,
        color,
        Align::Trailing,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_block(
    list: &mut DrawList,
    block: &Block,
    r: Rect,
    dy: f32,
    p: &Palette,
    hovered: bool,
    inspected: Option<usize>,
) {
    let pad = panel_padding();
    match block {
        Block::Card { .. } => card_surface(list, r, p, false),
        Block::BandTitle { title, note, .. } => {
            let title_w = text::measure(title, TextStyle::Large).min(r.width());
            text_line(list, r, title, TextStyle::Large, p.foreground);
            let mut line_end = r.right;
            if !note.is_empty() {
                let w = (text::measure(note, TextStyle::Caption) + 2.0)
                    .min((r.width() - title_w - 40.0).max(0.0));
                if w > 24.0 {
                    text_right(
                        list,
                        Rect::new(r.right - w, r.top, r.right, r.bottom),
                        note,
                        TextStyle::Caption,
                        p.muted,
                    );
                    line_end = r.right - w - 12.0;
                }
            }
            let start = r.left + title_w + 14.0;
            if line_end > start {
                list.hline(
                    start,
                    line_end,
                    ((r.top + r.bottom) * 0.5).round() + 0.5,
                    p.border,
                );
            }
        }
        Block::CardTitle { title, meta, .. } => {
            let title_w = (text::measure(title, TextStyle::Title) + 2.0).min(r.width());
            text_line(
                list,
                Rect::new(r.left, r.top, r.left + title_w, r.bottom),
                title,
                TextStyle::Title,
                p.foreground,
            );
            if !meta.is_empty() {
                text_right(
                    list,
                    Rect::new(r.left + title_w + 16.0, r.top, r.right, r.bottom),
                    meta,
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        Block::Text {
            text, style, muted, ..
        } => {
            text_line(
                list,
                r,
                text,
                *style,
                if *muted { p.muted } else { p.foreground },
            );
        }
        Block::Greeting { text, .. } => text_line(list, r, text, TextStyle::Display, p.foreground),
        Block::QuickAction {
            icon,
            label,
            weight,
            ..
        } => {
            let dark = theme::is_dark(p);
            let fg = match weight {
                Weight::Primary => {
                    list.elevation(r, CONTROL_RADIUS, crate::ui::draw::Elevation::Card, p);
                    list.rounded_rect_alpha(
                        r,
                        CONTROL_RADIUS,
                        if hovered {
                            theme::mix(0xffffff, p.accent, 0.10)
                        } else {
                            p.accent
                        },
                        if hovered { 1.0 } else { 0.96 },
                    );
                    if r.height() >= 22.0 {
                        let pad_x = (theme::effective_radius(CONTROL_RADIUS, r) * 0.65).max(1.0);
                        if r.width() > pad_x * 2.0 + 4.0 {
                            list.rounded_rect_alpha(
                                Rect::new(
                                    r.left + pad_x,
                                    r.top + 1.0,
                                    r.right - pad_x,
                                    r.top + 2.5,
                                ),
                                1.0,
                                0xffffff,
                                0.18,
                            );
                        }
                    }
                    list.rounded_border(r, CONTROL_RADIUS, theme::mix(0x000000, p.accent, 0.14));
                    crate::ui::surfaces::on_accent_color(p)
                }
                Weight::Ghost => {
                    let fill = if hovered {
                        theme::mix(
                            p.foreground,
                            if dark { p.surface_elevated } else { 0xffffff },
                            0.06,
                        )
                    } else if dark {
                        p.surface_elevated
                    } else {
                        0xffffff
                    };
                    list.rounded_rect_alpha(
                        r,
                        CONTROL_RADIUS,
                        fill,
                        if dark { 0.84 } else { 0.92 },
                    );
                    list.rounded_border(
                        r,
                        CONTROL_RADIUS,
                        crate::ui::surfaces::control_border_color(p, hovered),
                    );
                    p.foreground
                }
            };
            let icon_rect = Rect::from_size(r.left + 14.0, r.top, 16.0, r.height());
            list.icon_centered(icon_rect, *icon, 16.0, fg);
            text_line(
                list,
                Rect::new(icon_rect.right + 8.0, r.top, r.right - 12.0, r.bottom),
                label,
                TextStyle::Body,
                fg,
            );
        }
        Block::Link { text, .. } => {
            if hovered {
                list.rounded_rect_alpha(
                    r,
                    CONTROL_RADIUS,
                    p.foreground,
                    if theme::is_dark(p) { 0.09 } else { 0.055 },
                );
            }
            list.text_aligned(
                r,
                text.clone(),
                TextStyle::Caption,
                if hovered { p.foreground } else { p.muted },
                Align::Center,
            );
        }
        Block::Divider { .. } => list.rect(r, p.border),
        Block::Meter { ratio, .. } => meter(list, r, *ratio, p),
        Block::TimelineRow {
            time,
            title,
            meta,
            state,
            checkable,
            first,
            last,
            ..
        } => timeline_row(
            list, r, time, title, meta, *state, *checkable, *first, *last, hovered, p,
        ),
        Block::Notice { text, .. } => {
            let dark = theme::is_dark(p);
            list.rounded_rect_alpha(
                r,
                CONTROL_RADIUS,
                theme::mix(
                    p.warning,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.14,
                ),
                if dark { 0.84 } else { 0.90 },
            );
            list.rounded_border(r, CONTROL_RADIUS, theme::mix(p.warning, p.border, 0.42));
            list.icon_centered(
                Rect::from_size(r.left + 10.0, r.top, 16.0, r.height()),
                Icon::ALERT_TRIANGLE,
                14.0,
                p.warning,
            );
            text_line(
                list,
                Rect::new(r.left + 34.0, r.top, r.right - 10.0, r.bottom),
                text,
                TextStyle::Caption,
                p.foreground,
            );
        }
        Block::Journal {
            title,
            excerpt,
            meta,
            cta,
            ..
        } => {
            card_surface(list, r, p, hovered);
            let x = r.left + pad;
            let right = r.right - pad;
            let title_h = TextStyle::Title.line_height();
            list.icon_centered(
                Rect::from_size(x, r.top + pad, 16.0, title_h),
                Icon::BOOK_OPEN,
                15.0,
                p.muted,
            );
            text_line(
                list,
                Rect::new(x + 24.0, r.top + pad, right, r.top + pad + title_h),
                title,
                TextStyle::Title,
                p.foreground,
            );
            let mut y = r.top + pad + title_h + 8.0;
            let body_h = TextStyle::Body.line_height();
            for line in excerpt {
                text_line(
                    list,
                    Rect::new(x, y, right, y + body_h),
                    line,
                    TextStyle::Body,
                    p.muted,
                );
                y += body_h;
            }
            let footer = Rect::new(x, r.bottom - pad - caption_h(), right, r.bottom - pad);
            text_line(list, footer, meta, TextStyle::Caption, p.muted);
            cta_link(list, footer, cta, hovered, p);
        }
        Block::Resume {
            eyebrow,
            title,
            location,
            when,
            today,
            ..
        } => resume(
            list,
            r,
            eyebrow,
            title,
            location,
            when,
            today.as_deref(),
            hovered,
            p,
        ),
        Block::Row {
            icon,
            title,
            meta,
            trailing,
            ..
        } => {
            if hovered {
                list.rounded_rect_alpha(
                    r,
                    CONTROL_RADIUS,
                    p.foreground,
                    if theme::is_dark(p) { 0.09 } else { 0.055 },
                );
            }
            let x = r.left + 8.0;
            let title_h = TextStyle::Body.line_height();
            let block_h = title_h + caption_h() - 4.0;
            let top = r.top + (r.height() - block_h) * 0.5;
            list.icon_centered(
                Rect::from_size(x, top, 16.0, title_h),
                *icon,
                15.0,
                if *icon == Icon::STAR {
                    p.warning
                } else {
                    p.muted
                },
            );
            let text_x = x + 28.0;
            let trailing_w = if trailing.is_empty() {
                0.0
            } else {
                (text::measure(trailing, TextStyle::Caption) + 4.0).min(r.width() * 0.3)
            };
            let text_right_edge =
                r.right - 8.0 - trailing_w - if trailing_w > 0.0 { 16.0 } else { 0.0 };
            text_line(
                list,
                Rect::new(text_x, top, text_right_edge, top + title_h),
                title,
                TextStyle::Body,
                p.foreground,
            );
            text_line(
                list,
                Rect::new(text_x, top + title_h - 4.0, text_right_edge, top + block_h),
                meta,
                TextStyle::Caption,
                p.muted,
            );
            if trailing_w > 0.0 {
                text_right(
                    list,
                    Rect::new(
                        r.right - 8.0 - trailing_w,
                        top,
                        r.right - 8.0,
                        top + title_h,
                    ),
                    trailing,
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        Block::Chip { icon, text, .. } => {
            let radius = r.height() * 0.5;
            let dark = theme::is_dark(p);
            let fill = if hovered {
                theme::mix(
                    p.foreground,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.06,
                )
            } else if dark {
                theme::mix(p.surface_elevated, p.surface, 0.45)
            } else {
                0xffffff
            };
            list.rounded_rect_alpha(
                r,
                radius,
                fill,
                if hovered {
                    if dark {
                        0.88
                    } else {
                        0.94
                    }
                } else if dark {
                    0.76
                } else {
                    0.86
                },
            );
            list.rounded_border(
                r,
                radius,
                crate::ui::surfaces::control_border_color(p, hovered),
            );
            list.icon_centered(
                Rect::from_size(r.left + 10.0, r.top, 14.0, r.height()),
                *icon,
                12.0,
                if *icon == Icon::STAR {
                    p.warning
                } else {
                    p.muted
                },
            );
            text_line(
                list,
                Rect::new(r.left + 30.0, r.top, r.right - 12.0, r.bottom),
                text,
                TextStyle::Caption,
                p.foreground,
            );
        }
        Block::Kpi {
            label,
            value,
            unit,
            delta,
            spark,
            divider,
            ..
        } => {
            if *divider {
                list.vline(r.left.round() + 0.5, r.top + pad, r.bottom - pad, p.border);
            }
            let (x, right) = (r.left + pad, r.right - pad);
            let spark_w = (right - x - 96.0).clamp(0.0, 84.0);
            let label_top = r.top + pad - 2.0;
            text_line(
                list,
                Rect::new(x, label_top, right, label_top + caption_h()),
                label,
                TextStyle::Caption,
                p.muted,
            );
            let value_top = label_top + caption_h() + 2.0;
            let value_rect = Rect::new(
                x,
                value_top,
                right - spark_w - 8.0,
                value_top + TextStyle::Metric.line_height(),
            );
            metric(list, value_rect, value, unit, p);
            if let Some(delta) = delta {
                delta_line(
                    list,
                    Rect::new(
                        x,
                        value_rect.bottom + 2.0,
                        right,
                        value_rect.bottom + 2.0 + caption_h(),
                    ),
                    delta,
                    p,
                );
            }
            if spark_w >= 40.0 && spark.iter().any(|v| *v > 0) {
                sparkline(
                    list,
                    Rect::new(
                        right - spark_w,
                        value_rect.bottom - 26.0,
                        right,
                        value_rect.bottom - 2.0,
                    ),
                    spark,
                    p,
                );
            }
        }
        Block::Streak {
            label,
            value,
            unit,
            caption,
            week,
            divider,
            ..
        } => {
            if *divider {
                list.vline(r.left.round() + 0.5, r.top + pad, r.bottom - pad, p.border);
            }
            let (x, right) = (r.left + pad, r.right - pad);
            let label_top = r.top + pad - 2.0;
            text_line(
                list,
                Rect::new(x, label_top, right, label_top + caption_h()),
                label,
                TextStyle::Caption,
                p.muted,
            );
            let value_top = label_top + caption_h() + 2.0;
            let dots_w = if week.is_empty() {
                0.0
            } else {
                7.0 * 12.0 - 4.0
            };
            let show_dots = right - x - dots_w >= 72.0;
            let value_rect = Rect::new(
                x,
                value_top,
                if show_dots {
                    right - dots_w - 8.0
                } else {
                    right
                },
                value_top + TextStyle::Metric.line_height(),
            );
            metric(list, value_rect, value, unit, p);
            if !caption.is_empty() {
                text_line(
                    list,
                    Rect::new(
                        x,
                        value_rect.bottom + 2.0,
                        right,
                        value_rect.bottom + 2.0 + caption_h(),
                    ),
                    caption,
                    TextStyle::Caption,
                    p.muted,
                );
            }
            if show_dots {
                let cy = value_rect.bottom - 10.0;
                let mut dx = right - dots_w;
                for (_, active) in week {
                    let dot = Rect::new(dx, cy - 4.0, dx + 8.0, cy + 4.0);
                    match active {
                        Some(true) => list.rounded_rect(dot, 4.0, p.accent),
                        Some(false) => list.rounded_border(dot, 4.0, p.border_strong()),
                        None => list.rounded_rect_alpha(dot, 4.0, p.foreground, 0.12),
                    }
                    dx += 12.0;
                }
            }
        }
        Block::YearHeatmap { grid, .. } => charts::paint_year(list, grid, dy, p, inspected),
        Block::Legend { .. } => charts::paint_legend(list, r, p),
        Block::ColumnChart { chart, .. } => charts::paint_columns(list, chart, dy, p, inspected),
        Block::Rhythm { grid, .. } => charts::paint_rhythm(list, grid, dy, p, inspected),
        Block::Fact { label, value, .. } => {
            let label_h = 18.0;
            text_line(
                list,
                Rect::new(r.left, r.top, r.right, r.top + label_h),
                label,
                TextStyle::Caption,
                p.muted,
            );
            text_line(
                list,
                Rect::new(r.left, r.top + label_h, r.right, r.bottom + 2.0),
                value,
                TextStyle::Large,
                p.foreground,
            );
        }
        Block::Figure {
            value,
            unit,
            caption,
            delta,
            ..
        } => {
            let value_rect = Rect::new(
                r.left,
                r.top,
                r.right,
                r.top + TextStyle::Metric.line_height(),
            );
            let value_w = metric(list, value_rect, value, unit, p);
            if let Some(delta) = delta {
                let left = (r.left + value_w + 16.0).min(r.right);
                delta_line(
                    list,
                    Rect::new(
                        left,
                        value_rect.bottom - caption_h() - 2.0,
                        r.right,
                        value_rect.bottom - 2.0,
                    ),
                    delta,
                    p,
                );
            }
            text_line(
                list,
                Rect::new(r.left, value_rect.bottom + 2.0, r.right, r.bottom),
                caption,
                TextStyle::Caption,
                p.muted,
            );
        }
        Block::Insight { icon, text, .. } => {
            if let Some(icon) = icon {
                list.icon_centered(
                    Rect::from_size(r.left, r.top, 16.0, r.height()),
                    *icon,
                    14.0,
                    p.muted,
                );
            }
            text_line(
                list,
                Rect::new(r.left + 26.0, r.top, r.right, r.bottom),
                text,
                TextStyle::Body,
                p.foreground,
            );
        }
        Block::Tag { text, .. } => {
            list.rounded_rect_alpha(
                r,
                r.height() * 0.5,
                p.accent,
                if theme::is_dark(p) { 0.20 } else { 0.12 },
            );
            list.text_aligned(
                r,
                text.clone(),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        }
        Block::Shares { parts, .. } => shares(list, r, parts, p),
        Block::Milestone {
            label,
            caption,
            ratio,
            ..
        } => {
            let line = Rect::new(r.left, r.top, r.right, r.top + caption_h());
            let caption_w =
                (text::measure(caption, TextStyle::Caption) + 4.0).min(r.width() * 0.45);
            text_line(
                list,
                Rect::new(r.left, line.top, r.right - caption_w - 12.0, line.bottom),
                label,
                TextStyle::Caption,
                p.foreground,
            );
            text_right(
                list,
                Rect::new(r.right - caption_w, line.top, r.right, line.bottom),
                caption,
                TextStyle::Caption,
                p.muted,
            );
            meter(
                list,
                Rect::new(r.left, r.bottom - 5.0, r.right, r.bottom - 1.0),
                *ratio,
                p,
            );
        }
        Block::Hub {
            title,
            links,
            ratio,
            ..
        } => {
            if hovered {
                list.rounded_rect_alpha(
                    r,
                    CONTROL_RADIUS,
                    p.foreground,
                    if theme::is_dark(p) { 0.09 } else { 0.055 },
                );
            }
            let inner = r.inset(Edges::xy(8.0, 0.0));
            let links_w = (text::measure(links, TextStyle::Caption) + 4.0).min(inner.width() * 0.3);
            let bar_w = (inner.width() * 0.28).clamp(40.0, 120.0);
            let bar_right = inner.right - links_w - 12.0;
            let bar_left = bar_right - bar_w;
            list.icon_centered(
                Rect::from_size(inner.left, r.top, 16.0, r.height()),
                Icon::LINK2,
                14.0,
                p.muted,
            );
            text_line(
                list,
                Rect::new(inner.left + 26.0, r.top, bar_left - 16.0, r.bottom),
                title,
                TextStyle::Body,
                p.foreground,
            );
            let cy = (r.top + r.bottom) * 0.5;
            list.rounded_rect_alpha(
                Rect::new(bar_left, cy - 2.0, bar_right, cy + 2.0),
                2.0,
                p.foreground,
                0.10,
            );
            list.rounded_rect(
                Rect::new(
                    bar_left,
                    cy - 2.0,
                    bar_left + bar_w * ratio.clamp(0.04, 1.0),
                    cy + 2.0,
                ),
                2.0,
                heat_tone(p),
            );
            text_right(
                list,
                Rect::new(inner.right - links_w, r.top, inner.right, r.bottom),
                links,
                TextStyle::Caption,
                p.muted,
            );
        }
        Block::Discover {
            icon, title, body, ..
        } => {
            card_surface(list, r, p, hovered);
            let x = r.left + pad;
            let right = r.right - pad;
            let tile = |list: &mut DrawList, at: Rect| {
                let dark = theme::is_dark(p);
                if hovered {
                    list.rounded_rect_alpha(
                        at,
                        CONTROL_RADIUS,
                        p.accent,
                        if dark { 0.22 } else { 0.14 },
                    );
                } else {
                    list.rounded_rect_alpha(
                        at,
                        CONTROL_RADIUS,
                        p.foreground,
                        if dark { 0.09 } else { 0.055 },
                    );
                }
                list.icon_centered(
                    at,
                    *icon,
                    16.0,
                    if hovered {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                );
            };
            let title_h = TextStyle::Title.line_height();
            let horizontal = r.height() < 110.0;
            let (text_x, mut y) = if horizontal {
                tile(list, Rect::from_size(x, r.top + pad + 2.0, 32.0, 32.0));
                (x + 44.0, r.top + pad - 2.0)
            } else {
                tile(list, Rect::from_size(x, r.top + pad, 32.0, 32.0));
                (x, r.top + pad + 32.0 + 12.0)
            };
            text_line(
                list,
                Rect::new(text_x, y, right, y + title_h),
                title,
                TextStyle::Title,
                p.foreground,
            );
            y += title_h + if horizontal { -2.0 } else { 2.0 };
            for line in body {
                text_line(
                    list,
                    Rect::new(text_x, y, right, y + caption_h()),
                    line,
                    TextStyle::Caption,
                    p.muted,
                );
                y += caption_h();
            }
        }
    }
}

fn heat_tone(p: &Palette) -> u32 {
    charts::heat_color(3, p)
}

fn meter(list: &mut DrawList, r: Rect, ratio: f32, p: &Palette) {
    let radius = r.height() * 0.5;
    list.rounded_rect_alpha(r, radius, p.foreground, 0.10);
    let ratio = ratio.clamp(0.0, 1.0);
    if ratio > 0.0 {
        let w = (r.width() * ratio).max(r.height());
        list.rounded_rect(
            Rect::new(r.left, r.top, r.left + w, r.bottom),
            radius,
            p.accent,
        );
    }
}

/// 大号数值 + 小号单位，返回占用宽度。
fn metric(list: &mut DrawList, r: Rect, value: &str, unit: &str, p: &Palette) -> f32 {
    let value_w = (text::measure(value, TextStyle::Metric) + 2.0).min(r.width());
    text_line(
        list,
        Rect::new(r.left, r.top, r.left + value_w, r.bottom),
        value,
        TextStyle::Metric,
        p.foreground,
    );
    if unit.is_empty() || value == "—" {
        return value_w;
    }
    let unit_w = text::measure(unit, TextStyle::Caption) + 2.0;
    // 单位与数值底部对齐：数值行底部留出字体下沉。
    let bottom = r.bottom - 3.0;
    text_line(
        list,
        Rect::new(
            r.left + value_w + 4.0,
            bottom - caption_h(),
            r.left + value_w + 4.0 + unit_w,
            bottom,
        ),
        unit,
        TextStyle::Caption,
        p.muted,
    );
    value_w + 4.0 + unit_w
}

fn delta_line(list: &mut DrawList, r: Rect, delta: &Delta, p: &Palette) {
    let icon = if delta.up {
        Icon::ARROW_UP
    } else {
        Icon::ARROW_DOWN
    };
    list.icon_centered(
        Rect::from_size(r.left, r.top, 12.0, r.height()),
        icon,
        12.0,
        if delta.up { p.accent_text() } else { p.muted },
    );
    text_line(
        list,
        Rect::new(r.left + 16.0, r.top, r.right, r.bottom),
        &delta.text,
        TextStyle::Caption,
        p.muted,
    );
}

/// 最近七天的迷你柱：今天用强调色，其余中性。
fn sparkline(list: &mut DrawList, r: Rect, values: &[i64], p: &Palette) {
    let peak = values.iter().copied().max().unwrap_or(0).max(1) as f32;
    let n = values.len().max(1) as f32;
    let step = r.width() / n;
    let w = (step * 0.56).clamp(2.0, 8.0);
    let neutral = theme::mix(
        p.foreground,
        p.surface,
        if theme::is_dark(p) { 0.24 } else { 0.15 },
    );
    for (i, value) in values.iter().enumerate() {
        let x = r.left + i as f32 * step + (step - w) * 0.5;
        let h = if *value > 0 {
            (*value as f32 / peak * r.height()).max(2.0)
        } else {
            1.0
        };
        let color = if i + 1 == values.len() {
            p.accent
        } else {
            neutral
        };
        list.rounded_rect(
            Rect::new(x, r.bottom - h, x + w, r.bottom),
            (w * 0.5).min(1.5),
            color,
        );
    }
}

fn cta_link(list: &mut DrawList, footer: Rect, cta: &str, hovered: bool, p: &Palette) {
    let w = text::measure(cta, TextStyle::Caption) + 2.0;
    let arrow_x = footer.right - 12.0 + if hovered { 2.0 } else { 0.0 };
    let color = if hovered { p.foreground } else { p.muted };
    list.icon_centered(
        Rect::from_size(arrow_x, footer.top, 12.0, footer.height()),
        Icon::ARROW_RIGHT,
        12.0,
        color,
    );
    text_right(
        list,
        Rect::new(
            footer.right - 18.0 - w,
            footer.top,
            footer.right - 18.0,
            footer.bottom,
        ),
        cta,
        TextStyle::Caption,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
fn resume(
    list: &mut DrawList,
    r: Rect,
    eyebrow: &str,
    title: &[String],
    location: &str,
    when: &str,
    today: Option<&str>,
    hovered: bool,
    p: &Palette,
) {
    card_surface(list, r, p, hovered);
    let pad = panel_padding();
    let x = r.left + pad;
    let arrow = Rect::from_size(
        r.right - pad - 32.0,
        r.top + (r.height() - 32.0) * 0.5,
        32.0,
        32.0,
    );
    let right = arrow.left - 16.0;
    let mut y = r.top + pad;
    text_line(
        list,
        Rect::new(x, y, right, y + caption_h()),
        eyebrow,
        TextStyle::Caption,
        p.muted,
    );
    y += caption_h() + 2.0;
    let line_h = TextStyle::Large.line_height();
    for line in title {
        text_line(
            list,
            Rect::new(x, y, right, y + line_h),
            line,
            TextStyle::Large,
            p.foreground,
        );
        y += line_h;
    }
    y += 10.0;
    let meta_rect = Rect::new(x, y, right, y + caption_h());
    let mut mx = x;
    if !location.is_empty() {
        list.icon_centered(
            Rect::from_size(mx, meta_rect.top, 14.0, meta_rect.height()),
            Icon::FOLDER,
            13.0,
            p.muted,
        );
        mx += 20.0;
    }
    let meta = if location.is_empty() {
        when.to_owned()
    } else {
        format!("{location} · {when}")
    };
    let pill_w = today
        .map(|t| text::measure(t, TextStyle::Caption) + 20.0)
        .unwrap_or(0.0);
    let meta_right = (right - if pill_w > 0.0 { pill_w + 12.0 } else { 0.0 }).max(mx + 40.0);
    let meta_w = (text::measure(&meta, TextStyle::Caption) + 2.0).min(meta_right - mx);
    text_line(
        list,
        Rect::new(mx, meta_rect.top, mx + meta_w, meta_rect.bottom),
        &meta,
        TextStyle::Caption,
        p.muted,
    );
    if let Some(today) = today {
        let left = mx + meta_w + 12.0;
        if left + pill_w <= right {
            let pill = Rect::new(
                left,
                meta_rect.top + 1.0,
                left + pill_w,
                meta_rect.bottom - 1.0,
            );
            list.rounded_rect_alpha(
                pill,
                pill.height() * 0.5,
                p.accent,
                if theme::is_dark(p) { 0.20 } else { 0.12 },
            );
            list.text_aligned(
                pill,
                today.to_owned(),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        }
    }
    if hovered {
        list.rounded_rect_alpha(arrow, 16.0, p.accent, 0.96);
        list.icon_centered(
            arrow,
            Icon::ARROW_RIGHT,
            16.0,
            crate::ui::surfaces::on_accent_color(p),
        );
    } else {
        list.rounded_border(
            arrow.inset(Edges::xy(0.5, 0.5)),
            16.0,
            crate::ui::surfaces::control_border_color(p, false),
        );
        list.icon_centered(arrow, Icon::ARROW_RIGHT, 16.0, p.muted);
    }
}

#[allow(clippy::too_many_arguments)]
fn timeline_row(
    list: &mut DrawList,
    r: Rect,
    time: &str,
    title: &str,
    meta: &str,
    state: ItemState,
    checkable: bool,
    first: bool,
    last: bool,
    hovered: bool,
    p: &Palette,
) {
    if hovered {
        list.rounded_rect_alpha(
            r,
            CONTROL_RADIUS,
            p.foreground,
            if theme::is_dark(p) { 0.09 } else { 0.055 },
        );
    }
    let x = r.left + 8.0;
    let time_w = 44.0;
    let title_h = TextStyle::Body.line_height();
    let block_h = title_h + caption_h() - 4.0;
    let top = r.top + (r.height() - block_h) * 0.5;
    let node_x = x + time_w + 12.0;
    let node_cy = top + title_h * 0.5;
    let time_color = match state {
        ItemState::Overdue => p.danger,
        ItemState::Now => p.foreground,
        _ => p.muted,
    };
    text_line(
        list,
        Rect::new(x, top, x + time_w, top + title_h),
        time,
        TextStyle::Caption,
        time_color,
    );
    // 节点之间的竖线把单独的行连成一天的时间线。
    let line_top = if first { node_cy } else { r.top };
    let line_bottom = if last { node_cy } else { r.bottom };
    if line_bottom > line_top {
        list.vline(node_x.round() + 0.5, line_top, line_bottom, p.border);
    }
    let node = |size: f32| {
        Rect::new(
            node_x - size * 0.5 + 0.5,
            node_cy - size * 0.5,
            node_x + size * 0.5 + 0.5,
            node_cy + size * 0.5,
        )
    };
    let dark = theme::is_dark(p);
    if checkable {
        let check_rect = node(15.0);
        let done = state == ItemState::Done;
        if !done && state == ItemState::Now {
            list.rounded_rect_alpha(node(19.0), 9.5, p.accent, if dark { 0.22 } else { 0.14 });
        }
        crate::ui::surfaces::accent_checkbox(list, check_rect, done, hovered, p);
        if !done && state == ItemState::Overdue {
            list.rounded_border(check_rect, 4.0_f32.min(check_rect.height() * 0.3), p.danger);
        }
    } else {
        match state {
            ItemState::Now => {
                list.rounded_rect_alpha(node(16.0), 8.0, p.accent, if dark { 0.22 } else { 0.14 });
                list.rounded_rect_alpha(node(8.0), 4.0, p.accent, 0.98);
            }
            ItemState::Done => {
                list.rounded_rect_alpha(node(12.0), 6.0, p.foreground, 0.38);
                list.icon_centered(
                    node(12.0),
                    Icon::CHECK,
                    9.0,
                    if dark { 0x090d16 } else { 0xffffff },
                );
            }
            ItemState::Overdue => {
                list.rounded_rect_alpha(
                    node(10.0),
                    5.0,
                    if dark { 0x000000 } else { 0xffffff },
                    if dark { 0.28 } else { 0.88 },
                );
                list.rounded_border(node(10.0), 5.0, p.danger);
            }
            ItemState::Upcoming => {
                list.rounded_rect_alpha(
                    node(10.0),
                    5.0,
                    if dark { 0x000000 } else { 0xffffff },
                    if dark { 0.28 } else { 0.88 },
                );
                list.rounded_border(
                    node(10.0),
                    5.0,
                    crate::ui::surfaces::control_border_color(p, false),
                );
            }
            ItemState::Faded => {
                list.rounded_rect_alpha(node(6.0), 3.0, p.foreground, 0.25);
            }
        }
    }
    let text_x = node_x + 16.0;
    let right = r.right - 8.0;
    let title_color = match state {
        ItemState::Done | ItemState::Faded => p.muted,
        _ => p.foreground,
    };
    text_line(
        list,
        Rect::new(text_x, top, right, top + title_h),
        title,
        TextStyle::Body,
        title_color,
    );
    if state == ItemState::Done {
        let w = text::measure(title, TextStyle::Body).min(right - text_x);
        list.hline(
            text_x,
            text_x + w,
            (node_cy + 1.0).round(),
            theme::mix(p.muted, p.surface, 0.7),
        );
    }
    text_line(
        list,
        Rect::new(text_x, top + title_h - 4.0, right, top + block_h),
        meta,
        TextStyle::Caption,
        p.muted,
    );
}

/// 四个时段的占比条与图例。占比最高的时段用强调色，其余由浅到深的中性色区分。
fn shares(list: &mut DrawList, r: Rect, parts: &[(String, f32)], p: &Palette) {
    let total: f32 = parts.iter().map(|(_, v)| v.max(0.0)).sum();
    if total <= 0.0 {
        return;
    }
    let dominant = parts
        .iter()
        .enumerate()
        .max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
        .map(|(i, _)| i);
    let color = |i: usize| {
        if Some(i) == dominant {
            p.accent
        } else {
            theme::mix(p.foreground, p.surface, [0.12, 0.22, 0.32, 0.42][i.min(3)])
        }
    };
    let bar = Rect::new(r.left, r.top, r.right, r.top + 8.0);
    let gap = 2.0;
    let usable = bar.width() - gap * (parts.len().saturating_sub(1)) as f32;
    let mut x = bar.left;
    for (i, (_, value)) in parts.iter().enumerate() {
        let w = usable * value.max(0.0) / total;
        if w > 0.5 {
            list.rounded_rect(Rect::new(x, bar.top, x + w, bar.bottom), 2.0, color(i));
        }
        x += w + gap;
    }
    let legend_top = bar.bottom + 8.0;
    let cell = r.width() / parts.len().max(1) as f32;
    for (i, (label, value)) in parts.iter().enumerate() {
        let lx = r.left + i as f32 * cell;
        let cy = legend_top + caption_h() * 0.5;
        list.rounded_rect(Rect::new(lx, cy - 3.5, lx + 7.0, cy + 3.5), 2.0, color(i));
        let percent = format!("{label} {}%", (value / total * 100.0).round() as i64);
        text_line(
            list,
            Rect::new(
                lx + 12.0,
                legend_top,
                lx + cell - 6.0,
                legend_top + caption_h(),
            ),
            &percent,
            TextStyle::Caption,
            if Some(i) == dominant {
                p.foreground
            } else {
                p.muted
            },
        );
    }
}

/// 图表悬停说明：贴着被指向的标记，放不下时翻到下方，并始终留在视口内。
fn tooltip(list: &mut DrawList, area: Rect, anchor: Rect, title: &str, detail: &str, p: &Palette) {
    let title_h = 20.0;
    let detail_h = if detail.is_empty() { 0.0 } else { 18.0 };
    let w = text::measure(title, TextStyle::Title).max(text::measure(detail, TextStyle::Caption))
        + 24.0;
    let h = 10.0 + title_h + detail_h + 10.0;
    let cx = (anchor.left + anchor.right) * 0.5;
    let mut left = cx - w * 0.5;
    left = left.clamp(area.left + 8.0, (area.right - 8.0 - w).max(area.left + 8.0));
    let mut top = anchor.top - 8.0 - h;
    if top < area.top + 8.0 {
        top = anchor.bottom + 8.0;
    }
    let r = Rect::new(left, top, left + w, top + h);
    crate::ui::surfaces::solid_card(list, r, CONTROL_RADIUS, p);
    list.text(
        Rect::new(
            r.left + 12.0,
            r.top + 10.0,
            r.right - 12.0,
            r.top + 10.0 + title_h,
        ),
        title.to_owned(),
        TextStyle::Title,
        p.foreground,
    );
    if !detail.is_empty() {
        list.text(
            Rect::new(
                r.left + 12.0,
                r.top + 10.0 + title_h,
                r.right - 12.0,
                r.bottom - 10.0,
            ),
            detail.to_owned(),
            TextStyle::Caption,
            p.muted,
        );
    }
}
