//! 数据组件：把绑定到的墨池数据画成列表、数字、焦点或进度，并给出同一套命中区域。
use super::{Hit, Row, View};
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text, theme,
};
use mochi_core::desktop_cards::studio::{Display, Node, Trigger};

const HEADER: f32 = 24.0;

/// 列表行高：标题一行，空间够时再加一行说明。
fn row_height(n: &Node) -> f32 {
    n.font_size as f32 + 16.0 + if n.font_size <= 18 { 16.0 } else { 0.0 }
}

pub(super) fn entries<'a>(
    n: &Node,
    r: Rect,
    rows: &'a [Row],
    offset: usize,
) -> Vec<(Rect, &'a Row)> {
    let height = row_height(n);
    rows.iter()
        .skip(offset)
        .take(((r.height() - HEADER) / height).max(0.0) as usize)
        .enumerate()
        .map(|(i, row)| {
            (
                Rect::from_size(
                    r.left + 6.0,
                    r.top + HEADER + i as f32 * height,
                    r.width() - 12.0,
                    height,
                ),
                row,
            )
        })
        .collect()
}

/// 列表放不下全部条目时才出现上下翻页。
fn overflows(n: &Node, r: Rect, rows: &[Row]) -> bool {
    rows.len() > ((r.height() - HEADER) / row_height(n)).max(0.0) as usize
}

/// (未完成数, 已完成数, 有勾选状态的总数)。
fn tally(rows: &[Row]) -> (usize, usize, usize) {
    let done = rows.iter().filter(|r| r.checked == Some(true)).count();
    let open = rows.iter().filter(|r| r.checked == Some(false)).count();
    (open, done, open + done)
}

pub(super) fn hits(n: &Node, r: Rect, rows: Option<&Vec<Row>>, offset: usize) -> Vec<(Rect, Hit)> {
    let rows = rows.map(Vec::as_slice).unwrap_or(&[]);
    match n.display() {
        Display::List => {
            let mut hits = vec![];
            if overflows(n, r, rows) {
                hits.push((
                    Rect::from_size(r.right - 52.0, r.top, 24.0, 24.0),
                    Hit::WidgetScroll(n.id.clone(), -1),
                ));
                hits.push((
                    Rect::from_size(r.right - 26.0, r.top, 24.0, 24.0),
                    Hit::WidgetScroll(n.id.clone(), 1),
                ));
            }
            for (rect, row) in entries(n, r, rows, offset) {
                if row.checked.is_some() {
                    hits.push((
                        Rect::new(rect.left - 2.0, rect.top, rect.left + 22.0, rect.bottom),
                        Hit::WidgetRowToggle(n.id.clone(), row.id.clone()),
                    ));
                }
                hits.push((rect, Hit::WidgetRow(n.id.clone(), row.id.clone())));
            }
            // 标题区单击打开整个模块，与“查看全部”同义。
            hits.push((
                Rect::from_size(r.left, r.top, (r.width() - 56.0).max(0.0), HEADER),
                Hit::Widget(n.id.clone(), Trigger::Click),
            ));
            hits
        }
        Display::Spotlight => match rows.first() {
            Some(row) => vec![(r, Hit::WidgetRow(n.id.clone(), row.id.clone()))],
            None => vec![(r, Hit::Widget(n.id.clone(), Trigger::Click))],
        },
        Display::Count | Display::Progress => vec![(r, Hit::Widget(n.id.clone(), Trigger::Click))],
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    list: &mut DrawList,
    n: &Node,
    r: Rect,
    rows: Option<&Vec<Row>>,
    offset: usize,
    p: &theme::Palette,
    v: &View,
    hover: Option<&Hit>,
    color: u32,
) {
    let rows = rows.map(Vec::as_slice).unwrap_or(&[]);
    let muted = theme::mix(color, p.surface, 0.6);
    if let Some(bg) = n.background {
        list.rounded_rect(r, 8.0, bg);
    }
    if n.border {
        list.rounded_border(r, 8.0, p.border);
    }
    let whole = matches!(hover, Some(Hit::Widget(id, _)) if id == &n.id)
        || matches!(hover, Some(Hit::WidgetRow(id, _)) if id == &n.id && n.display() == Display::Spotlight);
    if whole && n.display() != Display::List {
        list.rounded_rect(r, 8.0, theme::mix(color, p.surface, 0.06));
    }
    let inner = Rect::new(r.left + 8.0, r.top, r.right - 8.0, r.bottom);
    match n.display() {
        Display::List => {
            let header_hover = matches!(hover, Some(Hit::Widget(id, _)) if id == &n.id);
            list.text(
                Rect::new(inner.left, r.top, inner.right - 56.0, r.top + HEADER),
                text::ellipsize(&n.title, TextStyle::Title, (inner.width() - 56.0).max(0.0)),
                TextStyle::Title,
                if header_hover { color } else { muted },
            );
            if overflows(n, r, rows) {
                for (dx, icon) in [(52.0, Icon::CHEVRON_UP), (26.0, Icon::CHEVRON_DOWN)] {
                    list.icon_centered(
                        Rect::from_size(r.right - dx, r.top, 24.0, 24.0),
                        icon,
                        12.0,
                        muted,
                    );
                }
            }
            let shown = entries(n, r, rows, offset);
            let last = shown.len().saturating_sub(1);
            for (i, (rr, row)) in shown.into_iter().enumerate() {
                let (row_palette, bg) = super::painting::item_palette(
                    p,
                    v,
                    &mochi_core::desktop_cards::item_key(&row.id, &row.meta.path),
                );
                let fill = Rect::new(rr.left - 4.0, rr.top + 1.0, rr.right + 4.0, rr.bottom - 1.0);
                if let Some(bg) = bg {
                    list.rounded_rect(fill, 6.0, bg);
                }
                if matches!(
                    hover,
                    Some(Hit::WidgetRow(id, row_id) | Hit::WidgetRowToggle(id, row_id))
                        if id == &n.id && row_id == &row.id
                ) {
                    list.rounded_rect(fill, 6.0, theme::mix(color, p.surface, 0.06));
                }
                let mut x = rr.left;
                if let Some(checked) = row.checked {
                    let c = Rect::from_size(
                        x,
                        rr.top + (n.font_size as f32 * 1.4 - 14.0) / 2.0 + 6.0,
                        14.0,
                        14.0,
                    );
                    if checked {
                        list.rounded_rect(c, 7.0, p.accent);
                        list.icon_centered(c, Icon::CHECK, 9.0, 0xffffff);
                    } else {
                        list.rounded_border(c, 7.0, theme::mix(color, p.surface, 0.4));
                    }
                    x += 22.0;
                }
                let title_h = n.font_size as f32 * 1.4;
                let fg = if row.checked == Some(true) {
                    muted
                } else {
                    row_color(row_palette.foreground, color, n)
                };
                super::painting::scaled(
                    list,
                    Rect::new(x, rr.top + 6.0, rr.right, rr.top + 6.0 + title_h),
                    &row.title,
                    n.font_size as f32,
                    fg,
                    Align::Leading,
                );
                if n.font_size <= 18 && !row.detail.is_empty() {
                    list.text(
                        Rect::new(x, rr.top + 6.0 + title_h - 2.0, rr.right, rr.bottom - 2.0),
                        text::ellipsize(&row.detail, TextStyle::Caption, rr.right - x),
                        TextStyle::Caption,
                        muted,
                    );
                }
                if i != last {
                    list.hline(
                        x,
                        rr.right,
                        rr.bottom.round() - 0.5,
                        theme::mix(color, p.surface, 0.08),
                    );
                }
            }
            if rows.is_empty() {
                list.text_aligned(
                    Rect::new(
                        inner.left,
                        r.top + HEADER,
                        inner.right,
                        r.bottom.min(r.top + HEADER + 48.0),
                    ),
                    mochi_i18n::text("app.desktop.widget.empty"),
                    TextStyle::Caption,
                    muted,
                    Align::Center,
                );
            }
        }
        Display::Count => {
            let (open, _, tracked) = tally(rows);
            let (value, caption) = if tracked > 0 {
                (
                    open,
                    mochi_i18n::message(
                        "app.desktop.widget.open_of",
                        &[("total", tracked.to_string())],
                    ),
                )
            } else {
                (
                    rows.len(),
                    mochi_i18n::text("app.desktop.widget.items").to_owned(),
                )
            };
            figure(
                list,
                inner,
                &n.title,
                &value.to_string(),
                &caption,
                color,
                muted,
            );
        }
        Display::Progress => {
            let (_, done, tracked) = tally(rows);
            let total = if tracked > 0 { tracked } else { rows.len() };
            let done = if tracked > 0 { done } else { 0 };
            let bar_h = 6.0;
            let label = r.top + 4.0;
            figure(
                list,
                Rect::new(
                    inner.left,
                    label,
                    inner.right,
                    (r.bottom - bar_h - 12.0).max(label + 40.0),
                ),
                &n.title,
                &format!("{done}/{total}"),
                mochi_i18n::text("app.desktop.widget.done"),
                color,
                muted,
            );
            let track = Rect::new(
                inner.left,
                r.bottom - bar_h - 10.0,
                inner.right,
                r.bottom - 10.0,
            );
            list.rounded_rect(track, bar_h / 2.0, theme::mix(color, p.surface, 0.1));
            if total > 0 && done > 0 {
                let w = (track.width() * done as f32 / total as f32).max(bar_h);
                list.rounded_rect(
                    Rect::new(track.left, track.top, track.left + w, track.bottom),
                    bar_h / 2.0,
                    p.accent,
                );
            }
        }
        Display::Spotlight => {
            list.text(
                Rect::new(inner.left, r.top + 2.0, inner.right, r.top + HEADER),
                text::ellipsize(&n.title, TextStyle::Caption, inner.width()),
                TextStyle::Caption,
                muted,
            );
            match rows.first() {
                Some(row) => {
                    let size = (n.font_size as f32 * 1.3).min(r.height() * 0.32);
                    let title_h = size * 1.35;
                    super::painting::scaled(
                        list,
                        Rect::new(
                            inner.left,
                            r.top + HEADER,
                            inner.right,
                            r.top + HEADER + title_h,
                        ),
                        &row.title,
                        size,
                        color,
                        Align::Leading,
                    );
                    if !row.detail.is_empty() {
                        list.text(
                            Rect::new(
                                inner.left,
                                r.top + HEADER + title_h,
                                inner.right,
                                r.top + HEADER + title_h + 20.0,
                            ),
                            text::ellipsize(&row.detail, TextStyle::Caption, inner.width()),
                            TextStyle::Caption,
                            muted,
                        );
                    }
                    if rows.len() > 1 {
                        list.text_aligned(
                            Rect::new(inner.left, r.bottom - 22.0, inner.right, r.bottom - 2.0),
                            mochi_i18n::message(
                                "app.desktop.widget.more",
                                &[("count", (rows.len() - 1).to_string())],
                            ),
                            TextStyle::Caption,
                            muted,
                            Align::Trailing,
                        );
                    }
                }
                None => list.text_aligned(
                    Rect::new(inner.left, r.top + HEADER, inner.right, r.bottom),
                    mochi_i18n::text("app.desktop.widget.empty"),
                    TextStyle::Caption,
                    muted,
                    Align::Leading,
                ),
            }
        }
    }
}

/// 条目文字颜色：组件指定了文字颜色时统一用它，否则保留条目自己的样式颜色。
fn row_color(row: u32, inherited: u32, n: &Node) -> u32 {
    if n.foreground.is_some() {
        inherited
    } else {
        row
    }
}

/// 标题 + 大数字 + 说明：数字按卡片空间放大，但不超过高度的一半。
fn figure(
    list: &mut DrawList,
    r: Rect,
    title: &str,
    value: &str,
    caption: &str,
    color: u32,
    muted: u32,
) {
    list.text(
        Rect::new(r.left, r.top + 2.0, r.right, r.top + HEADER),
        text::ellipsize(title, TextStyle::Caption, r.width()),
        TextStyle::Caption,
        muted,
    );
    let size = ((r.height() - HEADER - 20.0) * 0.8).clamp(18.0, 72.0);
    let value_h = size * 1.2;
    let top = r.top + HEADER;
    super::painting::scaled(
        list,
        Rect::new(r.left, top, r.right, top + value_h),
        value,
        size,
        color,
        Align::Leading,
    );
    let scale = size / 16.0;
    let value_w = (text::measure(value, TextStyle::Body16) * scale).min(r.width());
    let caption_left = r.left + value_w + 8.0;
    if caption_left + 24.0 < r.right {
        list.text(
            Rect::new(
                caption_left,
                top + value_h - 26.0,
                r.right,
                top + value_h - 4.0,
            ),
            text::ellipsize(caption, TextStyle::Caption, r.right - caption_left),
            TextStyle::Caption,
            muted,
        );
    }
}

/// 设计工作台里的所见即所得预览：用三条示例条目按真实样式绘制组件。
pub fn paint_preview(list: &mut DrawList, n: &Node, r: Rect, foreground: u32, p: &theme::Palette) {
    let rows: Vec<Row> = (1..=3)
        .map(|i| Row {
            id: i.to_string(),
            title: mochi_i18n::message(
                "app.desktop.widget.sample_title",
                &[("index", i.to_string())],
            ),
            detail: mochi_i18n::text("app.desktop.widget.sample_detail").into(),
            checked: Some(i == 3),
            meta: Default::default(),
        })
        .collect();
    let mut palette = *p;
    palette.foreground = foreground;
    paint(
        list,
        n,
        r,
        Some(&rows),
        0,
        &palette,
        &View::default(),
        None,
        n.foreground.unwrap_or(foreground),
    );
}
