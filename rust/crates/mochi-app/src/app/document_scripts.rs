//! 文档按钮调用同一原生工具注册表，保留工具的权限、提案和命令审阅。
use super::*;
use anyhow::{ensure, Context};
use mochi_core::foundation::work_pool;
use serde::Deserialize;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    tool: String,
    args: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    label: String,
    tools: Vec<Step>,
}
fn parse(raw: &str) -> anyhow::Result<Script> {
    ensure!(
        raw.len() <= 64 * 1024,
        mochi_i18n::text("app.script.validation.size_limit")
    );
    let script: Script =
        serde_json::from_str(raw).context(mochi_i18n::text("app.script.validation.json_schema"))?;
    ensure!(
        !script.label.trim().is_empty() && script.label.len() <= 240,
        mochi_i18n::text("app.script.validation.label_length")
    );
    ensure!(
        !script.tools.is_empty() && script.tools.len() <= 32,
        mochi_i18n::text("app.script.validation.step_count")
    );
    for step in &script.tools {
        ensure!(
            step.args.is_object() && mochi_core::ai::tools::definitions::find(&step.tool).is_some(),
            "{}",
            mochi_i18n::message(
                "app.script.validation.invalid_tool",
                &[("tool", step.tool.clone())]
            )
        );
    }
    Ok(script)
}
fn body(raw: &str) -> &str {
    let rest = raw.split_once('\n').map(|(_, s)| s).unwrap_or("");
    rest.rsplit_once("```")
        .map(|(s, _)| s.trim())
        .unwrap_or(rest.trim())
}
enum Outcome {
    Done,
    Pending(PendingReview, Vec<Step>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchKind {
    Inbox,
    Shell,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct ApprovalWatch {
    kind: WatchKind,
    id: String,
}
#[derive(Clone, Debug)]
enum ReviewKind {
    Console(Value),
    External {
        watches: Vec<ApprovalWatch>,
        manual: bool,
    },
}
#[derive(Clone, Debug)]
struct PendingReview {
    kind: ReviewKind,
    payload: Value,
}
#[derive(Clone, Debug)]
struct Continuation {
    review: PendingReview,
    remaining: Vec<Step>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReviewProgress {
    Unmatched,
    Waiting,
    Ready,
    Failed,
}
#[derive(Clone, Debug)]
struct ScriptUiContext {
    root: PathBuf,
    active_path: Option<PathBuf>,
    content: MainContent,
    viewport: Rect,
    focus: Focus,
}

impl ScriptUiContext {
    fn capture(app: &App) -> Option<Self> {
        Some(Self {
            root: app.shell.workspace()?.root.clone(),
            active_path: app.active_file_path(),
            content: app.content(),
            viewport: app.renderer.viewport(),
            focus: app.focus,
        })
    }
    fn matches(&self, app: &App) -> bool {
        let root = app
            .shell
            .workspace()
            .map(|workspace| workspace.root.as_path());
        let active_path = app.active_file_path();
        let same_path = |left: Option<&Path>, right: Option<&Path>| match (left, right) {
            (None, None) => true,
            (Some(a), Some(b)) => mochi_core::paths::paths_equal(a, b),
            _ => false,
        };
        same_path(Some(self.root.as_path()), root)
            && same_path(self.active_path.as_deref(), active_path.as_deref())
            && self.content == app.content()
            && self.viewport == app.renderer.viewport()
    }
}

impl PendingReview {
    fn resolve(&mut self, kind: WatchKind, id: &str, status: &str) -> ReviewProgress {
        let ReviewKind::External { watches, manual } = &mut self.kind else {
            return ReviewProgress::Unmatched;
        };
        let Some(index) = watches
            .iter()
            .position(|watch| watch.kind == kind && watch.id == id)
        else {
            return ReviewProgress::Unmatched;
        };
        match status {
            "applied" | "completed" => {
                watches.remove(index);
                if watches.is_empty() && !*manual {
                    ReviewProgress::Ready
                } else {
                    ReviewProgress::Waiting
                }
            }
            "rejected" | "error" | "conflict" | "cancelled" => ReviewProgress::Failed,
            _ => ReviewProgress::Waiting,
        }
    }
    fn needs_manual_continue(&self) -> bool {
        matches!(&self.kind, ReviewKind::External { manual: true, .. })
    }
    fn console_proposal(&self) -> Option<&Value> {
        if let ReviewKind::Console(proposal) = &self.kind {
            Some(proposal)
        } else {
            None
        }
    }
    fn mark_manual(&mut self, kind: WatchKind, id: &str) {
        if let ReviewKind::External { watches, manual } = &mut self.kind {
            watches.retain(|watch| watch.kind != kind || watch.id != id);
            *manual = true;
        }
    }
    fn watches(&self) -> Vec<ApprovalWatch> {
        if let ReviewKind::External { watches, .. } = &self.kind {
            watches.clone()
        } else {
            Vec::new()
        }
    }
}

fn collect_watch(
    value: &Value,
    kind: WatchKind,
    watches: &mut Vec<ApprovalWatch>,
    complete: &mut bool,
) {
    if let Some(items) = value.as_array() {
        for item in items {
            collect_watch(item, kind, watches, complete);
        }
        return;
    }
    let Some(object) = value.as_object() else {
        *complete = false;
        return;
    };
    let id = match kind {
        WatchKind::Inbox => object.get("inboxId").and_then(Value::as_str),
        WatchKind::Shell => object
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| object.get("requestId").and_then(Value::as_str)),
    };
    if let Some(id) = id.filter(|id| !id.is_empty()) {
        let watch = ApprovalWatch {
            kind,
            id: id.to_owned(),
        };
        if !watches.contains(&watch) {
            watches.push(watch);
        }
    } else {
        *complete = false;
    }
}

fn pending_review(data: &Value) -> Option<PendingReview> {
    if let Some(proposal) = data.get("pendingConsoleAction").filter(|v| v.is_object()) {
        return Some(PendingReview {
            kind: ReviewKind::Console(proposal.clone()),
            payload: data.clone(),
        });
    }
    let mut watches = Vec::new();
    let mut complete = true;
    let mut found = false;
    for key in [
        "pendingFileOperation",
        "pendingFileOperations",
        "pendingBlockEdit",
        "pendingBlockEdits",
    ] {
        if let Some(value) = data.get(key) {
            found = true;
            collect_watch(value, WatchKind::Inbox, &mut watches, &mut complete);
        }
    }
    if let Some(value) = data.get("pendingShellCommand") {
        found = true;
        collect_watch(value, WatchKind::Shell, &mut watches, &mut complete);
    }
    let status = data["status"].as_str();
    let has_operation_id = ["operationId", "jobId", "runId", "requestId"]
        .iter()
        .any(|key| {
            data.get(*key)
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
        });
    let unapplied = data["applied"] == false
        || status == Some("pending") && has_operation_id
        || matches!(status, Some("queued" | "running" | "in_progress")) && has_operation_id;
    if !found && !unapplied {
        return None;
    }
    let manual = !complete || watches.is_empty() || (!found && unapplied);
    Some(PendingReview {
        kind: ReviewKind::External { watches, manual },
        payload: data.clone(),
    })
}

#[derive(Default)]
pub(super) struct State {
    rx: Option<Receiver<std::result::Result<Outcome, String>>>,
    cancel: Option<Arc<AtomicBool>>,
    root: Option<PathBuf>,
    source_path: Option<PathBuf>,
    session_id: Option<String>,
    ui_context: Option<ScriptUiContext>,
    pending: Option<Continuation>,
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}
impl State {
    /// Timer polling is needed only while the worker is active.
    pub(super) fn pending(&self) -> bool {
        self.rx.is_some()
    }
    pub(super) fn busy(&self) -> bool {
        self.rx.is_some() || self.pending.is_some()
    }
    fn awaiting_review(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn needs_review_reconcile(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| !pending.review.watches().is_empty())
    }
    fn request_stop(&self) -> bool {
        if let Some(cancel) = self.cancel.as_ref().filter(|_| self.rx.is_some()) {
            cancel.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }
}
impl App {
    pub(in crate::app) fn capture_script_input_context(&mut self) {
        if self.document_scripts.pending() && self.ai.run.is_none() {
            self.document_scripts.ui_context = ScriptUiContext::capture(self);
        }
    }
    pub(super) fn insert_script_button(&mut self) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        buffer.insert("\n```mochi-button\n{\"label\":\"向 AI 提问\",\"tools\":[{\"tool\":\"console_navigate\",\"args\":{\"action\":\"open\",\"data\":{\"module\":\"ai\",\"prompt\":\"请帮我总结这份文档\"}}}]}\n```\n");
        self.doc.invalidate();
        self.after_doc_edit(false);
    }
    pub(super) fn hover_script_button_delete(&self, x: f32, y: f32) -> bool {
        self.content() == MainContent::Document
            && self.editor_area.contains(x, y)
            && self
                .doc
                .script_buttons(self.editor_area, self.shell.active_scroll())
                .into_iter()
                .any(|(_, rect, _)| DocPane::script_button_delete_rect(rect).contains(x, y))
    }

    pub(super) fn paint_script_buttons(&mut self, p: &Palette) {
        if self.content() != MainContent::Document {
            return;
        }
        let pointer = self.window_motion.pointer_pos.or(self.block_pointer);
        self.list.push_clip(self.editor_area);
        let allowed = mochi_core::script_security::ensure_allowed(
            &self.settings,
            self.active_file_path().as_deref(),
        )
        .is_ok();
        for (_, rect, label) in self
            .doc
            .script_buttons(self.editor_area, self.shell.active_scroll())
        {
            let button = rect.inset(crate::ui::layout::Edges::xy(4.0, 5.0));
            let del_rect = DocPane::script_button_delete_rect(rect);
            let del_hover = pointer.is_some_and(|(px, py)| del_rect.contains(px, py));
            self.list.rounded_rect(button, 6.0, p.surface);
            self.list.rounded_border(button, 6.0, p.border);
            self.list.icon_centered(
                Rect::from_size(button.left + 8.0, button.top + 6.0, 20.0, 20.0),
                if allowed { Icon::PLAY } else { Icon::SHIELD },
                18.0,
                p.foreground,
            );
            self.list.text(
                Rect::new(
                    button.left + 38.0,
                    button.top + 5.0,
                    (del_rect.left - 6.0).max(button.left + 38.0),
                    button.bottom - 4.0,
                ),
                if allowed {
                    label
                } else {
                    mochi_i18n::message("app.script.protected_button_label", &[("label", label)])
                },
                TextStyle::Label,
                p.foreground,
            );
            if del_hover {
                self.list
                    .rounded_rect(del_rect, 4.0, theme::mix(p.danger, p.surface, 0.14));
            }
            self.list.icon_centered(
                del_rect,
                Icon::X,
                14.0,
                if del_hover { p.danger } else { p.muted },
            );
        }
        self.list.pop_clip();
    }
    pub(super) fn click_script_button(&mut self, x: f32, y: f32, edit: bool) -> bool {
        if self.content() != MainContent::Document
            || self.shell.active().is_some_and(|t| t.source_mode())
            || !self.editor_area.contains(x, y)
        {
            return false;
        }
        let Some((range, row_rect, _)) = self
            .doc
            .script_buttons(self.editor_area, self.shell.active_scroll())
            .into_iter()
            .find(|(_, r, _)| r.contains(x, y))
        else {
            return false;
        };
        if !edit && DocPane::script_button_delete_rect(row_rect).contains(x, y) {
            return self.delete_script_button_range(range);
        }
        if !edit {
            if let Err(reason) = mochi_core::script_security::ensure_allowed(
                &self.settings,
                self.active_file_path().as_deref(),
            ) {
                self.block_document_script(reason);
                return true;
            }
        }
        if self.document_scripts.awaiting_review() {
            self.show_script_review_dialog(String::new());
            return true;
        }
        if self.document_scripts.pending() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.already_running"),
            );
            return true;
        }
        let Some(path) = self.active_file_path() else {
            return false;
        };
        let Some(original) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| b.text().get(range.clone()))
            .map(str::to_owned)
        else {
            return false;
        };
        if edit {
            let mut field = TextField::localized("app.script.json_placeholder").code_multiline();
            field.set_text(body(&original));
            self.overlays.dialog = Some(Dialog {
                title: mochi_i18n::text("app.script.edit_title").into(),
                description: mochi_i18n::text("app.script.edit_description").into(),
                field: Some(field),
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: None,
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.menu.delete").into(),
                        kind: ButtonKind::Danger,
                        action: DialogAction::ScriptButtonDelete {
                            path: path.clone(),
                            start: range.start,
                            original: original.clone(),
                        },
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.common.save").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ScriptButtonSave {
                            path,
                            start: range.start,
                            original,
                        },
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            self.focus = Focus::Dialog;
        } else {
            match parse(body(&original)).and_then(|s| self.start_script_steps(s.tools, path)) {
                Ok(()) => {}
                Err(e) => self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.script.not_executed", &[("error", format!("{e:#}"))]),
                ),
            }
        }
        true
    }
    fn delete_script_button_range(&mut self, range: std::ops::Range<usize>) -> bool {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return false;
        };
        if buffer.composition().is_some() || range.end > buffer.text().len() {
            return false;
        }
        let del_range = script_button_deletion_range(buffer.text(), range);
        buffer.replace_range(del_range, "");
        self.doc.invalidate();
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
        true
    }
    pub(super) fn delete_script_button_from_dialog(
        &mut self,
        path: &Path,
        start: usize,
        original: &str,
    ) {
        let result = (|| -> anyhow::Result<()> {
            ensure!(
                self.active_file_path().as_deref() == Some(path),
                mochi_i18n::text("app.script.document_changed")
            );
            let b = self
                .shell
                .active_buffer_mut()
                .context(mochi_i18n::text("app.script.document_closed"))?;
            ensure!(
                b.composition().is_none()
                    && b.text().get(start..start + original.len()) == Some(original),
                mochi_i18n::text("app.script.source_changed")
            );
            let del_range = script_button_deletion_range(b.text(), start..start + original.len());
            b.replace_range(del_range, "");
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.close_dialog();
                self.doc.invalidate();
                self.focus = Focus::Main;
                self.editor_engaged = true;
                self.after_doc_edit(true);
            }
            Err(e) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = format!("{e:#}");
                }
            }
        }
    }
    pub(super) fn save_script_button(&mut self, path: &Path, start: usize, original: &str) {
        let result = (|| -> anyhow::Result<()> {
            let raw = self
                .overlays
                .dialog
                .as_ref()
                .and_then(|d| d.field.as_ref())
                .context(mochi_i18n::text("app.script.editor_closed"))?
                .text()
                .to_owned();
            parse(&raw)?;
            ensure!(
                self.active_file_path().as_deref() == Some(path),
                mochi_i18n::text("app.script.document_changed")
            );
            let b = self
                .shell
                .active_buffer_mut()
                .context(mochi_i18n::text("app.script.document_closed"))?;
            ensure!(
                b.composition().is_none()
                    && b.text().get(start..start + original.len()) == Some(original),
                mochi_i18n::text("app.script.source_changed")
            );
            b.replace_range(
                start..start + original.len(),
                &format!("```mochi-button\n{raw}\n```\n"),
            );
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.close_dialog();
                self.doc.invalidate();
                self.after_doc_edit(false);
            }
            Err(e) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = format!("{e:#}");
                }
            }
        }
    }
    fn start_script_steps(&mut self, steps: Vec<Step>, source_path: PathBuf) -> anyhow::Result<()> {
        mochi_core::script_security::ensure_allowed(&self.settings, Some(&source_path))
            .map_err(anyhow::Error::msg)?;
        ensure!(
            !self.ai_generation_active() && !self.document_scripts.busy(),
            mochi_i18n::text("app.script.other_task_running")
        );
        let ws = self
            .shell
            .workspace()
            .context(mochi_i18n::text("app.workspace.open_first"))?;
        let root = ws.root.clone();
        let index = ws.index.clone();
        let ui_context = ScriptUiContext::capture(self);
        let host = self
            .ai
            .host
            .clone()
            .context(mochi_i18n::text("app.script.tool_host_unavailable"))?;
        let permissions = self
            .ai
            .permissions
            .clone()
            .context(mochi_i18n::text("app.script.tool_permissions_unavailable"))?;
        let settings = self.settings.clone();
        if let Ok(mut snapshot) = self.ai.snapshot.lock() {
            snapshot.active_document = self.ai_active_document();
            snapshot.active_text = self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .map(|b| b.text().to_owned());
            snapshot.selected_knowledge_base = self.shell.tree_root();
        }
        let session_id = self
            .ai
            .snapshot
            .lock()
            .ok()
            .and_then(|snapshot| snapshot.session_id.clone());
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = cancel.clone();
        self.document_scripts = State {
            rx: Some(rx),
            cancel: Some(cancel),
            root: Some(root.clone()),
            source_path: Some(source_path.clone()),
            session_id,
            ui_context,
            pending: None,
        };
        work_pool::background()
            .spawn(move || {
                use mochi_core::ai::{
                    models::{AiToolCall, AiToolFunction},
                    tools::registry::{self, ToolServices},
                };
                let services = ToolServices {
                    host,
                    permissions,
                    git: Arc::new(mochi_core::git::GitService::new(&root)),
                    agenda: Arc::new(mochi_core::agenda::AgendaStore::new(&root)),
                    settings: Arc::new(AppSettings::new(settings.clone())),
                    search: Arc::new(SearchService::new(&root, index)),
                    memory: mochi_core::memory::MemoryStore::open(&root)
                        .ok()
                        .map(|m| Arc::new(Mutex::new(m))),
                };
                let tools = registry::build(&services);
                let result = (|| -> std::result::Result<Outcome, String> {
                    for (i, step) in steps.iter().enumerate() {
                        // 每步复核：运行中撤销信任或完全禁用后，不启动后续工具。
                        mochi_core::script_security::ensure_allowed(&settings, Some(&source_path))?;
                        if stopped.load(Ordering::Relaxed) {
                            return Err(mochi_i18n::text("app.script.cancelled").into());
                        }
                        let call = AiToolCall {
                            id: format!("button-{i}"),
                            function: AiToolFunction {
                                name: step.tool.clone(),
                                arguments: step.args.to_string(),
                            },
                            ..Default::default()
                        };
                        let output = tools.execute(&call);
                        if stopped.load(Ordering::Relaxed) {
                            return Err(mochi_i18n::text(
                                "app.script.cancelled_current_may_finish",
                            )
                            .into());
                        }
                        let result: Value =
                            serde_json::from_str(&output).map_err(|e| e.to_string())?;
                        if stopped.load(Ordering::Relaxed) {
                            return Err(mochi_i18n::text(
                                "app.script.cancelled_current_may_finish",
                            )
                            .into());
                        }
                        if result["ok"] != true {
                            return Err(result["error"]
                                .as_str()
                                .unwrap_or(mochi_i18n::text("app.script.tool_failed"))
                                .into());
                        }
                        if let Some(review) = pending_review(&result["data"]) {
                            if stopped.load(Ordering::Relaxed) {
                                return Err(mochi_i18n::text(
                                    "app.script.cancelled_remaining_skipped",
                                )
                                .into());
                            }
                            return Ok(Outcome::Pending(review, steps[i + 1..].to_vec()));
                        }
                    }
                    if stopped.load(Ordering::Relaxed) {
                        return Err(
                            mochi_i18n::text("app.script.cancelled_remaining_skipped").into()
                        );
                    }
                    Ok(Outcome::Done)
                })();
                let _ = tx.send(result);
            })
            .expect("submit worker task");
        self.show_global_notice_in(
            crate::ui::notifications::Category::Document,
            mochi_i18n::text("app.script.running"),
        );
        Ok(())
    }
    pub(super) fn poll_document_script(&mut self) {
        let Some(result) = self
            .document_scripts
            .rx
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        else {
            if !self.document_scripts.pending() {
                self.reconcile_document_script_review();
            }
            return;
        };
        self.document_scripts.rx = None;
        if self.shell.workspace().map(|w| &w.root) != self.document_scripts.root.as_ref() {
            self.document_scripts = State::default();
            return;
        }
        match result {
            Ok(Outcome::Done) => {
                self.document_scripts = State::default();
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.script.completed"),
                );
            }
            Err(e) => {
                self.document_scripts = State::default();
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.script.stopped", &[("error", e)]),
                );
            }
            Ok(Outcome::Pending(review, remaining)) => {
                self.document_scripts.pending = Some(Continuation { review, remaining });
                self.reconcile_document_script_review();
                if self.document_scripts.awaiting_review() {
                    self.show_script_review_dialog(String::new());
                }
            }
        }
    }
    fn reconcile_document_script_review(&mut self) {
        let Some(root) = self.document_scripts.root.clone() else {
            return;
        };
        let Some(continuation) = self.document_scripts.pending.as_ref() else {
            return;
        };
        let session_id = self.document_scripts.session_id.clone();
        let watches = continuation.review.watches();
        let mut unresolved = Vec::new();
        let mut statuses = Vec::with_capacity(watches.len());
        for watch in watches {
            let status = match watch.kind {
                WatchKind::Inbox => mochi_core::ai::agent_inbox::AgentInboxService::new(&root)
                    .find(&watch.id)
                    .map(|entry| entry.status().to_owned()),
                WatchKind::Shell => self
                    .ai
                    .export_requests
                    .as_ref()
                    .and_then(|queue| queue.get(&watch.id))
                    .map(|request| request.state)
                    .or_else(|| {
                        self.document_script_shell_status(&root, session_id.as_deref(), &watch.id)
                    }),
            };
            if !matches!(
                status.as_deref(),
                Some(
                    "applied"
                        | "completed"
                        | "rejected"
                        | "error"
                        | "conflict"
                        | "cancelled"
                        | "pending"
                        | "running"
                        | "in_progress"
                        | "queued"
                )
            ) {
                unresolved.push(watch.clone());
            }
            statuses.push((watch, status));
        }
        for (watch, status) in statuses {
            let status = status.as_deref();
            match status {
                Some("applied" | "completed") => {
                    self.resolve_document_script_review(watch.kind, &watch.id, status.unwrap())
                }
                Some("rejected" | "error" | "conflict" | "cancelled") => {
                    self.resolve_document_script_review(watch.kind, &watch.id, status.unwrap())
                }
                Some("pending" | "running" | "in_progress" | "queued") => {}
                Some(_) | None => {
                    let Some(pending) = self.document_scripts.pending.as_mut() else {
                        break;
                    };
                    pending.review.mark_manual(watch.kind, &watch.id);
                }
            }
            if self.document_scripts.pending.is_none() || self.document_scripts.rx.is_some() {
                break;
            }
        }
        if !unresolved.is_empty() && self.document_scripts.awaiting_review() {
            self.show_script_review_dialog(
                mochi_i18n::text("app.script.review.unconfirmed_result").into(),
            );
        }
    }
    fn document_script_shell_status(
        &self,
        root: &Path,
        session_id: Option<&str>,
        request_id: &str,
    ) -> Option<String> {
        let service = mochi_core::ai::session::AiSessionService::new(root);
        let session_id = session_id
            .map(str::to_owned)
            .unwrap_or_else(|| format!("ai-conversation-{request_id}"));
        let conversation = service.load_session(&session_id)?;
        conversation.messages.iter().find_map(|message| {
            let command = message.get("pendingShellCommand")?;
            let id = command
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| command.get("requestId").and_then(Value::as_str));
            (id == Some(request_id)).then(|| {
                command
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            })
        })
    }
    fn show_script_review_dialog(&mut self, error: String) {
        let Some(continuation) = self.document_scripts.pending.as_ref() else {
            return;
        };
        let (title, description, buttons, dismiss) = if let Some(proposal) =
            continuation.review.console_proposal()
        {
            (
                mochi_i18n::text("app.script.review.confirm_action").to_owned(),
                proposal["summary"]
                    .as_str()
                    .unwrap_or(mochi_i18n::text("app.script.review.console_action"))
                    .to_owned(),
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.reject_and_stop").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::ScriptButtonCancel,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.approve_and_continue").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ScriptButtonApprove,
                    },
                ],
                DialogAction::ScriptButtonWait,
            )
        } else if continuation.review.needs_manual_continue() {
            (
                mochi_i18n::text("app.script.review.manual_title").into(),
                mochi_i18n::text("app.script.review.manual_description").into(),
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.stop_remaining").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::ScriptButtonCancel,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.confirmed_continue").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ScriptButtonContinue,
                    },
                ],
                DialogAction::ScriptButtonWait,
            )
        } else {
            (
                mochi_i18n::text("app.script.review.pending_title").into(),
                mochi_i18n::text("app.script.review.pending_description").into(),
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.stop_remaining").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::ScriptButtonCancel,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.script.review.return_and_wait").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ScriptButtonWait,
                    },
                ],
                DialogAction::ScriptButtonWait,
            )
        };
        let payload =
            serde_json::to_string_pretty(&continuation.review.payload).unwrap_or_default();
        let note = mochi_core::text_util::truncate_chars(&payload, 12_000).to_owned();
        self.overlays.dialog = Some(Dialog {
            title,
            description,
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error,
            note: Some(note.into()),
            buttons,
            dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
    pub(super) fn cancel_document_script(&mut self) {
        if self.document_scripts.request_stop() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.stopping_current_tool"),
            );
            return;
        }
        if self.document_scripts.pending.take().is_some() {
            self.document_scripts = State::default();
            self.close_dialog();
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.remaining_stopped"),
            );
        }
    }
    pub(super) fn wait_document_script_review(&mut self) {
        let manual = self
            .document_scripts
            .pending
            .as_ref()
            .is_some_and(|pending| pending.review.needs_manual_continue());
        self.close_dialog();
        if manual {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.paused_manual_review"),
            );
        } else {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.paused_waiting_review"),
            );
        }
    }
    pub(super) fn continue_document_script(&mut self) {
        let Some(continuation) = self.document_scripts.pending.as_ref() else {
            return;
        };
        if !continuation.review.needs_manual_continue() {
            return;
        }
        let continuation = self.document_scripts.pending.take().unwrap();
        self.close_dialog();
        self.resume_script_steps(continuation.remaining);
    }
    pub(super) fn document_script_inbox_review_resolved(&mut self, id: &str, status: &str) {
        self.resolve_document_script_review(WatchKind::Inbox, id, status);
    }
    pub(super) fn document_script_shell_review_resolved(&mut self, id: &str, status: &str) {
        self.resolve_document_script_review(WatchKind::Shell, id, status);
    }
    fn resolve_document_script_review(&mut self, kind: WatchKind, id: &str, status: &str) {
        let progress = self
            .document_scripts
            .pending
            .as_mut()
            .map(|continuation| continuation.review.resolve(kind, id, status));
        match progress {
            Some(ReviewProgress::Ready) => {
                let continuation = self.document_scripts.pending.take().unwrap();
                self.close_script_dialog();
                self.resume_script_steps(continuation.remaining);
            }
            Some(ReviewProgress::Failed) => {
                self.document_scripts = State::default();
                self.close_script_dialog();
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.script.review_rejected"),
                );
            }
            _ => {}
        }
    }
    fn close_script_dialog(&mut self) {
        let is_script = self.overlays.dialog.as_ref().is_some_and(|dialog| {
            dialog.buttons.iter().any(|button| {
                matches!(
                    &button.action,
                    DialogAction::ScriptButtonApprove
                        | DialogAction::ScriptButtonCancel
                        | DialogAction::ScriptButtonWait
                        | DialogAction::ScriptButtonContinue
                )
            })
        });
        if is_script {
            self.close_dialog();
        }
    }
    fn resume_script_steps(&mut self, steps: Vec<Step>) {
        if self.shell.workspace().map(|w| &w.root) != self.document_scripts.root.as_ref() {
            self.document_scripts = State::default();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.workspace_changed_remaining_skipped"),
            );
            return;
        }
        if steps.is_empty() {
            self.document_scripts = State::default();
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.completed"),
            );
            return;
        }
        let Some(source_path) = self.document_scripts.source_path.clone() else {
            self.document_scripts = State::default();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.source_unavailable"),
            );
            return;
        };
        if let Err(error) = self.start_script_steps(steps, source_path) {
            self.document_scripts = State::default();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.script.stopped", &[("error", format!("{error:#}"))]),
            );
        }
    }
    pub(super) fn approve_script_button_action(&mut self) {
        if let Err(reason) = mochi_core::script_security::ensure_allowed(
            &self.settings,
            self.document_scripts.source_path.as_deref(),
        ) {
            self.document_scripts = State::default();
            self.block_document_script(reason);
            return;
        }
        let Some(continuation) = self.document_scripts.pending.take() else {
            return;
        };
        let Some(raw) = continuation.review.console_proposal().cloned() else {
            self.document_scripts.pending = Some(continuation);
            return;
        };
        let ui_context = self.document_scripts.ui_context.clone();
        if self.shell.workspace().map(|w| &w.root) != self.document_scripts.root.as_ref() {
            self.document_scripts = State::default();
            self.close_script_dialog();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.workspace_changed_proposal_skipped"),
            );
            return;
        }
        if raw["toolName"] == "console_input"
            && !ui_context
                .as_ref()
                .is_some_and(|context| context.matches(self))
        {
            self.document_scripts = State::default();
            self.close_script_dialog();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.ui_changed_proposal_skipped"),
            );
            return;
        }
        self.close_dialog();
        if let Some(context) = ui_context.as_ref() {
            self.focus = context.focus;
        }
        let result = self.console_script_review(&raw);
        match result {
            Ok(receipt) => {
                if let Some(review) = console_receipt_review(&receipt) {
                    self.document_scripts.pending = Some(Continuation {
                        review,
                        remaining: continuation.remaining,
                    });
                    self.show_script_review_dialog(String::new());
                } else {
                    self.resume_script_steps(continuation.remaining);
                }
            }
            Err(e) => {
                self.document_scripts.pending = Some(continuation);
                self.show_script_review_dialog(format!("{e:#}"));
            }
        }
    }

    pub(super) fn cancel_disallowed_document_script(&mut self) {
        if self.document_scripts.busy()
            && mochi_core::script_security::ensure_allowed(
                &self.settings,
                self.document_scripts.source_path.as_deref(),
            )
            .is_err()
        {
            self.document_scripts = State::default();
            self.close_script_dialog();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.script.protection_updated_stopped"),
            );
        }
    }
}
fn console_receipt_review(receipt: &Value) -> Option<PendingReview> {
    let result = receipt.get("result").unwrap_or(receipt);
    if let Some(review) = pending_review(result) {
        return Some(review);
    }
    let status = result
        .get("status")
        .and_then(Value::as_str)
        .or_else(|| receipt.get("status").and_then(Value::as_str));
    if receipt["applied"] == false
        || result["applied"] == false
        || matches!(
            status,
            Some("pending" | "queued" | "running" | "in_progress")
        )
    {
        return Some(PendingReview {
            kind: ReviewKind::External {
                watches: Vec::new(),
                manual: true,
            },
            payload: receipt.clone(),
        });
    }
    None
}
fn script_button_deletion_range(
    source: &str,
    range: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let meta_start = crate::ui::code_blocks::metadata(source, range.start)
        .0
        .start;
    let nl = match source.get(range.end..) {
        Some(tail) if tail.starts_with("\r\n") => 2,
        Some(tail) if tail.starts_with(['\n', '\r']) => 1,
        _ => 0,
    };
    crate::ui::block_markers::deletion_range(source, meta_start..range.end + nl)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_button_can_be_deleted_via_canvas_x_and_right_click_dialog_with_single_undo() {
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
            let path = root.join("script-delete.md");
            let source = "# 标题\n\n```mochi-button\n{\"label\":\"向 AI 提问\",\"tools\":[{\"tool\":\"console_navigate\",\"args\":{\"action\":\"open\"}}]}\n```\n\n后文\n";
            std::fs::write(&path, source).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            // 1. 点击按钮行右侧的 × 直接删除整块（即使脚本权限默认未开启也能删除）
            let (_, row_rect, _) = app
                .doc
                .script_buttons(app.editor_area, 0.0)
                .into_iter()
                .next()
                .unwrap();
            let del_rect = DocPane::script_button_delete_rect(row_rect);
            app.on_click(
                (del_rect.left + del_rect.right) * 0.5,
                (del_rect.top + del_rect.bottom) * 0.5,
            );
            assert!(
                !app.shell
                    .active()
                    .unwrap()
                    .buffer()
                    .unwrap()
                    .text()
                    .contains("mochi-button"),
                "点击 × 后应删除脚本按钮块"
            );
            assert!(app.shell.active_buffer_mut().unwrap().undo());
            app.after_doc_edit(true);
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);

            // 2. 右键编辑对话框中的「删除」按钮删除整块，且保留 Save 在最后一个按钮
            let (_, row_rect, _) = app
                .doc
                .script_buttons(app.editor_area, 0.0)
                .into_iter()
                .next()
                .unwrap();
            app.on_right_click(row_rect.left + 30.0, row_rect.top + 20.0);
            let dialog = app
                .overlays
                .dialog
                .as_ref()
                .expect("右键应打开脚本按钮编辑弹窗");
            assert!(matches!(
                dialog.buttons.last().unwrap().action,
                DialogAction::ScriptButtonSave { .. }
            ));
            let delete_action = dialog
                .buttons
                .iter()
                .find(|b| matches!(b.action, DialogAction::ScriptButtonDelete { .. }))
                .expect("编辑弹窗应包含删除按钮")
                .action
                .clone();
            app.run_dialog_action(delete_action);
            assert!(app.overlays.dialog.is_none());
            assert!(!app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .contains("mochi-button"));
            assert!(app.shell.active_buffer_mut().unwrap().undo());
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        }
    }

    #[test]
    fn disabled_and_untrusted_documents_are_rejected_before_execution() {
        let settings_fixture = crate::test_support::SettingsFixture::new();
        let settings = settings_fixture.service();
        let mut app = App::with_settings(settings.clone()).unwrap();
        let path = settings.file_path().with_file_name("untrusted-document.md");
        let step = || {
            vec![Step {
                tool: "console_navigate".into(),
                args: serde_json::json!({"action":"open"}),
            }]
        };
        let error = app.start_script_steps(step(), path.clone()).unwrap_err();
        assert!(error.to_string().contains("完全禁用"));
        assert!(!app.document_scripts.busy());
        settings.set("app.security.documentScripts", "trusted-only");
        let error = app.start_script_steps(step(), path).unwrap_err();
        assert!(error.to_string().contains("尚未受信任"));
        assert!(!app.document_scripts.busy());
        assert!(
            !settings.file_path().exists(),
            "本测试只使用内存设置，无临时产物"
        );
    }

    #[test]
    fn disabling_scripts_discards_pending_review_and_signals_active_worker() {
        let settings_fixture = crate::test_support::SettingsFixture::new();
        let settings = settings_fixture.service();
        let mut app = App::with_settings(settings.clone()).unwrap();
        let (tx, rx) = channel();
        let _ = tx;
        let cancel = Arc::new(AtomicBool::new(false));
        app.document_scripts.rx = Some(rx);
        app.document_scripts.cancel = Some(cancel.clone());
        app.document_scripts.source_path = Some(settings.file_path().with_file_name("document.md"));
        app.document_scripts.pending = Some(Continuation {
            review: pending_review(&serde_json::json!({"applied":false})).unwrap(),
            remaining: vec![Step {
                tool: "console_navigate".into(),
                args: serde_json::json!({}),
            }],
        });
        app.cancel_disallowed_document_script();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!app.document_scripts.busy());
        assert!(app.document_scripts.source_path.is_none());
        assert!(!settings.file_path().exists());
    }
    #[test]
    fn script_validation_rejects_unknown_tools_and_accepts_ai_navigation() {
        assert!(parse(r#"{"label":"问 AI","tools":[{"tool":"console_navigate","args":{"action":"open","data":{"module":"ai","prompt":"问题"}}}]}"#).is_ok());
        assert!(
            parse(r#"{"label":"坏按钮","tools":[{"tool":"unregistered_shell","args":{}}]}"#)
                .is_err()
        );
        assert!(parse(r#"{"label":"空","tools":[]}"#).is_err());
    }
    #[test]
    fn unapplied_results_pause_and_wait_for_every_recognized_approval() {
        let data = serde_json::json!({"applied":false,"pendingFileOperations":[{"inboxId":"inbox-a"},{"inboxId":"inbox-b"}],"pendingShellCommand":{"id":"shell-c"}});
        let mut review = pending_review(&data).unwrap();
        let ReviewKind::External { watches, manual } = &review.kind else {
            panic!("external review expected")
        };
        assert_eq!(watches.len(), 3);
        assert!(!manual);
        assert_eq!(
            review.resolve(WatchKind::Inbox, "inbox-a", "applied"),
            ReviewProgress::Waiting
        );
        assert_eq!(
            review.resolve(WatchKind::Shell, "unrelated", "applied"),
            ReviewProgress::Unmatched
        );
        assert_eq!(
            review.resolve(WatchKind::Inbox, "inbox-b", "applied"),
            ReviewProgress::Waiting
        );
        assert_eq!(
            review.resolve(WatchKind::Shell, "shell-c", "applied"),
            ReviewProgress::Ready
        );
        let mut rejected =
            pending_review(&serde_json::json!({"pendingShellCommand":{"id":"shell-reject"}}))
                .unwrap();
        assert_eq!(
            rejected.resolve(WatchKind::Shell, "shell-reject", "rejected"),
            ReviewProgress::Failed
        );
        let unknown =
            pending_review(&serde_json::json!({"applied":false,"note":"manual approval"})).unwrap();
        assert!(unknown.needs_manual_continue());
        let mut unknown_review = unknown.clone();
        assert_eq!(
            unknown_review.resolve(WatchKind::Inbox, "missing", "applied"),
            ReviewProgress::Unmatched
        );
        assert!(
            pending_review(&serde_json::json!({"status":"pending","id":"agenda-item"})).is_none()
        );
        assert!(
            pending_review(&serde_json::json!({"status":"queued","runId":"workflow-1"})).is_some()
        );
        assert!(pending_review(&serde_json::json!({"applied":true})).is_none());
    }
    #[test]
    fn pending_console_actions_are_not_executed_without_explicit_approval() {
        let proposal = serde_json::json!({"status":"pending","toolName":"base_manage"});
        let review =
            pending_review(&serde_json::json!({"applied":false,"pendingConsoleAction":proposal}))
                .unwrap();
        assert_eq!(review.console_proposal().unwrap()["status"], "pending");
    }
    #[test]
    fn console_receipt_preserves_nested_pending_work_and_opaque_running_is_manual() {
        let receipt = serde_json::json!({"status":"applied","result":{"applied":false,"pendingFileOperation":{"inboxId":"inbox-1"}}});
        let review = console_receipt_review(&receipt).unwrap();
        assert_eq!(
            review.watches(),
            vec![ApprovalWatch {
                kind: WatchKind::Inbox,
                id: "inbox-1".into()
            }]
        );
        let running = console_receipt_review(
            &serde_json::json!({"status":"running","result":{"status":"running"}}),
        )
        .unwrap();
        assert!(running.needs_manual_continue());
    }
    #[test]
    fn missing_persistent_receipt_becomes_explicit_manual_review() {
        let mut review =
            pending_review(&serde_json::json!({"pendingShellCommand":{"id":"shell-1"}})).unwrap();
        review.mark_manual(WatchKind::Shell, "shell-1");
        assert!(review.needs_manual_continue());
        assert!(review.watches().is_empty());
    }
    #[test]
    fn script_busy_includes_review_pause_and_escape_stop_signals_worker() {
        let (tx, rx) = channel();
        let _ = tx;
        let cancel = Arc::new(AtomicBool::new(false));
        let state = State {
            rx: Some(rx),
            cancel: Some(cancel.clone()),
            root: None,
            source_path: None,
            session_id: None,
            ui_context: None,
            pending: None,
        };
        assert!(state.busy());
        assert!(state.request_stop());
        assert!(cancel.load(Ordering::Relaxed));
        let mut paused = State::default();
        paused.pending = Some(Continuation {
            review: pending_review(&serde_json::json!({"applied":false})).unwrap(),
            remaining: vec![],
        });
        assert!(paused.busy());
        assert!(!paused.pending());
        assert!(!paused.request_stop());
    }
}
