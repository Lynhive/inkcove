//! 文档起始模板支持按场景或格式筛选，也可分别复制。
use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    surfaces::{self, ButtonTone},
    text,
    theme::{self, Palette},
    workspace_ui,
};
use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::templates::Template;

fn page_title_height() -> f32 {
    TextStyle::Display.line_height().max(36.0)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    #[default]
    All,
    Mochi,
    Markdown,
    Text,
}
impl Format {
    const ALL: [Self; 4] = [Self::All, Self::Mochi, Self::Markdown, Self::Text];
    fn label(self) -> &'static str {
        match self {
            Self::All => mochi_i18n::text("surfaces.templates.all_formats"),
            Self::Mochi => mochi_i18n::text("surfaces.templates.mochi"),
            Self::Markdown => "Markdown",
            Self::Text => mochi_i18n::text("surfaces.templates.plain_text"),
        }
    }
    fn matches(self, template: &Template) -> bool {
        match self {
            Self::All => true,
            Self::Mochi => template.path.extension().is_some_and(|ext| ext == "mc"),
            Self::Text => template.path.extension().is_some_and(|ext| ext == "txt"),
            Self::Markdown => template.path.extension().is_some_and(|ext| ext == "md"),
        }
    }
}

#[derive(Default)]
pub struct State {
    pub items: Vec<Template>,
    pub groups: Vec<String>,
    pub selected_group: String,
    pub format: Format,
    pub error: String,
    pub scroll: f32,
    pub hover: Option<Hit>,
}
impl State {
    fn filtered(&self) -> impl Iterator<Item = (usize, &Template)> {
        self.items.iter().enumerate().filter(|(_, item)| {
            (self.selected_group.is_empty() || item.group == self.selected_group)
                && self.format.matches(item)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    New,
    NewGroup,
    AllGroups,
    Group(usize),
    Format(Format),
    Template(usize),
    Use(usize),
    Delete(usize),
    Blank,
}
#[derive(Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub list: Rect,
    pub max_scroll: f32,
    pub content: Rect,
    pub rows_top: f32,
    pub visible_count: usize,
}
impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(h, Hit::New | Hit::NewGroup | Hit::Blank) || self.list.contains(x, y))
            })
            .map(|(_, h)| *h)
    }
}

fn chip(out: &mut Layout, x: &mut f32, y: &mut f32, label: &str, hit: Hit) {
    let width = (text::measure(label, TextStyle::Label) + 28.0)
        .max(72.0)
        .min(out.content.width());
    if *x > out.content.left && *x + width > out.content.right {
        *x = out.content.left;
        *y += 40.0;
    }
    out.entries
        .push((Rect::from_size(*x, *y, width, 32.0), hit));
    *x += width + 8.0;
}

pub fn layout(state: &State, area: Rect) -> Layout {
    let c = workspace_ui::column(area, 1120.0);
    let title_extra = page_title_height() - 36.0;
    let mut out = Layout {
        content: c,
        ..Default::default()
    };
    out.entries.push((area, Hit::Blank));
    out.entries.push((
        Rect::from_size(c.left, c.top + 78.0 + title_extra, 120.0, 36.0),
        Hit::New,
    ));
    out.entries.push((
        Rect::from_size(c.left + 132.0, c.top + 78.0 + title_extra, 112.0, 36.0),
        Hit::NewGroup,
    ));
    out.list = Rect::new(
        c.left,
        c.top + 134.0 + title_extra,
        c.right,
        c.bottom - if state.error.is_empty() { 0.0 } else { 36.0 },
    );
    let mut x = c.left;
    let mut y = out.list.top;
    chip(
        &mut out,
        &mut x,
        &mut y,
        mochi_i18n::text("surfaces.templates.all_groups"),
        Hit::AllGroups,
    );
    for (i, group) in state.groups.iter().enumerate() {
        chip(
            &mut out,
            &mut x,
            &mut y,
            &mochi_core::templates::group_label(group),
            Hit::Group(i),
        );
    }
    x = c.left;
    y += 44.0;
    for format in Format::ALL {
        chip(
            &mut out,
            &mut x,
            &mut y,
            format.label(),
            Hit::Format(format),
        );
    }
    y += 56.0;
    out.rows_top = y;
    const GAP: f32 = 14.0;
    const HEIGHT: f32 = 232.0;
    let columns = if c.width() >= 900.0 {
        3
    } else if c.width() >= 570.0 {
        2
    } else {
        1
    };
    let width = (c.width() - GAP * (columns - 1) as f32) / columns as f32;
    for (offset, (i, _)) in state.filtered().enumerate() {
        let r = Rect::from_size(
            c.left + (offset % columns) as f32 * (width + GAP),
            y + (offset / columns) as f32 * (HEIGHT + GAP),
            width,
            HEIGHT,
        );
        out.entries.push((r, Hit::Template(i)));
        out.entries.push((
            Rect::from_size(r.left + 16.0, r.bottom - 48.0, 100.0, 32.0),
            Hit::Use(i),
        ));
        out.entries.push((
            Rect::from_size(r.right - 44.0, r.bottom - 48.0, 28.0, 32.0),
            Hit::Delete(i),
        ));
        out.visible_count += 1;
    }
    let rows = out.visible_count.div_ceil(columns);
    let height = if rows == 0 {
        150.0
    } else {
        rows as f32 * (HEIGHT + GAP) - GAP
    };
    out.max_scroll = ScrollState::new(y + height, out.list.bottom).max_offset();
    let scroll = ScrollState::from_max(out.max_scroll).clamp(state.scroll);
    out.rows_top -= scroll;
    for (r, hit) in &mut out.entries {
        if !matches!(hit, Hit::New | Hit::NewGroup | Hit::Blank) {
            r.top -= scroll;
            r.bottom -= scroll;
        }
    }
    out
}

fn paint_segmented_tracks(list: &mut DrawList, rects: &[Rect], clip: Rect, p: &Palette) {
    let mut row: Option<Rect> = None;
    for &r in rects {
        if let Some(cur) = row {
            if (r.top - cur.top).abs() < 2.0 {
                row = Some(Rect::new(
                    cur.left.min(r.left),
                    cur.top.min(r.top),
                    cur.right.max(r.right),
                    cur.bottom.max(r.bottom),
                ));
                continue;
            }
            let trk = Rect::new(
                cur.left - 2.0,
                cur.top - 2.0,
                cur.right + 2.0,
                cur.bottom + 2.0,
            );
            if trk.bottom >= clip.top && trk.top <= clip.bottom {
                surfaces::segmented_track(list, trk, p);
            }
        }
        row = Some(r);
    }
    if let Some(cur) = row {
        let trk = Rect::new(
            cur.left - 2.0,
            cur.top - 2.0,
            cur.right + 2.0,
            cur.bottom + 2.0,
        );
        if trk.bottom >= clip.top && trk.top <= clip.bottom {
            surfaces::segmented_track(list, trk, p);
        }
    }
}

pub fn paint(list: &mut DrawList, area: Rect, state: &State, lay: &Layout, p: &Palette) {
    list.push_clip(area);
    list.rect(area, p.area_main_default);
    let p = &surfaces::material_palette(p);
    let c = lay.content;
    let title_height = page_title_height();
    list.text(
        Rect::new(c.left, c.top, c.right, c.top + title_height),
        mochi_i18n::text("surfaces.templates.title"),
        TextStyle::Display,
        p.foreground,
    );
    list.text(
        Rect::new(
            c.left,
            c.top + title_height + 8.0,
            c.right,
            c.top + title_height + 28.0,
        ),
        text::ellipsize(
            &mochi_i18n::message(
                "surfaces.templates.count",
                &[("count", state.items.len().to_string())],
            ),
            TextStyle::Caption,
            c.width(),
        ),
        TextStyle::Caption,
        p.muted,
    );
    for (r, h) in &lay.entries {
        match h {
            Hit::New => surfaces::page_button(
                list,
                *r,
                Some(Icon::PLUS),
                mochi_i18n::text("surfaces.templates.new"),
                ButtonTone::SolidAccent,
                state.hover == Some(*h),
                false,
                p,
            ),
            Hit::NewGroup => surfaces::page_button(
                list,
                *r,
                None,
                mochi_i18n::text("surfaces.templates.new_group"),
                ButtonTone::Secondary,
                state.hover == Some(*h),
                false,
                p,
            ),
            _ => {}
        }
    }
    let list_clip = Rect::new(
        (lay.list.left - 4.0).max(area.left),
        (lay.list.top - 3.0).max(area.top),
        (lay.list.right + 4.0).min(area.right),
        (lay.list.bottom + 2.0).min(area.bottom),
    );
    list.push_clip(list_clip);
    let group_rects: Vec<Rect> = lay
        .entries
        .iter()
        .filter_map(|(r, h)| matches!(h, Hit::AllGroups | Hit::Group(_)).then_some(*r))
        .collect();
    let format_rects: Vec<Rect> = lay
        .entries
        .iter()
        .filter_map(|(r, h)| matches!(h, Hit::Format(_)).then_some(*r))
        .collect();
    paint_segmented_tracks(list, &group_rects, lay.list, p);
    paint_segmented_tracks(list, &format_rects, lay.list, p);
    for (r, h) in &lay.entries {
        if r.bottom < lay.list.top || r.top > lay.list.bottom {
            continue;
        }
        match *h {
            Hit::AllGroups => surfaces::segmented_tab(
                list,
                *r,
                mochi_i18n::text("surfaces.templates.all_groups"),
                state.selected_group.is_empty(),
                state.hover == Some(*h),
                p,
            ),
            Hit::Group(i) => surfaces::segmented_tab(
                list,
                *r,
                &mochi_core::templates::group_label(&state.groups[i]),
                state.groups[i] == state.selected_group,
                state.hover == Some(*h),
                p,
            ),
            Hit::Format(format) => surfaces::segmented_tab(
                list,
                *r,
                format.label(),
                state.format == format,
                state.hover == Some(*h),
                p,
            ),
            Hit::Template(i) => paint_card(
                list,
                *r,
                &state.items[i],
                matches!(state.hover, Some(Hit::Template(j) | Hit::Use(j) | Hit::Delete(j)) if i == j),
                p,
            ),
            Hit::Use(_) => surfaces::page_button(
                list,
                *r,
                None,
                mochi_i18n::text("surfaces.templates.use"),
                ButtonTone::AccentSoft,
                state.hover == Some(*h),
                false,
                p,
            ),
            Hit::Delete(_) => surfaces::button(
                list,
                *r,
                Some(Icon::TRASH2),
                "",
                ButtonTone::DangerSoft,
                state.hover == Some(*h),
                false,
                p,
            ),
            _ => {}
        }
    }
    if lay.visible_count == 0 {
        let empty_card = Rect::from_size(c.left, lay.rows_top, c.width(), 116.0);
        surfaces::card_box(list, empty_card, 9.0, false, false, p);
        list.text(
            Rect::new(
                c.left + 18.0,
                lay.rows_top + 24.0,
                c.right - 18.0,
                lay.rows_top + 52.0,
            ),
            if state.items.is_empty() {
                mochi_i18n::text("surfaces.templates.empty")
            } else {
                mochi_i18n::text("surfaces.templates.filtered_empty")
            },
            TextStyle::Large,
            p.foreground,
        );
        list.text(
            Rect::new(
                c.left + 18.0,
                lay.rows_top + 62.0,
                c.right - 18.0,
                lay.rows_top + 90.0,
            ),
            text::ellipsize(
                if state.items.is_empty() {
                    mochi_i18n::text("surfaces.templates.empty_hint")
                } else {
                    mochi_i18n::text("surfaces.templates.filter_hint")
                },
                TextStyle::Caption,
                (c.width() - 36.0).max(1.0),
            ),
            TextStyle::Caption,
            p.muted,
        );
    }
    list.pop_clip();
    if lay.max_scroll > 0.0 && lay.list.height() > 0.0 {
        let track = lay.list.height();
        let height = (track * track / (track + lay.max_scroll))
            .max(28.0)
            .min(track);
        let top = lay.list.top
            + (track - height) * ScrollState::from_max(lay.max_scroll).clamp(state.scroll)
                / lay.max_scroll;
        list.rounded_rect(
            Rect::from_size(lay.list.right + 10.0, top, 3.0, height),
            1.5,
            p.muted,
        );
    }
    if !state.error.is_empty() {
        list.text(
            Rect::new(c.left, c.bottom - 28.0, c.right, c.bottom),
            text::ellipsize(&state.error, TextStyle::Label, c.width()),
            TextStyle::Label,
            p.danger,
        );
    }
    list.pop_clip();
}

fn paint_card(list: &mut DrawList, r: Rect, template: &Template, hovered: bool, p: &Palette) {
    surfaces::card_box(list, r, 9.0, hovered, false, p);
    let left = r.left + 16.0;
    let right = r.right - 16.0;
    let icon = match template.group.as_str() {
        "日常" => Icon::CALENDAR,
        "学习" | "研究" => Icon::BOOK_OPEN,
        "开发" => Icon::CODE2,
        "写作" => Icon::PEN_LINE,
        _ => Icon::FILE_TEXT,
    };
    list.icon_centered(
        Rect::from_size(left, r.top + 16.0, 24.0, 24.0),
        icon,
        18.0,
        p.muted,
    );
    list.text(
        Rect::new(left + 32.0, r.top + 16.0, right, r.top + 40.0),
        text::ellipsize(
            &format!("{} · {}", template.display_group(), template.format_label()),
            TextStyle::Caption,
            r.width() - 64.0,
        ),
        TextStyle::Caption,
        p.muted,
    );
    list.text(
        Rect::new(
            left,
            r.top + 48.0,
            right,
            r.top + 48.0 + TextStyle::Large.line_height().max(28.0),
        ),
        text::ellipsize(&template.display_name(), TextStyle::Large, right - left),
        TextStyle::Large,
        p.foreground,
    );
    let title_extra = (TextStyle::Large.line_height() - 28.0).max(0.0);
    for (i, line) in text::wrap_source(template.description(), TextStyle::Caption, right - left)
        .into_iter()
        .take(2)
        .enumerate()
    {
        let line: String = line.into_iter().map(|run| run.text).collect();
        list.text(
            Rect::from_size(
                left,
                r.top + 83.0 + title_extra + i as f32 * 21.0,
                right - left,
                21.0,
            ),
            line,
            TextStyle::Caption,
            p.muted,
        );
    }
    let is_builtin = template.builtin().is_some();
    let features = if is_builtin {
        template.localized_features()
    } else {
        mochi_i18n::text("surfaces.templates.custom").into()
    };
    let badge_text = text::ellipsize(&features, TextStyle::Small, (right - left - 16.0).max(1.0));
    let badge_w =
        (text::measure(&badge_text, TextStyle::Small) + 16.0).min((right - left).max(1.0));
    let badge_r = Rect::from_size(left, r.top + 136.0, badge_w, 22.0);
    list.rounded_rect_alpha(
        badge_r,
        5.0,
        if is_builtin { p.accent } else { p.foreground },
        if theme::is_dark(p) { 0.16 } else { 0.09 },
    );
    list.text_aligned(
        badge_r,
        badge_text,
        TextStyle::Small,
        if is_builtin { p.accent_text() } else { p.muted },
        Align::Center,
    );
    list.hline(left, right, r.bottom - 61.0, p.border);
    list.text(
        Rect::new(left + 112.0, r.bottom - 48.0, right - 36.0, r.bottom - 16.0),
        mochi_i18n::text("surfaces.templates.edit"),
        TextStyle::Caption,
        p.muted,
    );
}

#[cfg(test)]
mod tests;
