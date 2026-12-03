//! 收件箱的加载、绘制和操作。
use mochi_core::foundation::work_pool;
use mochi_core::paths::path_key as normalize_path_key;

use super::*;

#[cfg(test)]
mod tests;

fn same_file_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => normalize_path_key(a) == normalize_path_key(b),
    }
}

fn resolve_safe_workspace_subpath(root: &Path, rel_path: &str) -> Option<PathBuf> {
    use std::path::Component;
    let trimmed = rel_path.trim().trim_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.contains(':') || trimmed.chars().any(char::is_control) {
        return None;
    }
    let rel = Path::new(trimmed);
    if !rel
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let candidate = root.join(rel);
    let root_canon = root.canonicalize().ok()?;
    let mut probe = candidate.as_path();
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let probe_canon = probe.canonicalize().ok()?;
    if !mochi_core::paths::path_is_within(&root_canon, &probe_canon) {
        return None;
    }
    Some(candidate)
}

impl App {
    pub(super) fn reload_inbox(&mut self) {
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let root = ws.root.clone();
        let svc = CaptureService::new(&root);
        let _ = svc.initialize();
        self.views.inbox.items = svc.list_items("all");
        // 可归档的库：排除 ai-prompts
        self.views.inbox.libraries = ws
            .libraries
            .iter()
            .filter(|l| l.kind != navigation::HIDDEN_TYPE_ID)
            .map(|l| (l.name.clone(), PathBuf::from(&l.path)))
            .collect();
        if self.views.inbox.target_library >= self.views.inbox.libraries.len() {
            self.views.inbox.target_library = 0;
        }
        if let Some((_, sub_path)) = &self.views.inbox.target_subfolder {
            let valid = match (root.canonicalize(), sub_path.canonicalize()) {
                (Ok(rc), Ok(sc)) => mochi_core::paths::path_is_within(&rc, &sc) && sc.is_dir(),
                _ => false,
            };
            if !valid {
                self.views.inbox.target_subfolder = None;
            }
        }
        let active_inbox_ids: std::collections::HashSet<&str> = self
            .views
            .inbox
            .items
            .iter()
            .filter(|i| i.status == "inbox")
            .map(|i| i.id.as_str())
            .collect();
        self.views
            .inbox
            .triage_suggestions
            .retain(|sug| active_inbox_ids.contains(sug.item_id.as_str()));
        self.views.inbox.loaded = true;
        self.nav.inbox_count = svc.count_inbox();
    }

    pub(super) fn paint_inbox(&mut self, area: Rect, p: &Palette) {
        if !self.views.inbox.loaded {
            self.reload_inbox();
        }
        self.views.inbox.quick_focused = self.focus == Focus::InboxQuick;
        let mut lay = views::inbox::layout(&self.views.inbox, area);
        let max = lay.max_scroll();
        if self.views.inbox.scroll > max {
            self.views.inbox.scroll = max;
            lay = views::inbox::layout(&self.views.inbox, area);
        }
        views::inbox::paint(
            &mut self.list,
            area,
            &mut self.views.inbox,
            &lay,
            self.focus == Focus::InboxEdit,
            Self::now_ms(),
            p,
        );
        self.views.inbox_layout = lay;
    }

    pub(super) fn inbox_quick_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        match self.views.inbox.quick.key(key, shift, ctrl) {
            FieldKey::Submit => {
                self.submit_inbox_quick();
                true
            }
            FieldKey::Cancel => {
                if !self.views.inbox.quick.text().is_empty() {
                    self.views.inbox.quick.clear();
                } else {
                    self.focus = Focus::Main;
                }
                self.invalidate_main();
                true
            }
            FieldKey::Edited => {
                self.invalidate_main();
                true
            }
            FieldKey::Ignored => false,
        }
    }

    pub(super) fn submit_inbox_quick(&mut self) {
        let content = self.views.inbox.quick.text().trim().to_owned();
        if content.is_empty() {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let svc = CaptureService::new(&root);
        let _ = svc.initialize();
        match svc.add(&content, "quick-capture") {
            Ok(_) => {
                self.views.inbox.quick.clear();
                self.views.inbox.error.clear();
                self.views.inbox.scroll = 0.0;
                self.reload_inbox();
                self.show_global_notice(mochi_i18n::text("app.inbox.quick_saved"));
            }
            Err(err) => {
                self.views.inbox.error = err.to_string();
            }
        }
        self.invalidate_main();
    }

    pub(super) fn inbox_archive_item_to_folder(&mut self, item_id: &str, folder: &Path) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let svc = CaptureService::new(&root);
        match svc.archive_to_note_with_extension(
            item_id,
            folder,
            self.app_settings.default_document_extension(),
        ) {
            Ok(_) => {
                self.views.inbox.error.clear();
                self.views
                    .inbox
                    .triage_suggestions
                    .retain(|sug| sug.item_id != item_id);
            }
            Err(err) => {
                self.views.inbox.error = err.to_string();
            }
        }
        self.shell.refresh_tree();
        self.reload_inbox();
        self.invalidate_main();
    }

    pub(super) fn inbox_append_item_to_today_journal(
        &mut self,
        item_id: &str,
    ) -> std::result::Result<PathBuf, String> {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return Err(mochi_i18n::text("app.workspace.not_open").into());
        };
        let svc = CaptureService::new(&root);
        let today = chrono::Local::now().date_naive();
        let extension = self.app_settings.default_document_extension();
        let journal_path = mochi_core::capture::triage::resolve_daily_note_path_with_extension(
            &root, today, extension,
        );

        let open_dirty_idx = self.shell.tabs().iter().position(|tab| {
            matches!(
                &tab.kind,
                TabKind::File { path, buffer, .. }
                    if same_file_path(path, &journal_path) && buffer.dirty()
            )
        });

        let written_path = if let Some(tab_idx) = open_dirty_idx {
            let item = svc
                .list_items("all")
                .into_iter()
                .find(|i| i.id == item_id)
                .ok_or_else(|| format!("未找到收件箱条目: {item_id}"))?;
            let now_hm = chrono::Local::now().format("%H:%M").to_string();
            {
                let Some(tab) = self.shell.tabs_mut().get_mut(tab_idx) else {
                    return Err("目标日记标签页状态已变更".into());
                };
                let Some(buffer) = tab.buffer_mut() else {
                    return Err("目标日记标签页不可编辑".into());
                };
                let updated = mochi_core::capture::triage::append_item_to_journal_text(
                    buffer.text(),
                    &item,
                    &now_hm,
                );
                let old_len = buffer.text().len();
                buffer.replace_range(0..old_len, &updated);
                mochi_core::files::FileService::new()
                    .write_file_safe(&journal_path, buffer.text())
                    .map_err(|e| e.to_string())?;
                buffer.mark_saved();
            }
            svc.update(
                item_id,
                None,
                Some("archived"),
                Some(Some(journal_path.to_string_lossy().into_owned())),
            )
            .map_err(|e| e.to_string())?;
            self.doc.invalidate();
            self.source.invalidate();
            journal_path
        } else {
            let path = mochi_core::capture::triage::archive_to_journal_with_extension(
                &svc, &root, item_id, today, extension,
            )
            .map_err(|e| e.to_string())?;
            // 若该日记在干净的文件标签页中打开，立即刷新缓冲区以呈现新追加内容。
            if let Ok(disk_text) = std::fs::read_to_string(&path) {
                let mut refreshed_open_buffer = false;
                for tab in self.shell.tabs_mut() {
                    if let TabKind::File {
                        path: open_path,
                        buffer,
                        ..
                    } = &mut tab.kind
                    {
                        if same_file_path(open_path, &path) && !buffer.dirty() {
                            let len = buffer.text().len();
                            buffer.replace_range(0..len, &disk_text);
                            buffer.mark_saved();
                            refreshed_open_buffer = true;
                        }
                    }
                }
                if refreshed_open_buffer {
                    self.doc.invalidate();
                    self.source.invalidate();
                }
            }
            path
        };

        self.views
            .inbox
            .triage_suggestions
            .retain(|sug| sug.item_id != item_id);
        self.shell
            .reconcile_file_events(vec![mochi_core::watcher::WatchEvent::new(
                mochi_core::watcher::WatchChangeType::Change,
                written_path.clone(),
            )]);
        self.shell.refresh_tree();
        self.reload_inbox();
        self.invalidate_main();
        Ok(written_path)
    }

    pub(super) fn inbox_archive_item_to_base(
        &mut self,
        item_id: &str,
        base_path: &Path,
    ) -> std::result::Result<(), String> {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return Err(mochi_i18n::text("app.workspace.not_open").into());
        };
        let root_canon = root.canonicalize().map_err(|e| e.to_string())?;
        let base_canon = base_path.canonicalize().map_err(|e| e.to_string())?;
        if !mochi_core::paths::path_is_within(&root_canon, &base_canon) || !base_canon.is_file() {
            return Err("目标多维表格不在当前工作区内".into());
        }

        let svc = CaptureService::new(&root);
        let open_dirty_idx = self.shell.tabs().iter().position(|tab| {
            matches!(
                &tab.kind,
                TabKind::Viewer {
                    path,
                    content: viewer::Content::Base(state),
                } if same_file_path(path, base_path) && state.has_unsaved_changes()
            )
        });

        if let Some(tab_idx) = open_dirty_idx {
            let item = svc
                .list_items("all")
                .into_iter()
                .find(|i| i.id == item_id)
                .ok_or_else(|| format!("未找到收件箱条目: {item_id}"))?;
            {
                let Some(tab) = self.shell.tabs_mut().get_mut(tab_idx) else {
                    return Err("目标多维表格标签页状态已变更".into());
                };
                let TabKind::Viewer {
                    content: viewer::Content::Base(state),
                    ..
                } = &mut tab.kind
                else {
                    return Err("目标标签页不是多维表格视图".into());
                };
                let _ = state.commit_inline_edit();
                mochi_core::capture::triage::append_record_to_base_doc(&mut state.document, &item)
                    .map_err(|e| e.to_string())?;
                let serialized = mochi_core::base::serialize_base_document(&state.document)
                    .map_err(|e| e.to_string())?;
                mochi_core::files::FileService::new()
                    .write_file_safe(base_path, &serialized)
                    .map_err(|e| e.to_string())?;
                state.saved_raw = serialized;
                state.saved_document = state.document.clone();
                state.dirty = false;
            }
            svc.update(
                item_id,
                None,
                Some("archived"),
                Some(Some(base_path.to_string_lossy().into_owned())),
            )
            .map_err(|e| e.to_string())?;
        } else {
            mochi_core::capture::triage::archive_to_base(&svc, item_id, base_path)
                .map_err(|e| e.to_string())?;
            if let Ok(raw) = std::fs::read_to_string(base_path) {
                if let Ok(doc) = mochi_core::base::parse_base_document(&raw) {
                    for tab in self.shell.tabs_mut() {
                        if let TabKind::Viewer {
                            path,
                            content: viewer::Content::Base(state),
                        } = &mut tab.kind
                        {
                            if same_file_path(path, base_path) && !state.has_unsaved_changes() {
                                state.document = doc.clone();
                                state.saved_document = doc.clone();
                                state.saved_raw = raw.clone();
                                state.dirty = false;
                            }
                        }
                    }
                }
            }
        }

        self.views
            .inbox
            .triage_suggestions
            .retain(|sug| sug.item_id != item_id);
        self.shell
            .reconcile_file_events(vec![mochi_core::watcher::WatchEvent::new(
                mochi_core::watcher::WatchChangeType::Change,
                base_path.to_path_buf(),
            )]);
        self.reload_inbox();
        self.invalidate_main();
        Ok(())
    }

    pub(super) fn start_inbox_ai_triage(&mut self) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        if !self.views.inbox.loaded {
            self.reload_inbox();
        }
        let unarchived: Vec<mochi_core::capture::CaptureItem> = self
            .views
            .inbox
            .visible()
            .into_iter()
            .filter(|i| i.status == "inbox")
            .take(40)
            .cloned()
            .collect();
        if unarchived.is_empty() {
            self.show_global_notice(mochi_i18n::text("app.inbox.triage_empty"));
            return;
        }
        let Some(provider) = ai_runtime::load_provider(&self.settings) else {
            self.views.inbox.error = mochi_i18n::text("app.inbox.triage_no_provider").into();
            self.invalidate_main();
            return;
        };

        if let Some(prev) = self.views.inbox_triage_cancel.take() {
            prev.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.views.inbox_triage_generation = self.views.inbox_triage_generation.wrapping_add(1);
        let generation = self.views.inbox_triage_generation;
        let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.views.inbox_triage_cancel = Some(cancel_flag.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.views.inbox_triage_rx = Some(rx);
        self.views.inbox.triage_running = true;
        self.views.inbox.error.clear();

        let service = mochi_core::ai::service::AiService::with_cancel_timeout(
            provider,
            cancel_flag,
            std::time::Duration::from_secs(45),
        )
        .with_runtime_settings(&self.settings, &root);
        let libraries = self.views.inbox.libraries.clone();
        let today = chrono::Local::now().date_naive();
        let hwnd_raw = self.hwnd_raw;

        let _ = work_pool::background().spawn(move || {
            let (folders, bases) =
                mochi_core::capture::triage::collect_triage_workspace_targets(&root, &libraries);
            let (system_prompt, user_prompt) = mochi_core::capture::triage::build_triage_prompts(
                &unarchived,
                &folders,
                &bases,
                today,
            );
            let request = mochi_core::ai::models::AiCompletionRequest {
                messages: vec![
                    mochi_core::ai::models::AiMessage::new("system", &system_prompt),
                    mochi_core::ai::models::AiMessage::new("user", &user_prompt),
                ],
                temperature: Some(0.2),
                ..Default::default()
            };
            let result = service
                .complete_once(&request)
                .map_err(|e| e.to_string())
                .and_then(|resp| {
                    mochi_core::capture::triage::parse_and_validate_triage(
                        &resp.content,
                        &unarchived,
                        &folders,
                        &bases,
                        today,
                    )
                    .map_err(|e| e.to_string())
                });
            if tx.send((generation, result)).is_ok() && hwnd_raw != 0 {
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_AI_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        self.invalidate_main();
    }

    pub fn inbox_poll_ai_triage(&mut self) -> bool {
        let mut latest = None;
        let mut disconnected = false;
        if let Some(rx) = self.views.inbox_triage_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok((gen, result)) => {
                        if gen == self.views.inbox_triage_generation {
                            latest = Some(result);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        } else {
            return false;
        }

        let Some(result) = latest else {
            if disconnected {
                self.views.inbox_triage_rx = None;
                self.views.inbox_triage_cancel = None;
                self.views.inbox.triage_running = false;
                self.invalidate_main();
                return true;
            }
            return false;
        };

        self.views.inbox_triage_rx = None;
        self.views.inbox_triage_cancel = None;
        self.views.inbox.triage_running = false;
        match result {
            Ok(suggestions) => {
                if self.views.inbox.loaded {
                    self.reload_inbox();
                }
                let active_ids: std::collections::HashSet<&str> = self
                    .views
                    .inbox
                    .items
                    .iter()
                    .filter(|i| i.status == "inbox")
                    .map(|i| i.id.as_str())
                    .collect();
                self.views.inbox.triage_suggestions = suggestions
                    .into_iter()
                    .filter(|s| active_ids.contains(s.item_id.as_str()))
                    .collect();
                self.views.inbox.error.clear();
                self.show_global_notice(mochi_i18n::text("app.inbox.triage_completed"));
            }
            Err(err) => {
                self.views.inbox.error = err;
            }
        }
        self.invalidate_main();
        true
    }

    pub(super) fn apply_inbox_triage_suggestions(&mut self, only_index: Option<usize>) {
        use mochi_core::capture::triage::TriageTarget;

        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let to_apply: Vec<mochi_core::capture::triage::TriageSuggestion> = match only_index {
            Some(idx) => self
                .views
                .inbox
                .triage_suggestions
                .get(idx)
                .cloned()
                .into_iter()
                .collect(),
            None => self
                .views
                .inbox
                .triage_suggestions
                .iter()
                .filter(|s| s.selected)
                .cloned()
                .collect(),
        };
        if to_apply.is_empty() {
            return;
        }

        let perms = mochi_core::ai::permission::AiPermissionService::new(&root);
        let active_inbox_ids: std::collections::HashSet<String> = CaptureService::new(&root)
            .list_items("inbox")
            .into_iter()
            .map(|i| i.id)
            .collect();

        let mut applied_ids = std::collections::HashSet::new();
        let mut applied_count = 0usize;
        let mut touched_tree = false;
        let mut touched_schedule = false;
        let mut last_error: Option<String> = None;

        for sug in to_apply {
            if !active_inbox_ids.contains(&sug.item_id) {
                applied_ids.insert(sug.item_id);
                continue;
            }
            match &sug.target {
                TriageTarget::ArchiveFolder { rel_path } => {
                    let Some(folder) = resolve_safe_workspace_subpath(&root, rel_path) else {
                        last_error = Some(format!("无效的目标文件夹路径: {rel_path}"));
                        continue;
                    };
                    if !perms.is_path_visible(&folder.to_string_lossy()) {
                        last_error = Some(format!("目标文件夹受权限保护: {rel_path}"));
                        continue;
                    }
                    match CaptureService::new(&root).archive_to_note_with_extension(
                        &sug.item_id,
                        &folder,
                        self.app_settings.default_document_extension(),
                    ) {
                        Ok(_) => {
                            applied_ids.insert(sug.item_id);
                            applied_count += 1;
                            touched_tree = true;
                        }
                        Err(err) => last_error = Some(err.to_string()),
                    }
                }
                TriageTarget::AppendJournal => {
                    match self.inbox_append_item_to_today_journal(&sug.item_id) {
                        Ok(_) => {
                            applied_ids.insert(sug.item_id);
                            applied_count += 1;
                        }
                        Err(err) => last_error = Some(err),
                    }
                }
                TriageTarget::AppendBase { rel_path } => {
                    let Some(base_path) = resolve_safe_workspace_subpath(&root, rel_path) else {
                        last_error = Some(format!("无效的多维表格路径: {rel_path}"));
                        continue;
                    };
                    if !perms.is_path_visible(&base_path.to_string_lossy()) {
                        last_error = Some(format!("多维表格受权限保护: {rel_path}"));
                        continue;
                    }
                    match self.inbox_archive_item_to_base(&sug.item_id, &base_path) {
                        Ok(()) => {
                            applied_ids.insert(sug.item_id);
                            applied_count += 1;
                        }
                        Err(err) => last_error = Some(err),
                    }
                }
                TriageTarget::ScheduleTask { date, title } => {
                    let agenda = mochi_core::agenda::AgendaStore::new(&root);
                    let date_opt = (!date.trim().is_empty()).then_some(date.as_str());
                    let title_opt = (!title.trim().is_empty()).then_some(title.as_str());
                    match CaptureService::new(&root).convert_to_task_on_date(
                        &sug.item_id,
                        &agenda,
                        date_opt,
                        title_opt,
                    ) {
                        Ok(_) => {
                            applied_ids.insert(sug.item_id);
                            applied_count += 1;
                            touched_schedule = true;
                        }
                        Err(err) => last_error = Some(err.to_string()),
                    }
                }
            }
        }

        self.views
            .inbox
            .triage_suggestions
            .retain(|s| !applied_ids.contains(&s.item_id));
        if touched_tree {
            self.shell.refresh_tree();
        }
        if touched_schedule && self.sched.view.data.is_some() {
            self.reload_schedule();
        }
        self.reload_inbox();
        if let Some(err) = last_error {
            self.views.inbox.error = err;
        } else {
            self.views.inbox.error.clear();
        }
        if applied_count > 0 {
            let msg = mochi_i18n::message(
                "app.inbox.triage_applied_count",
                &[("count", applied_count.to_string())],
            );
            self.show_global_notice(&msg);
        }
        self.invalidate_main();
    }

    pub(super) fn on_inbox_click(&mut self, x: f32, y: f32) {
        use views::inbox::{Hit, Tab};
        let Some(hit) = self.views.inbox_layout.hit(x, y) else {
            return;
        };
        if hit != Hit::EditField && self.focus == Focus::InboxEdit {
            // 点到编辑框外只移开焦点，不保存，编辑框保留
            self.focus = Focus::Main;
        }
        if !matches!(hit, Hit::QuickInput | Hit::QuickSubmit) && self.focus == Focus::InboxQuick {
            self.focus = Focus::Main;
        }
        if hit == Hit::QuickInput {
            self.focus = Focus::InboxQuick;
            if let Some(r) = self.views.inbox_layout.rect_of(Hit::QuickInput) {
                self.views
                    .inbox
                    .quick
                    .click(x - (r.left + 32.0), shift_down());
            }
            self.invalidate_main();
            return;
        }
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let root = ws.root.clone();
        let svc = CaptureService::new(&root);
        let visible_ids: Vec<String> = self
            .views
            .inbox
            .visible()
            .iter()
            .map(|i| i.id.clone())
            .collect();
        match hit {
            Hit::Refresh => self.reload_inbox(),
            Hit::Capture => {
                self.show_capture();
            }
            Hit::QuickInput => {}
            Hit::QuickSubmit => {
                self.submit_inbox_quick();
            }
            Hit::AiTriage => {
                if !self.views.inbox.triage_running {
                    self.start_inbox_ai_triage();
                }
            }
            Hit::ApplyAllTriage => {
                self.apply_inbox_triage_suggestions(None);
            }
            Hit::DismissTriage => {
                self.views.inbox.triage_suggestions.clear();
                self.invalidate_main();
            }
            Hit::ToggleTriage(sug_idx) => {
                if let Some(sug) = self.views.inbox.triage_suggestions.get_mut(sug_idx) {
                    sug.selected = !sug.selected;
                    self.invalidate_main();
                }
            }
            Hit::ApplyOneTriage(sug_idx) => {
                self.apply_inbox_triage_suggestions(Some(sug_idx));
            }
            Hit::TabInbox => {
                self.views.inbox.tab = Tab::Inbox;
                self.views.inbox.scroll = 0.0;
            }
            Hit::TabArchived => {
                self.views.inbox.tab = Tab::Archived;
                self.views.inbox.scroll = 0.0;
            }
            Hit::TargetLibrary => {
                let Some(r) = self.views.inbox_layout.rect_of(Hit::TargetLibrary) else {
                    return;
                };
                self.views.inbox.target_subfolder = None;
                let current = self.views.inbox.target_library;
                let items: Vec<MenuItem<MenuAction>> = self
                    .views
                    .inbox
                    .libraries
                    .iter()
                    .enumerate()
                    .map(|(i, (name, _))| {
                        let mut item = MenuItem::new(name.clone(), MenuAction::PickInboxLibrary(i));
                        if i == current {
                            item = item.icon(Icon::CHECK);
                        }
                        item
                    })
                    .collect();
                self.overlays.menu = Some(Menu::open_anchored(items, r, self.renderer.viewport()));
            }
            Hit::PickTargetSubfolder => {
                self.open_object_picker(object_picker_host::Purpose::InboxDefaultFolder);
            }
            Hit::ClearTargetSubfolder => {
                self.views.inbox.target_subfolder = None;
                self.invalidate_main();
            }
            Hit::Archive(i) => {
                let target_dir = self
                    .views
                    .inbox
                    .target_subfolder
                    .as_ref()
                    .map(|(_, p)| p.clone())
                    .or_else(|| {
                        self.views
                            .inbox
                            .libraries
                            .get(self.views.inbox.target_library)
                            .map(|(_, dir)| dir.clone())
                    });
                let (Some(id), Some(dir)) = (visible_ids.get(i), target_dir) else {
                    return;
                };
                self.inbox_archive_item_to_folder(id, &dir);
            }
            Hit::ArchiveSubfolder(i) => {
                let Some(id) = visible_ids.get(i) else { return };
                self.open_object_picker(object_picker_host::Purpose::InboxArchiveFolder {
                    item_id: id.clone(),
                });
            }
            Hit::AppendJournal(i) => {
                let Some(id) = visible_ids.get(i) else { return };
                match self.inbox_append_item_to_today_journal(id) {
                    Ok(journal_path) => {
                        self.views.inbox.error.clear();
                        let label = journal_path
                            .strip_prefix(&root)
                            .ok()
                            .map(mochi_core::paths::forward_slash_path)
                            .unwrap_or_else(|| journal_path.display().to_string());
                        let msg = mochi_i18n::message(
                            "app.inbox.archived_to_journal",
                            &[("path", label)],
                        );
                        self.show_global_notice(&msg);
                    }
                    Err(err) => self.views.inbox.error = err,
                }
            }
            Hit::ArchiveBase(i) => {
                let Some(id) = visible_ids.get(i) else { return };
                self.open_object_picker(object_picker_host::Purpose::InboxArchiveBase {
                    item_id: id.clone(),
                });
            }
            Hit::ToTask(i) => {
                let Some(id) = visible_ids.get(i) else { return };
                let agenda = mochi_core::agenda::AgendaStore::new(&root);
                match svc.convert_to_task(id, &agenda) {
                    Ok(_) => {
                        self.views.inbox.error.clear();
                        self.views
                            .inbox
                            .triage_suggestions
                            .retain(|sug| &sug.item_id != id);
                    }
                    Err(e) => self.views.inbox.error = e.to_string(),
                }
                self.reload_inbox();
                if self.sched.view.data.is_some() {
                    self.reload_schedule();
                }
            }
            Hit::Edit(i) => {
                if let Some(item) = visible_ids
                    .get(i)
                    .and_then(|id| self.views.inbox.items.iter().find(|x| &x.id == id))
                    .cloned()
                {
                    self.views.inbox.start_edit(&item);
                    self.focus = Focus::InboxEdit;
                }
            }
            Hit::Delete(i) => {
                if let Some(id) = visible_ids.get(i) {
                    if let Err(error) = svc.remove(id) {
                        self.views.inbox.error = error.to_string();
                    } else {
                        self.views
                            .inbox
                            .triage_suggestions
                            .retain(|sug| &sug.item_id != id);
                    }
                }
                self.reload_inbox();
            }
            Hit::SaveEdit(_) => self.save_inbox_edit(),
            Hit::CancelEdit(_) => {
                self.views.inbox.editing = None;
                self.focus = Focus::Main;
            }
            Hit::OpenArchived(i) => {
                let path = visible_ids
                    .get(i)
                    .and_then(|id| self.views.inbox.items.iter().find(|x| &x.id == id))
                    .and_then(|x| {
                        x.archived_path.clone().or_else(|| {
                            x.web_clip
                                .as_ref()
                                .map(|m| root.join(&m.document).to_string_lossy().into_owned())
                        })
                    });
                if let Some(path) = path {
                    if Path::new(&path)
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("html"))
                    {
                        platform::open_external(&path);
                        return;
                    }
                    if self.open_file_from_ui(Path::new(&path)) {
                        self.state.view = WorkspaceView::Editor;
                        self.invalidate_main();
                        self.sync_state();
                    }
                }
            }
            Hit::EditField => {
                self.focus = Focus::InboxEdit;
                if let (Some((_, f)), Some(r)) = (
                    self.views.inbox.editing.as_mut(),
                    self.views.inbox_layout.rect_of(Hit::EditField),
                ) {
                    f.multiline_select(r, x, y, shift_down());
                }
            }
            Hit::Blank => {}
        }
    }

    pub(super) fn save_inbox_edit(&mut self) {
        let Some((id, field)) = self.views.inbox.editing.take() else {
            return;
        };
        self.focus = Focus::Main;
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let content = field.text().trim().to_owned();
        if content.is_empty() {
            return;
        }
        if let Err(error) = CaptureService::new(&ws.root).update(&id, Some(&content), None, None) {
            self.views.inbox.error = error.to_string();
        }
        self.reload_inbox();
    }
}

#[cfg(test)]
mod multiline_edit_tests {
    use super::*;

    #[test]
    fn inbox_edit_supports_multiline_enter_click_selection_and_ctrl_enter_save() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let svc = CaptureService::new(&root);
            svc.initialize().unwrap();
            let item = svc.add("第一行内容", "quick-capture").unwrap();
            app.state.view = WorkspaceView::Inbox;
            app.reload_inbox();
            app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let edit_btn = app
                .views
                .inbox_layout
                .rect_of(views::inbox::Hit::Edit(0))
                .unwrap();
            app.on_click(edit_btn.left + 8.0, edit_btn.top + 8.0);
            assert_eq!(app.focus, Focus::InboxEdit);
            app.paint(HWND::default()).unwrap();

            // Plain Enter inserts a newline instead of closing/saving
            assert!(app.on_edit_key(13, false, false));
            assert!(app.on_char('二'));
            assert_eq!(
                app.views.inbox.editing.as_ref().unwrap().1.text(),
                "第一行内容\n二"
            );
            app.paint(HWND::default()).unwrap();

            // Clicking top-left of EditField moves cursor back to line 1
            let field_rect = app
                .views
                .inbox_layout
                .rect_of(views::inbox::Hit::EditField)
                .unwrap();
            app.on_click(field_rect.left + 4.0, field_rect.top + 4.0);
            assert_eq!(
                app.views.inbox.editing.as_ref().unwrap().1.buffer.cursor(),
                0
            );

            // Ctrl+Enter saves the multiline draft to disk
            assert!(app.on_edit_key(13, false, true));
            assert!(app.views.inbox.editing.is_none());
            let reloaded = svc.list_items("inbox");
            assert_eq!(reloaded[0].id, item.unwrap().id);
            assert_eq!(reloaded[0].content, "第一行内容\n二");
        }
    }
}
