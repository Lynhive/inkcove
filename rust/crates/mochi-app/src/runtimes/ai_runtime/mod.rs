//! AppHost 向工具提供 UI 状态快照，后台 Agent 事件投回 UI 线程。
//! Provider 设置与 Electron 共用 mochi/settings.json；Windows 密钥使用 CurrentUser DPAPI。

#[cfg(all(test, windows))]
mod command_tests;

#[cfg(all(test, windows))]
mod folder_prompt_tests;

mod execution;
mod tool_host;
pub use execution::*;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

use mochi_core::agenda::AgendaStore;
use mochi_core::ai::agent_inbox::AgentInboxService;
use mochi_core::ai::agent_runner::{self, AgentEvent, AgentMode, AgentRequest, AgentTraceStep};
use mochi_core::ai::models::{AiMessage, AiProvider};
use mochi_core::ai::permission::AiPermissionService;
use mochi_core::ai::service::AiService;
use mochi_core::ai::tools::host::{
    ActiveDocument, BlockEditProposal, FileChange, PendingFileOperation, ToolHost,
};
use mochi_core::ai::tools::registry::{self, ToolServices};
use mochi_core::app_settings::AppSettings;
use mochi_core::git::GitService;
use mochi_core::memory::MemoryStore;
use mochi_core::metadata_index::MetadataIndexService;
use mochi_core::search::SearchService;
use mochi_core::settings::SettingsService;

// ---------- 提供方 ----------

pub const KEY_NAME: &str = "ai.provider.name";
pub const KEY_BASE_URL: &str = "ai.provider.baseUrl";
pub const KEY_MODEL: &str = "ai.provider.model";
pub const KEY_API_KEY: &str = "ai.provider.apiKey";
pub const GLOBAL_SYSTEM_PROMPT_KEY: &str = "ai.systemPrompt";

/// HTTP 服务方需要端点和模型；CLI 后端可自动发现程序并使用默认模型。
pub fn load_provider(settings: &SettingsService) -> Option<AiProvider> {
    if settings.get("ai.providers").is_some() {
        return mochi_core::ai::providers::selected(settings);
    }
    let base_url = settings
        .get(KEY_BASE_URL)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    let model = settings
        .get(KEY_MODEL)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    Some(AiProvider {
        id: "default".into(),
        name: settings
            .get(KEY_NAME)
            .unwrap_or_else(|| mochi_i18n::text("runtime.ai.provider.default").into()),
        base_url,
        api_key: settings.get_secret(KEY_API_KEY).unwrap_or_default(),
        model,
        stream: true,
        protocol: "openai-completions".into(),
    })
}

// ---------- 宿主 ----------

/// UI 状态的快照。Agent 在后台线程跑，不能直接读 `App`，
/// 所以每次开跑前把它需要知道的几样抄一份进来。
#[derive(Debug, Clone, Default)]
pub struct HostSnapshot {
    pub edit_apply_mode: String,
    pub typography: crate::ui::editor_preferences::Preferences,
    pub active_text: Option<String>,
    pub selected_knowledge_base: Option<PathBuf>,
    pub active_document: Option<ActiveDocument>,
    /// 活动页签之外、处于打开状态的文档文本缓冲。多个页签都有未保存
    /// 修改时 UI 会填充它；块工具优先用这里的内容，再回落到磁盘，
    /// 提案就不会基于过期字节。若两边恰好同路径，仍以活动文档为准。
    pub buffered_documents: Vec<BufferedDocument>,
    /// 输入法正在组合的文本缓冲路径。临时文档读取/更新不能把组合态
    /// 当成已保存版本，否则会吞掉用户尚未确认的输入。
    pub composing_documents: Vec<String>,
    pub session_id: Option<String>,
    pub selected_agent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BufferedDocument {
    pub document: ActiveDocument,
    pub text: String,
}

pub struct DesktopRequest {
    pub name: String,
    pub args: serde_json::Value,
    pub deadline: std::time::Instant,
    pub reply: Sender<Result<serde_json::Value, String>>,
}
pub struct AppHost {
    console_request: Arc<Mutex<Option<DesktopRequest>>>,
    canvas_request: Arc<Mutex<Option<DesktopRequest>>>,
    desktop_request: Arc<Mutex<Option<DesktopRequest>>>,
    file_changes: Arc<Mutex<Vec<FileChange>>>,
    settings: Option<Arc<SettingsService>>,
    knowledge_request: Arc<Mutex<Option<PathBuf>>>,
    settings_request: Arc<Mutex<Option<String>>>,
    exports: Option<Arc<crate::export_requests::Queue>>,
    root: PathBuf,
    snapshot: Arc<Mutex<HostSnapshot>>,
    permissions: Arc<AiPermissionService>,
    command_cancel: Arc<std::sync::atomic::AtomicBool>,
    inbox: AgentInboxService,
    /// 文件变了 → 让 UI 刷新。跨线程只能发消息。
    notify: Arc<dyn Fn() + Send + Sync>,
    /// 当前工作区的插件宿主；插件 AI 工具与 Skill 在每次运行时挂入注册表。
    plugins: Weak<Mutex<Option<mochi_plugin_host::PluginHost>>>,
}

/// 应用持有插件共享槽位；AI 宿主只弱引用它，避免工具注册表反向持有自身。
pub type PluginSlot = Arc<Mutex<Option<mochi_plugin_host::PluginHost>>>;

impl AppHost {
    pub fn new(
        root: &Path,
        snapshot: Arc<Mutex<HostSnapshot>>,
        permissions: Arc<AiPermissionService>,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            console_request: Arc::new(Mutex::new(None)),
            canvas_request: Arc::new(Mutex::new(None)),
            file_changes: Arc::new(Mutex::new(Vec::new())),
            desktop_request: Arc::new(Mutex::new(None)),
            settings: None,
            knowledge_request: Arc::new(Mutex::new(None)),
            settings_request: Arc::new(Mutex::new(None)),
            exports: None,
            root: root.to_path_buf(),
            snapshot,
            permissions,
            command_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            inbox: AgentInboxService::new(root),
            notify: Arc::new(notify),
            plugins: Weak::new(),
        }
    }
    pub fn with_export_queue(
        mut self,
        exports: Option<Arc<crate::export_requests::Queue>>,
    ) -> Self {
        self.exports = exports;
        self
    }
    pub fn with_runtime_settings(mut self, settings: Arc<SettingsService>) -> Self {
        self.settings = Some(settings);
        self
    }
    pub fn take_knowledge_request(&self) -> Option<PathBuf> {
        self.knowledge_request.lock().ok()?.take()
    }
    pub fn take_file_changes(&self) -> Vec<FileChange> {
        self.file_changes
            .lock()
            .map(|mut changes| std::mem::take(&mut *changes))
            .unwrap_or_default()
    }
    pub fn take_desktop_request(&self) -> Option<DesktopRequest> {
        self.desktop_request.lock().ok()?.take()
    }
    pub fn take_console_request(&self) -> Option<DesktopRequest> {
        self.console_request.lock().ok()?.take()
    }
    pub fn take_canvas_request(&self) -> Option<DesktopRequest> {
        self.canvas_request.lock().ok()?.take()
    }
    pub fn take_settings_request(&self) -> Option<String> {
        self.settings_request.lock().ok()?.take()
    }
    /// 当前编辑器/磁盘源码里是否带有任何正式的块标记。部分转换过的
    /// 文档同样受保护：整文件覆盖会把已转换块的 ID 抹掉。
    /// 探测是只读的；转换仍由用户在 UI 里显式决定。
    fn has_persisted_blocks(&self, path: &str) -> bool {
        let source_path = Path::new(path);
        let extension = source_path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if !extension.eq_ignore_ascii_case("md") && !extension.eq_ignore_ascii_case("mc") {
            return false;
        }
        let Ok(source) = <Self as ToolHost>::read_document_text(self, path) else {
            // 真正的新文件没有可覆盖的块身份。
            // 已存在但读不出来的文档依旧受保护。
            return !matches!(source_path.try_exists(), Ok(false));
        };
        // 报错说明扫描器发现了畸形/未闭合的标记语法。视为受保护内容：
        // 放行覆盖会让损坏的块文档受损更重，还绕过了审批。
        let scanned_marker = match mochi_blocks::model::scan_markers(&source) {
            Ok(markers) => !markers.is_empty(),
            Err(_) => true,
        };
        match mochi_core::document_blocks::document_from_source(source_path, &source) {
            Ok(document) => {
                scanned_marker
                    || document
                        .blocks()
                        .iter()
                        .any(|block| block.marker_span.is_some())
            }
            // 一次合法的标记扫描就足以保护畸形源码；
            // 调用方之后可以在编辑器里显式修复/转换。
            Err(_) => scanned_marker,
        }
    }
    fn configured_automatic_edit_mode(&self) -> Option<bool> {
        self.settings
            .as_ref()
            .and_then(|settings| settings.get("app.ai.editApplyMode"))
            .map(|mode| mode == "auto")
    }
    fn automatic_edit_mode(&self) -> bool {
        self.configured_automatic_edit_mode().unwrap_or_else(|| {
            self.snapshot
                .lock()
                .map(|snapshot| snapshot.edit_apply_mode == "auto")
                .unwrap_or(false)
        })
    }
    fn document_has_uncommitted_input(snapshot: &HostSnapshot, path: &str) -> bool {
        let matches = |candidate: &str| same_document_path(candidate, path);
        snapshot
            .active_document
            .as_ref()
            .is_some_and(|document| matches(&document.path) && document.is_dirty)
            || snapshot
                .buffered_documents
                .iter()
                .any(|buffer| matches(&buffer.document.path) && buffer.document.is_dirty)
            || snapshot
                .composing_documents
                .iter()
                .any(|composing_path| matches(composing_path))
    }
    /// Apply only when the auto setting, permission, and every open buffer still
    /// agree with the exact source used to build the range edit.
    fn try_apply_clean_document_edit(
        &self,
        edit: &mochi_core::document_range::PendingDocumentEdit,
        source: &str,
    ) -> Result<
        Option<(
            String,
            Option<mochi_core::document_backup::DocumentBackupSnapshot>,
        )>,
        String,
    > {
        let automatic = self.automatic_edit_mode();
        if !automatic {
            return Ok(None);
        }
        self.permissions
            .assert_tool_action_allowed(
                mochi_core::ai::permission::AiToolAction::WriteFile,
                Some(&edit.path),
            )
            .map_err(|denied| denied.message)?;
        if self.has_persisted_blocks(&edit.path) {
            return Err(mochi_i18n::text("runtime.ai.edit.legacy_range").into());
        }

        let mut snapshot = self
            .snapshot
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.context.unavailable"))?;
        let automatic = self
            .configured_automatic_edit_mode()
            .unwrap_or(snapshot.edit_apply_mode == "auto");
        if !automatic || Self::document_has_uncommitted_input(&snapshot, &edit.path) {
            let current = snapshot
                .active_document
                .as_ref()
                .filter(|document| same_document_path(&document.path, &edit.path))
                .and_then(|_| snapshot.active_text.clone())
                .or_else(|| {
                    snapshot
                        .buffered_documents
                        .iter()
                        .find(|buffer| same_document_path(&buffer.document.path, &edit.path))
                        .map(|buffer| buffer.text.clone())
                });
            let current = match current {
                Some(current) => current,
                None => std::fs::read_to_string(&edit.path).map_err(|e| e.to_string())?,
            };
            if current != source {
                return Err(mochi_i18n::text("runtime.ai.edit.changed").into());
            }
            return Ok(None);
        }

        let buffered_source = snapshot
            .active_document
            .as_ref()
            .filter(|document| same_document_path(&document.path, &edit.path))
            .and_then(|_| snapshot.active_text.clone())
            .or_else(|| {
                snapshot
                    .buffered_documents
                    .iter()
                    .find(|buffer| same_document_path(&buffer.document.path, &edit.path))
                    .map(|buffer| buffer.text.clone())
            });
        let disk_source = std::fs::read_to_string(&edit.path).map_err(|e| e.to_string())?;
        let current = buffered_source.as_deref().unwrap_or(&disk_source);
        if current != source
            || mochi_core::document_range::normalize_text(current)
                != mochi_core::document_range::normalize_text(&disk_source)
        {
            return Err(mochi_i18n::text("runtime.ai.edit.save_state_changed").into());
        }
        let updated = mochi_core::document_range::apply_document_edit(&disk_source, edit)?;
        // Recheck immediately before the atomic replacement so a disk change
        // observed during this tool call cannot be silently overwritten.
        if std::fs::read_to_string(&edit.path).map_err(|e| e.to_string())? != disk_source {
            return Err(mochi_i18n::text("runtime.ai.edit.disk_changed").into());
        }
        if !self
            .configured_automatic_edit_mode()
            .unwrap_or(snapshot.edit_apply_mode == "auto")
        {
            return Ok(None);
        }
        // start() gives the background Agent its own frozen snapshot. Backup
        // I/O stays on that worker, and failure leaves the preimage intact.
        let backup = mochi_core::document_backup::DocumentBackupService::new(&self.root)
            .map_err(|error| error.to_string())?
            .replace(&edit.path, &disk_source, &updated)
            .map_err(|e| e.to_string())?;

        if snapshot
            .active_document
            .as_ref()
            .is_some_and(|document| same_document_path(&document.path, &edit.path))
        {
            snapshot.active_text = Some(updated.clone());
        }
        for buffer in &mut snapshot.buffered_documents {
            if same_document_path(&buffer.document.path, &edit.path) {
                buffer.text = updated.clone();
            }
        }
        drop(snapshot);
        self.notify_change(FileChange::Write {
            path: edit.path.clone(),
        });
        Ok(Some((updated, backup)))
    }
    fn persist_proposal(
        &self,
        op: PendingFileOperation,
        extra_fields: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        if matches!(op.kind.as_str(), "write" | "overwrite") && self.has_persisted_blocks(&op.path)
        {
            return Err(mochi_i18n::text("runtime.ai.edit.legacy_overwrite").into());
        }
        let id = format!(
            "op-{}-{}",
            mochi_core::jstime::now_millis(),
            mochi_core::paths::random_base36(12)
        );
        let mut operation = serde_json::Map::new();
        operation.insert("id".into(), id.clone().into());
        operation.insert("kind".into(), op.kind.clone().into());
        operation.insert("path".into(), op.path.clone().into());
        operation.insert("title".into(), op.title.clone().into());
        operation.insert("summary".into(), op.summary.clone().into());
        if let Some(path) = &op.new_path {
            operation.insert("newPath".into(), path.clone().into());
        }
        if let Some(content) = &op.content {
            operation.insert("content".into(), content.clone().into());
        }
        if let Some(content) = &op.previous_content {
            operation.insert("previousContent".into(), content.clone().into());
        }
        if !op.entries.is_empty() {
            operation.insert(
                "entries".into(),
                serde_json::Value::Array(
                    op.entries
                        .iter()
                        .map(|entry| entry.clone().into())
                        .collect(),
                ),
            );
        }
        operation.insert("reason".into(), op.reason.clone().into());
        operation.insert("status".into(), "pending".into());
        if let Some(fields) = extra_fields.and_then(|value| value.as_object().cloned()) {
            operation.extend(fields);
        }
        let entry = self
            .inbox
            .add(
                serde_json::Value::Object(operation),
                None,
                Some(mochi_i18n::text("runtime.ai.assistant")),
            )
            .map_err(|e| e.to_string())?;
        (self.notify)();
        Ok(serde_json::json!({
            "status": "pending",
            "operationId": id,
            "inboxId": entry.id(),
            "message": mochi_i18n::message("runtime.ai.proposal.pending", &[("summary", op.summary.clone())]),
        }))
    }
    fn queue_document_range_edit(
        &self,
        edit: &mochi_core::document_range::PendingDocumentEdit,
        source: &str,
        content: &str,
    ) -> Result<serde_json::Value, String> {
        let input_protected = self
            .snapshot
            .lock()
            .map(|snapshot| Self::document_has_uncommitted_input(&snapshot, &edit.path))
            .unwrap_or(true);
        let summary = edit.summary.clone();
        let mut result = self.persist_proposal(
            PendingFileOperation {
                kind: "overwrite".into(),
                path: edit.path.clone(),
                new_path: None,
                title: edit
                    .title
                    .clone()
                    .unwrap_or_else(|| mochi_i18n::text("runtime.ai.edit.local").into()),
                summary,
                content: Some(content.to_owned()),
                previous_content: Some(source.to_owned()),
                entries: Vec::new(),
                reason: if input_protected && self.automatic_edit_mode() {
                    "document-range-unsaved-buffer".into()
                } else {
                    "document-range".into()
                },
            },
            Some(serde_json::json!({"documentEdit": edit})),
        )?;
        if let Some(message) = result.get_mut("message") {
            *message = if input_protected && self.automatic_edit_mode() {
                mochi_i18n::text("runtime.ai.edit.pending_unsaved").into()
            } else {
                mochi_i18n::text("runtime.ai.edit.pending").into()
            };
        }
        let mut pending = serde_json::to_value(edit).map_err(|e| e.to_string())?;
        if let Some(object) = pending.as_object_mut() {
            if let Some(value) = result.get("inboxId").cloned() {
                object.insert("inboxId".into(), value);
            }
            if let Some(value) = result.get("operationId").cloned() {
                object.insert("operationId".into(), value);
            }
        }
        result["pendingEdit"] = pending;
        Ok(result)
    }
    fn frozen(&self) -> Self {
        Self {
            console_request: self.console_request.clone(),
            canvas_request: self.canvas_request.clone(),
            root: self.root.clone(),
            desktop_request: self.desktop_request.clone(),
            snapshot: Arc::new(Mutex::new(
                self.snapshot.lock().map(|s| s.clone()).unwrap_or_default(),
            )),
            permissions: self.permissions.clone(),
            command_cancel: self.command_cancel.clone(),
            inbox: AgentInboxService::new(&self.root),
            exports: self.exports.clone(),
            settings: self.settings.clone(),
            file_changes: self.file_changes.clone(),
            knowledge_request: self.knowledge_request.clone(),
            settings_request: self.settings_request.clone(),
            notify: self.notify.clone(),
            plugins: self.plugins.clone(),
        }
    }

    pub fn with_plugins(mut self, slot: PluginSlot) -> Self {
        self.plugins = Arc::downgrade(&slot);
        self
    }

    fn plugin_host(&self) -> Option<mochi_plugin_host::PluginHost> {
        let slot = self.plugins.upgrade()?;
        let host = slot.lock().ok()?.clone();
        host
    }
}

fn same_document_path(left: &str, right: &str) -> bool {
    mochi_core::paths::to_forward_slashes(left)
        .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(right))
}

#[cfg(test)]
mod tests;

/// 插件宿主使用的原生工具注册表：与 AI 共用应用宿主、权限服务与设置，
/// 因此插件经 `mochi.tools.call` 写文件同样受用户的 AI 路径权限约束。
pub fn plugin_tool_registry(
    root: &Path,
    host: Arc<AppHost>,
    settings: Arc<SettingsService>,
    index: Arc<MetadataIndexService>,
    git: Arc<GitService>,
) -> mochi_core::ai::tools::ToolRegistry {
    let services = ToolServices {
        host: host.clone() as Arc<dyn ToolHost>,
        permissions: Arc::clone(&host.permissions),
        git,
        agenda: Arc::new(AgendaStore::new(root)),
        settings: Arc::new(AppSettings::new(settings)),
        search: Arc::new(SearchService::new(root, index)),
        memory: None,
    };
    registry::build(&services)
}
