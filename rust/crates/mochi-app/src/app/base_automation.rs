//! 自动化界面的宿主逻辑：本地授权、后台规划和受保护的持久化。
use super::*;
use anyhow::Context;
use mochi_core::{base as model, base_automation as engine};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc;

mod panel;
pub(super) use panel::TextEdit;
const GRANTS_KEY: &str = "native.baseAutomationGrants";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Grant {
    path: PathBuf,
    table_id: String,
    view_id: String,
    rule_id: String,
    signature: String,
}
type Grants = BTreeMap<String, Grant>;
fn grants(settings: &SettingsService) -> Grants {
    settings
        .get(GRANTS_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
fn grant_key(path: &Path, table: &str, view: &str, rule: &str) -> String {
    engine::hash(&(path.to_string_lossy(), table, view, rule))
}
fn authorized(grants: &Grants, path: &Path) -> BTreeSet<String> {
    grants
        .values()
        .filter(|g| g.path == path)
        .map(|g| g.signature.clone())
        .collect()
}

#[derive(Default)]
pub(super) struct State {
    pub panel: Option<panel::Panel>,
    root: Option<PathBuf>,
    generation: u64,
    grants_raw: Option<String>,
    grants: Grants,
    cache: BTreeMap<PathBuf, Cache>,
    job: Option<mpsc::Receiver<Batch>>,
    pending: BTreeSet<PathBuf>,
    blocked: BTreeSet<PathBuf>,
    timer_due: Option<u64>,
    last_error: String,
}
#[derive(Clone, Default)]
struct Cache {
    stamp: Option<(std::time::SystemTime, u64)>,
    next_due: u64,
    snapshot: engine::Snapshot,
    consent: BTreeSet<String>,
}
struct Plan {
    path: PathBuf,
    original: String,
    document: model::BaseDocument,
    content: Option<String>,
    cache: Cache,
}
struct Batch {
    root: PathBuf,
    generation: u64,
    plans: Vec<Plan>,
    errors: Vec<String>,
}

impl State {
    fn next_deadline(&self) -> Option<u64> {
        if self.job.is_some() {
            return None;
        }
        if !self.pending.is_empty() {
            return Some(0);
        }
        self.cache
            .iter()
            .filter(|(path, _)| !self.blocked.contains(*path))
            .map(|(_, cache)| cache.next_due)
            .filter(|due| *due != u64::MAX)
            .min()
    }

    fn take_timer_request(&mut self, now: u64) -> Option<u32> {
        let due = self.next_deadline()?.max(now.saturating_add(1));
        if self.timer_due.is_some_and(|armed| armed <= due) {
            return None;
        }
        // Win32 caps a timer interval at USER_TIMER_MAXIMUM. Preserve the
        // absolute deadline so ordinary input cannot continually postpone it.
        let delay = due.saturating_sub(now).clamp(1, 0x7fff_ffff) as u32;
        self.timer_due = Some(now.saturating_add(u64::from(delay)));
        Some(delay)
    }
}

fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}
fn in_workspace(path: &Path, root: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mcb"))
        && path
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_some_and(|(p, r)| p.starts_with(r))
}

/// 本次写入新增的运行里由「发送通知」动作产生的消息：(规则名称, 通知文本)。
fn new_notifications(original: &str, result: &model::BaseDocument) -> Vec<(String, String)> {
    let before = model::parse_base_document(original)
        .map(|doc| {
            engine::runtime(&doc)
                .runs
                .into_iter()
                .map(|run| run.id)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    engine::runtime(result)
        .runs
        .into_iter()
        .filter(|run| !before.contains(&run.id))
        .flat_map(|run| {
            let name = engine::scope(result, &run.table_id, &run.view_id)
                .ok()
                .and_then(|(_, view)| engine::rules(view).ok())
                .and_then(|rules| rules.into_iter().find(|rule| rule.id == run.rule_id))
                .map(|rule| rule.name)
                .unwrap_or_default();
            run.notifications
                .into_iter()
                .map(move |message| (name.clone(), message))
        })
        .collect()
}

fn plan_file(
    path: &Path,
    cache: &Cache,
    consent: BTreeSet<String>,
    now: u64,
) -> anyhow::Result<Option<Plan>> {
    let current_stamp = stamp(path).context(mochi_i18n::pick(
        "无法读取自动化文件",
        "Failed to read automation file",
    ))?;
    anyhow::ensure!(
        current_stamp.1 <= engine::MAX_FILE_BYTES,
        "{}",
        mochi_i18n::pick(
            "自动化文件超过 10 MiB",
            "Automation file exceeds 10 MiB limit"
        )
    );
    if cache.stamp == Some(current_stamp) && cache.consent == consent && now < cache.next_due {
        return Ok(None);
    }
    let original = std::fs::read_to_string(path)?;
    let document = model::parse_base_document(&original)?;
    let (result, snapshot) = engine::evaluate(&document, &cache.snapshot, &consent, now)?;
    let content = if result != document {
        Some(model::serialize_base_document(&result)?)
    } else {
        None
    };
    let next_due = next_interval_deadline(&result, &consent, now)?;
    Ok(Some(Plan {
        path: path.into(),
        original,
        document: result,
        content,
        cache: Cache {
            stamp: Some(current_stamp),
            next_due,
            snapshot,
            consent,
        },
    }))
}

fn next_interval_deadline(
    document: &model::BaseDocument,
    consent: &BTreeSet<String>,
    now: u64,
) -> anyhow::Result<u64> {
    let mut next_due = u64::MAX;
    for table in &document.tables {
        for view in &table.views {
            for rule in engine::rules(view)? {
                if !rule.enabled
                    || !consent.contains(&engine::signature(document, table, view, &rule))
                {
                    continue;
                }
                if let engine::Trigger::Interval { minutes, start_at } = rule.trigger {
                    if minutes > 0 {
                        let interval = u64::from(minutes) * 60_000;
                        let next = if now < start_at {
                            start_at
                        } else {
                            start_at.saturating_add(
                                ((now - start_at) / interval + 1).saturating_mul(interval),
                            )
                        };
                        next_due = next_due.min(next);
                    }
                }
            }
        }
    }
    Ok(next_due)
}

impl App {
    pub(super) fn publish_automation_notifications(
        &mut self,
        original: &str,
        result: &model::BaseDocument,
    ) {
        for (rule, message) in new_notifications(original, result) {
            let title = if rule.is_empty() {
                mochi_i18n::text("app.automation.notify_title").to_owned()
            } else {
                rule
            };
            self.publish_notification(
                crate::ui::notifications::Category::Automation,
                &title,
                &message,
            );
        }
    }

    fn automation_sync_context(&mut self) {
        let root = self.shell.workspace().map(|w| w.root.clone());
        if self.automation.root != root {
            self.automation.root = root.clone();
            self.automation.generation = self.automation.generation.wrapping_add(1);
            self.automation.cache.clear();
            self.automation.job = None;
            self.automation.pending.clear();
            self.automation.blocked.clear();
            self.automation.timer_due = None;
            self.automation.grants_raw = None;
            self.automation.grants.clear();
        }
        if root.is_none() {
            return;
        }
        let raw = self.settings.get(GRANTS_KEY);
        if self.automation.grants_raw != raw {
            let consent: Grants = raw
                .as_deref()
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
            let paths: BTreeSet<_> = consent.values().map(|grant| grant.path.clone()).collect();
            for path in &paths {
                if authorized(&consent, path) != authorized(&self.automation.grants, path) {
                    self.automation.pending.insert(path.clone());
                }
            }
            self.automation.cache.retain(|path, _| paths.contains(path));
            self.automation.pending.retain(|path| paths.contains(path));
            self.automation.blocked.retain(|path| paths.contains(path));
            self.automation.grants = consent;
            self.automation.grants_raw = raw;
        }
        // Editing is checked only when a window event already wakes the UI.
        // A blocked document owns no retry timer while the user is editing it.
        let unblocked: Vec<_> = self
            .automation
            .blocked
            .iter()
            .filter(|path| !self.automation_file_busy(path))
            .cloned()
            .collect();
        for path in unblocked {
            self.automation.blocked.remove(&path);
            self.automation.pending.insert(path);
        }
    }

    pub(super) fn automation_timer_request(&mut self) -> Option<u32> {
        if !self.has_automations() || crate::window_launch::current().secondary {
            return None;
        }
        self.automation_sync_context();
        self.automation.take_timer_request(engine::now_ms())
    }

    pub(super) fn automation_file_events(&mut self, events: &[mochi_core::watcher::WatchEvent]) {
        if !self.has_automations() || crate::window_launch::current().secondary {
            return;
        }
        self.automation_sync_context();
        use mochi_core::watcher::WatchChangeType;
        for grant in self.automation.grants.values() {
            let changed = events.iter().any(|event| {
                let directory = matches!(
                    event.kind,
                    WatchChangeType::AddDir
                        | WatchChangeType::UnlinkDir
                        | WatchChangeType::RenameDir
                );
                [Some(event.path.as_path()), event.old_path.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|path| {
                        mochi_core::paths::same_path(&grant.path, path)
                            || (directory && grant.path.starts_with(path))
                    })
            });
            if changed {
                self.automation.pending.insert(grant.path.clone());
            }
        }
    }

    pub(super) fn automation_timer(&mut self) -> bool {
        self.automation.timer_due = None;
        self.automation_ready()
    }

    /// A planning batch posts its own completion message; no polling timer is
    /// kept alive while the background pool owns the job.
    pub fn automation_ready(&mut self) -> bool {
        if !self.has_automations() || crate::window_launch::current().secondary {
            return false;
        }
        self.automation_sync_context();
        let Some(root) = self.automation.root.clone() else {
            return false;
        };
        let mut dirty = false;
        let consent = self.automation.grants.clone();
        if let Some(job) = &self.automation.job {
            match job.try_recv() {
                Ok(batch) => {
                    self.automation.job = None;
                    if batch.root == root && batch.generation == self.automation.generation {
                        for mut plan in batch.plans {
                            if self.automation_file_busy(&plan.path) {
                                self.automation.blocked.insert(plan.path);
                                continue;
                            }
                            if authorized(&consent, &plan.path) != plan.cache.consent
                                || !in_workspace(&plan.path, &root)
                            {
                                continue;
                            }
                            if let Some(content) = &plan.content {
                                match self.persist_automation(
                                    &plan.path,
                                    &plan.original,
                                    content,
                                    &plan.document,
                                ) {
                                    Ok(()) => {
                                        plan.cache.stamp = stamp(&plan.path);
                                        self.publish_automation_notifications(
                                            &plan.original,
                                            &plan.document,
                                        );
                                        self.publish_notification(
                                            crate::ui::notifications::Category::Automation,
                                            mochi_i18n::pick(
                                                "表格自动化已完成",
                                                "Table Automation Completed",
                                            ),
                                            &if mochi_i18n::is_english() {
                                                format!(
                                                    "Automation changes saved for {}.",
                                                    plan.path
                                                        .file_name()
                                                        .unwrap_or_default()
                                                        .to_string_lossy()
                                                )
                                            } else {
                                                format!(
                                                    "{} 的自动化修改已保存。",
                                                    plan.path
                                                        .file_name()
                                                        .unwrap_or_default()
                                                        .to_string_lossy()
                                                )
                                            },
                                        );
                                        self.invalidate_main();
                                        dirty = true;
                                    }
                                    Err(error) => {
                                        dirty |= self.automation_error(&error.to_string());
                                        continue;
                                    }
                                }
                            } else if stamp(&plan.path) != plan.cache.stamp {
                                continue;
                            }
                            self.automation.cache.insert(plan.path, plan.cache);
                        }
                        for error in batch.errors {
                            dirty |= self.automation_error(&error);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => {
                    self.automation.job = None;
                    dirty |= self.automation_error(mochi_i18n::pick("自动化后台任务意外退出，下次检查会重试", "Automation background worker exited unexpectedly; will retry on next check"));
                }
            }
        }
        let now = engine::now_ms();
        for (path, cache) in &self.automation.cache {
            if cache.next_due <= now && !self.automation.blocked.contains(path) {
                self.automation.pending.insert(path.clone());
            }
        }
        // Only event-invalidated files and exact interval deadlines become work.
        let paths: Vec<_> = self.automation.pending.iter().cloned().collect();
        let mut work = vec![];
        for path in paths {
            self.automation.pending.remove(&path);
            if self.automation_file_busy(&path) {
                self.automation.blocked.insert(path);
                continue;
            }
            work.push((
                path.clone(),
                self.automation
                    .cache
                    .get(&path)
                    .cloned()
                    .unwrap_or_default(),
                authorized(&consent, &path),
            ));
            // Consume this deadline even if planning fails. A later file or
            // editing event retries it without creating an error polling loop.
            if let Some(cache) = self.automation.cache.get_mut(&path) {
                cache.next_due = u64::MAX;
            }
            if work.len() == 8 {
                break;
            }
        }
        if work.is_empty() {
            return dirty;
        }
        let (tx, rx) = mpsc::channel();
        self.automation.job = Some(rx);
        let generation = self.automation.generation;
        let hwnd_raw = self.hwnd_raw;
        let submitted = mochi_core::foundation::work_pool::background().spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut batch = Batch {
                    root,
                    generation,
                    plans: vec![],
                    errors: vec![],
                };
                for (path, cache, consent) in work {
                    if !in_workspace(&path, &batch.root) {
                        continue;
                    }
                    match plan_file(&path, &cache, consent, engine::now_ms()) {
                        Ok(Some(plan)) => batch.plans.push(plan),
                        Ok(None) => {}
                        Err(error) => batch.errors.push(format!(
                            "{}：{error}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )),
                    }
                }
                batch
            }));
            if let Ok(batch) = result {
                let _ = tx.send(batch);
            }
            drop(tx);
            // SAFETY: Posts a scalar wakeup to the UI thread; the channel owns
            // the result and the workspace generation rejects stale batches.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    platform::WM_APP_BASE_AUTOMATION_READY,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
        if let Err(error) = submitted {
            self.automation.job = None;
            dirty |= self.automation_error(&error.to_string());
        }
        dirty
    }

    fn automation_error(&mut self, error: &str) -> bool {
        if self.automation.last_error != error {
            self.automation.last_error = error.into();
            self.show_global_error_in(
                crate::ui::notifications::Category::Automation,
                mochi_i18n::message("app.automation.save_failed", &[("error", error.to_owned())]),
            );
            return true;
        }
        false
    }
    fn automation_file_busy(&self, path: &Path) -> bool {
        self.automation
            .panel
            .as_ref()
            .is_some_and(|p| p.path == path)
            || self.shell.tabs().iter().any(|tab| {
                if !tab.path().is_some_and(|open| same_path(open, path)) {
                    return false;
                }
                match &tab.kind {
                    TabKind::Viewer {
                        content: viewer::Content::Base(state),
                        ..
                    } => state.inline_edit.is_some() || state.has_unsaved_changes(),
                    _ => {
                        tab.dirty()
                            || tab
                                .buffer()
                                .is_some_and(|buffer| buffer.composition().is_some())
                    }
                }
            })
            || self.overlays.dialog.as_ref().is_some_and(|d| {
                d.buttons.iter().any(
                |b| matches!(&b.action,DialogAction::BaseEdit { path: p, .. } if same_path(p,path)),
            )
            })
    }
    fn persist_automation(
        &mut self,
        path: &Path,
        original: &str,
        content: &str,
        document: &model::BaseDocument,
    ) -> anyhow::Result<()> {
        let _gate = engine::MUTATION_GATE.try_lock().map_err(|_| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::pick(
                    "另一个表格操作正在保存，请稍后重试",
                    "Another table operation is saving; please try again shortly"
                )
            )
        })?;
        let _file_lock = engine::FileLock::acquire(path)?;
        anyhow::ensure!(
            self.shell
                .workspace()
                .is_some_and(|w| in_workspace(path, &w.root)),
            "{}",
            mochi_i18n::pick(
                "文件不在当前工作区",
                "File is outside the current workspace"
            )
        );
        let disk_raw = std::fs::read_to_string(path)?;
        let disk_document = model::parse_base_document(&disk_raw)?;
        let original_document = model::parse_base_document(original)?;
        anyhow::ensure!(
            disk_document == original_document,
            "{}",
            mochi_i18n::pick(
                "表格结构已被修改，请重新打开自动化面板后再试",
                "Table schema changed; reopen the automation panel and try again"
            )
        );
        for tab in self.shell.tabs_mut() {
            if let TabKind::Viewer {
                path: open,
                content: viewer::Content::Base(state),
            } = &mut tab.kind
            {
                if same_path(open, path) {
                    anyhow::ensure!(
                        state.document == disk_document,
                        "{}",
                        mochi_i18n::pick(
                            "文档有未保存修改，请保存后重试",
                            "Document has unsaved edits; save first and try again"
                        )
                    );
                    // A formatting-only or already-synchronized disk write must
                    // refresh the baseline before the structured API commits.
                    state.saved_raw = disk_raw.clone();
                    state.saved_document = disk_document.clone();
                    state.dirty = false;
                    state.error.clear();
                }
            }
        }
        mochi_core::files::FileService::new().write_file_safe(path, content)?;
        for tab in self.shell.tabs_mut() {
            if let TabKind::Viewer {
                path: open,
                content: viewer::Content::Base(state),
            } = &mut tab.kind
            {
                if same_path(open, path) && !state.has_unsaved_changes() {
                    // 保留视口位置、选中的视图、筛选和搜索条件，以及行详情的位置。
                    let active_table = state.document.active_table_id.clone();
                    let active_views: BTreeMap<_, _> = state
                        .document
                        .tables
                        .iter()
                        .map(|t| (t.id.clone(), t.active_view_id.clone()))
                        .collect();
                    state.document = document.clone();
                    state.document.active_table_id = active_table;
                    for table in &mut state.document.tables {
                        if let Some(view) = active_views.get(&table.id) {
                            table.active_view_id = view.clone();
                        }
                    }
                    state.saved_raw = content.into();
                    // Keep the exact parsed on-disk baseline. If preserving the
                    // current table/view selection differs from the file, the tab
                    // correctly remains dirty and can save that local preference.
                    if let Ok(saved) = model::parse_base_document(&state.saved_raw) {
                        state.saved_document = saved;
                    }
                    state.error.clear();
                }
            }
        }
        self.sync_linked_bases_from_open_tab(path);
        self.automation.last_error.clear();
        Ok(())
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    mochi_core::paths::same_path(a, b)
        || a.canonicalize()
            .ok()
            .zip(b.canonicalize().ok())
            .is_some_and(|(ca, cb)| mochi_core::paths::same_path(&ca, &cb))
}
