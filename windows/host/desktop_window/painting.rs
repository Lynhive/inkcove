//! 绘制桌面卡片窗口的导航列表和页面内容。
use super::{Hit, Spec, State, View};
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::{Edges, Rect},
    text, theme,
};
use chrono::{Datelike, NaiveDate};
use mochi_core::desktop_cards::{Module, GLASS_BACKGROUND};

fn row_height(spec: &Spec, detail: bool) -> f32 {
    spec.appearance.font_size as f32
        + 8.0
        + 2.0 * spec.appearance.row_padding as f32
        + if detail { 20.0 } else { 0.0 }
}
pub(super) fn navigation_extent(spec: &Spec, view: &View, a: Rect) -> f32 {
    if view.tabs.len() <= 1 && !spec.appearance.show_single_page_name {
        return 0.0;
    }
    let axis = if spec.appearance.tabs_left {
        a.width()
    } else {
        a.height()
    };
    if spec.appearance.tabs_ratio == 0 {
        if spec.appearance.tabs_left {
            104.0
        } else {
            46.0
        }
    } else {
        (axis * spec.appearance.tabs_ratio as f32 / 100.0).clamp(48.0, (axis - 100.0).max(48.0))
    }
}
pub(super) fn content_rect(spec: &Spec, view: &View, a: Rect) -> Rect {
    let extent = navigation_extent(spec, view, a);
    let left = if spec.appearance.tabs_left && extent > 0.0 {
        extent + 8.0
    } else {
        16.0
    };
    let top = if !spec.appearance.tabs_left && extent > 0.0 {
        extent + 8.0
    } else {
        36.0
    };
    Rect::new(a.left + left, a.top + top, a.right - 16.0, a.bottom - 16.0)
}
pub(super) fn scroll_body(spec: &Spec, view: &View, a: Rect) -> Rect {
    let mut body = content_rect(spec, view, a);
    if view.module == Some(Module::Schedule) && view.presentation.schedule_view == 1 {
        body.top += 66.0;
    }
    if view.module == Some(Module::Folder) {
        body.top += 32.0;
    }
    if super::utility_views::has_search_bar(spec, view) {
        body.top += super::utility_views::SEARCH_BAR_OFFSET;
        if !view.subtitle.trim().is_empty() {
            body.top += super::utility_views::SEARCH_SUBTITLE_OFFSET;
        }
    }
    if super::utility_views::has_quick_note_bar(spec, view) {
        body.top += super::utility_views::QUICK_NOTE_BAR_OFFSET;
    }
    if super::utility_views::has_schedule_add_bar(spec, view) {
        body.bottom = (body.bottom - super::utility_views::SCHEDULE_ADD_BAR_OFFSET).max(body.top);
    }
    body
}
#[derive(Clone)]
struct Entry {
    rect: Rect,
    row: usize,
    grid: bool,
}
struct Content {
    entries: Vec<Entry>,
    headings: Vec<(Rect, String)>,
    cells: Vec<(Rect, String, usize)>,
    height: f32,
}
fn visible_rows(spec: &Spec, view: &View) -> Vec<usize> {
    let hide_capture_row = super::utility_views::has_quick_note_bar(spec, view);
    view.rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            if hide_capture_row
                && matches!(
                    row.id.as_str(),
                    "capture" | "quick-note:capture" | "inbox:capture"
                )
            {
                return false;
            }
            !view.collapsed.iter().any(|path| {
                row.meta.path != *path && row.meta.path.starts_with(&format!("{path}/"))
            })
        })
        .map(|(i, _)| i)
        .collect()
}
fn month(view: &View) -> NaiveDate {
    let today = chrono::Local::now().date_naive();
    let months = today.year() * 12 + today.month0() as i32 + view.month_offset;
    NaiveDate::from_ymd_opt(months.div_euclid(12), months.rem_euclid(12) as u32 + 1, 1)
        .unwrap_or(today)
}
fn content(spec: &Spec, view: &View, body: Rect) -> Content {
    let mut c = Content {
        entries: vec![],
        headings: vec![],
        cells: vec![],
        height: 0.0,
    };
    let p = &view.presentation;
    let indices = visible_rows(spec, view);
    if view.module == Some(Module::Schedule) && p.schedule_view == 1 {
        let first = month(view);
        let start = first - chrono::Duration::days(first.weekday().num_days_from_monday() as i64);
        let mut y = 0.0;
        for week in 0..6 {
            let dates: Vec<_> = (0..7)
                .map(|day| start + chrono::Duration::days((week * 7 + day) as i64))
                .collect();
            if week > 3 && dates[0].month() != first.month() {
                break;
            }
            let days: Vec<Vec<usize>> = dates
                .iter()
                .map(|date| {
                    indices
                        .iter()
                        .copied()
                        .filter(|i| view.rows[*i].meta.date == date.to_string())
                        .collect()
                })
                .collect();
            let line = spec.appearance.font_size as f32 + 8.0;
            let max = days.iter().map(Vec::len).max().unwrap_or(0);
            let height = if p.calendar_expanded {
                32.0 + line * max.max(1) as f32
            } else {
                32.0 + line * 2.0 + 22.0
            };
            for day in 0..7 {
                let rect = Rect::from_size(
                    body.left + day as f32 * body.width() / 7.0,
                    body.top + y,
                    body.width() / 7.0,
                    height,
                );
                let shown = if p.calendar_expanded {
                    days[day].len()
                } else {
                    days[day].len().min(2)
                };
                c.cells.push((
                    rect,
                    dates[day].format("%d").to_string(),
                    days[day].len() - shown,
                ));
                for (n, &row) in days[day].iter().take(shown).enumerate() {
                    c.entries.push(Entry {
                        rect: Rect::new(
                            rect.left + 3.0,
                            rect.top + 28.0 + n as f32 * line,
                            rect.right - 3.0,
                            rect.top + 28.0 + (n + 1) as f32 * line,
                        ),
                        row,
                        grid: true,
                    });
                }
            }
            y += height;
        }
        c.height = y;
        return c;
    }
    if view.module == Some(Module::Folder) && view.rows.iter().any(|r| !r.meta.group.is_empty()) {
        let cols = if p.grid { p.columns.max(1) as usize } else { 1 };
        let height = if p.grid {
            p.grid_height.max(64) as f32
        } else {
            row_height(spec, spec.appearance.show_details || p.show_modified)
        };
        let mut at = 0;
        let mut y = body.top;
        while at < indices.len() {
            let group = &view.rows[indices[at]].meta.group;
            let end = (at + 1..indices.len())
                .find(|i| view.rows[indices[*i]].meta.group != *group)
                .unwrap_or(indices.len());
            if !group.is_empty() {
                c.headings.push((
                    Rect::from_size(body.left, y, body.width(), 30.0),
                    group.clone(),
                ));
                y += 30.0;
            }
            if group.is_empty() || !view.collapsed.contains(&format!("folder-group:{group}")) {
                for (i, row) in indices[at..end].iter().enumerate() {
                    c.entries.push(Entry {
                        rect: Rect::from_size(
                            body.left + (i % cols) as f32 * body.width() / cols as f32,
                            y + (i / cols) as f32 * height,
                            body.width() / cols as f32,
                            height,
                        ),
                        row: *row,
                        grid: p.grid,
                    });
                }
                y += (end - at).div_ceil(cols) as f32 * height;
            }
            at = end;
        }
        c.height = y - body.top;
        return c;
    }
    if p.grid {
        let cols = p.columns.max(1) as usize;
        let height = (if p.grid_height == 0 {
            body.height() / p.rows.max(1) as f32
        } else {
            p.grid_height as f32
        })
        .max(row_height(spec, false) + if p.show_icons { 26.0 } else { 0.0 });
        for (i, &row) in indices.iter().enumerate() {
            c.entries.push(Entry {
                rect: Rect::from_size(
                    body.left + (i % cols) as f32 * body.width() / cols as f32,
                    body.top + (i / cols) as f32 * height,
                    body.width() / cols as f32,
                    height,
                ),
                row,
                grid: true,
            });
        }
        c.height = indices.len().div_ceil(cols) as f32 * height;
        return c;
    }
    let mut group = String::new();
    let mut y = body.top;
    for row in indices {
        let item = &view.rows[row];
        if p.show_groups && !item.meta.group.is_empty() && group != item.meta.group {
            group = item.meta.group.clone();
            let height = p.heading_size as f32 + 18.0;
            c.headings.push((
                Rect::from_size(body.left, y, body.width(), height),
                group.clone(),
            ));
            y += height;
        }
        let details =
            (spec.appearance.show_details || item.meta.always_detail) && !item.detail.is_empty();
        let height = row_height(spec, details);
        c.entries.push(Entry {
            rect: Rect::from_size(body.left, y, body.width(), height),
            row,
            grid: false,
        });
        y += height;
    }
    c.height = y - body.top;
    c
}
fn shifted(r: Rect, offset: usize) -> Rect {
    Rect::new(
        r.left,
        r.top - offset as f32,
        r.right,
        r.bottom - offset as f32,
    )
}
pub(super) fn scroll_max(spec: &Spec, view: &View, a: Rect) -> usize {
    if super::tree::enabled(view) {
        return super::tree::scroll_max(spec, view, a);
    }
    if super::shortcuts::enabled(view) {
        return super::shortcuts::scroll_max(spec, view, a);
    }
    if super::widgets::has_chat(view) {
        return super::widgets::chat_max(spec, view, a);
    }
    if super::widgets::is_studio(view) {
        return super::widgets::studio_max(spec, view, a);
    }
    if view.module == Some(Module::Pomodoro) {
        return 0;
    }
    let body = scroll_body(spec, view, a);
    (content(spec, view, body).height - body.height())
        .ceil()
        .max(0.0) as usize
}
pub(super) fn drag_header_bottom(spec: &Spec, view: &View, a: Rect) -> f32 {
    let extent = navigation_extent(spec, view, a);
    if !spec.appearance.tabs_left && extent > 0.0 {
        extent.min(46.0)
    } else {
        34.0
    }
}
fn chrome(spec: &Spec, view: &View, a: Rect, reveal_chrome: bool) -> Vec<(Rect, Hit)> {
    // 嵌在主窗口侧栏时没有置顶、锁定、管理和收成胶囊的概念。
    let mut hits = vec![];
    if !spec.embedded {
        hits.push((
            Rect::from_size(a.right - 30.0, a.top + 6.0, 24.0, 24.0),
            Hit::Pin,
        ));
        if reveal_chrome {
            hits.push((
                Rect::from_size(a.right - 56.0, a.top + 6.0, 24.0, 24.0),
                Hit::Lock,
            ));
        }
        hits.push((
            Rect::from_size(a.right - 82.0, a.top + 6.0, 24.0, 24.0),
            Hit::Capsule,
        ));
        if reveal_chrome {
            hits.push((
                Rect::from_size(a.right - 108.0, a.top + 6.0, 24.0, 24.0),
                Hit::Manage,
            ));
        }
    }
    if spec.appearance.capsule {
        return hits;
    }
    hits.extend(super::navigation::controls(spec, view, a));
    if view.module == Some(Module::Folder) {
        let b = content_rect(spec, view, a);
        for (i, command) in [
            super::folder::Command::Up,
            super::folder::Command::Root,
            super::folder::Command::Refresh,
        ]
        .into_iter()
        .enumerate()
        {
            hits.push((
                Rect::from_size(b.right - 90.0 + i as f32 * 30.0, b.top, 28.0, 28.0),
                Hit::FolderCommand(command),
            ));
        }
    }
    if view.module == Some(Module::Schedule) && view.presentation.schedule_view == 1 {
        let b = content_rect(spec, view, a);
        hits.push((
            Rect::from_size(b.right - 62.0, b.top, 28.0, 28.0),
            Hit::Month(-1),
        ));
        hits.push((
            Rect::from_size(b.right - 30.0, b.top, 28.0, 28.0),
            Hit::Month(1),
        ));
    }
    hits
}
pub(super) fn controls_with_chrome(
    spec: &Spec,
    view: &View,
    a: Rect,
    offset: usize,
    reveal_chrome: bool,
) -> Vec<(Rect, Hit)> {
    let mut hits = chrome(spec, view, a, reveal_chrome);
    if spec.appearance.capsule {
        hits.extend(super::capsule::controls(spec, view, a, reveal_chrome));
        return hits;
    }
    if super::tree::enabled(view) {
        hits.extend(super::tree::controls(spec, view, a, offset));
        return hits;
    }
    if super::shortcuts::enabled(view) {
        hits.extend(super::shortcuts::controls(spec, view, a, offset));
        return hits;
    }
    if let Some(extra) = super::widgets::controls(spec, view, a, offset) {
        hits.extend(extra);
        return hits;
    }
    hits.extend(super::utility_views::inline_controls(spec, view, a));
    let body = scroll_body(spec, view, a);
    let offset = offset.min(scroll_max(spec, view, a));
    let layout = content(spec, view, body);
    if view.module == Some(Module::Folder) {
        for (rect, name) in &layout.headings {
            let rect = shifted(*rect, offset).intersect(&body);
            if !rect.is_empty() {
                hits.push((rect, Hit::FolderGroup(format!("folder-group:{name}"))));
            }
        }
    }
    for entry in layout.entries {
        let row = &view.rows[entry.row];
        let rect = shifted(entry.rect, offset).intersect(&body);
        if rect.is_empty() {
            continue;
        }
        if row.meta.directory
            && view.presentation.expand_libraries
            && view.module != Some(Module::Folder)
        {
            hits.push((rect, Hit::Folder(row.meta.path.clone())));
            continue;
        }
        if row.checked.is_some() && view.presentation.show_checks && !view.pending {
            let check = Rect::new(
                (rect.right - 30.0).max(rect.left),
                rect.top,
                rect.right,
                rect.bottom,
            );
            hits.push((check, Hit::Row(row.id.clone(), true)));
            hits.push((
                Rect::new(rect.left, rect.top, check.left, rect.bottom),
                Hit::Row(row.id.clone(), false),
            ));
        } else {
            hits.push((rect, Hit::Row(row.id.clone(), false)));
        }
    }
    hits
}
pub(super) fn controls(spec: &Spec, view: &View, a: Rect, offset: usize) -> Vec<(Rect, Hit)> {
    controls_with_chrome(spec, view, a, offset, false)
}
pub(super) fn hit(s: &State, a: Rect, x: f32, y: f32) -> Option<Hit> {
    let reveal = s.window_hover || y <= 34.0;
    if s.spec.appearance.capsule {
        return controls_with_chrome(&s.spec, &s.view, a, s.offset, reveal)
            .into_iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| h);
    }
    if super::widgets::has_chat(&s.view) {
        if let Some(h) = super::chat::hit(&s.spec, &s.view, a, s.offset, x, y) {
            return Some(h);
        }
    }
    controls_with_chrome(&s.spec, &s.view, a, s.offset, reveal)
        .into_iter()
        .find(|(r, _)| r.contains(x, y))
        .map(|(_, h)| h)
}
/// 玻璃模式下，模糊后的壁纸上覆盖着一层浅霜。
const GLASS_TINT: u32 = 0xf4f6f8;
/// 深色主题的玻璃：同一层模糊壁纸上压一层石墨色，文字换成浅色。
const DARK_GLASS_TINT: u32 = 0x16191b;
/// 深色玻璃用于推算文字与分隔线颜色的等效底色。
const DARK_GLASS_SURFACE: u32 = 0x1f2326;

/// 玻璃卡片通过半透明磨砂层对其背后的壁纸做模糊处理，保持窗口整体不透明。
pub(super) fn is_glass(spec: &Spec) -> bool {
    spec.appearance.background_color == Some(GLASS_BACKGROUND)
}

/// 全量程连续调节清透到乳白的磨砂效果；保留默认 85% 的柔和浅霜。
pub(super) fn glass_tint_alpha(spec: &Spec) -> f32 {
    let t = spec.appearance.opacity.min(100) as f32 / 100.0;
    if spec.dark {
        // 深色字要压住明亮的壁纸，石墨层需要更厚。
        0.30 + 0.45 * t.powf(1.6)
    } else {
        0.45 * t.powf(3.2)
    }
}

fn glass_tint(spec: &Spec) -> u32 {
    if spec.dark {
        DARK_GLASS_TINT
    } else {
        GLASS_TINT
    }
}

pub(super) fn palette(spec: &Spec) -> theme::Palette {
    let mut p = theme::configured_palette(spec.dark);
    // 加上一点前景色，避免默认卡片在壁纸上看起来像一张空白应用页面。
    p.surface = theme::mix(p.foreground, p.surface, 0.03);
    if let Some(bg) = spec.appearance.background_color {
        // 玻璃底色跟随主题：深色主题下按石墨玻璃推算文字颜色。
        let bg = if bg == GLASS_BACKGROUND && spec.dark {
            DARK_GLASS_SURFACE
        } else {
            bg
        };
        p.surface = bg;
        let dark = ((bg >> 16) & 255) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114 < 145000;
        p.foreground = if dark { 0xf0f2f4 } else { 0x252b32 };
        p.muted = theme::mix(p.foreground, bg, 0.58);
        p.border = theme::mix(p.foreground, bg, 0.10);
        p.surface_muted = theme::mix(p.foreground, bg, 0.05);
    }
    if let Some(fg) = spec.appearance.font_color {
        p.foreground = fg;
        p.muted = theme::mix(fg, p.surface, 0.6);
    }
    p.surface_muted = theme::mix(p.foreground, p.surface, 0.06);
    p.border = theme::mix(p.foreground, p.surface, 0.12);
    p
}
fn icon(name: &str) -> Icon {
    match name {
        "home" => Icon::HOME,
        "schedule" => Icon::CALENDAR,
        "inbox" => Icon::INBOX,
        "favorites" => Icon::STAR,
        "ai" => Icon::BOT,
        "settings" => Icon::SETTINGS,
        "notifications" => Icon::BELL,
        "recent" => Icon::CLOCK,
        "folder" => Icon::FOLDER_OPEN,
        "library" | "knowledge" => Icon::BOOK_OPEN,
        "file" => Icon::FILE_TEXT,
        "quickNote" => Icon::PENCIL_LINE,
        "templates" => Icon::FILE_PLUS,
        "automations" => Icon::GIT_BRANCH,
        "desktopCards" => Icon::LAYOUT_GRID,
        "marketplace" => Icon::BLOCKS,
        _ => Icon::BOOK_OPEN,
    }
}
fn paint_icon(list: &mut DrawList, r: Rect, name: &str, size: f32, color: u32) {
    if let Some(named) = crate::ui::icons::named(name) {
        list.icon_centered(r, named, size, color);
    } else if !name.is_ascii() {
        list.text_aligned(r, name, TextStyle::Body16, color, Align::Center);
    } else {
        list.icon_centered(r, icon(name), size, color);
    }
}
fn paint_row_icon(
    list: &mut DrawList,
    view: &View,
    row: &super::Row,
    rect: Rect,
    size: f32,
    color: u32,
) {
    if view.module == Some(Module::Folder) {
        if let Some(path) = super::shortcut_icon::path(&view.workspace, &row.meta.path) {
            list.image(
                Rect::from_size(
                    rect.left + (rect.width() - size) / 2.0,
                    rect.top + (rect.height() - size) / 2.0,
                    size,
                    size,
                ),
                path,
                &row.title,
            );
            return;
        }
    }
    paint_icon(list, rect, &row.meta.icon, size, color);
}
pub(super) fn scaled(
    list: &mut DrawList,
    r: Rect,
    value: &str,
    size: f32,
    color: u32,
    align: Align,
) {
    let scale = size / 16.0;
    let start = list.cmds().len();
    list.text_aligned(
        r,
        text::ellipsize(value, TextStyle::Body16, r.width() / scale),
        TextStyle::Body16,
        color,
        align,
    );
    list.scale_text_since(start, scale);
}
pub(super) fn paint(
    list: &mut DrawList,
    spec: &Spec,
    view: &View,
    a: Rect,
    offset: usize,
    hover: Option<&Hit>,
    focused: Option<&Hit>,
) {
    paint_window(list, spec, view, a, offset, hover, focused, false);
}

pub(super) fn paint_window(
    list: &mut DrawList,
    spec: &Spec,
    view: &View,
    a: Rect,
    offset: usize,
    hover: Option<&Hit>,
    focused: Option<&Hit>,
    window_hover: bool,
) {
    let p = palette(spec);
    paint_window_inner(
        list,
        spec,
        view,
        a,
        offset,
        hover,
        focused,
        window_hover,
        true,
        &p,
    );
    if window_hover && !spec.embedded && !spec.locked && !spec.appearance.capsule {
        let grip = theme::mix(p.muted, p.surface, 0.45);
        list.hline(a.right - 11.0, a.right - 4.0, a.bottom - 4.0, grip);
        list.vline(a.right - 4.0, a.bottom - 11.0, a.bottom - 4.0, grip);
        list.hline(a.right - 8.0, a.right - 6.0, a.bottom - 7.0, grip);
    }
}

/// 贴边抽屉收起时，在朝向屏幕内部的 8 DIP 边缘绘制醒目唤醒条，避免找不到抽屉位置。
pub(super) fn paint_dock_indicator(
    list: &mut DrawList,
    a: Rect,
    edge: super::dock::Edge,
    p: &theme::Palette,
) {
    if a.is_empty() {
        return;
    }
    match edge {
        super::dock::Edge::Left => {
            let strip = Rect::new((a.right - 8.0).max(a.left), a.top, a.right, a.bottom);
            list.rect_alpha(strip, p.accent, 0.16);
            let pill_h = (a.height() * 0.36).clamp(28.0_f32.min(a.height()), 76.0);
            let pill = Rect::from_size(
                (a.right - 5.5).max(a.left),
                a.top + (a.height() - pill_h) * 0.5,
                3.5,
                pill_h,
            );
            list.rounded_rect(pill, 1.75, p.accent);
        }
        super::dock::Edge::Right => {
            let strip = Rect::new(a.left, a.top, (a.left + 8.0).min(a.right), a.bottom);
            list.rect_alpha(strip, p.accent, 0.16);
            let pill_h = (a.height() * 0.36).clamp(28.0_f32.min(a.height()), 76.0);
            let pill = Rect::from_size(
                (a.left + 2.0).min(a.right),
                a.top + (a.height() - pill_h) * 0.5,
                3.5,
                pill_h,
            );
            list.rounded_rect(pill, 1.75, p.accent);
        }
        super::dock::Edge::Top => {
            let strip = Rect::new(a.left, (a.bottom - 8.0).max(a.top), a.right, a.bottom);
            list.rect_alpha(strip, p.accent, 0.16);
            let pill_w = (a.width() * 0.36).clamp(28.0_f32.min(a.width()), 76.0);
            let pill = Rect::from_size(
                a.left + (a.width() - pill_w) * 0.5,
                (a.bottom - 5.5).max(a.top),
                pill_w,
                3.5,
            );
            list.rounded_rect(pill, 1.75, p.accent);
        }
        super::dock::Edge::Bottom => {
            let strip = Rect::new(a.left, a.top, a.right, (a.top + 8.0).min(a.bottom));
            list.rect_alpha(strip, p.accent, 0.16);
            let pill_w = (a.width() * 0.36).clamp(28.0_f32.min(a.width()), 76.0);
            let pill = Rect::from_size(
                a.left + (a.width() - pill_w) * 0.5,
                (a.top + 2.0).min(a.bottom),
                pill_w,
                3.5,
            );
            list.rounded_rect(pill, 1.75, p.accent);
        }
    }
}

/// 点击“定位卡片”时绘制高对比聚光边框，方便一眼锁定卡片所在位置。
pub(super) fn paint_spotlight(list: &mut DrawList, a: Rect, p: &theme::Palette) {
    if a.width() < 8.0 || a.height() < 8.0 {
        return;
    }
    list.rounded_border(a.inset(Edges::xy(1.0, 1.0)), 9.0, p.accent);
    list.rounded_border(a.inset(Edges::xy(2.0, 2.0)), 8.0, p.accent);
}

pub(super) fn paint_card_preview(list: &mut DrawList, spec: &Spec, view: &View, a: Rect) {
    if a.is_empty() {
        return;
    }
    let p = palette(spec);
    let radius = if spec.appearance.capsule {
        22.0
    } else {
        spec.appearance.corner_radius as f32
    };
    list.rounded_rect_alpha(
        Rect::new(a.left - 2.0, a.top + 4.0, a.right + 2.0, a.bottom + 8.0),
        (radius + 2.0).max(2.0),
        0x000000,
        if spec.dark { 0.30 } else { 0.14 },
    );
    if is_glass(spec) {
        list.rounded_rect_alpha(a, radius, glass_tint(spec), glass_tint_alpha(spec));
        list.rounded_rect_alpha(
            Rect::new(a.left, a.top, a.right, a.top + a.height() * 0.46),
            radius,
            0xffffff,
            if spec.dark { 0.04 } else { 0.14 },
        );
        if !spec.appearance.show_border {
            list.rounded_border(
                a,
                radius,
                theme::mix(0xffffff, p.border, if spec.dark { 0.10 } else { 0.32 }),
            );
        }
    } else {
        let alpha = (spec.appearance.opacity.min(100) as f32 / 100.0).clamp(0.0, 1.0);
        list.rounded_rect_alpha(a, radius, p.surface, alpha);
    }
    list.push_clip(a);
    paint_window_inner(list, spec, view, a, 0, None, None, false, false, &p);
    list.pop_clip();
    if spec.appearance.show_border {
        list.rounded_border(a, radius, p.border);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_window_inner(
    list: &mut DrawList,
    spec: &Spec,
    view: &View,
    a: Rect,
    offset: usize,
    hover: Option<&Hit>,
    focused: Option<&Hit>,
    window_hover: bool,
    paint_fill: bool,
    p: &theme::Palette,
) {
    let p = *p;
    // 边框沿着圆角窗口轮廓绘制，因此由 DWM 负责绘制（见 `apply_frame`）。
    if !paint_fill || spec.embedded {
        // 侧栏与控制台圆角预览由外层绘制底板，这里只画内容。
    } else if is_glass(spec) {
        // 这里的窗口是透明的：DWM 会模糊壁纸，而本函数
        // 只绘制覆盖其上的颜色，所以文字保持完全不透明。
        list.rect_alpha(a, glass_tint(spec), glass_tint_alpha(spec));
        list.glass_sheen(a);
    } else {
        list.rect(a, p.surface);
    }
    if !spec.embedded && window_hover {
        let pill = Rect::from_size(a.right - 112.0, a.top + 4.0, 108.0, 28.0);
        list.rounded_rect(pill, 8.0, theme::mix(p.foreground, p.surface, 0.06));
        list.rounded_border(pill, 8.0, p.border);
        if !spec.locked && !spec.appearance.capsule {
            let handle = Rect::from_size((a.left + a.right) * 0.5 - 14.0, a.top + 4.0, 28.0, 3.5);
            list.rounded_rect(handle, 2.0, theme::mix(p.muted, p.surface, 0.42));
        }
    }
    for (r, h) in chrome(spec, view, a, window_hover) {
        if hover == Some(&h) {
            list.rounded_rect(r, 6.0, p.surface_muted);
        }
        match &h {
            Hit::Manage => list.icon_centered(
                r,
                Icon::SLIDERS_HORIZONTAL,
                13.5,
                if hover == Some(&h) {
                    p.foreground
                } else {
                    p.muted
                },
            ),
            Hit::Capsule
                if window_hover
                    || spec.appearance.capsule
                    || hover == Some(&h)
                    || focused == Some(&h) =>
            {
                list.icon_centered(
                    r,
                    if spec.appearance.capsule {
                        Icon::CHEVRON_DOWN
                    } else {
                        Icon::CHEVRON_UP
                    },
                    14.0,
                    if hover == Some(&h) {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
            }
            Hit::Capsule => {}
            Hit::Lock => list.icon_centered(
                r,
                if spec.locked {
                    Icon::LOCK
                } else {
                    Icon::LOCK_OPEN
                },
                13.5,
                if spec.locked {
                    p.accent
                } else if hover == Some(&h) {
                    p.foreground
                } else {
                    p.muted
                },
            ),
            Hit::FolderCommand(command) => list.icon_centered(
                r,
                match command {
                    super::folder::Command::Up => Icon::CHEVRON_UP,
                    super::folder::Command::Root => Icon::HOME,
                    _ => Icon::ROTATE_CCW,
                },
                14.0,
                p.muted,
            ),
            Hit::Pin
                if window_hover
                    || spec.appearance.pinned
                    || hover == Some(&h)
                    || focused == Some(&h) =>
            {
                list.icon_centered(
                    r,
                    Icon::PIN,
                    14.0,
                    if spec.appearance.pinned {
                        p.accent
                    } else if hover == Some(&h) {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
            }
            Hit::Pin => {}
            Hit::TabScroll(delta) => list.icon_centered(
                r,
                if *delta < 0 {
                    if spec.appearance.tabs_left {
                        Icon::CHEVRON_UP
                    } else {
                        Icon::CHEVRON_LEFT
                    }
                } else if spec.appearance.tabs_left {
                    Icon::CHEVRON_DOWN
                } else {
                    Icon::CHEVRON_RIGHT
                },
                12.0,
                p.muted,
            ),
            Hit::Month(delta) => list.icon_centered(
                r,
                if *delta < 0 {
                    Icon::CHEVRON_LEFT
                } else {
                    Icon::CHEVRON_RIGHT
                },
                14.0,
                p.muted,
            ),
            Hit::Page(id) => {
                let label = view
                    .tabs
                    .iter()
                    .find(|(key, _)| key == id)
                    .map(|(_, label)| label.as_str())
                    .unwrap_or("");
                if view.tabs.len() == 1 {
                    // 单页只是一个安静的页名，不画成可切换的标签。
                    list.text(
                        Rect::new(r.left + 4.0, r.top, r.right, r.bottom),
                        text::ellipsize(label, TextStyle::Title, r.width() - 4.0),
                        TextStyle::Title,
                        p.foreground,
                    );
                } else {
                    let active = *id == view.page_id;
                    let pill = r.height().min(r.width()) / 2.0;
                    if active {
                        list.rounded_rect(r, pill, theme::mix(p.foreground, p.surface, 0.09));
                    } else if hover == Some(&h) {
                        list.rounded_rect(r, pill, theme::mix(p.foreground, p.surface, 0.05));
                    }
                    scaled(
                        list,
                        Rect::new(r.left + 10.0, r.top, r.right - 10.0, r.bottom),
                        label,
                        super::navigation::TAB_FONT,
                        if active { p.foreground } else { p.muted },
                        Align::Center,
                    );
                }
            }
            _ => {}
        }
        if focused == Some(&h) {
            list.rounded_border(r, 4.0, p.accent);
        }
    }
    if spec.appearance.capsule {
        super::capsule::paint(list, spec, view, a, hover, window_hover);
        return;
    }
    if spec.appearance.tabs_divider {
        let extent = navigation_extent(spec, view, a);
        if extent > 0.0 {
            if spec.appearance.tabs_left {
                list.vline(a.left + extent, a.top + 12.0, a.bottom - 12.0, p.border);
            } else {
                list.hline(a.left + 12.0, a.right - 12.0, a.top + extent, p.border);
            }
        }
    }
    let header = content_rect(spec, view, a);
    if view.module == Some(Module::Folder) {
        scaled(
            list,
            Rect::from_size(
                header.left,
                header.top,
                (header.width() - 94.0).max(1.0),
                28.0,
            ),
            &view.subtitle,
            12.0,
            p.muted,
            Align::Leading,
        );
    }
    if super::tree::enabled(view) {
        super::tree::paint(list, spec, view, a, offset, hover);
        return;
    }
    if super::shortcuts::enabled(view) {
        super::shortcuts::paint(list, spec, view, a, offset, hover);
        return;
    }
    if super::widgets::paint(list, spec, view, a, offset, hover) {
        return;
    }
    super::utility_views::paint_inline_bars(list, spec, view, a, hover);
    let body = scroll_body(spec, view, a);
    let offset = offset.min(scroll_max(spec, view, a));
    let c = content(spec, view, body);
    let calendar = view.module == Some(Module::Schedule) && view.presentation.schedule_view == 1;
    let homegrid = view.presentation.grid;
    if calendar {
        let first = month(view);
        scaled(
            list,
            Rect::from_size(header.left, header.top, header.width() - 70.0, 30.0),
            &mochi_i18n::message(
                "app.date.year_month",
                &[
                    ("year", first.format("%Y").to_string()),
                    ("month", first.format("%m").to_string()),
                ],
            ),
            16.0,
            p.foreground,
            Align::Leading,
        );
        for (i, day) in [
            "app.date.weekday.short.monday",
            "app.date.weekday.short.tuesday",
            "app.date.weekday.short.wednesday",
            "app.date.weekday.short.thursday",
            "app.date.weekday.short.friday",
            "app.date.weekday.short.saturday",
            "app.date.weekday.short.sunday",
        ]
        .iter()
        .enumerate()
        {
            let r = Rect::from_size(
                body.left + i as f32 * body.width() / 7.0,
                header.top + 34.0,
                body.width() / 7.0,
                26.0,
            );
            list.text_aligned(
                r,
                mochi_i18n::text(day),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
    }
    list.push_clip(body);
    for (r, label, more) in c.cells {
        let r = shifted(r, offset);
        if r.intersect(&body).is_empty() {
            continue;
        }
        list.rounded_border(r, 0.0, p.border);
        list.text(
            Rect::from_size(r.left + 6.0, r.top + 2.0, r.width() - 12.0, 24.0),
            label,
            TextStyle::Caption,
            p.muted,
        );
        if more > 0 {
            let bubble = Rect::from_size(r.right - 42.0, r.bottom - 22.0, 36.0, 18.0);
            list.rounded_rect(bubble, 9.0, p.surface_muted);
            list.text_aligned(
                bubble,
                format!("+{more}"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
    }
    for (r, label) in c.headings {
        let label = if view.module == Some(Module::Folder) {
            let count = view.rows.iter().filter(|r| r.meta.group == label).count();
            format!(
                "{}  {label} · {count}",
                if view.collapsed.contains(&format!("folder-group:{label}")) {
                    "▸"
                } else {
                    "▾"
                }
            )
        } else {
            label
        };
        let r = shifted(r, offset);
        let size = view.presentation.heading_size as f32;
        let label_w = (text::measure(&label, TextStyle::Body16) * size / 16.0 + 4.0).min(r.width());
        scaled(
            list,
            Rect::new(r.left + 4.0, r.top, r.left + 4.0 + label_w, r.bottom),
            &label,
            size,
            p.muted,
            Align::Leading,
        );
        // 分组名后的细线把一组内容和下一组分开，比加粗字号更安静。
        if r.left + label_w + 16.0 < r.right - 4.0 {
            list.hline(
                r.left + label_w + 12.0,
                r.right - 4.0,
                ((r.top + r.bottom) / 2.0).round() + 0.5,
                theme::mix(p.foreground, p.surface, 0.08),
            );
        }
    }
    let last_list_entry = c.entries.iter().rposition(|e| !e.grid);
    for (ordinal, entry) in c.entries.iter().enumerate() {
        let r = shifted(entry.rect, offset);
        if r.intersect(&body).is_empty() {
            continue;
        }
        if entry.grid && view.presentation.grid_lines {
            list.rounded_border(r, 0.0, p.border);
        }
        let row = &view.rows[entry.row];
        let (p, background) = item_palette(
            &p,
            view,
            &mochi_core::desktop_cards::item_key(&row.id, &row.meta.path),
        );
        // 行的高亮底色向两侧多铺 6px，文字仍与卡片内容边对齐。
        let fill = if entry.grid {
            r.inset(Edges::xy(2.0, 2.0))
        } else {
            Rect::new(r.left - 6.0, r.top + 1.0, r.right + 6.0, r.bottom - 1.0)
        };
        if let Some(bg) = background {
            list.rounded_rect(fill, 8.0, bg);
        }
        let action = if row.meta.directory
            && view.presentation.expand_libraries
            && view.module != Some(Module::Folder)
        {
            Hit::Folder(row.meta.path.clone())
        } else {
            Hit::Row(row.id.clone(), false)
        };
        let check_hit = Hit::Row(row.id.clone(), true);
        if hover == Some(&action) || hover == Some(&check_hit) {
            list.rounded_rect(fill, 8.0, theme::mix(p.foreground, p.surface, 0.06));
        }
        if view.module == Some(Module::Folder) && view.folder_selected.contains(&row.id) {
            list.rounded_rect(fill, 8.0, theme::mix(p.accent, p.surface, 0.16));
            list.rounded_border(fill, 8.0, theme::mix(p.accent, p.surface, 0.6));
        }
        if focused == Some(&action) {
            list.rounded_border(fill, 8.0, p.focus_ring());
        }
        let done = row.checked == Some(true);
        let mut x = r.left + 4.0 + (row.meta.depth.min(8) as f32 * 14.0);
        let mut right = r.right - 4.0;
        if row.checked.is_some() && view.presentation.show_checks {
            right -= 30.0;
            let size = 18.0;
            let check = Rect::from_size(
                r.right - 4.0 - size,
                r.top + (r.height() - size) / 2.0,
                size,
                size,
            );
            if done {
                list.rounded_rect(check, size / 2.0, p.accent);
                list.icon_centered(check, Icon::CHECK, 12.0, 0xffffff);
            } else {
                let ring = if hover == Some(&check_hit) {
                    theme::mix(p.accent, p.surface, 0.8)
                } else {
                    theme::mix(p.foreground, p.surface, 0.32)
                };
                list.rounded_border(check, size / 2.0, ring);
                list.rounded_border(check.inset(Edges::xy(0.5, 0.5)), size / 2.0 - 0.5, ring);
            }
        }
        if !entry.grid && view.presentation.show_numbers {
            list.text(
                Rect::from_size(x, r.top, 28.0, r.height()),
                format!("{}", ordinal + 1),
                TextStyle::Caption,
                p.muted,
            );
            x += 28.0;
        }
        if row.meta.directory
            && view.presentation.expand_libraries
            && view.module != Some(Module::Folder)
        {
            list.icon_centered(
                Rect::from_size(x, r.top, 16.0, r.height()),
                if view.collapsed.contains(&row.meta.path) {
                    Icon::CHEVRON_RIGHT
                } else {
                    Icon::CHEVRON_DOWN
                },
                12.0,
                p.muted,
            );
            x += 18.0;
        }
        let mut top = r.top;
        let mut height = r.height();
        if view.presentation.show_icons && !row.meta.icon.is_empty() && !calendar {
            if homegrid {
                paint_row_icon(
                    list,
                    view,
                    row,
                    Rect::from_size(
                        r.left,
                        r.top + (r.height() - 64.0).max(0.0) / 2.0,
                        r.width(),
                        28.0,
                    ),
                    22.0,
                    p.muted,
                );
                top = r.top + (r.height() - 64.0).max(0.0) / 2.0 + 34.0;
                height = 28.0;
            } else {
                paint_row_icon(
                    list,
                    view,
                    row,
                    Rect::from_size(x, r.top, 20.0, r.height()),
                    16.0,
                    p.muted,
                );
                x += 28.0;
            }
        }
        let detail = !calendar
            && (!entry.grid || row.meta.always_detail)
            && (spec.appearance.show_details || row.meta.always_detail)
            && !row.detail.is_empty();
        if detail {
            if homegrid {
                top = r.top
                    + (r.height() - 90.0).max(0.0) / 2.0
                    + if view.presentation.show_icons {
                        34.0
                    } else {
                        0.0
                    };
                height = 26.0;
            } else {
                // 标题与次要信息作为一组居中：上下内边距相等，两行之间只留 1px。
                let title_h = spec.appearance.font_size as f32 * 1.4;
                let block = title_h + 18.0;
                top = r.top + ((r.height() - block) / 2.0).max(0.0);
                height = title_h;
            }
        }
        let title_color = if done && view.module == Some(Module::Schedule) {
            p.muted
        } else {
            p.foreground
        };
        if view.module != Some(Module::Folder) || view.presentation.show_names {
            scaled(
                list,
                Rect::new(x, top, right, top + height),
                &row.title,
                spec.appearance.font_size as f32,
                title_color,
                if homegrid {
                    Align::Center
                } else {
                    Align::Leading
                },
            );
        }
        if done
            && view.module == Some(Module::Schedule)
            && view.presentation.completed_behavior
                == Some(mochi_core::desktop_cards::CompletedBehavior::Strike)
        {
            let scale = spec.appearance.font_size as f32 / 16.0;
            let title = text::ellipsize(&row.title, TextStyle::Body16, (right - x) / scale);
            let width =
                (text::measure(&title, TextStyle::Body16) * scale).min((right - x).max(0.0));
            list.hline(x, x + width, (top + height / 2.0).round() + 0.5, p.muted);
        }
        if detail {
            let (detail_top, detail_bottom) = if homegrid {
                (top + height, r.bottom)
            } else {
                (top + height + 1.0, top + height + 19.0)
            };
            list.text(
                Rect::new(x, detail_top, right, detail_bottom),
                text::ellipsize(&row.detail, TextStyle::Caption, right - x),
                TextStyle::Caption,
                p.muted,
            );
        }
        // 最后一行不画分隔线：卡片底部本身就是边界。
        if spec.appearance.show_separators && !entry.grid && Some(ordinal) != last_list_entry {
            list.hline(
                x,
                r.right,
                r.bottom.round() - 0.5,
                theme::mix(p.foreground, p.surface, 0.07),
            );
        }
    }
    if c.entries.is_empty() && !calendar {
        let message = if view.empty.is_empty() {
            mochi_i18n::text("app.desktop.empty_content")
        } else {
            &view.empty
        };
        let mid = body.top + body.height().min(220.0) * 0.42;
        list.icon_centered(
            Rect::from_size(body.left, mid - 34.0, body.width(), 24.0),
            if view.pending {
                Icon::LOADER2
            } else {
                Icon::INBOX
            },
            20.0,
            theme::mix(p.muted, p.surface, 0.7),
        );
        list.text_aligned(
            Rect::new(body.left + 12.0, mid - 4.0, body.right - 12.0, mid + 20.0),
            text::ellipsize(message, TextStyle::Caption, body.width() - 24.0),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    }
    list.pop_clip();
    if c.height > body.height() {
        let h = (body.height() * body.height() / c.height).max(18.0);
        let y = body.top + (body.height() - h) * offset as f32 / (c.height - body.height());
        list.rounded_rect(
            Rect::from_size(a.right - 6.0, y, 3.0, h),
            1.5,
            theme::mix(p.foreground, p.surface, 0.22),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_calendar_week_heights_and_hidden_counts_follow_content() {
        let spec = Spec {
            id: "calendar".into(),
            title: String::new(),
            x: 0,
            y: 0,
            width: 480,
            height: 340,
            locked: false,
            dark: false,
            embedded: false,
            appearance: Default::default(),
        };
        let mut view = View {
            module: Some(Module::Schedule),
            ..Default::default()
        };
        view.presentation.schedule_view = 1;
        let first = month(&view);
        for i in 0..5 {
            view.rows.push(super::super::Row {
                id: i.to_string(),
                title: format!("安排{i}"),
                meta: mochi_core::desktop_cards::RowMeta {
                    date: first.to_string(),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let area = Rect::from_size(0.0, 0.0, 480.0, 340.0);
        let body = scroll_body(&spec, &view, area);
        let expanded = content(&spec, &view, body);
        assert_eq!(expanded.entries.len(), 5);
        assert!(expanded.cells[0].0.height() > expanded.cells[7].0.height());
        assert!(expanded.cells.iter().all(|(_, _, more)| *more == 0));
        view.presentation.calendar_expanded = false;
        let collapsed = content(&spec, &view, body);
        assert_eq!(collapsed.entries.len(), 2);
        assert_eq!(collapsed.cells[0].0.height(), collapsed.cells[7].0.height());
        assert!(collapsed.cells.iter().any(|(_, _, more)| *more == 3));
        for (r, h) in controls(&spec, &view, area, 80) {
            if matches!(h, Hit::Row(_, _)) {
                assert!(r.top >= body.top);
            }
        }
    }
}

pub(super) fn item_palette(
    base: &theme::Palette,
    view: &View,
    key: &str,
) -> (theme::Palette, Option<u32>) {
    let defaults = mochi_core::desktop_cards::ItemStyle {
        foreground: view.presentation.item_foreground,
        background: view.presentation.item_background,
    };
    let style = view
        .item_styles
        .get(key)
        .cloned()
        .unwrap_or_default()
        .over(&defaults);
    let mut p = *base;
    if let Some(bg) = style.background {
        p.surface = bg;
        p.foreground =
            if ((bg >> 16) & 255) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114 < 145000 {
                0xf0f2f4
            } else {
                0x252b32
            };
    }
    if let Some(fg) = style.foreground {
        p.foreground = fg;
    }
    p.muted = theme::mix(p.foreground, p.surface, 0.62);
    p.surface_muted = theme::mix(p.foreground, p.surface, 0.08);
    p.border = theme::mix(p.foreground, p.surface, 0.16);
    (p, style.background)
}
