//! 设置 → 云同步页面的布局与绘制。
//!
//! 一次遍历同时完成绘制和命中区域计算，避免两份几何代码互相漂移。
//! 页面内容随连接阶段变化：连接服务器 → 创建或加入保险库 → 同步状态与选项。
use crate::cloud_sync_runtime::{Activity, Snapshot, Stage};
use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::text_diff::DiffLineKind;
use mochi_sync::engine::Phase;

use super::draw::{DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::Palette;
use super::widgets::{FieldLook, TextField};
use super::workspace_ui;

pub const FIELD_COUNT: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Url = 0,
    Token = 1,
    DeviceName = 2,
    Secret = 3,
    Interval = 4,
    MaxSize = 5,
    Passphrase = 6,
}

impl Field {
    pub const ALL: [Field; FIELD_COUNT] = [
        Field::Url,
        Field::Token,
        Field::DeviceName,
        Field::Secret,
        Field::Interval,
        Field::MaxSize,
        Field::Passphrase,
    ];

    pub fn masked(self) -> bool {
        matches!(self, Field::Passphrase)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Field(Field),
    Connect,
    CreateVault,
    Join,
    StartPairing,
    CancelPairing,
    ClaimPairing(String),
    ApprovePairing(String),
    RejectPairing(String),
    CopyWords,
    ExportRecoveryCard,
    ConfirmWords,
    SyncNow,
    TogglePause,
    Resync,
    FolderCheck(usize),
    FolderExpand(usize),
    SaveOptions,
    CompareConflict(i64),
    ResolveKeepCurrent(i64),
    ResolveUseCopy(i64),
    OpenConflict(String),
    DismissConflict(i64),
    ToggleTrash,
    RestoreTrash(String),
    RefreshDevices,
    RevokeDevice(String),
    IssueToken,
    CopyToken,
    DismissToken,
    SetPassphrase,
    RemovePassphrase,
    RegenerateRecovery,
    Disconnect,
    ResetLocalBinding,
    DismissNotice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictPreview {
    pub conflict_id: i64,
    pub summary: String,
    pub lines: Vec<(DiffLineKind, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tri {
    Checked,
    Partial,
    Unchecked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub state: Tri,
}

pub struct View<'a> {
    pub snapshot: &'a Snapshot,
    pub fields: &'a mut [TextField; FIELD_COUNT],
    pub focus: Option<Field>,
    pub folders: &'a [FolderRow],
    pub hover: Option<&'a Hit>,
    pub conflict_preview: Option<&'a ConflictPreview>,
    pub trash_expanded: bool,
    /// 撤销设备前的二次确认。
    pub confirm_revoke: Option<&'a str>,
    pub confirm_disconnect: bool,
    pub now_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub hits: Vec<(Rect, Hit)>,
    pub fields: Vec<(Field, Rect)>,
    pub body: Rect,
    pub content_height: f32,
    pub scrollbar_track: Rect,
    pub scrollbar_thumb: Rect,
}

impl Layout {
    pub fn scrollbar_hotzone(&self) -> Rect {
        super::settings::scrollbar_hotzone(self.scrollbar_track)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if !self.body.contains(x, y) {
            return None;
        }
        HitList::new(&self.hits)
            .last_at(x, y)
            .map(|(_, hit)| hit.clone())
    }

    pub fn field_rect(&self, field: Field) -> Option<Rect> {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, rect)| *rect)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

const PAD: f32 = 28.0;
const MAX_WIDTH: f32 = 720.0;
const FIELD_HEIGHT: f32 = 34.0;
const BUTTON_HEIGHT: f32 = 32.0;

struct Builder<'l, 'p> {
    list: &'l mut DrawList,
    p: &'p Palette,
    body: Rect,
    left: f32,
    right: f32,
    y: f32,
    top: f32,
    layout: Layout,
    hover: Option<Hit>,
}

impl Builder<'_, '_> {
    fn visible(&self, rect: Rect) -> bool {
        rect.bottom > self.body.top && rect.top < self.body.bottom
    }

    fn hit(&mut self, rect: Rect, hit: Hit) {
        if self.visible(rect) {
            self.layout.hits.push((rect, hit));
        }
    }

    fn gap(&mut self, h: f32) {
        self.y += h;
    }

    fn heading(&mut self, key: &str) {
        self.gap(18.0);
        let rect = Rect::new(self.left, self.y, self.right, self.y + 26.0);
        self.list.text(
            rect,
            mochi_i18n::text(key),
            TextStyle::Title,
            self.p.foreground,
        );
        self.y += 30.0;
        self.list
            .hline(self.left, self.right, self.y - 2.0, self.p.border);
        self.gap(8.0);
    }

    fn paragraph(&mut self, value: &str, style: TextStyle, color: u32) {
        let width = self.right - self.left;
        let line = style.line_height() + 2.0;
        for row in wrap(value, style, width) {
            let rect = Rect::new(self.left, self.y, self.right, self.y + line);
            if self.visible(rect) {
                self.list.text(rect, row, style, color);
            }
            self.y += line;
        }
        self.gap(4.0);
    }

    fn label(&mut self, key: &str) {
        let rect = Rect::new(self.left, self.y, self.right, self.y + 22.0);
        self.list.text(
            rect,
            mochi_i18n::text(key),
            TextStyle::Label,
            self.p.foreground,
        );
        self.y += 24.0;
    }

    fn field(&mut self, field: Field, view: &mut View, width: Option<f32>) {
        let right = width.map_or(self.right, |w| (self.left + w).min(self.right));
        let rect = Rect::new(self.left, self.y, right, self.y + FIELD_HEIGHT);
        let focused = view.focus == Some(field);
        let input = &mut view.fields[field as usize];
        if self.visible(rect) {
            if field.masked() {
                input.paint_masked(self.list, rect, focused, self.p, FieldLook::dialog(self.p));
            } else {
                input.paint(self.list, rect, focused, self.p, FieldLook::dialog(self.p));
            }
        }
        self.layout.fields.push((field, rect));
        self.hit(rect, Hit::Field(field));
        self.y += FIELD_HEIGHT + 10.0;
    }

    /// 一行按钮，从左往右排。`kind`: 0 普通，1 主要，2 危险。
    fn buttons(&mut self, buttons: &[(String, Hit, u8)]) {
        let mut x = self.left;
        for (label, hit, kind) in buttons {
            let width = (text::measure(label, TextStyle::Label) + 32.0).max(88.0);
            if x + width > self.right && x > self.left {
                x = self.left;
                self.y += BUTTON_HEIGHT + 8.0;
            }
            let rect = Rect::new(x, self.y, x + width, self.y + BUTTON_HEIGHT);
            if self.visible(rect) {
                let hovered = self.hover.as_ref() == Some(hit);
                if *kind == 2 {
                    workspace_ui::danger_button(self.list, rect, label, None, hovered, self.p);
                } else {
                    workspace_ui::button(self.list, rect, label, None, *kind == 1, hovered, self.p);
                }
            }
            self.hit(rect, hit.clone());
            x += width + 10.0;
        }
        self.y += BUTTON_HEIGHT + 10.0;
    }

    /// 带图标和一行文字的状态条。
    fn banner(&mut self, icon: Icon, value: &str, color: u32) {
        let width = self.right - self.left - 44.0;
        let lines = wrap(value, TextStyle::Label, width);
        let line = TextStyle::Label.line_height() + 2.0;
        let height = (lines.len() as f32 * line + 20.0).max(44.0);
        let rect = Rect::new(self.left, self.y, self.right, self.y + height);
        if self.visible(rect) {
            self.list
                .rounded_rect(rect, super::theme::RADIUS_CONTROL, self.p.surface_muted);
            self.list
                .rounded_border(rect, super::theme::RADIUS_CONTROL, self.p.border);
            self.list.icon_centered(
                Rect::new(
                    rect.left + 10.0,
                    rect.top + 10.0,
                    rect.left + 34.0,
                    rect.top + 34.0,
                ),
                icon,
                18.0,
                color,
            );
            let mut y = rect.top + 10.0 + (24.0 - line) / 2.0;
            for row in lines {
                self.list.text(
                    Rect::new(rect.left + 44.0, y, rect.right - 12.0, y + line),
                    row,
                    TextStyle::Label,
                    self.p.foreground,
                );
                y += line;
            }
        }
        self.y += height + 10.0;
    }
}

/// 绘制整个页面并返回命中区域。
pub fn paint(list: &mut DrawList, area: Rect, scroll: f32, view: &mut View, p: &Palette) -> Layout {
    let width = (area.width() - PAD * 2.0).clamp(0.0, MAX_WIDTH);
    let left = area.left + PAD;
    let mut b = Builder {
        list,
        p,
        body: area,
        left,
        right: left + width,
        y: area.top + 8.0 - scroll,
        top: area.top + 8.0 - scroll,
        layout: Layout {
            body: area,
            ..Layout::default()
        },
        hover: view.hover.cloned(),
    };
    b.list.push_clip(area);
    if let Some(notice) = &view.snapshot.notice {
        let color = if notice.error { p.danger } else { p.accent };
        let icon = if notice.error {
            Icon::ALERT_CIRCLE
        } else {
            Icon::CHECK
        };
        let top = b.y;
        b.banner(icon, &notice.text, color);
        let close = Rect::new(b.right - 30.0, top + 8.0, b.right - 6.0, top + 32.0);
        if b.visible(close) {
            b.list.icon_centered(close, Icon::X, 14.0, p.muted);
        }
        b.hit(close, Hit::DismissNotice);
    }

    let busy = view
        .snapshot
        .activity
        .is_some_and(|a| a != Activity::Syncing);
    if let Some(activity) = view.snapshot.activity.filter(|_| busy) {
        let key = match activity {
            Activity::Connecting => "cloud_sync.activity.connecting",
            Activity::CreatingVault => "cloud_sync.activity.creating_vault",
            Activity::Joining => "cloud_sync.activity.joining",
            _ => "cloud_sync.activity.working",
        };
        b.banner(Icon::REFRESH_CW, mochi_i18n::text(key), p.accent);
    }

    match &view.snapshot.stage {
        Stage::Loading => b.paragraph(
            mochi_i18n::text("cloud_sync.loading"),
            TextStyle::Label,
            p.muted,
        ),
        Stage::Locked => b.banner(Icon::INFO, mochi_i18n::text("cloud_sync.locked"), p.muted),
        Stage::Failed(error) => {
            b.banner(
                Icon::ALERT_TRIANGLE,
                &mochi_i18n::message("cloud_sync.failed", &[("error", error.clone())]),
                p.danger,
            );
            if view.snapshot.can_reset_local {
                b.paragraph(
                    mochi_i18n::text("cloud_sync.failed.rebind_help"),
                    TextStyle::Caption,
                    p.muted,
                );
                b.gap(4.0);
                b.buttons(&[(
                    mochi_i18n::text("cloud_sync.failed.rebind").into(),
                    Hit::ResetLocalBinding,
                    1,
                )]);
            }
        }
        Stage::NotConnected => connect_section(&mut b, view),
        Stage::NeedsVault => vault_section(&mut b, view),
        Stage::Ready => {
            if let Some(words) = &view.snapshot.recovery_words {
                recovery_section(&mut b, words);
            } else {
                ready_sections(&mut b, view);
            }
        }
    }
    b.gap(24.0);
    b.layout.content_height = b.y - b.top + 8.0;
    (b.layout.scrollbar_track, b.layout.scrollbar_thumb) =
        super::settings::scrollbar_for(area, b.layout.content_height, scroll);
    if !b.layout.scrollbar_track.is_empty() {
        b.list
            .rect_alpha(b.layout.scrollbar_track, p.foreground, 0.06);
        b.list.rect_alpha(b.layout.scrollbar_thumb, p.muted, 0.55);
    }
    b.list.pop_clip();
    b.layout
}

fn connect_section(b: &mut Builder, view: &mut View) {
    b.heading("cloud_sync.connect.title");
    b.label("cloud_sync.connect.url");
    b.field(Field::Url, view, None);
    b.label("cloud_sync.connect.token");
    b.field(Field::Token, view, None);
    b.label("cloud_sync.connect.device_name");
    b.field(Field::DeviceName, view, Some(320.0));
    b.buttons(&[(
        mochi_i18n::text("cloud_sync.connect.button").into(),
        Hit::Connect,
        1,
    )]);
}

fn format_sas(sas: &str) -> String {
    if sas.len() == 6 {
        format!("{} {}", &sas[..3], &sas[3..])
    } else {
        sas.to_owned()
    }
}

fn vault_section(b: &mut Builder, view: &mut View) {
    b.heading("cloud_sync.vault.title");
    b.paragraph(
        &mochi_i18n::message(
            "cloud_sync.vault.connected_to",
            &[
                ("server", view.snapshot.server_url.clone()),
                ("device", view.snapshot.device_name.clone()),
            ],
        ),
        TextStyle::Label,
        b.p.foreground,
    );
    if view.snapshot.vaults_exist {
        if let Some(pairing) = &view.snapshot.outgoing_pairing {
            let text = match &pairing.sas {
                Some(sas) => mochi_i18n::message(
                    "cloud_sync.pairing.outgoing_sas",
                    &[("code", format_sas(sas))],
                ),
                None => mochi_i18n::text("cloud_sync.pairing.outgoing_waiting").into(),
            };
            b.banner(Icon::SHIELD, &text, b.p.accent);
            b.buttons(&[(
                mochi_i18n::text("cloud_sync.pairing.cancel").into(),
                Hit::CancelPairing,
                0,
            )]);
        } else {
            b.label("cloud_sync.vault.secret");
            b.field(Field::Secret, view, None);
            b.buttons(&[(
                mochi_i18n::text("cloud_sync.vault.join").into(),
                Hit::Join,
                1,
            )]);
            b.gap(6.0);
            b.buttons(&[
                (
                    mochi_i18n::text("cloud_sync.pairing.start").into(),
                    Hit::StartPairing,
                    0,
                ),
                (
                    mochi_i18n::text("cloud_sync.vault.create").into(),
                    Hit::CreateVault,
                    0,
                ),
            ]);
        }
    } else {
        b.buttons(&[(
            mochi_i18n::text("cloud_sync.vault.create").into(),
            Hit::CreateVault,
            1,
        )]);
    }
    b.gap(8.0);
    disconnect_button(b, view);
}

fn recovery_section(b: &mut Builder, words: &str) {
    b.heading("cloud_sync.recovery.title");
    b.banner(
        Icon::SHIELD,
        mochi_i18n::text("cloud_sync.recovery.warning"),
        b.p.warning,
    );
    let list: Vec<&str> = words.split_whitespace().collect();
    let columns = if b.right - b.left > 520.0 { 4 } else { 3 };
    let cell_width = (b.right - b.left) / columns as f32;
    let rows = list.len().div_ceil(columns);
    let card = Rect::new(b.left, b.y, b.right, b.y + rows as f32 * 30.0 + 20.0);
    if b.visible(card) {
        b.list
            .rounded_rect(card, super::theme::RADIUS_CONTROL, b.p.surface_elevated);
        b.list
            .rounded_border(card, super::theme::RADIUS_CONTROL, b.p.border);
    }
    for (index, word) in list.iter().enumerate() {
        // 按列从上到下编号，便于对照抄写。
        let column = index / rows;
        let row = index % rows;
        let x = b.left + 14.0 + column as f32 * cell_width;
        let y = card.top + 10.0 + row as f32 * 30.0;
        let rect = Rect::new(x, y, x + cell_width - 14.0, y + 28.0);
        if b.visible(rect) {
            b.list.text(
                Rect::new(rect.left, rect.top, rect.left + 28.0, rect.bottom),
                format!("{}.", index + 1),
                TextStyle::Caption,
                b.p.muted,
            );
            b.list.text(
                Rect::new(rect.left + 30.0, rect.top, rect.right, rect.bottom),
                (*word).to_owned(),
                TextStyle::Label,
                b.p.foreground,
            );
        }
    }
    b.y = card.bottom + 12.0;
    b.buttons(&[
        (
            mochi_i18n::text("cloud_sync.recovery.copy").into(),
            Hit::CopyWords,
            0,
        ),
        (
            mochi_i18n::text("cloud_sync.recovery.export_card").into(),
            Hit::ExportRecoveryCard,
            0,
        ),
        (
            mochi_i18n::text("cloud_sync.recovery.confirm").into(),
            Hit::ConfirmWords,
            1,
        ),
    ]);
}

fn ready_sections(b: &mut Builder, view: &mut View) {
    let s = view.snapshot;
    let p = b.p;
    b.heading("cloud_sync.status.title");
    let (icon, color, status) = if s.activity == Some(Activity::Syncing) {
        let detail = s.progress.map(|progress| {
            let key = match progress.phase {
                Phase::Pulling => "cloud_sync.status.pulling",
                Phase::Applying => "cloud_sync.status.applying",
                Phase::Uploading => "cloud_sync.status.uploading",
                Phase::Committing => "cloud_sync.status.committing",
            };
            mochi_i18n::message(
                key,
                &[
                    ("done", progress.done.to_string()),
                    ("total", progress.total.to_string()),
                ],
            )
        });
        (
            Icon::REFRESH_CW,
            p.accent,
            detail.unwrap_or_else(|| mochi_i18n::text("cloud_sync.status.syncing").into()),
        )
    } else if s.rollback {
        (
            Icon::ALERT_TRIANGLE,
            p.danger,
            mochi_i18n::text("cloud_sync.error.rollback").into(),
        )
    } else if let Some(error) = &s.last_error {
        (
            Icon::ALERT_CIRCLE,
            p.danger,
            mochi_i18n::message("cloud_sync.status.failed", &[("error", error.clone())]),
        )
    } else if s.paused {
        (
            Icon::PAUSE,
            p.muted,
            mochi_i18n::text("cloud_sync.status.paused").into(),
        )
    } else if let Some(ms) = s.last_success_ms {
        (
            Icon::CHECK,
            p.accent,
            mochi_i18n::message(
                "cloud_sync.status.synced",
                &[("time", format_time(ms, view.now_ms))],
            ),
        )
    } else {
        (
            Icon::CLOCK,
            p.muted,
            mochi_i18n::text("cloud_sync.status.never").into(),
        )
    };
    b.banner(icon, &status, color);
    let mut facts = vec![mochi_i18n::message(
        "cloud_sync.status.server",
        &[
            ("server", s.server_url.clone()),
            ("device", s.device_name.clone()),
        ],
    )];
    if s.pending_remote > 0 {
        facts.push(mochi_i18n::message(
            "cloud_sync.status.pending_remote",
            &[("count", s.pending_remote.to_string())],
        ));
    }
    if s.deferred > 0 {
        facts.push(mochi_i18n::message(
            "cloud_sync.status.deferred",
            &[("count", s.deferred.to_string())],
        ));
    }
    if let (Some(next), false, None) = (s.next_run_ms, s.paused, s.activity) {
        facts.push(mochi_i18n::message(
            "cloud_sync.status.next",
            &[("time", format_time(next, view.now_ms))],
        ));
    }
    for fact in facts {
        b.paragraph(&fact, TextStyle::Caption, p.muted);
    }
    for note in s.notes.iter().take(5) {
        b.paragraph(&format!("· {note}"), TextStyle::Caption, p.muted);
    }
    let pause_label = if s.paused {
        "cloud_sync.status.resume"
    } else {
        "cloud_sync.status.pause"
    };
    let mut buttons = vec![
        (
            mochi_i18n::text("cloud_sync.status.sync_now").into(),
            Hit::SyncNow,
            1,
        ),
        (mochi_i18n::text(pause_label).into(), Hit::TogglePause, 0),
    ];
    if s.rollback {
        buttons.push((
            mochi_i18n::text("cloud_sync.status.resync").into(),
            Hit::Resync,
            2,
        ));
    }
    b.buttons(&buttons);
    if s.rollback {
        b.paragraph(
            mochi_i18n::text("cloud_sync.status.resync_help"),
            TextStyle::Caption,
            p.muted,
        );
    }

    // 同步内容
    b.heading("cloud_sync.folders.title");
    if view.folders.is_empty() {
        b.paragraph(
            mochi_i18n::text("cloud_sync.folders.empty"),
            TextStyle::Caption,
            p.muted,
        );
    }
    for (index, row) in view.folders.iter().enumerate() {
        let rect = Rect::new(b.left, b.y, b.right, b.y + 28.0);
        let indent = row.depth as f32 * 20.0;
        let chevron = Rect::new(
            rect.left + indent,
            rect.top + 4.0,
            rect.left + indent + 20.0,
            rect.bottom - 4.0,
        );
        let check = Rect::new(
            chevron.right + 4.0,
            rect.top + 6.0,
            chevron.right + 20.0,
            rect.top + 22.0,
        );
        if b.visible(rect) {
            if b.hover.as_ref() == Some(&Hit::FolderCheck(index)) {
                b.list
                    .rounded_rect(rect, super::theme::RADIUS_SMALL, p.hover_background());
            }
            if row.has_children {
                let icon = if row.expanded {
                    Icon::CHEVRON_DOWN
                } else {
                    Icon::CHEVRON_RIGHT
                };
                b.list.icon_centered(chevron, icon, 14.0, p.muted);
            }
            match row.state {
                Tri::Checked => b.list.checkbox(check, true, p),
                Tri::Unchecked => b.list.checkbox(check, false, p),
                Tri::Partial => {
                    b.list
                        .rounded_rect(check, super::theme::RADIUS_SMALL, p.accent);
                    b.list
                        .icon_centered(check, Icon::MINUS, 12.0, p.accent_foreground);
                }
            }
            b.list.icon_centered(
                Rect::new(
                    check.right + 6.0,
                    rect.top + 4.0,
                    check.right + 26.0,
                    rect.bottom - 4.0,
                ),
                Icon::FOLDER,
                15.0,
                p.muted,
            );
            b.list.text(
                Rect::new(check.right + 30.0, rect.top, rect.right - 8.0, rect.bottom),
                text::ellipsize(
                    &row.name,
                    TextStyle::Label,
                    (rect.right - check.right - 40.0).max(0.0),
                ),
                TextStyle::Label,
                if row.state == Tri::Unchecked {
                    p.muted
                } else {
                    p.foreground
                },
            );
        }
        if row.has_children {
            b.hit(chevron, Hit::FolderExpand(index));
        }
        b.hit(
            Rect::new(chevron.right, rect.top, rect.right, rect.bottom),
            Hit::FolderCheck(index),
        );
        b.y += 30.0;
    }

    // 选项
    b.heading("cloud_sync.options.title");
    b.label("cloud_sync.options.interval");
    b.field(Field::Interval, view, Some(160.0));
    b.label("cloud_sync.options.max_size");
    b.field(Field::MaxSize, view, Some(160.0));
    b.buttons(&[(
        mochi_i18n::text("cloud_sync.options.save").into(),
        Hit::SaveOptions,
        0,
    )]);

    // 冲突
    if !s.conflicts.is_empty() {
        b.heading("cloud_sync.conflicts.title");
        for conflict in s.conflicts.iter().take(20) {
            b.paragraph(
                &mochi_i18n::message(
                    "cloud_sync.conflicts.row",
                    &[
                        ("path", conflict.path.clone()),
                        ("copy", conflict.copy_path.clone()),
                        ("time", format_time(conflict.created_ms, view.now_ms)),
                    ],
                ),
                TextStyle::Label,
                p.foreground,
            );
            let showing_diff = view
                .conflict_preview
                .is_some_and(|cp| cp.conflict_id == conflict.id);
            b.buttons(&[
                (
                    mochi_i18n::text(if showing_diff {
                        "cloud_sync.conflicts.hide_diff"
                    } else {
                        "cloud_sync.conflicts.compare"
                    })
                    .into(),
                    Hit::CompareConflict(conflict.id),
                    0,
                ),
                (
                    mochi_i18n::text("cloud_sync.conflicts.keep_current").into(),
                    Hit::ResolveKeepCurrent(conflict.id),
                    1,
                ),
                (
                    mochi_i18n::text("cloud_sync.conflicts.use_copy").into(),
                    Hit::ResolveUseCopy(conflict.id),
                    0,
                ),
                (
                    mochi_i18n::text("cloud_sync.conflicts.open").into(),
                    Hit::OpenConflict(conflict.copy_path.clone()),
                    0,
                ),
                (
                    mochi_i18n::text("cloud_sync.conflicts.dismiss").into(),
                    Hit::DismissConflict(conflict.id),
                    0,
                ),
            ]);
            if let Some(preview) = view
                .conflict_preview
                .filter(|cp| cp.conflict_id == conflict.id)
            {
                b.paragraph(&preview.summary, TextStyle::Caption, p.muted);
                if !preview.lines.is_empty() {
                    paint_diff_preview(b, preview);
                }
            }
        }
    }

    // 设备
    b.heading("cloud_sync.devices.title");
    for pairing in &s.incoming_pairings {
        b.paragraph(
            &mochi_i18n::message(
                "cloud_sync.pairing.incoming_row",
                &[
                    ("name", pairing.device_name.clone()),
                    ("key", pairing.fingerprint.clone()),
                ],
            ),
            TextStyle::Label,
            p.foreground,
        );
        if pairing.state == "claimed" {
            if let Some(sas) = &pairing.sas {
                b.banner(
                    Icon::SHIELD,
                    &mochi_i18n::message(
                        "cloud_sync.pairing.incoming_sas",
                        &[("code", format_sas(sas))],
                    ),
                    p.accent,
                );
            }
            b.buttons(&[
                (
                    mochi_i18n::text("cloud_sync.pairing.approve").into(),
                    Hit::ApprovePairing(pairing.id.clone()),
                    1,
                ),
                (
                    mochi_i18n::text("cloud_sync.pairing.reject").into(),
                    Hit::RejectPairing(pairing.id.clone()),
                    2,
                ),
            ]);
        } else {
            b.buttons(&[
                (
                    mochi_i18n::text("cloud_sync.pairing.claim").into(),
                    Hit::ClaimPairing(pairing.id.clone()),
                    1,
                ),
                (
                    mochi_i18n::text("cloud_sync.pairing.reject").into(),
                    Hit::RejectPairing(pairing.id.clone()),
                    0,
                ),
            ]);
        }
    }
    if s.devices.is_empty() {
        b.paragraph(
            mochi_i18n::text("cloud_sync.devices.not_loaded"),
            TextStyle::Caption,
            p.muted,
        );
    }
    for device in &s.devices {
        let mut line = mochi_i18n::message(
            "cloud_sync.devices.row",
            &[
                ("name", device.name.clone()),
                ("key", device.fingerprint.clone()),
                ("time", format_time(device.last_seen * 1000, view.now_ms)),
            ],
        );
        if device.this_device {
            line.push_str(mochi_i18n::text("cloud_sync.devices.this_device"));
        } else if !device.verified {
            line.push_str(mochi_i18n::text("cloud_sync.devices.unverified"));
        }
        b.paragraph(&line, TextStyle::Label, p.foreground);
        if !device.this_device {
            let confirming = view.confirm_revoke == Some(device.id.as_str());
            let key = if confirming {
                "cloud_sync.devices.revoke_confirm"
            } else {
                "cloud_sync.devices.revoke"
            };
            b.buttons(&[(
                mochi_i18n::text(key).into(),
                Hit::RevokeDevice(device.id.clone()),
                2,
            )]);
        }
    }
    if let Some(token) = &s.issued_token {
        b.paragraph(
            &mochi_i18n::message("cloud_sync.devices.token", &[("token", token.clone())]),
            TextStyle::Label,
            p.foreground,
        );
        b.buttons(&[
            (
                mochi_i18n::text("cloud_sync.devices.copy_token").into(),
                Hit::CopyToken,
                0,
            ),
            (
                mochi_i18n::text("cloud_sync.devices.hide_token").into(),
                Hit::DismissToken,
                0,
            ),
        ]);
    }
    b.buttons(&[
        (
            mochi_i18n::text("cloud_sync.devices.issue_token").into(),
            Hit::IssueToken,
            0,
        ),
        (
            mochi_i18n::text("cloud_sync.devices.refresh").into(),
            Hit::RefreshDevices,
            0,
        ),
    ]);

    // 恢复方式
    b.heading("cloud_sync.keys.title");
    b.paragraph(
        mochi_i18n::text("cloud_sync.keys.help"),
        TextStyle::Caption,
        p.muted,
    );
    b.label("cloud_sync.keys.passphrase");
    b.field(Field::Passphrase, view, Some(360.0));
    b.buttons(&[
        (
            mochi_i18n::text("cloud_sync.keys.set_passphrase").into(),
            Hit::SetPassphrase,
            0,
        ),
        (
            mochi_i18n::text("cloud_sync.keys.remove_passphrase").into(),
            Hit::RemovePassphrase,
            0,
        ),
        (
            mochi_i18n::text("cloud_sync.keys.regenerate").into(),
            Hit::RegenerateRecovery,
            0,
        ),
    ]);

    // 同步隔离回收站
    if !s.trash_items.is_empty() {
        b.heading("cloud_sync.trash.title");
        let label = mochi_i18n::message(
            if view.trash_expanded {
                "cloud_sync.trash.hide"
            } else {
                "cloud_sync.trash.show"
            },
            &[("count", s.trash_items.len().to_string())],
        );
        b.buttons(&[(label, Hit::ToggleTrash, 0)]);
        if view.trash_expanded {
            for item in s.trash_items.iter().take(30) {
                b.paragraph(
                    &mochi_i18n::message(
                        "cloud_sync.trash.row",
                        &[
                            ("path", item.original_path.clone()),
                            ("time", item.deleted_at.clone()),
                        ],
                    ),
                    TextStyle::Caption,
                    p.foreground,
                );
                b.buttons(&[(
                    mochi_i18n::text("cloud_sync.trash.restore").into(),
                    Hit::RestoreTrash(item.id.clone()),
                    0,
                )]);
            }
        }
    }

    b.gap(8.0);
    disconnect_button(b, view);
}

fn paint_diff_preview(b: &mut Builder, preview: &ConflictPreview) {
    let p = b.p;
    let inner_w = (b.right - b.left - 24.0).max(80.0);
    let line_h = TextStyle::Mono.line_height() + 2.0;
    let mut wrapped: Vec<(u32, String)> = Vec::new();
    for (kind, text) in &preview.lines {
        let color = match kind {
            DiffLineKind::Added => p.accent,
            DiffLineKind::Removed => p.danger,
            DiffLineKind::HunkHeader => p.muted,
            DiffLineKind::Context => p.foreground,
        };
        for row in wrap(text, TextStyle::Mono, inner_w) {
            wrapped.push((color, row));
        }
    }
    if wrapped.is_empty() {
        return;
    }
    let height = wrapped.len() as f32 * line_h + 16.0;
    let rect = Rect::new(b.left, b.y, b.right, b.y + height);
    if b.visible(rect) {
        b.list
            .rounded_rect(rect, super::theme::RADIUS_CONTROL, p.surface_muted);
        b.list
            .rounded_border(rect, super::theme::RADIUS_CONTROL, p.border);
        let mut y = rect.top + 8.0;
        for (color, row) in wrapped {
            let line_rect = Rect::new(rect.left + 12.0, y, rect.right - 12.0, y + line_h);
            if b.visible(line_rect) {
                b.list.text(line_rect, row, TextStyle::Mono, color);
            }
            y += line_h;
        }
    }
    b.y = rect.bottom + 10.0;
}

fn disconnect_button(b: &mut Builder, view: &View) {
    let key = if view.confirm_disconnect {
        "cloud_sync.disconnect_confirm"
    } else {
        "cloud_sync.disconnect"
    };
    if view.confirm_disconnect {
        b.paragraph(
            mochi_i18n::text("cloud_sync.disconnect_help"),
            TextStyle::Caption,
            b.p.muted,
        );
    }
    b.buttons(&[(mochi_i18n::text(key).into(), Hit::Disconnect, 2)]);
}

/// “14:32”、“昨天 09:10”或“10-18 09:10”。
pub fn format_time(ms: i64, now_ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let (Some(at), Some(now)) = (
        Local.timestamp_millis_opt(ms).single(),
        Local.timestamp_millis_opt(now_ms).single(),
    ) else {
        return String::new();
    };
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        0 => at.format("%H:%M").to_string(),
        1 => mochi_i18n::message(
            "cloud_sync.time.yesterday",
            &[("time", at.format("%H:%M").to_string())],
        ),
        -1 => mochi_i18n::message(
            "cloud_sync.time.tomorrow",
            &[("time", at.format("%H:%M").to_string())],
        ),
        _ => at.format("%Y-%m-%d %H:%M").to_string(),
    }
}

/// 按宽度折行：拉丁单词在空格处断开，中文可在任意字符前断开。
pub fn wrap(value: &str, style: TextStyle, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in value.split('\n') {
        let mut line = String::new();
        let mut last_space: Option<usize> = None;
        for ch in paragraph.chars() {
            line.push(ch);
            if ch == ' ' {
                last_space = Some(line.len());
            }
            if text::measure(&line, style) <= width || line.chars().count() < 2 {
                continue;
            }
            // 只有溢出发生在拉丁单词中间时才退回到上一个空格；
            // 中文等字符直接在溢出字符前换行。
            let in_word = ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':');
            let split = match last_space {
                Some(at) if in_word && at < line.len() => at,
                _ => line.len() - ch.len_utf8(),
            };
            let rest = line.split_off(split);
            lines.push(line.trim_end().to_owned());
            line = rest.trim_start().to_owned();
            last_space = line.rfind(' ').map(|at| at + 1);
        }
        lines.push(line);
    }
    lines
}

#[path = "cloud_sync_card.rs"]
mod card;
pub use card::{
    format_recovery_card_text, paint_recovery_card, RecoveryCardMeta, RECOVERY_CARD_HEIGHT,
    RECOVERY_CARD_WIDTH,
};

#[cfg(test)]
#[path = "cloud_sync_tests.rs"]
mod tests;
