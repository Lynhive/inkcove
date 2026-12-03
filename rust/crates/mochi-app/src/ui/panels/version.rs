//! 四合一「时光机版本历史」侧栏面板：统一展示恢复快照、Git 提交、AI 备份与冲突/回收站记录。

use crate::ui::interaction::{HitList, ScrollState};
use std::collections::HashSet;
use std::path::PathBuf;

use mochi_core::time_machine::{EntryLocator, TimelineEntry, TimelineFilter, TimelineSource};

use super::*;
use crate::ui::time_machine_diff;

pub struct LoadResult {
    pub generation: u64,
    pub source: Option<PathBuf>,
    pub workspace_scope: bool,
    pub result: std::result::Result<Vec<TimelineEntry>, String>,
    pub recovery_enabled: bool,
    pub git_enabled: bool,
    pub recovery_error: String,
    pub git_error: String,
    pub recovery_max_file_size_bytes: u64,
    pub git_max_file_size_bytes: u64,
}

pub struct State {
    pub source: Option<PathBuf>,
    pub preview_path: Option<PathBuf>,
    pub preview_origin: Option<PathBuf>,
    pub filter: TimelineFilter,
    pub workspace_scope: bool,
    pub entries: Vec<TimelineEntry>,
    pub record_git: bool,
    /// 用户软隐藏的 Git OID 或条目 UID。
    pub deleted: HashSet<String>,
    pub message: TextField,
    pub loading: bool,
    pub error: String,
    pub recovery_error: String,
    pub git_error: String,
    pub recovery_enabled: bool,
    pub git_enabled: bool,
    pub recovery_max_file_size_bytes: u64,
    pub git_max_file_size_bytes: u64,
    pub scroll: f32,
    pub generation: u64,
    pub diff_view: Option<time_machine_diff::State>,
    pub diff_layout: time_machine_diff::Layout,
}

impl Default for State {
    fn default() -> Self {
        let mut message = TextField::localized("ui.panels.version.commit_placeholder");
        message.style = TextStyle::Label;
        Self {
            source: None,
            preview_path: None,
            preview_origin: None,
            filter: TimelineFilter::All,
            workspace_scope: false,
            entries: Vec::new(),
            record_git: false,
            deleted: HashSet::new(),
            message,
            loading: false,
            error: String::new(),
            recovery_error: String::new(),
            git_error: String::new(),
            recovery_enabled: true,
            git_enabled: true,
            recovery_max_file_size_bytes: 16 * 1024 * 1024,
            git_max_file_size_bytes: 10 * 1024 * 1024,
            scroll: 0.0,
            generation: 0,
            diff_view: None,
            diff_layout: Default::default(),
        }
    }
}

impl State {
    pub fn is_entry_hidden(&self, entry: &TimelineEntry) -> bool {
        if self.deleted.contains(&entry.uid) {
            return true;
        }
        if let EntryLocator::Git { oid, .. } = &entry.locator {
            if self.deleted.contains(oid) {
                return true;
            }
        }
        false
    }

    /// 返回当前过滤条件下可见的 `(原始下标, 条目引用)` 列表。
    pub fn visible_entries(&self) -> Vec<(usize, &TimelineEntry)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.filter.matches(e.source) && !self.is_entry_hidden(e))
            .collect()
    }

    pub fn is_git_capture_mode(&self) -> bool {
        (self.filter == TimelineFilter::Git || self.record_git) && self.git_enabled
    }

    pub fn can_record_now(&self) -> bool {
        self.source.is_some()
            && !self.workspace_scope
            && (self.is_git_capture_mode() || self.recovery_enabled)
    }

    pub fn visible_error(&self) -> &str {
        if !self.error.is_empty() {
            return &self.error;
        }
        match self.filter {
            TimelineFilter::Git => &self.git_error,
            TimelineFilter::Recovery => &self.recovery_error,
            _ if !self.recovery_error.is_empty() => &self.recovery_error,
            _ => &self.git_error,
        }
    }

    pub fn size_limit_bytes(&self) -> u64 {
        if self.is_git_capture_mode() || self.filter == TimelineFilter::Git {
            self.git_max_file_size_bytes
        } else {
            self.recovery_max_file_size_bytes
        }
    }
}

/// 去掉 `auto:` / `manual:` 等自动提交前缀。
pub fn clean_message(m: &str) -> String {
    let lower = m.to_lowercase();
    for prefix in [
        "auto:",
        "ai-before:",
        "ai-after:",
        "manual:",
        "restore:",
        "rename:",
        "delete:",
        "import:",
    ] {
        if lower.starts_with(prefix) {
            return m[prefix.len()..].trim().to_owned();
        }
    }
    m.trim().to_owned()
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Close,
    Refresh,
    ScopeDoc,
    ScopeWorkspace,
    Filter(TimelineFilter),
    Message,
    Record,
    Compare(usize),
    View(usize),
    Restore(usize),
    Delete(usize),
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub card_rects: Vec<(usize, Rect)>,
    pub list: Rect,
    pub content_height: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |hit| {
                !matches!(
                    hit,
                    Hit::Compare(_) | Hit::View(_) | Hit::Restore(_) | Hit::Delete(_)
                ) || self.list.contains(x, y)
            })
            .map(|(_, h)| *h)
    }

    pub fn rect_of(&self, h: Hit) -> Option<Rect> {
        HitList::new(&self.entries).last_rect(&h)
    }

    pub fn card_rect_of(&self, raw_idx: usize) -> Option<Rect> {
        self.card_rects
            .iter()
            .find(|(i, _)| *i == raw_idx)
            .map(|(_, r)| *r)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list.height()).max_offset()
    }
}

const HEADER: f32 = 63.0;
const ROW: f32 = 88.0;
fn card_actions(raw_idx: usize, source: TimelineSource) -> [(Hit, &'static str); 4] {
    let del_label = if source == TimelineSource::Git {
        mochi_i18n::text("ui.panels.version.hide")
    } else {
        mochi_i18n::text("ui.common.delete")
    };
    [
        (
            Hit::Compare(raw_idx),
            mochi_i18n::text("ui.time_machine.compare"),
        ),
        (
            Hit::View(raw_idx),
            mochi_i18n::text("ui.panels.version.view"),
        ),
        (
            Hit::Restore(raw_idx),
            mochi_i18n::text("ui.panels.version.restore"),
        ),
        (Hit::Delete(raw_idx), del_label),
    ]
}

fn layout_card_actions(
    card_left: f32,
    card_right: f32,
    card_top: f32,
    raw_idx: usize,
    source: TimelineSource,
) -> (f32, [(Hit, Rect); 4]) {
    let actions = card_actions(raw_idx, source);
    let action_gap = 4.0;
    let btn_h = 23.0;
    let widths = actions.map(|(_, l)| (text::measure(l, TextStyle::Caption) + 14.0).max(38.0));
    let avail_w = (card_right - card_left - 16.0).max(60.0);
    let total_w: f32 = widths.iter().sum::<f32>() + action_gap * 3.0;

    if total_w <= avail_w {
        let card_bottom = card_top + ROW;
        let mut bx = (card_right - 8.0 - total_w).max(card_left + 8.0);
        let mut out = [(Hit::Close, Rect::ZERO); 4];
        for (idx, ((hit, _), w)) in actions.into_iter().zip(widths).enumerate() {
            let br = Rect::new(
                bx,
                card_bottom - 29.0,
                (bx + w).min(card_right - 6.0),
                card_bottom - 29.0 + btn_h,
            );
            out[idx] = (hit, br);
            bx += w + action_gap;
        }
        (ROW, out)
    } else {
        // Narrow sidebar (< ~250px): wrap the 4 action buttons cleanly onto 2 rows of 2 buttons each.
        let card_h = ROW + 27.0;
        let card_bottom = card_top + card_h;
        let mut out = [(Hit::Close, Rect::ZERO); 4];
        for (row_idx, (i0, i1)) in [(0usize, 1usize), (2usize, 3usize)].into_iter().enumerate() {
            let top = if row_idx == 0 {
                card_bottom - 56.0
            } else {
                card_bottom - 29.0
            };
            let mut w0 = widths[i0];
            let mut w1 = widths[i1];
            if w0 + action_gap + w1 > avail_w {
                let half = ((avail_w - action_gap) * 0.5).max(28.0);
                w0 = w0.min(half);
                w1 = w1.min((avail_w - action_gap - w0).max(28.0));
            }
            let row_w = w0 + action_gap + w1;
            let x0 = (card_right - 8.0 - row_w).max(card_left + 8.0);
            let r0 = Rect::new(x0, top, (x0 + w0).min(card_right - 6.0), top + btn_h);
            let x1 = r0.right + action_gap;
            let r1 = Rect::new(x1, top, (x1 + w1).min(card_right - 6.0), top + btn_h);
            out[i0] = (actions[i0].0, r0);
            out[i1] = (actions[i1].0, r1);
        }
        (card_h, out)
    }
}

fn refresh_rect(area: Rect) -> Rect {
    let close = close_rect(area);
    Rect::new(close.left - 28.0, close.top, close.left - 4.0, close.bottom)
}

fn filter_items() -> [(TimelineFilter, &'static str); 5] {
    [
        (
            TimelineFilter::All,
            mochi_i18n::text("ui.time_machine.filter_all"),
        ),
        (
            TimelineFilter::Recovery,
            mochi_i18n::text("ui.time_machine.filter_recovery"),
        ),
        (
            TimelineFilter::Git,
            mochi_i18n::text("ui.time_machine.filter_git"),
        ),
        (
            TimelineFilter::AiBackup,
            mochi_i18n::text("ui.time_machine.filter_ai"),
        ),
        (
            TimelineFilter::ConflictTrash,
            mochi_i18n::text("ui.time_machine.filter_conflict_trash"),
        ),
    ]
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }

    out.entries.push((refresh_rect(area), Hit::Refresh));
    out.entries.push((close_rect(area), Hit::Close));

    let mut y = area.top + HEADER;
    let inner_left = area.left + 12.0;
    let inner_right = area.right - 12.0;
    let avail_w = (inner_right - inner_left).max(0.0);

    // Scope segmented bar: [当前文档] | [全库记录]
    let scope_gap = 6.0;
    let scope_w = ((avail_w - scope_gap) * 0.5).max(0.0);
    out.entries.push((
        Rect::new(inner_left, y + 8.0, inner_left + scope_w, y + 34.0),
        Hit::ScopeDoc,
    ));
    out.entries.push((
        Rect::new(
            inner_left + scope_w + scope_gap,
            y + 8.0,
            inner_right,
            y + 34.0,
        ),
        Hit::ScopeWorkspace,
    ));
    y += 42.0;

    if s.source.is_none() && !s.workspace_scope {
        let btn_label = mochi_i18n::text("ui.time_machine.scope_workspace");
        let btn_w = (text::measure(btn_label, TextStyle::Caption) + 28.0).min(avail_w);
        let btn_left = area.left + (area.width() - btn_w) * 0.5;
        out.entries.push((
            Rect::from_size(btn_left, y + 64.0, btn_w, 28.0),
            Hit::ScopeWorkspace,
        ));
        out.list = Rect::new(area.left, y + 104.0, area.right, area.bottom);
        return out;
    }

    // Filter pills row (wrapping cleanly if narrow)
    let pill_h = 24.0;
    let pill_gap_x = 6.0;
    let pill_gap_y = 6.0;
    let mut px = inner_left;
    let mut py = y;
    for (flt, label) in filter_items() {
        let pw = (text::measure(label, TextStyle::Caption) + 16.0).min(avail_w);
        if px > inner_left && px + pw > inner_right {
            px = inner_left;
            py += pill_h + pill_gap_y;
        }
        out.entries
            .push((Rect::from_size(px, py, pw, pill_h), Hit::Filter(flt)));
        px += pw + pill_gap_x;
    }
    y = py + pill_h + 8.0;

    // Optional service-disabled notice banner
    if (s.filter == TimelineFilter::Git && !s.git_enabled)
        || (s.filter == TimelineFilter::Recovery && !s.recovery_enabled)
    {
        y += 40.0;
    }

    // Manual Snapshot / Git Commit bar (when active document in doc scope)
    if s.source.is_some() && !s.workspace_scope {
        if s.is_git_capture_mode() {
            out.entries.push((
                Rect::new(inner_left, y, inner_right, y + 36.0),
                Hit::Message,
            ));
            y += 42.0;
            let rec_label = mochi_i18n::text("ui.panels.version.record_version");
            let rec_w =
                (13.0 + 4.0 + text::measure(rec_label, TextStyle::Caption) + 20.0).min(avail_w);
            out.entries
                .push((Rect::from_size(inner_left, y, rec_w, 28.0), Hit::Record));
            y += 34.0;
        } else if s.recovery_enabled {
            let rec_label = mochi_i18n::text("ui.panels.version.record_snapshot");
            let rec_w =
                (13.0 + 4.0 + text::measure(rec_label, TextStyle::Caption) + 20.0).min(avail_w);
            out.entries
                .push((Rect::from_size(inner_left, y, rec_w, 28.0), Hit::Record));
            y += 34.0;
        }
    }

    if !s.visible_error().is_empty() {
        y += 34.0;
    }

    let list = Rect::new(area.left, y.min(area.bottom), area.right, area.bottom);
    out.list = list;

    let visible = s.visible_entries();
    let mut ly = list.top + 8.0 - s.scroll;
    let card_left = list.left + 8.0;
    let card_right = list.right - 8.0;
    for (raw_idx, entry) in &visible {
        let (card_h, action_rects) =
            layout_card_actions(card_left, card_right, ly, *raw_idx, entry.source);
        let r = Rect::new(card_left, ly, card_right, ly + card_h);
        if r.bottom > list.top && r.top < list.bottom {
            out.card_rects.push((*raw_idx, r));
            // Clicking the card body opens the native diff view; action buttons pushed after win in hit().
            out.entries.push((r, Hit::Compare(*raw_idx)));
            for (hit, br) in action_rects {
                if !br.is_empty() {
                    out.entries.push((br, hit));
                }
            }
        }
        ly += card_h + 6.0;
    }
    out.content_height = (ly + s.scroll - list.top).max(0.0) + 8.0;
    out
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, lay: &Layout, focused: bool, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);

    let subtitle = if s.workspace_scope {
        mochi_i18n::text("ui.time_machine.scope_workspace").to_owned()
    } else {
        basename(s.source.as_deref())
    };
    paint_time_machine_header(list, area, &subtitle, p);

    // Scope segmented bar
    for (hit, label, active) in [
        (
            Hit::ScopeDoc,
            mochi_i18n::text("ui.time_machine.scope_doc"),
            !s.workspace_scope,
        ),
        (
            Hit::ScopeWorkspace,
            mochi_i18n::text("ui.time_machine.scope_workspace"),
            s.workspace_scope,
        ),
    ] {
        // Use the first matching rect for ScopeWorkspace (the top segmented bar button).
        if let Some((rect, _)) = lay.entries.iter().find(|(_, h)| *h == hit) {
            paint_pill_toggle(list, *rect, label, active, p);
        }
    }

    if s.source.is_none() && !s.workspace_scope {
        centered_hint(
            list,
            area,
            area.top + HEADER + 64.0,
            mochi_i18n::text("ui.panels.version.open_document_hint"),
            p,
        );
        if let Some(cta) = lay.rect_of(Hit::ScopeWorkspace) {
            list.rounded_rect(cta, 5.0, p.surface);
            list.rounded_border(cta, 5.0, p.border_strong());
            list.text_aligned(
                cta,
                mochi_i18n::text("ui.time_machine.scope_workspace"),
                TextStyle::Caption,
                p.accent_text(),
                Align::Center,
            );
        }
        list.pop_clip();
        return;
    }

    // Filter pills
    for (flt, label) in filter_items() {
        if let Some(r) = lay.rect_of(Hit::Filter(flt)) {
            paint_pill_toggle(list, r, label, s.filter == flt, p);
        }
    }

    // Optional service-disabled notice
    let inner_left = area.left + 12.0;
    let inner_right = area.right - 12.0;
    let last_pill_bottom = filter_items()
        .iter()
        .filter_map(|(flt, _)| lay.rect_of(Hit::Filter(*flt)).map(|r| r.bottom))
        .fold(area.top + HEADER + 42.0, f32::max);
    let mut info_y = last_pill_bottom + 8.0;

    if s.filter == TimelineFilter::Git && !s.git_enabled {
        paint_disabled_banner(
            list,
            Rect::new(inner_left, info_y, inner_right, info_y + 34.0),
            mochi_i18n::text("ui.panels.version.git_disabled"),
            p,
        );
        info_y += 40.0;
    } else if s.filter == TimelineFilter::Recovery && !s.recovery_enabled {
        paint_disabled_banner(
            list,
            Rect::new(inner_left, info_y, inner_right, info_y + 34.0),
            mochi_i18n::text("ui.panels.version.recovery_disabled"),
            p,
        );
        info_y += 40.0;
    }
    let _ = info_y;

    // Manual capture bar
    if s.source.is_some() && !s.workspace_scope {
        if let Some(r) = lay.rect_of(Hit::Message) {
            let mut f = s.message.clone();
            f.paint(list, r, focused, p, FieldLook::dialog(p));
        }
        if let Some(r) = lay.rect_of(Hit::Record) {
            list.glass_button(r, 4.0, p, false);
            list.icon_centered(
                Rect::new(r.left + 10.0, r.top, r.left + 23.0, r.bottom),
                Icon::SAVE,
                13.0,
                p.button_foreground(),
            );
            let label = if s.is_git_capture_mode() {
                mochi_i18n::text("ui.panels.version.record_version")
            } else {
                mochi_i18n::text("ui.panels.version.record_snapshot")
            };
            list.text(
                Rect::new(r.left + 27.0, r.top, r.right - 6.0, r.bottom),
                label,
                TextStyle::Caption,
                p.button_foreground(),
            );

            let size_limit = if s.size_limit_bytes() == 0 {
                mochi_i18n::text("ui.panels.version.no_limit").to_owned()
            } else {
                format_size(s.size_limit_bytes())
            };
            let limit_rect = Rect::new(r.right + 8.0, r.top, inner_right, r.bottom);
            if limit_rect.width() > 48.0 {
                list.text(
                    limit_rect,
                    text::ellipsize(
                        &mochi_i18n::message(
                            "ui.panels.version.file_size_limit",
                            &[("size", size_limit)],
                        ),
                        TextStyle::Caption,
                        limit_rect.width(),
                    ),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
    }

    let list_rect = lay.list;
    list.hline(
        area.left,
        area.right,
        (list_rect.top - 1.0).max(area.top),
        p.border,
    );
    if !s.visible_error().is_empty() {
        let err_r = Rect::new(
            area.left,
            (list_rect.top - 33.0).max(area.top),
            area.right,
            (list_rect.top - 1.0).max(area.top),
        );
        list.rect(err_r, theme::mix(p.danger, p.area_assistant_default, 0.10));
        list.text(
            Rect::new(
                err_r.left + 12.0,
                err_r.top,
                err_r.right - 12.0,
                err_r.bottom,
            ),
            text::ellipsize(s.visible_error(), TextStyle::Caption, err_r.width() - 24.0),
            TextStyle::Caption,
            p.danger,
        );
    }

    list.push_clip(list_rect);
    let visible = s.visible_entries();
    if s.loading {
        centered_hint(
            list,
            area,
            list_rect.top + 32.0,
            mochi_i18n::text("ui.panels.version.loading"),
            p,
        );
    } else if visible.is_empty() {
        let hint = if s.filter == TimelineFilter::Git {
            mochi_i18n::text("ui.panels.version.no_git_versions")
        } else {
            mochi_i18n::text("ui.panels.version.no_recovery_snapshots")
        };
        centered_hint(list, area, list_rect.top + 32.0, hint, p);
    } else {
        for (raw_idx, entry) in visible {
            let Some(r) = lay.card_rect_of(raw_idx) else {
                continue;
            };
            paint_timeline_card(list, r, raw_idx, entry, s, lay, p);
        }
    }
    list.pop_clip();
    list.pop_clip();
}

fn paint_time_machine_header(list: &mut DrawList, area: Rect, subtitle: &str, p: &Palette) {
    let head = Rect::new(area.left, area.top, area.right, area.top + HEADER);
    let right_controls = refresh_rect(area).left - 6.0;
    list.icon_centered(
        Rect::new(
            head.left + 16.0,
            head.top + 12.0,
            head.left + 33.0,
            head.top + 32.0,
        ),
        Icon::HISTORY,
        17.0,
        p.foreground,
    );
    list.text_run(
        Rect::new(
            head.left + 41.0,
            head.top + 12.0,
            right_controls,
            head.top + 32.0,
        ),
        mochi_i18n::text("ui.time_machine.title"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.text(
        Rect::new(
            head.left + 16.0,
            head.top + 34.0,
            right_controls,
            head.top + 50.0,
        ),
        text::ellipsize(
            subtitle,
            TextStyle::Caption,
            (right_controls - head.left - 16.0).max(0.0),
        ),
        TextStyle::Caption,
        p.muted,
    );
    list.icon_centered(refresh_rect(area), Icon::REFRESH_CW, 14.0, p.muted);
    list.icon_centered(close_rect(area), Icon::X, 16.0, p.muted);
    list.border_bottom(head, p.border);
}

fn paint_pill_toggle(list: &mut DrawList, rect: Rect, label: &str, active: bool, p: &Palette) {
    if active {
        list.rounded_rect(rect, 4.0, p.selection_background());
        list.rounded_border(rect, 4.0, p.selection_border());
        list.text_aligned(
            rect,
            text::ellipsize(label, TextStyle::Caption, rect.width() - 8.0),
            TextStyle::Caption,
            p.accent_text(),
            Align::Center,
        );
    } else {
        list.rounded_rect(rect, 4.0, p.surface);
        list.rounded_border(rect, 4.0, p.border);
        list.text_aligned(
            rect,
            text::ellipsize(label, TextStyle::Caption, rect.width() - 8.0),
            TextStyle::Caption,
            p.foreground,
            Align::Center,
        );
    }
}

fn paint_disabled_banner(list: &mut DrawList, r: Rect, text_msg: &str, p: &Palette) {
    list.rounded_rect(r, 4.0, p.surface);
    list.rounded_border(r, 4.0, p.border);
    list.icon_centered(
        Rect::new(r.left + 8.0, r.top, r.left + 24.0, r.bottom),
        Icon::ALERT_TRIANGLE,
        13.0,
        p.muted,
    );
    list.text(
        Rect::new(r.left + 28.0, r.top, r.right - 8.0, r.bottom),
        text::ellipsize(text_msg, TextStyle::Caption, (r.width() - 36.0).max(0.0)),
        TextStyle::Caption,
        p.muted,
    );
}

fn paint_timeline_card(
    list: &mut DrawList,
    r: Rect,
    raw_idx: usize,
    entry: &TimelineEntry,
    s: &State,
    lay: &Layout,
    p: &Palette,
) {
    let inspecting = s
        .diff_view
        .as_ref()
        .is_some_and(|d| d.entry_uid == entry.uid);
    list.rounded_rect(
        r,
        6.0,
        if inspecting {
            p.selection_background()
        } else {
            p.surface
        },
    );
    list.rounded_border(r, 6.0, if inspecting { p.accent } else { p.border });

    // Colored source pill badge
    let (badge_bg, badge_border, badge_fg) =
        time_machine_diff::source_badge_colors(entry.source, p);
    let badge_w = (text::measure(&entry.badge, TextStyle::Caption) + 12.0).min(110.0);
    let badge_rect = Rect::from_size(r.left + 8.0, r.top + 7.0, badge_w, 20.0);
    list.rounded_rect(badge_rect, 4.0, badge_bg);
    list.rounded_border(badge_rect, 4.0, badge_border);
    list.text_aligned(
        badge_rect,
        text::ellipsize(&entry.badge, TextStyle::Caption, badge_w - 6.0),
        TextStyle::Caption,
        badge_fg,
        Align::Center,
    );

    // Timestamp on top-right
    let time_str = format_time(entry.timestamp_ms);
    let time_w = text::measure(&time_str, TextStyle::Caption) + 4.0;
    let time_left = (r.right - 8.0 - time_w).max(badge_rect.right + 8.0);
    list.text_aligned(
        Rect::new(time_left, r.top + 7.0, r.right - 8.0, r.top + 27.0),
        &time_str,
        TextStyle::Caption,
        p.muted,
        Align::Trailing,
    );

    // Title next to badge
    let cleaned = clean_message(&entry.title);
    let headline = if cleaned.is_empty() {
        entry.badge.as_str()
    } else {
        cleaned.as_str()
    };
    let title_rect = Rect::new(
        badge_rect.right + 8.0,
        r.top + 7.0,
        time_left - 6.0,
        r.top + 27.0,
    );
    if !title_rect.is_empty() {
        list.text(
            title_rect,
            text::ellipsize(headline, TextStyle::Label, title_rect.width()),
            TextStyle::Label,
            p.foreground,
        );
    }

    // Subtitle / relative path line
    let sub_text = if entry.subtitle.is_empty() {
        entry.rel_path.as_str()
    } else {
        entry.subtitle.as_str()
    };
    list.text(
        Rect::new(r.left + 10.0, r.top + 30.0, r.right - 10.0, r.top + 48.0),
        text::ellipsize(sub_text, TextStyle::Caption, (r.width() - 20.0).max(0.0)),
        TextStyle::Caption,
        p.muted,
    );

    // Action buttons
    for (hit, label) in card_actions(raw_idx, entry.source) {
        if let Some(btn) = lay.rect_of(hit) {
            let active_compare = matches!(hit, Hit::Compare(_)) && inspecting;
            list.rounded_rect(
                btn,
                4.0,
                if active_compare {
                    p.selection_background()
                } else {
                    p.background
                },
            );
            list.rounded_border(btn, 4.0, if active_compare { p.accent } else { p.border });
            list.text_aligned(
                btn,
                text::ellipsize(label, TextStyle::Caption, (btn.width() - 4.0).max(0.0)),
                TextStyle::Caption,
                if active_compare {
                    p.accent_text()
                } else {
                    p.foreground
                },
                Align::Center,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    const AREA: Rect = Rect {
        left: 780.0,
        top: 72.0,
        right: 1200.0,
        bottom: 800.0,
    };

    fn texts(list: &DrawList) -> Vec<String> {
        list.cmds()
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn make_entry(
        uid: &str,
        source: TimelineSource,
        badge: &str,
        title: &str,
        locator: EntryLocator,
    ) -> TimelineEntry {
        TimelineEntry {
            uid: uid.into(),
            source,
            badge: badge.into(),
            title: title.into(),
            subtitle: "notes/a.md · 128 B".into(),
            target_path: PathBuf::from("notes/a.md"),
            rel_path: "notes/a.md".into(),
            timestamp_ms: 1_700_000_000_000,
            bytes: Some(128),
            is_key_node: true,
            locator,
        }
    }

    #[test]
    fn four_sources_filter_hide_and_hit_test_cleanly() {
        let mut s = State {
            source: Some(PathBuf::from("notes/a.md")),
            entries: vec![
                make_entry(
                    "rec:1",
                    TimelineSource::Recovery,
                    "保存后",
                    "a.md",
                    EntryLocator::Recovery { id: 1 },
                ),
                make_entry(
                    "git:c2:notes/a.md",
                    TimelineSource::Git,
                    "Git 版本",
                    "auto: 修改预算",
                    EntryLocator::Git {
                        oid: "c2".into(),
                        rel_path: "notes/a.md".into(),
                    },
                ),
                make_entry(
                    "ai:b1",
                    TimelineSource::AiBackup,
                    "AI 备份",
                    "AI 改写前",
                    EntryLocator::AiBackup { id: "b1".into() },
                ),
                make_entry(
                    "trash:ws:batch/notes/a.md",
                    TimelineSource::ConflictTrash,
                    "工作区回收站",
                    "a.md",
                    EntryLocator::TrashFile {
                        trash_path: PathBuf::from(".mochi/trash/batch/notes/a.md"),
                    },
                ),
            ],
            ..Default::default()
        };
        assert_eq!(clean_message("auto: 修改预算"), "修改预算");
        assert_eq!(s.visible_entries().len(), 4);

        // Hiding by raw Git OID hides matching Git entries.
        s.deleted.insert("c2".into());
        assert_eq!(s.visible_entries().len(), 3);
        s.deleted.clear();

        s.filter = TimelineFilter::AiBackup;
        assert_eq!(s.visible_entries().len(), 1);
        assert_eq!(s.visible_entries()[0].0, 2);

        s.filter = TimelineFilter::All;
        let lay = layout(&s, AREA);
        for hit in [
            Hit::Compare(0),
            Hit::View(0),
            Hit::Restore(0),
            Hit::Delete(0),
            Hit::Record,
            Hit::Refresh,
            Hit::ScopeDoc,
            Hit::ScopeWorkspace,
        ] {
            let r = lay.rect_of(hit).expect("control rect");
            assert_eq!(
                lay.hit((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5),
                Some(hit)
            );
        }
        // Card body click opens Compare(0), while Delete(0) button wins over card body.
        let card0 = lay.card_rect_of(0).unwrap();
        assert_eq!(
            lay.hit(card0.left + 12.0, card0.top + 12.0),
            Some(Hit::Compare(0))
        );

        for dark in [false, true] {
            let mut list = DrawList::new();
            paint(
                &mut list,
                AREA,
                &s,
                &lay,
                false,
                theme::tokens().palette(dark),
            );
            let rendered = texts(&list);
            assert!(rendered.iter().any(|t| t.contains("文档版本信息")));
            assert!(rendered.iter().any(|t| t.contains("修改预算")));
            assert!(list.finish().is_ok());
        }
    }

    #[test]
    fn panel_without_document_offers_workspace_scope_and_clips_scrolled_cards() {
        let mut s = State::default();
        let lay = layout(&s, AREA);
        assert!(lay.rect_of(Hit::Record).is_none());
        assert!(lay.rect_of(Hit::ScopeWorkspace).is_some());
        let mut list = DrawList::new();
        paint(
            &mut list,
            AREA,
            &s,
            &lay,
            false,
            theme::tokens().palette(false),
        );
        assert!(texts(&list).contains(&"打开文档后查看版本历史".to_owned()));
        assert!(list.finish().is_ok());

        // Switching to workspace_scope works even when source is None.
        s.workspace_scope = true;
        s.entries.push(make_entry(
            "trash:ws:1",
            TimelineSource::ConflictTrash,
            "工作区回收站",
            "deleted.md",
            EntryLocator::TrashFile {
                trash_path: PathBuf::from(".mochi/trash/1/deleted.md"),
            },
        ));
        let ws_lay = layout(&s, AREA);
        assert!(ws_lay.rect_of(Hit::Restore(0)).is_some());

        // Scrolled card buttons above list.top do not steal header/filter hits.
        s.scroll = 72.0;
        let scrolled = layout(&s, AREA);
        if let Some(r) = scrolled.rect_of(Hit::Restore(0)) {
            assert_ne!(
                scrolled.hit(r.left + 2.0, scrolled.list.top - 2.0),
                Some(Hit::Restore(0))
            );
        }
    }

    #[test]
    fn narrow_240px_sidebar_wraps_all_four_card_buttons_without_dropping_delete() {
        let narrow = Rect::from_size(0.0, 0.0, 240.0, 720.0);
        let s = State {
            source: Some(PathBuf::from("notes/a.md")),
            entries: vec![make_entry(
                "rec:1",
                TimelineSource::Recovery,
                "保存后",
                "a.md",
                EntryLocator::Recovery { id: 1 },
            )],
            ..Default::default()
        };
        mochi_i18n::with_locale("en", || {
            let lay = layout(&s, narrow);
            let cmp = lay.rect_of(Hit::Compare(0)).expect("Compare button");
            let view = lay.rect_of(Hit::View(0)).expect("View button");
            let restore = lay.rect_of(Hit::Restore(0)).expect("Restore button");
            let del = lay
                .rect_of(Hit::Delete(0))
                .expect("Delete button must never be dropped");
            assert!(!del.is_empty());
            assert!(
                del.top > cmp.top,
                "240px narrow English card must wrap buttons onto 2 rows"
            );
            assert_eq!(
                lay.hit((del.left + del.right) * 0.5, (del.top + del.bottom) * 0.5),
                Some(Hit::Delete(0))
            );
            let _ = (view, restore);
            let mut list = DrawList::new();
            paint(
                &mut list,
                narrow,
                &s,
                &lay,
                false,
                theme::tokens().palette(false),
            );
            assert!(list.finish().is_ok());
        });
    }
}
