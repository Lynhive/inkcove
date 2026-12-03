//! 收件箱视图：记录、归档和批量处理。

use crate::ui::interaction::{HitList, ScrollState};
use std::path::PathBuf;

use mochi_core::capture::triage::{TriageSuggestion, TriageTarget};
use mochi_core::capture::{derive_title, CaptureItem};

use super::super::draw::{Align, DrawList, Elevation, TextStyle};
use super::super::icons::Icon;
use super::super::layout::Rect;
use super::super::surfaces::{self, ButtonTone};
use super::super::text::{self, Emphasis};
use super::super::theme::{self, Palette};
use super::super::widgets::TextField;
use super::{paint_header, relative_time};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Inbox,
    Archived,
}

pub struct State {
    pub items: Vec<CaptureItem>,
    pub tab: Tab,
    pub editing: Option<(String, TextField)>,
    /// 归档目标库（下标进 `libraries`）。
    pub target_library: usize,
    pub libraries: Vec<(String, PathBuf)>,
    /// 可选的默认归档子目录覆盖 `(展示标签, 绝对路径)`。
    pub target_subfolder: Option<(String, PathBuf)>,
    /// 顶部原位速记输入框。
    pub quick: TextField,
    pub quick_focused: bool,
    /// AI 批量分拣状态与待确认建议列表。
    pub triage_running: bool,
    pub triage_suggestions: Vec<TriageSuggestion>,
    pub scroll: f32,
    pub error: String,
    pub loaded: bool,
    pub hover: Option<Hit>,
}

impl Default for State {
    fn default() -> Self {
        let mut quick = TextField::localized("ui.views.inbox.quick_placeholder");
        quick.style = TextStyle::Label;
        State {
            items: Vec::new(),
            tab: Tab::Inbox,
            editing: None,
            target_library: 0,
            libraries: Vec::new(),
            target_subfolder: None,
            quick,
            quick_focused: false,
            triage_running: false,
            triage_suggestions: Vec::new(),
            scroll: 0.0,
            error: String::new(),
            loaded: false,
            hover: None,
        }
    }
}

impl State {
    pub fn visible(&self) -> Vec<&CaptureItem> {
        let want = if self.tab == Tab::Inbox {
            "inbox"
        } else {
            "archived"
        };
        let mut v: Vec<&CaptureItem> = self.items.iter().filter(|i| i.status == want).collect();
        v.sort_by_key(|b| std::cmp::Reverse(&b.created_at));
        v
    }

    pub fn start_edit(&mut self, item: &CaptureItem) {
        let mut f = TextField::new("").with_text(&item.content);
        f.style = TextStyle::Label;
        self.editing = Some((item.id.clone(), f));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Refresh,
    Capture,
    AiTriage,
    TabInbox,
    TabArchived,
    TargetLibrary,
    PickTargetSubfolder,
    ClearTargetSubfolder,
    QuickInput,
    QuickSubmit,
    ApplyAllTriage,
    DismissTriage,
    /// 切换单条分拣建议勾选状态（下标进 `triage_suggestions`）。
    ToggleTriage(usize),
    /// 立即执行单条分拣建议（下标进 `triage_suggestions`）。
    ApplyOneTriage(usize),
    /// 行内动作按钮（下标进 `visible()`）。
    Archive(usize),
    ArchiveSubfolder(usize),
    AppendJournal(usize),
    ArchiveBase(usize),
    ToTask(usize),
    Edit(usize),
    Delete(usize),
    SaveEdit(usize),
    CancelEdit(usize),
    OpenArchived(usize),
    EditField,
    Blank,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub rows: Vec<(usize, Rect)>,
    pub triage_banner: Option<Rect>,
    pub row_triage_strips: Vec<(usize, usize, Rect)>,
    pub card: Rect,
    pub content_height: f32,
    pub viewport: Rect,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if !self.viewport.contains(x, y) {
            return None;
        }
        if let Some((_, h)) = HitList::new(&self.entries).last_at(x, y) {
            return Some(*h);
        }
        self.viewport.contains(x, y).then_some(Hit::Blank)
    }

    pub fn rect_of(&self, h: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&h)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.viewport.height()).max_offset()
    }
}

const PILL_H: f32 = 26.0;
const PILL_GAP: f32 = 6.0;

pub fn triage_target_label(target: &TriageTarget) -> String {
    match target {
        TriageTarget::ArchiveFolder { rel_path } => mochi_i18n::message(
            "ui.views.inbox.triage_to_folder",
            &[("path", rel_path.clone())],
        ),
        TriageTarget::AppendJournal => mochi_i18n::text("ui.views.inbox.triage_to_journal").into(),
        TriageTarget::AppendBase { rel_path } => mochi_i18n::message(
            "ui.views.inbox.triage_to_base",
            &[("path", rel_path.clone())],
        ),
        TriageTarget::ScheduleTask { date, title } => mochi_i18n::message(
            "ui.views.inbox.triage_to_task",
            &[("date", date.clone()), ("title", title.clone())],
        ),
    }
}

fn triage_target_icon(target: &TriageTarget) -> Icon {
    match target {
        TriageTarget::ArchiveFolder { .. } => Icon::FOLDER_OPEN,
        TriageTarget::AppendJournal => Icon::BOOK_OPEN,
        TriageTarget::AppendBase { .. } => Icon::TABLE,
        TriageTarget::ScheduleTask { .. } => Icon::CHECK_SQUARE,
    }
}

fn inbox_action_spec(index: usize) -> [(Hit, Icon, &'static str); 7] {
    [
        (
            Hit::Archive(index),
            Icon::ARCHIVE,
            mochi_i18n::text("ui.agenda.action.archive"),
        ),
        (
            Hit::ArchiveSubfolder(index),
            Icon::FOLDER_OPEN,
            mochi_i18n::text("ui.views.inbox.archive_subfolder"),
        ),
        (
            Hit::AppendJournal(index),
            Icon::BOOK_OPEN,
            mochi_i18n::text("ui.views.inbox.append_journal"),
        ),
        (
            Hit::ArchiveBase(index),
            Icon::TABLE,
            mochi_i18n::text("ui.views.inbox.archive_base"),
        ),
        (
            Hit::ToTask(index),
            Icon::CHECK_SQUARE,
            mochi_i18n::text("ui.agenda.task_status.todo"),
        ),
        (
            Hit::Edit(index),
            Icon::PEN_LINE,
            mochi_i18n::text("ui.providers.action.edit"),
        ),
        (
            Hit::Delete(index),
            Icon::TRASH2,
            mochi_i18n::text("ui.common.delete"),
        ),
    ]
}

fn layout_action_pills(
    left: f32,
    right: f32,
    start_y: f32,
    specs: &[(Hit, Icon, &'static str)],
) -> (Vec<(Rect, Hit)>, f32) {
    let max_w = (right - left).max(40.0);
    let mut rects = Vec::with_capacity(specs.len());
    let (mut x, mut y) = (left, start_y);
    for &(hit, _, label) in specs {
        let w = (37.0 + text::measure(label, TextStyle::Caption)).min(max_w);
        if x > left && x + w > right {
            x = left;
            y += PILL_H + PILL_GAP;
        }
        rects.push((Rect::new(x, y, x + w, y + PILL_H), hit));
        x += w + PILL_GAP;
    }
    (rects, y + PILL_H)
}

fn layout_header_actions(s: &State, col: Rect, top: f32, out: &mut Layout) -> f32 {
    let triage_label = if s.triage_running {
        mochi_i18n::text("ui.views.inbox.ai_triage_running")
    } else {
        mochi_i18n::text("ui.views.inbox.ai_triage")
    };
    let max_w = col.width().max(48.0);
    let triage_w = (44.0 + text::measure(triage_label, TextStyle::Label)).min(max_w);
    let ref_w =
        (48.0 + text::measure(mochi_i18n::text("ui.views.refresh"), TextStyle::Label)).min(max_w);
    let cap_w = (48.0
        + text::measure(mochi_i18n::text("ui.views.inbox.capture"), TextStyle::Label))
    .min(max_w);

    let total_w = triage_w + 8.0 + ref_w + 8.0 + cap_w;
    if col.width() >= total_w + 220.0 {
        let mut right = col.right;
        for (w, hit) in [
            (cap_w, Hit::Capture),
            (ref_w, Hit::Refresh),
            (triage_w, Hit::AiTriage),
        ] {
            out.entries
                .push((Rect::new(right - w, top, right, top + 36.0), hit));
            right -= w + 8.0;
        }
        top + 88.0
    } else {
        let (mut x, mut y) = (col.left, top + 76.0);
        for (w, hit) in [
            (triage_w, Hit::AiTriage),
            (ref_w, Hit::Refresh),
            (cap_w, Hit::Capture),
        ] {
            if x > col.left && x + w > col.right {
                x = col.left;
                y += 44.0;
            }
            out.entries
                .push((Rect::new(x, y, (x + w).min(col.right), y + 36.0), hit));
            x += w + 8.0;
        }
        y + 52.0
    }
}

fn layout_triage_banner(s: &State, col: Rect, y: f32, out: &mut Layout) -> f32 {
    let selected_count = s.triage_suggestions.iter().filter(|x| x.selected).count();
    let apply_label = mochi_i18n::message(
        "ui.views.inbox.ai_triage_apply_all",
        &[("count", selected_count.to_string())],
    );
    let dismiss_label = mochi_i18n::text("ui.views.inbox.ai_triage_dismiss");
    let max_btn_w = (col.width() - 24.0).max(48.0);
    let apply_w = (text::measure(&apply_label, TextStyle::Label) + 28.0).min(max_btn_w);
    let dismiss_w = (text::measure(dismiss_label, TextStyle::Label) + 24.0).min(max_btn_w);

    if col.width() >= 680.0 {
        let banner = Rect::new(col.left, y, col.right, y + 48.0);
        let dismiss_r = Rect::new(
            banner.right - 12.0 - dismiss_w,
            banner.top + 8.0,
            banner.right - 12.0,
            banner.top + 40.0,
        );
        let apply_r = Rect::new(
            dismiss_r.left - 8.0 - apply_w,
            banner.top + 8.0,
            dismiss_r.left - 8.0,
            banner.top + 40.0,
        );
        out.triage_banner = Some(banner);
        out.entries.push((apply_r, Hit::ApplyAllTriage));
        out.entries.push((dismiss_r, Hit::DismissTriage));
        banner.bottom + 12.0
    } else {
        let (mut bx, mut by) = (col.left + 12.0, y + 36.0);
        let apply_r = Rect::new(bx, by, (bx + apply_w).min(col.right - 12.0), by + 32.0);
        bx = apply_r.right + 8.0;
        if bx + dismiss_w > col.right - 12.0 {
            bx = col.left + 12.0;
            by += 38.0;
        }
        let dismiss_r = Rect::new(bx, by, (bx + dismiss_w).min(col.right - 12.0), by + 32.0);
        let banner = Rect::new(col.left, y, col.right, dismiss_r.bottom + 10.0);
        out.triage_banner = Some(banner);
        out.entries.push((apply_r, Hit::ApplyAllTriage));
        out.entries.push((dismiss_r, Hit::DismissTriage));
        banner.bottom + 12.0
    }
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    out.viewport = area;
    let col = super::super::workspace_ui::column(area, 1120.0);
    let top = col.top - s.scroll;
    let mut y = layout_header_actions(s, col, top, &mut out);

    let seg_a = text::measure(
        mochi_i18n::text("ui.views.inbox.tab_inbox"),
        TextStyle::Label,
    ) + 24.0;
    let seg_b = text::measure(
        mochi_i18n::text("ui.views.inbox.tab_archived"),
        TextStyle::Label,
    ) + 24.0;
    out.entries.push((
        Rect::new(col.left + 2.0, y + 2.0, col.left + 2.0 + seg_a, y + 34.0),
        Hit::TabInbox,
    ));
    out.entries.push((
        Rect::new(
            col.left + 2.0 + seg_a,
            y + 2.0,
            col.left + 2.0 + seg_a + seg_b,
            y + 34.0,
        ),
        Hit::TabArchived,
    ));

    if s.tab == Tab::Inbox && !s.libraries.is_empty() {
        let lib_name = s
            .libraries
            .get(s.target_library)
            .map(|l| l.0.as_str())
            .unwrap_or("");
        let sub_label = s
            .target_subfolder
            .as_ref()
            .map(|(label, _)| label.as_str())
            .unwrap_or_else(|| mochi_i18n::text("ui.views.inbox.archive_subfolder"));
        let has_sub = s.target_subfolder.is_some();
        let (clear_w, clear_gap) = if has_sub { (28.0, 4.0) } else { (0.0, 0.0) };

        let lib_w = (text::measure(lib_name, TextStyle::Label) + 40.0)
            .clamp(76.0, (col.width() - 64.0).clamp(76.0, 210.0));
        let sub_w = (text::measure(sub_label, TextStyle::Label) + 32.0)
            .clamp(84.0, (col.width() - clear_w - clear_gap).clamp(84.0, 200.0));
        let total_picker_w = 64.0 + lib_w + 8.0 + sub_w + clear_gap + clear_w;

        if col.width() < seg_a + seg_b + total_picker_w + 16.0 {
            y += 44.0;
        }
        if total_picker_w <= col.width() {
            let mut right = col.right;
            if has_sub {
                out.entries.push((
                    Rect::new(right - clear_w, y, right, y + 36.0),
                    Hit::ClearTargetSubfolder,
                ));
                right -= clear_w + clear_gap;
            }
            out.entries.push((
                Rect::new(right - sub_w, y, right, y + 36.0),
                Hit::PickTargetSubfolder,
            ));
            right -= sub_w + 8.0;
            out.entries.push((
                Rect::new(right - lib_w, y, right, y + 36.0),
                Hit::TargetLibrary,
            ));
        } else {
            let lib_clamped = lib_w.min((col.width() - 64.0).max(76.0).min(col.width()));
            out.entries.push((
                Rect::new(col.right - lib_clamped, y, col.right, y + 36.0),
                Hit::TargetLibrary,
            ));
            y += 42.0;
            let mut right = col.right;
            if has_sub {
                out.entries.push((
                    Rect::new(right - clear_w, y, right, y + 36.0),
                    Hit::ClearTargetSubfolder,
                ));
                right -= clear_w + clear_gap;
            }
            let sub_clamped = sub_w.min((right - col.left).max(60.0));
            out.entries.push((
                Rect::new(right - sub_clamped, y, right, y + 36.0),
                Hit::PickTargetSubfolder,
            ));
        }
    }
    y += 50.0;

    if s.tab == Tab::Inbox {
        let submit_label = mochi_i18n::text("ui.views.inbox.quick_submit");
        let submit_w = (64.0 + text::measure(submit_label, TextStyle::Label))
            .min((col.width() * 0.36).max(68.0));
        out.entries.push((
            Rect::new(
                col.left,
                y,
                (col.right - submit_w - 8.0).max(col.left + 40.0),
                y + 38.0,
            ),
            Hit::QuickInput,
        ));
        out.entries.push((
            Rect::new(col.right - submit_w, y, col.right, y + 38.0),
            Hit::QuickSubmit,
        ));
        y += 52.0;
    }

    if s.tab == Tab::Inbox && !s.triage_suggestions.is_empty() {
        y = layout_triage_banner(s, col, y, &mut out);
    }
    if !s.error.is_empty() {
        y += 52.0;
    }

    let card_top = y;
    let visible = s.visible();
    let mut cy = card_top;
    if visible.is_empty() {
        cy += 220.0;
    }
    let inner_left = col.left + 16.0;
    let inner_right = (col.right - 16.0).max(inner_left + 40.0);

    for (i, item) in visible.iter().enumerate() {
        let editing = s.editing.as_ref().is_some_and(|(id, _)| id == &item.id);
        let suggestion = (!editing && s.tab == Tab::Inbox)
            .then(|| {
                s.triage_suggestions
                    .iter()
                    .enumerate()
                    .find(|(_, sug)| sug.item_id == item.id)
            })
            .flatten();

        let r = if editing {
            let draft = s
                .editing
                .as_ref()
                .map(|(_, f)| f.text())
                .unwrap_or(item.content.as_str());
            let lines = draft.split('\n').count().clamp(3, 10) as f32;
            let row_r = Rect::new(col.left, cy, col.right, cy + 64.0 + lines * 20.0);
            let mut bx = row_r.right - 16.0;
            for hit in [Hit::CancelEdit(i), Hit::SaveEdit(i)] {
                out.entries.push((
                    Rect::new(bx - 32.0, row_r.top + 8.0, bx, row_r.top + 40.0),
                    hit,
                ));
                bx -= 36.0;
            }
            out.entries.push((
                Rect::new(
                    row_r.left + 16.0,
                    row_r.top + 12.0,
                    (row_r.right - 96.0).max(row_r.left + 48.0),
                    row_r.bottom - 36.0,
                ),
                Hit::EditField,
            ));
            row_r
        } else if s.tab == Tab::Inbox {
            let mut cursor_y = cy + 12.0 + if item.web_clip.is_some() { 22.0 } else { 0.0 };
            cursor_y += (item.content.lines().count().clamp(1, 12) as f32) * 22.0 + 8.0;

            if let Some((sug_idx, _)) = suggestion {
                let strip_h = if inner_right - inner_left < 300.0 {
                    64.0
                } else {
                    38.0
                };
                let strip = Rect::new(inner_left, cursor_y, inner_right, cursor_y + strip_h);
                out.row_triage_strips.push((i, sug_idx, strip));
                out.entries.push((
                    Rect::new(
                        strip.left + 8.0,
                        strip.top + 8.0,
                        strip.left + 28.0,
                        strip.top + 28.0,
                    ),
                    Hit::ToggleTriage(sug_idx),
                ));
                let apply_label = mochi_i18n::text("ui.views.inbox.ai_triage_apply_one");
                let apply_w = (text::measure(apply_label, TextStyle::Caption) + 22.0)
                    .min((strip.width() - 44.0).max(40.0));
                let apply_top = if strip_h > 44.0 {
                    strip.bottom - 30.0
                } else {
                    strip.top + 6.0
                };
                out.entries.push((
                    Rect::new(
                        strip.right - 8.0 - apply_w,
                        apply_top,
                        strip.right - 8.0,
                        apply_top + 24.0,
                    ),
                    Hit::ApplyOneTriage(sug_idx),
                ));
                cursor_y = strip.bottom + 8.0;
            }

            let specs = inbox_action_spec(i);
            let (pill_rects, pills_bottom) =
                layout_action_pills(inner_left, inner_right, cursor_y, &specs);
            out.entries.extend(pill_rects);
            let meta_top = pills_bottom + 8.0;
            if item.archived_path.is_some() || item.web_clip.is_some() {
                push_open_archived_hit(item, i, inner_left, inner_right, meta_top, &mut out);
            }
            Rect::new(col.left, cy, col.right, meta_top + 28.0)
        } else {
            let lines = item.content.lines().count().clamp(1, 12) as f32;
            let h = 44.0 + lines * 22.0 + if item.web_clip.is_some() { 22.0 } else { 0.0 };
            let row_r = Rect::new(col.left, cy, col.right, cy + h);
            out.entries.push((
                Rect::new(
                    row_r.right - 48.0,
                    row_r.top + 8.0,
                    row_r.right - 16.0,
                    row_r.top + 40.0,
                ),
                Hit::Delete(i),
            ));
            if item.archived_path.is_some() || item.web_clip.is_some() {
                push_open_archived_hit(
                    item,
                    i,
                    inner_left,
                    inner_right,
                    row_r.bottom - 28.0,
                    &mut out,
                );
            }
            row_r
        };

        out.rows.push((i, r));
        cy = r.bottom + 1.0;
    }

    out.card = Rect::new(col.left, card_top, col.right, cy.max(card_top + 1.0));
    out.content_height = cy + s.scroll - area.top + 24.0;
    out.entries.retain(|(r, h)| match h {
        Hit::Refresh
        | Hit::Capture
        | Hit::AiTriage
        | Hit::TabInbox
        | Hit::TabArchived
        | Hit::TargetLibrary
        | Hit::PickTargetSubfolder
        | Hit::ClearTargetSubfolder
        | Hit::QuickInput
        | Hit::QuickSubmit
        | Hit::ApplyAllTriage
        | Hit::DismissTriage => true,
        _ => r.bottom > area.top && r.top < area.bottom,
    });
    out.rows
        .retain(|(_, r)| r.bottom > area.top && r.top < area.bottom);
    out.row_triage_strips
        .retain(|(_, _, r)| r.bottom > area.top && r.top < area.bottom);
    out
}

fn push_open_archived_hit(
    item: &CaptureItem,
    index: usize,
    inner_left: f32,
    inner_right: f32,
    meta_top: f32,
    out: &mut Layout,
) {
    let label_w = 18.0 + text::measure(&derive_title(&item.content), TextStyle::Caption);
    let now = mochi_core::jstime::now_millis();
    let mut meta_x =
        inner_left + text::measure(&relative_time(item.created_at, now), TextStyle::Caption) + 8.0;
    if item.source == "quick-capture" {
        let suffix = mochi_i18n::text("ui.views.inbox.quick_capture_suffix");
        meta_x += text::measure(suffix, TextStyle::Caption) + 8.0;
    }
    meta_x += 12.0;
    if meta_x < inner_right {
        out.entries.push((
            Rect::new(
                meta_x,
                meta_top,
                (meta_x + label_w).min(inner_right),
                meta_top + 16.0,
            ),
            Hit::OpenArchived(index),
        ));
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    s: &mut State,
    lay: &Layout,
    focused: bool,
    now_ms: i64,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rect(area, p.area_main_default);
    let p = &surfaces::material_palette(p);
    let dark = theme::is_dark(p);
    let col = super::super::workspace_ui::column(area, 1120.0);
    let top = col.top - s.scroll;
    paint_header(
        list,
        Rect::new(col.left, top, col.right, col.bottom),
        mochi_i18n::text("ui.views.inbox.title"),
        p,
    );
    let inbox_count = s
        .items
        .iter()
        .filter(|i| i.status == "inbox")
        .count()
        .to_string();
    list.text(
        Rect::new(col.left, top + 44.0, col.right, top + 64.0),
        mochi_i18n::message("ui.views.inbox.summary", &[("count", inbox_count)]),
        TextStyle::Caption,
        p.muted,
    );

    if let Some(r) = lay.rect_of(Hit::AiTriage) {
        let label = if s.triage_running {
            mochi_i18n::text("ui.views.inbox.ai_triage_running")
        } else {
            mochi_i18n::text("ui.views.inbox.ai_triage")
        };
        surfaces::page_button(
            list,
            r,
            Some(Icon::SPARKLES),
            label,
            ButtonTone::AccentSoft,
            s.hover == Some(Hit::AiTriage) || s.triage_running,
            false,
            p,
        );
    }
    if let Some(r) = lay.rect_of(Hit::Refresh) {
        surfaces::page_button(
            list,
            r,
            Some(Icon::REFRESH_CW),
            mochi_i18n::text("ui.views.refresh"),
            ButtonTone::Secondary,
            s.hover == Some(Hit::Refresh),
            false,
            p,
        );
    }
    if let Some(r) = lay.rect_of(Hit::Capture) {
        surfaces::page_button(
            list,
            r,
            Some(Icon::PLUS),
            mochi_i18n::text("ui.views.inbox.capture"),
            ButtonTone::SolidAccent,
            s.hover == Some(Hit::Capture),
            false,
            p,
        );
    }

    if let (Some(a), Some(b)) = (lay.rect_of(Hit::TabInbox), lay.rect_of(Hit::TabArchived)) {
        surfaces::segmented_track(
            list,
            Rect::new(a.left - 2.0, a.top - 2.0, b.right + 2.0, b.bottom + 2.0),
            p,
        );
        for (r, label, tab, hit) in [
            (
                a,
                mochi_i18n::text("ui.views.inbox.tab_inbox"),
                Tab::Inbox,
                Hit::TabInbox,
            ),
            (
                b,
                mochi_i18n::text("ui.views.inbox.tab_archived"),
                Tab::Archived,
                Hit::TabArchived,
            ),
        ] {
            surfaces::segmented_tab(list, r, label, s.tab == tab, s.hover == Some(hit), p);
        }
    }

    if let Some(r) = lay.rect_of(Hit::TargetLibrary) {
        let name = s
            .libraries
            .get(s.target_library)
            .map(|l| l.0.clone())
            .unwrap_or_default();
        if r.left - col.left >= 56.0 {
            list.text_aligned(
                Rect::new((r.left - 64.0).max(col.left), r.top, r.left - 8.0, r.bottom),
                mochi_i18n::text("ui.views.inbox.archive_to"),
                TextStyle::Label,
                p.muted,
                Align::Trailing,
            );
        }
        let hovered = s.hover == Some(Hit::TargetLibrary);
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
            surfaces::CONTROL_RADIUS,
            fill,
            if dark { 0.84 } else { 0.92 },
        );
        list.rounded_border(
            r,
            surfaces::CONTROL_RADIUS,
            surfaces::control_border_color(p, hovered),
        );
        list.text(
            Rect::new(r.left + 8.0, r.top, r.right - 24.0, r.bottom),
            text::ellipsize(&name, TextStyle::Label, (r.width() - 36.0).max(0.0)),
            TextStyle::Label,
            p.foreground,
        );
        list.icon_centered(
            Rect::new(r.right - 22.0, r.top, r.right - 8.0, r.bottom),
            Icon::CHEVRON_DOWN,
            14.0,
            p.muted,
        );
    }

    if let Some(r) = lay.rect_of(Hit::PickTargetSubfolder) {
        let has_sub = s.target_subfolder.is_some();
        let sub_label = s
            .target_subfolder
            .as_ref()
            .map(|(label, _)| label.clone())
            .unwrap_or_else(|| mochi_i18n::text("ui.views.inbox.archive_subfolder").into());
        let hovered = s.hover == Some(Hit::PickTargetSubfolder);
        let (fill, alpha, border, fg) = if has_sub {
            (
                theme::mix(
                    p.accent,
                    if dark { p.surface_elevated } else { 0xffffff },
                    if hovered { 0.22 } else { 0.14 },
                ),
                if dark { 0.90 } else { 0.94 },
                if hovered {
                    p.accent
                } else {
                    theme::mix(p.accent, p.border, 0.50)
                },
                p.accent_text(),
            )
        } else {
            (
                if hovered {
                    theme::mix(
                        p.foreground,
                        if dark { p.surface_elevated } else { 0xffffff },
                        0.06,
                    )
                } else if dark {
                    p.surface_elevated
                } else {
                    0xffffff
                },
                if dark { 0.84 } else { 0.92 },
                surfaces::control_border_color(p, hovered),
                p.foreground,
            )
        };
        list.rounded_rect_alpha(r, surfaces::CONTROL_RADIUS, fill, alpha);
        list.rounded_border(r, surfaces::CONTROL_RADIUS, border);
        list.icon_centered(
            Rect::new(r.left + 8.0, r.top, r.left + 22.0, r.bottom),
            Icon::FOLDER_OPEN,
            14.0,
            if has_sub { p.accent } else { p.muted },
        );
        list.text(
            Rect::new(r.left + 26.0, r.top, r.right - 8.0, r.bottom),
            text::ellipsize(&sub_label, TextStyle::Label, (r.width() - 34.0).max(0.0)),
            TextStyle::Label,
            fg,
        );
    }
    if let Some(r) = lay.rect_of(Hit::ClearTargetSubfolder) {
        surfaces::page_button(
            list,
            r,
            Some(Icon::X),
            "",
            ButtonTone::Secondary,
            s.hover == Some(Hit::ClearTargetSubfolder),
            false,
            p,
        );
    }

    if let Some(r) = lay.rect_of(Hit::QuickInput) {
        surfaces::input_well(
            list,
            r,
            s.quick_focused,
            s.hover == Some(Hit::QuickInput),
            p,
        );
        list.icon_centered(
            Rect::new(r.left + 10.0, r.top, r.left + 26.0, r.bottom),
            Icon::PEN_LINE,
            15.0,
            if s.quick_focused { p.accent } else { p.muted },
        );
        s.quick.paint(
            list,
            Rect::new(r.left + 32.0, r.top + 5.0, r.right - 10.0, r.bottom - 5.0),
            s.quick_focused,
            p,
            surfaces::bare_field_look(0.0, 0.0, None),
        );
    }
    if let Some(r) = lay.rect_of(Hit::QuickSubmit) {
        surfaces::page_button(
            list,
            r,
            Some(Icon::SEND),
            mochi_i18n::text("ui.views.inbox.quick_submit"),
            ButtonTone::SolidAccent,
            s.hover == Some(Hit::QuickSubmit),
            false,
            p,
        );
    }

    if let Some(banner) = lay.triage_banner {
        paint_triage_banner(list, banner, s, lay, p);
    }

    if !s.error.is_empty() {
        let r = Rect::new(
            col.left,
            lay.card.top - 52.0,
            col.right,
            lay.card.top - 12.0,
        );
        list.rounded_rect_alpha(
            r,
            surfaces::CONTROL_RADIUS,
            theme::mix(
                p.danger,
                if dark { p.surface_elevated } else { 0xffffff },
                0.12,
            ),
            if dark { 0.88 } else { 0.94 },
        );
        list.rounded_border(
            r,
            surfaces::CONTROL_RADIUS,
            theme::mix(p.danger, p.border, 0.45),
        );
        list.text(
            Rect::new(r.left + 12.0, r.top, r.right - 12.0, r.bottom),
            text::ellipsize(&s.error, TextStyle::Label, (r.width() - 24.0).max(0.0)),
            TextStyle::Label,
            p.danger,
        );
    }

    let card = lay.card;
    surfaces::section_card(list, card, None, 0.0, p);
    let visible: Vec<CaptureItem> = s.visible().into_iter().cloned().collect();
    if visible.is_empty() {
        paint_empty_state(list, card, s.tab, p);
    }
    for &(i, r) in &lay.rows {
        let Some(item) = visible.get(i) else { continue };
        if i > 0 {
            list.hline(card.left + 1.0, card.right - 1.0, r.top - 1.0, p.border);
        }
        paint_row(list, i, r, item, s, lay, focused, now_ms, p);
    }
    list.pop_clip();
}

fn paint_triage_banner(list: &mut DrawList, banner: Rect, s: &State, lay: &Layout, p: &Palette) {
    let dark = theme::is_dark(p);
    list.elevation(banner, 8.0, Elevation::Card, p);
    list.rounded_rect_alpha(
        banner,
        8.0,
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.16 } else { 0.10 },
        ),
        if dark { 0.86 } else { 0.92 },
    );
    list.rounded_border(banner, 8.0, theme::mix(p.accent, p.border, 0.45));
    list.icon_centered(
        Rect::new(
            banner.left + 12.0,
            banner.top + 8.0,
            banner.left + 28.0,
            banner.top + 38.0,
        ),
        Icon::SPARKLES,
        15.0,
        p.accent,
    );
    let selected_count = s.triage_suggestions.iter().filter(|x| x.selected).count();
    let banner_text = mochi_i18n::message(
        "ui.views.inbox.ai_triage_banner",
        &[("count", s.triage_suggestions.len().to_string())],
    );
    let text_right = lay
        .rect_of(Hit::ApplyAllTriage)
        .filter(|ar| (ar.top - banner.top).abs() < 20.0)
        .map(|ar| ar.left - 10.0)
        .unwrap_or(banner.right - 12.0);
    list.text_run(
        Rect::new(
            banner.left + 34.0,
            banner.top + 8.0,
            text_right,
            banner.top + 38.0,
        ),
        text::ellipsize(
            &banner_text,
            TextStyle::Label,
            (text_right - banner.left - 34.0).max(0.0),
        ),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    if let Some(apply_r) = lay.rect_of(Hit::ApplyAllTriage) {
        let apply_label = mochi_i18n::message(
            "ui.views.inbox.ai_triage_apply_all",
            &[("count", selected_count.to_string())],
        );
        surfaces::page_button(
            list,
            apply_r,
            None,
            &apply_label,
            if selected_count > 0 {
                ButtonTone::SolidAccent
            } else {
                ButtonTone::Muted
            },
            s.hover == Some(Hit::ApplyAllTriage),
            false,
            p,
        );
    }
    if let Some(dismiss_r) = lay.rect_of(Hit::DismissTriage) {
        surfaces::page_button(
            list,
            dismiss_r,
            None,
            mochi_i18n::text("ui.views.inbox.ai_triage_dismiss"),
            ButtonTone::Secondary,
            s.hover == Some(Hit::DismissTriage),
            false,
            p,
        );
    }
}

fn paint_empty_state(list: &mut DrawList, card: Rect, tab: Tab, p: &Palette) {
    let cy = card.top + 56.0;
    let cx = (card.left + card.right) / 2.0;
    let icon_box = Rect::new(cx - 24.0, cy, cx + 24.0, cy + 48.0);
    list.rounded_rect_alpha(
        icon_box,
        10.0,
        p.foreground,
        if theme::is_dark(p) { 0.09 } else { 0.055 },
    );
    list.icon_centered(icon_box, Icon::INBOX, 20.0, p.muted);
    let (title, desc) = if tab == Tab::Inbox {
        (mochi_i18n::text("ui.views.inbox.empty_inbox"), None)
    } else {
        (
            mochi_i18n::text("ui.views.inbox.empty_archived"),
            Some(mochi_i18n::text("ui.views.inbox.empty_archived_hint")),
        )
    };
    list.text_run(
        Rect::new(card.left, cy + 60.0, card.right, cy + 80.0),
        title,
        TextStyle::Label,
        p.foreground,
        Align::Center,
        Emphasis::Bold,
    );
    if let Some(desc) = desc {
        list.text_aligned(
            Rect::new(card.left, cy + 88.0, card.right, cy + 108.0),
            desc,
            TextStyle::Label,
            p.muted,
            Align::Center,
        );
    }
}

fn paint_row(
    list: &mut DrawList,
    i: usize,
    r: Rect,
    item: &CaptureItem,
    s: &mut State,
    lay: &Layout,
    focused: bool,
    now_ms: i64,
    p: &Palette,
) {
    let editing = s.editing.as_ref().is_some_and(|(id, _)| id == &item.id);
    let right_pad = if editing {
        88.0
    } else if s.tab == Tab::Inbox {
        16.0
    } else {
        52.0
    };
    let text_right = (r.right - right_pad).max(r.left + 48.0);

    if editing {
        if let (Some(fr), Some((_, field))) = (lay.rect_of(Hit::EditField), s.editing.as_mut()) {
            surfaces::input_well(list, fr, focused, s.hover == Some(Hit::EditField), p);
            field.paint_multiline_with_look(
                list,
                fr,
                focused,
                p,
                surfaces::bare_field_look(0.0, 0.0, None),
            );
        }
        for (hit, icon, tone) in [
            (Hit::SaveEdit(i), Icon::CHECK, ButtonTone::AccentSoft),
            (Hit::CancelEdit(i), Icon::X, ButtonTone::Secondary),
        ] {
            if let Some(br) = lay.rect_of(hit) {
                surfaces::button(
                    list,
                    br,
                    Some(icon),
                    "",
                    tone,
                    s.hover == Some(hit),
                    false,
                    p,
                );
            }
        }
    } else {
        if let Some(meta) = item.web_clip.as_ref() {
            let label = mochi_i18n::message(
                "ui.views.inbox.web_clip",
                &[
                    ("format", meta.format.to_uppercase()),
                    ("url", meta.url.clone()),
                ],
            );
            list.text(
                Rect::new(r.left + 16.0, r.top + 12.0, text_right, r.top + 28.0),
                text::ellipsize(
                    &label,
                    TextStyle::Caption,
                    (text_right - r.left - 16.0).max(0.0),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
        let mut ly = r.top + 12.0 + if item.web_clip.is_some() { 22.0 } else { 0.0 };
        for line in item.content.lines().take(12) {
            list.text(
                Rect::new(r.left + 16.0, ly, text_right, ly + 22.0),
                text::ellipsize(
                    line,
                    TextStyle::Label,
                    (text_right - r.left - 16.0).max(0.0),
                ),
                TextStyle::Label,
                p.foreground,
            );
            ly += 22.0;
        }
        if s.tab == Tab::Inbox {
            if let Some(&(_, sug_idx, strip)) = lay
                .row_triage_strips
                .iter()
                .find(|(row_i, _, _)| *row_i == i)
            {
                if let Some(sug) = s.triage_suggestions.get(sug_idx) {
                    paint_triage_strip(list, strip, sug_idx, sug, lay, s.hover, p);
                }
            }
            for (hit, icon, label) in inbox_action_spec(i) {
                let Some(br) = lay.rect_of(hit) else { continue };
                let hovered = s.hover == Some(hit);
                let tone = if matches!(hit, Hit::Delete(_)) && hovered {
                    ButtonTone::DangerSoft
                } else {
                    ButtonTone::Secondary
                };
                surfaces::button(list, br, Some(icon), label, tone, hovered, false, p);
            }
        } else if let Some(br) = lay.rect_of(Hit::Delete(i)) {
            surfaces::button(
                list,
                br,
                Some(Icon::TRASH2),
                "",
                ButtonTone::DangerSoft,
                s.hover == Some(Hit::Delete(i)),
                false,
                p,
            );
        }
    }

    let meta_y = r.bottom - 28.0;
    let when = relative_time(item.created_at, now_ms);
    let mut mx = r.left + 16.0;
    list.text(
        Rect::new(mx, meta_y, r.right - 16.0, meta_y + 16.0),
        when.clone(),
        TextStyle::Caption,
        p.muted,
    );
    mx += text::measure(&when, TextStyle::Caption) + 8.0;
    if item.source == "quick-capture" {
        let suffix = mochi_i18n::text("ui.views.inbox.quick_capture_suffix");
        list.text(
            Rect::new(mx, meta_y, r.right - 16.0, meta_y + 16.0),
            suffix,
            TextStyle::Caption,
            p.muted,
        );
        mx += text::measure(suffix, TextStyle::Caption) + 8.0;
    }
    if let Some(a) = lay.rect_of(Hit::OpenArchived(i)) {
        list.text(
            Rect::new(mx, meta_y, mx + 8.0, meta_y + 16.0),
            "·",
            TextStyle::Caption,
            p.muted,
        );
        list.icon_centered(
            Rect::new(a.left, a.top, a.left + 14.0, a.bottom),
            Icon::ARCHIVE_RESTORE,
            14.0,
            p.accent,
        );
        list.text(
            Rect::new(a.left + 18.0, a.top, a.right, a.bottom),
            text::ellipsize(
                &derive_title(&item.content),
                TextStyle::Caption,
                (a.width() - 18.0).max(0.0),
            ),
            TextStyle::Caption,
            p.accent,
        );
    }
}

fn paint_triage_strip(
    list: &mut DrawList,
    strip: Rect,
    sug_idx: usize,
    sug: &TriageSuggestion,
    lay: &Layout,
    hover: Option<Hit>,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    list.rounded_rect_alpha(
        strip,
        7.0,
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.14 } else { 0.08 },
        ),
        if dark { 0.80 } else { 0.88 },
    );
    list.rounded_border(strip, 7.0, theme::mix(p.accent, p.border, 0.38));

    if let Some(cb) = lay.rect_of(Hit::ToggleTriage(sug_idx)) {
        let box_r = Rect::new(cb.left + 2.0, cb.top + 2.0, cb.right - 2.0, cb.bottom - 2.0);
        surfaces::accent_checkbox(
            list,
            box_r,
            sug.selected,
            hover == Some(Hit::ToggleTriage(sug_idx)),
            p,
        );
    }

    let apply_r = lay.rect_of(Hit::ApplyOneTriage(sug_idx));
    let target_label = triage_target_label(&sug.target);
    let stacked = strip.height() > 44.0;
    let first_right = if stacked {
        strip.right - 10.0
    } else {
        apply_r.map(|r| r.left - 10.0).unwrap_or(strip.right - 10.0)
    };

    list.icon_centered(
        Rect::new(
            strip.left + 32.0,
            strip.top + 8.0,
            strip.left + 46.0,
            strip.top + 28.0,
        ),
        triage_target_icon(&sug.target),
        13.0,
        p.accent,
    );
    if stacked {
        list.text_run(
            Rect::new(
                strip.left + 50.0,
                strip.top + 8.0,
                first_right,
                strip.top + 28.0,
            ),
            text::ellipsize(
                &target_label,
                TextStyle::Caption,
                (first_right - strip.left - 50.0).max(0.0),
            ),
            TextStyle::Caption,
            p.accent,
            Align::Leading,
            Emphasis::Bold,
        );
        let reason_right = apply_r.map(|r| r.left - 8.0).unwrap_or(strip.right - 10.0);
        if !sug.reason.is_empty() && reason_right > strip.left + 32.0 {
            list.text(
                Rect::new(
                    strip.left + 32.0,
                    strip.bottom - 28.0,
                    reason_right,
                    strip.bottom - 8.0,
                ),
                text::ellipsize(
                    &sug.reason,
                    TextStyle::Caption,
                    (reason_right - strip.left - 32.0).max(0.0),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
    } else {
        let combined = if sug.reason.is_empty() {
            target_label
        } else {
            format!("{target_label}  ·  {}", sug.reason)
        };
        list.text_run(
            Rect::new(
                strip.left + 50.0,
                strip.top + 8.0,
                first_right,
                strip.bottom - 8.0,
            ),
            text::ellipsize(
                &combined,
                TextStyle::Caption,
                (first_right - strip.left - 50.0).max(0.0),
            ),
            TextStyle::Caption,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
    }

    if let Some(ar) = apply_r {
        surfaces::button(
            list,
            ar,
            None,
            mochi_i18n::text("ui.views.inbox.ai_triage_apply_one"),
            ButtonTone::AccentSoft,
            hover == Some(Hit::ApplyOneTriage(sug_idx)),
            false,
            p,
        );
    }
}

#[cfg(test)]
mod tests;
