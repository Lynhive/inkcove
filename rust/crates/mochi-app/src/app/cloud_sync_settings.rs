//! 设置 → 云同步：把页面交互接到后台同步线程。
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::*;
use crate::cloud_sync_runtime::{self as runtime, CloudSync, Command, Prefs, Snapshot, Stage};
use crate::ui::cloud_sync::{self, Field, FolderRow, Hit, Tri, FIELD_COUNT};
use mochi_sync::paths::RelPath;
use zeroize::Zeroizing;

pub(super) const TAB: &str = "cloud-sync";

pub(super) struct CloudUi {
    pub(super) worker: Option<CloudSync>,
    pub(super) fields: [TextField; FIELD_COUNT],
    pub(super) focus: Option<Field>,
    pub(super) scroll: f32,
    pub(super) layout: cloud_sync::Layout,
    pub(super) hover: Option<Hit>,
    expanded: HashSet<String>,
    folders: Vec<FolderRow>,
    /// 目录树基于哪份排除列表构建；变化时重建。
    folders_key: Option<(PathBuf, Vec<String>, usize)>,
    conflict_preview: Option<cloud_sync::ConflictPreview>,
    trash_expanded: bool,
    seen_disk_revision: u64,
    confirm_revoke: Option<String>,
    confirm_disconnect: bool,
    /// 选项输入框最近一次从工作线程同步过来的值。
    shown_prefs: Option<Prefs>,
    devices_requested: bool,
}

impl Default for CloudUi {
    fn default() -> Self {
        let mut fields: [TextField; FIELD_COUNT] = std::array::from_fn(|_| TextField::new(""));
        fields[Field::Url as usize] = TextField::localized("cloud_sync.placeholder.url");
        fields[Field::Token as usize] = TextField::localized("cloud_sync.placeholder.token");
        fields[Field::DeviceName as usize] =
            TextField::new("").with_text(&runtime::default_device_name());
        fields[Field::Secret as usize] = TextField::localized("cloud_sync.placeholder.secret");
        fields[Field::Passphrase as usize] =
            TextField::localized("cloud_sync.placeholder.passphrase");
        Self {
            worker: None,
            fields,
            focus: None,
            scroll: 0.0,
            layout: Default::default(),
            hover: None,
            expanded: HashSet::new(),
            folders: Vec::new(),
            folders_key: None,
            conflict_preview: None,
            trash_expanded: false,
            seen_disk_revision: 0,
            confirm_revoke: None,
            confirm_disconnect: false,
            shown_prefs: None,
            devices_requested: false,
        }
    }
}

impl App {
    pub(super) fn is_cloud_settings(tab: &str) -> bool {
        tab == TAB
    }

    /// 让同步线程跟随当前工作区：切换工作区时停止旧线程并启动新线程。
    pub(super) fn ensure_cloud_sync(&mut self) {
        // 单元测试会大量打开临时工作区；不在其中启动同步线程或创建 `.mochi/sync`。
        if cfg!(test) {
            return;
        }
        let root = self.shell.workspace().map(|ws| ws.root.clone());
        let current = self.cloud.worker.as_ref().map(|w| w.root().to_path_buf());
        if root == current {
            return;
        }
        self.cloud.worker = None;
        self.cloud.folders_key = None;
        self.cloud.conflict_preview = None;
        self.cloud.trash_expanded = false;
        self.cloud.seen_disk_revision = 0;
        self.cloud.shown_prefs = None;
        self.cloud.devices_requested = false;
        self.cloud.scroll = 0.0;
        let Some(root) = root else { return };
        let hwnd = self.hwnd_raw;
        self.cloud.worker = Some(CloudSync::start(
            root,
            // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
            Arc::new(move || unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    platform::WM_APP_CLOUD_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }),
        ));
    }

    /// 工作线程状态更新：同步改动落盘时即时刷新打开文档与文件树，并通知界面重绘。
    pub fn on_cloud_sync_event(&mut self) -> bool {
        let snap = self.cloud_snapshot();
        if snap.disk_revision != self.cloud.seen_disk_revision {
            self.cloud.seen_disk_revision = snap.disk_revision;
            self.cloud.folders_key = None;
            if self
                .cloud
                .conflict_preview
                .as_ref()
                .is_some_and(|p| !snap.conflicts.iter().any(|c| c.id == p.conflict_id))
            {
                self.cloud.conflict_preview = None;
            }
            let _ = self.shell.refresh_visible_files(None);
            let _ = self.shell.consume_file_events();
            self.shell.refresh_tree();
            self.shell.reload_favorites();
            self.sync_document_format_changes();
            self.doc.invalidate();
            self.source.invalidate();
            self.invalidate_workspace_panes();
        }
        true
    }

    fn cloud_send(&mut self, command: Command) {
        if let Some(worker) = &self.cloud.worker {
            worker.send(command);
        }
    }

    fn cloud_snapshot(&self) -> Snapshot {
        match &self.cloud.worker {
            Some(worker) => worker.snapshot(),
            None => Snapshot {
                stage: Stage::Failed(mochi_i18n::text("cloud_sync.no_workspace").into()),
                ..Snapshot::default()
            },
        }
    }

    pub(super) fn paint_cloud_sync_settings(&mut self, area: Rect, p: &Palette) {
        self.ensure_cloud_sync();
        let snapshot = self.cloud_snapshot();
        if snapshot.stage == Stage::Ready && !self.cloud.devices_requested {
            self.cloud.devices_requested = true;
            self.cloud_send(Command::RefreshDevices);
        }
        if snapshot.stage == Stage::NotConnected
            && !snapshot.server_url.is_empty()
            && self.cloud.focus != Some(Field::Url)
            && self.cloud.fields[Field::Url as usize]
                .text()
                .trim()
                .is_empty()
        {
            self.cloud.fields[Field::Url as usize].set_text(&snapshot.server_url);
        }
        // 选项输入框跟随已保存的值，正在编辑时不覆盖。
        if self.cloud.shown_prefs.as_ref() != Some(&snapshot.prefs) {
            for (field, value) in [
                (Field::Interval, snapshot.prefs.interval_minutes.to_string()),
                (Field::MaxSize, snapshot.prefs.max_file_mib.to_string()),
            ] {
                if self.cloud.focus != Some(field) {
                    self.cloud.fields[field as usize].set_text(&value);
                }
            }
            self.cloud.shown_prefs = Some(snapshot.prefs.clone());
        }
        self.refresh_cloud_folders(&snapshot.prefs.excluded);
        let focus = (self.focus == Focus::CloudSyncField)
            .then_some(self.cloud.focus)
            .flatten();
        let ui = &mut self.cloud;
        let mut view = cloud_sync::View {
            snapshot: &snapshot,
            fields: &mut ui.fields,
            focus,
            folders: &ui.folders,
            hover: ui.hover.as_ref(),
            conflict_preview: ui.conflict_preview.as_ref(),
            trash_expanded: ui.trash_expanded,
            confirm_revoke: ui.confirm_revoke.as_deref(),
            confirm_disconnect: ui.confirm_disconnect,
            now_ms: Self::now_ms(),
        };
        let mut layout = cloud_sync::paint(&mut self.list, area, ui.scroll, &mut view, p);
        if ui.scroll > layout.max_scroll() {
            ui.scroll = layout.max_scroll();
            layout = cloud_sync::paint(&mut self.list, area, ui.scroll, &mut view, p);
        }
        ui.layout = layout;
    }

    fn refresh_cloud_folders(&mut self, excluded: &[String]) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            self.cloud.folders.clear();
            return;
        };
        let key = (root.clone(), excluded.to_vec(), self.cloud.expanded.len());
        if self.cloud.folders_key.as_ref() == Some(&key) {
            return;
        }
        self.cloud.folders = folder_rows(&root, excluded, &self.cloud.expanded);
        self.cloud.folders_key = Some(key);
    }

    /// 界面快照：用固定的示例状态替换同步线程。
    pub(super) fn preview_cloud_sync(&mut self, stage: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let now = Self::now_ms();
        let mut snapshot = Snapshot {
            stage: Stage::NotConnected,
            ..Snapshot::default()
        };
        if stage.starts_with("-ready")
            || stage.starts_with("-recovery")
            || stage.starts_with("-error")
        {
            snapshot.stage = Stage::Ready;
            snapshot.server_url = "https://sync.example.com".into();
            snapshot.device_name = "Laptop".into();
            snapshot.last_success_ms = Some(now - 3 * 60_000);
            snapshot.next_run_ms = Some(now + 2 * 60_000);
            snapshot.prefs.excluded = vec!["media".into()];
            snapshot.conflicts = vec![mochi_sync::state::Conflict {
                id: 1,
                created_ms: now - 3_600_000,
                path: "笔记/计划.md".into(),
                copy_path: "笔记/计划 (conflict Desktop 2026-10-19 0912).md".into(),
                reason: "edited on this device and another device".into(),
            }];
            snapshot.devices = vec![
                runtime::DeviceRow {
                    id: "a".repeat(32),
                    name: "Laptop".into(),
                    last_seen: now / 1000,
                    this_device: true,
                    fingerprint: "1f2e 3d4c".into(),
                    verified: true,
                },
                runtime::DeviceRow {
                    id: "b".repeat(32),
                    name: "Desktop".into(),
                    last_seen: now / 1000 - 86_400,
                    this_device: false,
                    fingerprint: "9a8b 7c6d".into(),
                    verified: true,
                },
            ];
        }
        if stage.starts_with("-error") {
            snapshot.last_error = Some(mochi_i18n::message(
                "cloud_sync.error.network",
                &[("detail", "connection refused".into())],
            ));
        }
        if stage.starts_with("-recovery") {
            snapshot.recovery_words = Some(Zeroizing::new(
                "legal winner thank year wave sausage worth useful legal winner thank yellow \
                 legal winner thank year wave sausage worth useful legal winner thank yellow"
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            ));
        }
        if stage.starts_with("-vault") {
            snapshot.stage = Stage::NeedsVault;
            snapshot.server_url = "https://sync.example.com".into();
            snapshot.device_name = "Laptop".into();
            snapshot.vaults_exist = true;
        }
        self.cloud.devices_requested = true;
        self.cloud.worker = Some(CloudSync::detached(root, snapshot));
    }

    pub(super) fn cloud_sync_scroll(&mut self, step: f32) {
        self.cloud.scroll = (self.cloud.scroll - step).clamp(0.0, self.cloud.layout.max_scroll());
    }

    pub(super) fn cloud_sync_hover(&mut self, x: f32, y: f32) -> bool {
        let hit = self
            .cloud
            .layout
            .hit(x, y)
            .filter(|h| !matches!(h, Hit::Field(_)));
        if hit == self.cloud.hover {
            return false;
        }
        self.cloud.hover = hit;
        true
    }

    pub(super) fn cloud_sync_cursor(&self, x: f32, y: f32) -> Option<Hit> {
        self.cloud.layout.hit(x, y)
    }

    pub(super) fn on_cloud_sync_click(&mut self, x: f32, y: f32) {
        if self.cloud.layout.scrollbar_hotzone().contains(x, y) {
            self.cloud.focus = None;
            self.focus = Focus::Main;
            let lay = &self.cloud.layout;
            if lay.scrollbar_thumb.contains(x, y) {
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: y - lay.scrollbar_thumb.top,
                });
            } else {
                let grab = lay.scrollbar_thumb.height() * 0.5;
                self.cloud.scroll = settings::scrollbar_scroll_from_pointer(
                    lay.scrollbar_track,
                    lay.scrollbar_thumb,
                    lay.max_scroll(),
                    y,
                    grab,
                );
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: grab,
                });
                self.invalidate_main();
            }
            return;
        }
        let Some(hit) = self.cloud.layout.hit(x, y) else {
            self.cloud.focus = None;
            self.focus = Focus::Main;
            return;
        };
        if !matches!(hit, Hit::RevokeDevice(_)) {
            self.cloud.confirm_revoke = None;
        }
        if hit != Hit::Disconnect {
            self.cloud.confirm_disconnect = false;
        }
        match hit {
            Hit::Field(field) => {
                self.cloud.focus = Some(field);
                self.focus = Focus::CloudSyncField;
                if let Some(rect) = self.cloud.layout.field_rect(field) {
                    let input = &mut self.cloud.fields[field as usize];
                    if field.masked() {
                        input.click_masked(x - rect.left - 12.0, false);
                    } else {
                        input.click(x - rect.left - 12.0, false);
                    }
                }
                self.sync_input_scopes();
                return;
            }
            Hit::Connect => self.cloud_connect(),
            Hit::Join => self.cloud_join(),
            Hit::CreateVault => self.cloud_send(Command::CreateVault),
            Hit::StartPairing => self.cloud_send(Command::StartPairing),
            Hit::CancelPairing => self.cloud_send(Command::CancelPairing),
            Hit::ClaimPairing(id) => self.cloud_send(Command::ClaimPairing(id)),
            Hit::ApprovePairing(id) => self.cloud_send(Command::ApprovePairing(id)),
            Hit::RejectPairing(id) => self.cloud_send(Command::RejectPairing(id)),
            Hit::CopyWords => {
                if let Some(words) = self.cloud_snapshot().recovery_words {
                    platform::copy_to_clipboard(&words);
                }
            }
            Hit::ExportRecoveryCard => self.cloud_export_recovery_card(),
            Hit::ConfirmWords => self.cloud_send(Command::DismissRecovery),
            Hit::SyncNow => {
                if self.flush_dirty_before_manual_sync() {
                    self.cloud_send(Command::SyncNow);
                }
            }
            Hit::TogglePause => {
                let paused = self.cloud_snapshot().paused;
                self.cloud_send(Command::SetPaused(!paused));
            }
            Hit::Resync => {
                if self.flush_dirty_before_manual_sync() {
                    self.cloud_send(Command::Resync);
                }
            }
            Hit::FolderExpand(index) => {
                if let Some(row) = self.cloud.folders.get(index) {
                    let path = row.path.clone();
                    if !self.cloud.expanded.remove(&path) {
                        self.cloud.expanded.insert(path);
                    }
                    self.cloud.folders_key = None;
                }
            }
            Hit::FolderCheck(index) => {
                let Some(path) = self.cloud.folders.get(index).map(|r| r.path.clone()) else {
                    return;
                };
                let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
                    return;
                };
                let mut prefs = self.cloud_snapshot().prefs;
                toggle_folder(&root, &mut prefs.excluded, &path);
                self.cloud.folders_key = None;
                self.cloud_send(Command::UpdatePrefs(prefs));
            }
            Hit::SaveOptions => self.cloud_save_options(),
            Hit::CompareConflict(id) => {
                if self
                    .cloud
                    .conflict_preview
                    .as_ref()
                    .is_some_and(|p| p.conflict_id == id)
                {
                    self.cloud.conflict_preview = None;
                } else if let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                    if let Some(conflict) = self
                        .cloud_snapshot()
                        .conflicts
                        .into_iter()
                        .find(|c| c.id == id)
                    {
                        self.cloud.conflict_preview =
                            Some(build_conflict_preview(&root, &conflict));
                    }
                }
            }
            Hit::ResolveKeepCurrent(id) => {
                if !self.flush_dirty_before_manual_sync() {
                    return;
                }
                if self
                    .cloud
                    .conflict_preview
                    .as_ref()
                    .is_some_and(|p| p.conflict_id == id)
                {
                    self.cloud.conflict_preview = None;
                }
                self.cloud_send(Command::ResolveConflict {
                    id,
                    use_copy: false,
                });
            }
            Hit::ResolveUseCopy(id) => {
                if !self.flush_dirty_before_manual_sync() {
                    return;
                }
                if self
                    .cloud
                    .conflict_preview
                    .as_ref()
                    .is_some_and(|p| p.conflict_id == id)
                {
                    self.cloud.conflict_preview = None;
                }
                self.cloud_send(Command::ResolveConflict { id, use_copy: true });
            }
            Hit::OpenConflict(path) => {
                if let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                    if let Ok(rel) = RelPath::parse(&path) {
                        let disk = rel.to_disk(&root);
                        if disk.exists() {
                            self.close_settings();
                            self.open_file_from_ui(&disk);
                            return;
                        }
                    }
                }
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("cloud_sync.conflicts.missing"),
                );
            }
            Hit::DismissConflict(id) => {
                if self
                    .cloud
                    .conflict_preview
                    .as_ref()
                    .is_some_and(|p| p.conflict_id == id)
                {
                    self.cloud.conflict_preview = None;
                }
                self.cloud_send(Command::DismissConflict(id));
            }
            Hit::ToggleTrash => {
                self.cloud.trash_expanded = !self.cloud.trash_expanded;
            }
            Hit::RestoreTrash(item_id) => {
                self.cloud_send(Command::RestoreTrash(item_id));
            }
            Hit::RefreshDevices => self.cloud_send(Command::RefreshDevices),
            Hit::RevokeDevice(id) => {
                if self.cloud.confirm_revoke.as_deref() == Some(id.as_str()) {
                    self.cloud.confirm_revoke = None;
                    self.cloud_send(Command::RevokeDevice(id));
                } else {
                    self.cloud.confirm_revoke = Some(id);
                }
            }
            Hit::IssueToken => self.cloud_send(Command::IssueToken),
            Hit::CopyToken => {
                if let Some(token) = self.cloud_snapshot().issued_token {
                    platform::copy_to_clipboard(&token);
                }
            }
            Hit::DismissToken => self.cloud_send(Command::DismissToken),
            Hit::SetPassphrase => self.cloud_set_passphrase(),
            Hit::RemovePassphrase => self.cloud_send(Command::RemovePassphrase),
            Hit::RegenerateRecovery => self.cloud_send(Command::RegenerateRecovery),
            Hit::Disconnect => {
                if self.cloud.confirm_disconnect {
                    self.cloud.confirm_disconnect = false;
                    self.cloud.devices_requested = false;
                    self.cloud_send(Command::Disconnect);
                } else {
                    self.cloud.confirm_disconnect = true;
                }
            }
            Hit::ResetLocalBinding => {
                let saved_url = self.cloud_snapshot().server_url;
                if !saved_url.is_empty() {
                    self.cloud.fields[Field::Url as usize].set_text(&saved_url);
                }
                self.cloud.devices_requested = false;
                self.cloud_send(Command::ResetLocalBinding);
            }
            Hit::DismissNotice => {
                if let Some(worker) = &self.cloud.worker {
                    // 提示只存在于快照里；清掉它不需要经过工作线程排队。
                    worker.clear_notice();
                }
            }
        }
        self.cloud.focus = None;
        if self.focus == Focus::CloudSyncField {
            self.focus = Focus::Main;
        }
        self.sync_input_scopes();
    }

    fn cloud_field_text(&self, field: Field) -> String {
        self.cloud.fields[field as usize].text().trim().to_owned()
    }

    fn cloud_notice(&mut self, key: &str) {
        if let Some(worker) = &self.cloud.worker {
            worker.set_notice(true, mochi_i18n::text(key).into());
        }
    }

    /// 手动点击「立即同步 / 从头重新同步」前，先把当前正在编辑的标题、表格单元格、桌面卡片与脏标签页刷盘。
    pub(super) fn flush_dirty_before_manual_sync(&mut self) -> bool {
        self.autosave.clear_pending();
        let _ = self.desktop_flush_before_exit();
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let activities = self.dirty_text_save_activities();
        if let Err(error) = self.shell.save_dirty_tabs() {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.editor.autosave_failed",
                    &[("error", error.to_string())],
                ),
            );
            self.refresh_history_after_save(false);
            return false;
        }
        self.record_text_save_activities(activities);
        self.sync_linked_bases_with_open_tabs();
        self.sync_document_format_changes();
        self.sync_state();
        self.refresh_history_after_save(true);
        true
    }

    fn cloud_export_recovery_card(&mut self) {
        let snapshot = self.cloud_snapshot();
        let Some(words) = snapshot.recovery_words else {
            return;
        };
        let desktop_dir = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .map(|p| p.join("Desktop"))
            .filter(|d| d.is_dir());
        let fallback_dir = self
            .shell
            .workspace()
            .and_then(|ws| ws.root.parent().map(Path::to_path_buf));
        let initial_dir = default_recovery_export_dir(desktop_dir, fallback_dir);
        let Some(path) = platform::save_file_with_filter(
            HWND(self.hwnd_raw as *mut _),
            mochi_i18n::text("cloud_sync.recovery.card_filename"),
            initial_dir.as_deref(),
            mochi_i18n::text("cloud_sync.recovery.card_filter"),
            "*.png;*.txt",
            "png",
        ) else {
            return;
        };
        let workspace_name = self
            .shell
            .workspace()
            .and_then(|ws| {
                ws.root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let created_at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        let meta = cloud_sync::RecoveryCardMeta {
            workspace: &workspace_name,
            server_url: &snapshot.server_url,
            device_name: &snapshot.device_name,
            created_at: &created_at,
        };
        match export_recovery_card_to_path(&path, &words, &meta) {
            Ok(()) => {
                if let Some(worker) = &self.cloud.worker {
                    let key = if is_cloud_synced_path(&path) {
                        "cloud_sync.notice.recovery_exported_cloud_warn"
                    } else {
                        "cloud_sync.notice.recovery_exported"
                    };
                    worker.set_notice(
                        false,
                        mochi_i18n::message(key, &[("path", path.display().to_string())]),
                    );
                }
            }
            Err(error) => {
                if let Some(worker) = &self.cloud.worker {
                    worker.set_notice(true, format!("{error:#}"));
                }
            }
        }
    }

    fn cloud_connect(&mut self) {
        let url = self.cloud_field_text(Field::Url);
        let token = self.cloud_field_text(Field::Token);
        let device_name = self.cloud_field_text(Field::DeviceName);
        if mochi_sync::protocol::normalize_server_url(&url).is_err() {
            return self.cloud_notice("cloud_sync.error.url");
        }
        if mochi_sync::account::parse_token(&token).is_err() {
            return self.cloud_notice("cloud_sync.error.token_format");
        }
        if device_name.is_empty() || device_name.chars().count() > 100 {
            return self.cloud_notice("cloud_sync.error.device_name");
        }
        self.cloud.fields[Field::Token as usize].clear();
        self.cloud_send(Command::Connect {
            url,
            token: Zeroizing::new(token),
            device_name,
        });
    }

    fn cloud_join(&mut self) {
        let secret = Zeroizing::new(self.cloud_field_text(Field::Secret));
        if secret.is_empty() {
            return self.cloud_notice("cloud_sync.error.secret_empty");
        }
        if secret.split_whitespace().count() == 24
            && mochi_sync::keys::RecoveryKey::from_words(&secret).is_err()
        {
            return self.cloud_notice("cloud_sync.error.recovery_words");
        }
        self.cloud.fields[Field::Secret as usize].clear();
        self.cloud_send(Command::Join(secret));
    }

    fn cloud_set_passphrase(&mut self) {
        let passphrase = Zeroizing::new(
            self.cloud.fields[Field::Passphrase as usize]
                .text()
                .to_owned(),
        );
        if passphrase.chars().count() < mochi_sync::keys::MIN_PASSPHRASE_CHARS {
            return self.cloud_notice("cloud_sync.error.passphrase_short");
        }
        self.cloud.fields[Field::Passphrase as usize].clear();
        self.cloud_send(Command::SetPassphrase(passphrase));
    }

    fn cloud_save_options(&mut self) {
        let interval = self.cloud_field_text(Field::Interval).parse::<u32>();
        let max = self.cloud_field_text(Field::MaxSize).parse::<u64>();
        let (Ok(interval), Ok(max)) = (interval, max) else {
            return self.cloud_notice("cloud_sync.error.options");
        };
        if !(1..=240).contains(&interval) || !(1..=runtime::MAX_FILE_MIB).contains(&max) {
            return self.cloud_notice("cloud_sync.error.options");
        }
        let mut prefs = self.cloud_snapshot().prefs;
        prefs.interval_minutes = interval;
        prefs.max_file_mib = max;
        self.cloud.shown_prefs = None;
        self.cloud_send(Command::UpdatePrefs(prefs));
    }

    pub(super) fn cloud_sync_field_mut(&mut self) -> Option<&mut TextField> {
        let field = self.cloud.focus?;
        Some(&mut self.cloud.fields[field as usize])
    }

    pub(super) fn cloud_sync_char(&mut self, ch: char) -> bool {
        self.cloud_sync_field_mut().is_some_and(|f| f.char(ch))
    }

    pub(super) fn cloud_sync_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(field) = self.cloud.focus else {
            return false;
        };
        if key == 9 {
            // Tab 在当前页面可见的输入框之间循环。
            let visible: Vec<Field> = self.cloud.layout.fields.iter().map(|(f, _)| *f).collect();
            if let Some(index) = visible.iter().position(|f| *f == field) {
                let next = if shift {
                    (index + visible.len() - 1) % visible.len()
                } else {
                    (index + 1) % visible.len()
                };
                self.cloud.focus = Some(visible[next]);
                self.sync_input_scopes();
            }
            return true;
        }
        let result = self.cloud.fields[field as usize].key(key, shift, ctrl);
        match result {
            FieldKey::Submit => {
                match field {
                    Field::Url | Field::Token | Field::DeviceName => self.cloud_connect(),
                    Field::Secret => self.cloud_join(),
                    Field::Interval | Field::MaxSize => self.cloud_save_options(),
                    Field::Passphrase => self.cloud_set_passphrase(),
                }
                true
            }
            FieldKey::Cancel => {
                self.cloud.focus = None;
                self.focus = Focus::Main;
                self.sync_input_scopes();
                true
            }
            FieldKey::Edited => true,
            FieldKey::Ignored => false,
        }
    }
}

trait CloudNotices {
    fn clear_notice(&self);
    fn set_notice(&self, error: bool, text: String);
}

impl CloudNotices for CloudSync {
    fn clear_notice(&self) {
        self.with_snapshot(|s| s.notice = None);
    }

    fn set_notice(&self, error: bool, text: String) {
        self.with_snapshot(|s| s.notice = Some(runtime::Notice { error, text }));
    }
}

pub(super) fn export_recovery_card_to_path(
    path: &Path,
    words: &str,
    meta: &cloud_sync::RecoveryCardMeta<'_>,
) -> anyhow::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
    {
        let content = cloud_sync::format_recovery_card_text(words, meta);
        std::fs::write(path, content)?;
        return Ok(());
    }
    let palette = theme::configured_palette(false);
    let mut list = crate::ui::draw::DrawList::new();
    cloud_sync::paint_recovery_card(&mut list, words, meta, &palette);
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = crate::gfx::Renderer::new()?;
    let target = renderer.prepare_snapshot(
        cloud_sync::RECOVERY_CARD_WIDTH * 2,
        cloud_sync::RECOVERY_CARD_HEIGHT * 2,
        192.0,
    )?;
    renderer.present(HWND::default(), palette.background, &list)?;
    renderer.save_snapshot(&target, path)?;
    Ok(())
}

/// 工作区里可选择的文件夹（不含 `.mochi`、`.mochi-appdata`、`.git`、链接和不可移植的名称）。
fn child_folders(root: &Path, dir: &RelPath) -> Vec<(String, bool)> {
    let Ok(read) = std::fs::read_dir(dir.to_disk(root)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, bool)> = read
        .flatten()
        .filter_map(|item| {
            let name = item.file_name().to_str()?.to_owned();
            let meta = std::fs::symlink_metadata(item.path()).ok()?;
            if !meta.is_dir() || mochi_sync::engine::is_transient(&name) {
                return None;
            }
            if dir.components().is_empty() && name == mochi_core::sync_appdata::MIRROR_DIR {
                return None;
            }
            let path = dir
                .join(&name)
                .ok()
                .filter(|p| p.name() == Some(name.as_str()))?;
            if path.is_internal() {
                return None;
            }
            let has_children = std::fs::read_dir(item.path()).is_ok_and(|mut r| {
                r.any(|e| e.is_ok_and(|e| e.file_type().is_ok_and(|t| t.is_dir())))
            });
            Some((name, has_children))
        })
        .collect();
    out.sort_by_key(|(name, _)| mochi_sync::paths::collision_key(name));
    out
}

fn parse_all(excluded: &[String]) -> Vec<RelPath> {
    excluded
        .iter()
        .filter_map(|p| RelPath::parse(p).ok())
        .collect()
}

fn tri_state(path: &RelPath, excluded: &[RelPath]) -> Tri {
    if excluded.iter().any(|e| path.starts_with(e)) {
        Tri::Unchecked
    } else if excluded.iter().any(|e| e.starts_with(path)) {
        Tri::Partial
    } else {
        Tri::Checked
    }
}

pub(super) fn folder_rows(
    root: &Path,
    excluded: &[String],
    expanded: &HashSet<String>,
) -> Vec<FolderRow> {
    let excluded = parse_all(excluded);
    let mut rows = Vec::new();
    let mut stack = vec![(RelPath::root(), 0usize)];
    // 深度优先、按名称排序；只展开用户展开过的文件夹。
    while let Some((dir, depth)) = stack.pop() {
        let children = child_folders(root, &dir);
        let mut pending = Vec::new();
        for (name, has_children) in children {
            let Ok(path) = dir.join(&name) else { continue };
            let key = path.as_string();
            let is_expanded = expanded.contains(&key);
            pending.push((
                FolderRow {
                    state: tri_state(&path, &excluded),
                    path: key,
                    name,
                    depth,
                    has_children,
                    expanded: is_expanded,
                },
                path,
            ));
        }
        // 把子项插到父行后面：逐个插入并递归展开。
        let insert_at = rows
            .iter()
            .position(|r: &FolderRow| r.path == dir.as_string())
            .map(|i| i + 1)
            .unwrap_or(rows.len());
        for (offset, (row, path)) in pending.into_iter().enumerate() {
            if row.expanded && row.has_children {
                stack.push((path, depth + 1));
            }
            rows.insert(insert_at + offset, row);
        }
        if rows.len() > 2000 {
            break;
        }
    }
    rows
}

/// 勾选或取消勾选一个文件夹，维护最小的排除列表。
pub(super) fn toggle_folder(root: &Path, excluded: &mut Vec<String>, path: &str) {
    let Ok(target) = RelPath::parse(path) else {
        return;
    };
    let parsed = parse_all(excluded);
    match tri_state(&target, &parsed) {
        Tri::Checked | Tri::Partial => {
            excluded.retain(|e| RelPath::parse(e).map_or(true, |e| !e.starts_with(&target)));
            excluded.push(target.as_string());
        }
        Tri::Unchecked => {
            let Some(ancestor) = parsed.iter().find(|e| target.starts_with(e)).cloned() else {
                return;
            };
            excluded.retain(|e| RelPath::parse(e).map_or(true, |e| e != ancestor));
            // 祖先原本整体排除：重新包含目标时，其余兄弟项继续排除。
            let mut current = ancestor.clone();
            for component in &target.components()[ancestor.components().len()..] {
                if let Ok(read) = std::fs::read_dir(current.to_disk(root)) {
                    for item in read.flatten() {
                        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                            continue;
                        };
                        if mochi_sync::paths::collision_key(&name)
                            == mochi_sync::paths::collision_key(component)
                        {
                            continue;
                        }
                        if let Ok(sibling) = current.join(&name) {
                            let is_mirror = sibling
                                .components()
                                .first()
                                .is_some_and(|c| c == mochi_core::sync_appdata::MIRROR_DIR);
                            if !sibling.is_internal() && !is_mirror {
                                excluded.push(sibling.as_string());
                            }
                        }
                    }
                }
                match current.join(component) {
                    Ok(next) => current = next,
                    Err(_) => break,
                }
            }
        }
    }
    excluded.sort();
    excluded.dedup();
}

pub(super) fn is_cloud_synced_path(path: &Path) -> bool {
    path.components().any(|component| {
        let lower = component.as_os_str().to_string_lossy().to_ascii_lowercase();
        lower == "onedrive"
            || lower.starts_with("onedrive ")
            || lower == "icloud"
            || lower == "dropbox"
            || lower == "googledrive"
            || lower == "google drive"
    })
}

pub(super) fn default_recovery_export_dir(
    desktop: Option<PathBuf>,
    workspace_parent: Option<PathBuf>,
) -> Option<PathBuf> {
    if desktop.as_deref().is_some_and(is_cloud_synced_path) {
        workspace_parent.or(desktop)
    } else {
        desktop.or(workspace_parent)
    }
}

pub(super) fn build_conflict_preview(
    root: &Path,
    conflict: &mochi_sync::state::Conflict,
) -> cloud_sync::ConflictPreview {
    const MAX_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
    const MAX_PREVIEW_LINES: usize = 80;
    let read_text = |rel_str: &str| -> Option<String> {
        let rel = RelPath::parse(rel_str).ok()?;
        let disk = rel.to_disk(root);
        let bytes = std::fs::read(&disk).ok()?;
        if bytes.len() > MAX_PREVIEW_BYTES || bytes.contains(&0) {
            return None;
        }
        String::from_utf8(bytes).ok()
    };
    let (Some(current), Some(copy)) = (read_text(&conflict.path), read_text(&conflict.copy_path))
    else {
        return cloud_sync::ConflictPreview {
            conflict_id: conflict.id,
            summary: mochi_i18n::text("cloud_sync.conflicts.diff_binary").into(),
            lines: Vec::new(),
        };
    };
    let diff = mochi_core::text_diff::compute_text_diff(&current, &copy, false);
    if diff.identical {
        return cloud_sync::ConflictPreview {
            conflict_id: conflict.id,
            summary: mochi_i18n::text("cloud_sync.conflicts.diff_identical").into(),
            lines: Vec::new(),
        };
    }
    let summary = mochi_i18n::message(
        "cloud_sync.conflicts.diff_summary",
        &[
            ("added", diff.added_lines.to_string()),
            ("removed", diff.removed_lines.to_string()),
        ],
    );
    let lines = diff
        .unified
        .into_iter()
        .take(MAX_PREVIEW_LINES)
        .map(|row| {
            let prefix = match row.kind {
                mochi_core::text_diff::DiffLineKind::Added => "+",
                mochi_core::text_diff::DiffLineKind::Removed => "-",
                mochi_core::text_diff::DiffLineKind::Context => " ",
                mochi_core::text_diff::DiffLineKind::HunkHeader => "",
            };
            (row.kind, format!("{prefix}{}", row.text))
        })
        .collect();
    cloud_sync::ConflictPreview {
        conflict_id: conflict.id,
        summary,
        lines,
    }
}

#[cfg(test)]
#[path = "cloud_sync_settings_tests.rs"]
mod tests;
