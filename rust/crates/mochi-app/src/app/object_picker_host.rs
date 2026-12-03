//! 为对象选择器提供弹层、选中值和 AI 文档挂载数据。
use super::*;
use crate::ui::object_picker as picker;
use mochi_core::foundation::work_pool;
use mochi_core::object_reference::{self as objects, ObjectCandidate, ObjectKind, ObjectReference};
use serde_json::Value;

mod cache;
pub(super) use cache::Cache;
#[cfg(test)]
mod cache_flow_tests;

#[derive(Clone)]
pub(super) enum Purpose {
    DesktopSources {
        card: String,
        page: String,
        module: mochi_core::desktop_cards::Module,
        /// 有值时为设计工作台里的数据组件挑选对象，结果写入该组件的绑定。
        node: Option<String>,
    },
    Workflow,
    Attach,
    Session(String),
    Message(String, String),
    Reference {
        path: PathBuf,
        table: String,
        record: String,
        field: String,
    },
    Insert,
    Canvas(PathBuf),
    MindMapNode {
        path: PathBuf,
        node: Vec<usize>,
    },
    AgendaDocuments(String),
    AgendaItems(PathBuf),
    InboxDefaultFolder,
    InboxArchiveFolder {
        item_id: String,
    },
    InboxArchiveBase {
        item_id: String,
    },
}
pub(super) struct DialogState {
    pub state: picker::State,
    pub purpose: Purpose,
    pub previous_focus: Focus,
    pub loading: bool,
    pub(super) workspace: PathBuf,
    base: Option<(PathBuf, mochi_core::base::BaseDocument)>,
    files_only: bool,
}

fn overlay_base(
    candidates: &mut Vec<ObjectCandidate>,
    workspace: &Path,
    base: Option<&(PathBuf, mochi_core::base::BaseDocument)>,
) {
    if let Some((path, document)) = base {
        objects::replace_record_candidates(candidates, path, workspace, document);
    }
}

impl App {
    /// 读取用于解析具体块的源文本。打开的缓冲区优先于磁盘，这样附加块时
    /// 不会悄悄把旧的已保存内容发给助手。先看活动标签页，再看其它打开的
    /// 规范路径相同的标签页。
    fn block_source(&self, path: &Path, canonical: &Path) -> anyhow::Result<String> {
        if let Some(tab) = self.shell.active() {
            if tab
                .path()
                .and_then(|open| open.canonicalize().ok())
                .as_deref()
                == Some(canonical)
            {
                if let Some(buffer) = tab.buffer() {
                    return Ok(buffer.text().to_owned());
                }
            }
        }
        for tab in self.shell.tabs() {
            let Some(open) = tab.path() else { continue };
            if open.canonicalize().ok().as_deref() != Some(canonical) {
                continue;
            }
            if let Some(buffer) = tab.buffer() {
                return Ok(buffer.text().to_owned());
            }
        }
        std::fs::read_to_string(path).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::message(
                    "app.object_picker.block_source_read_failed",
                    &[("error", error.to_string())],
                )
            )
        })
    }

    /// 为一个持久化块构建既有的选中上下文协议。上下文里带稳定的块 ID 与
    /// 源码区间，显示文本则尽量取自当前编辑器快照。
    fn block_selection_value(
        &self,
        reference: &ObjectReference,
        workspace: &Path,
    ) -> anyhow::Result<(PathBuf, Value)> {
        anyhow::ensure!(
            reference.kind == ObjectKind::Block,
            "{}",
            mochi_i18n::text("app.object_picker.not_block_reference")
        );
        let root = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        let path = reference.resolve_path(Some(workspace)).ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::text("app.object_picker.block_path_missing")
            )
        })?;
        let canonical = path.canonicalize().map_err(|error| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::message(
                    "app.object_picker.block_document_read_failed",
                    &[("error", error.to_string())],
                )
            )
        })?;
        anyhow::ensure!(
            mochi_core::paths::path_is_within(&root, &canonical) && canonical.is_file(),
            "{}",
            mochi_i18n::text("app.object_picker.block_outside_workspace")
        );
        let source = self.block_source(&path, &canonical)?;
        let document =
            mochi_core::document_blocks::document_from_source(&path, &source).map_err(|error| {
                anyhow::anyhow!(
                    "{}",
                    mochi_i18n::message(
                        "app.object_picker.block_parse_failed",
                        &[("error", error.to_string())],
                    )
                )
            })?;
        let id = reference.block_id.as_deref().ok_or_else(|| {
            anyhow::anyhow!("{}", mochi_i18n::text("app.object_picker.block_id_missing"))
        })?;
        let block = document.find_block(id).map_err(|error| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::message(
                    "app.object_picker.block_read_failed",
                    &[("error", error.to_string())],
                )
            )
        })?;
        anyhow::ensure!(
            block.marker_span.is_some(),
            "{}",
            mochi_i18n::text("app.object_picker.block_not_converted")
        );
        let title = path
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned());
        let selection = crate::ui::assistant::context::selection_from_document(
            &path.to_string_lossy(),
            title.as_deref(),
            &source,
            (block.source_span.start, block.source_span.end),
        )
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::text("app.object_picker.block_selection_empty")
            )
        })?;
        Ok((path, selection.to_value()))
    }

    fn ai_mount_block_session(
        &mut self,
        session_id: &str,
        reference: &ObjectReference,
        workspace: &Path,
    ) {
        let result = (|| -> anyhow::Result<()> {
            let (path, selection) = self.block_selection_value(reference, workspace)?;
            let snippet = crate::ui::assistant::context::SelectionContext::from_value(&selection)
                .map(|selection| {
                    mochi_core::text_util::truncate_chars(&selection.text, 160).to_owned()
                })
                .unwrap_or_default();
            let session_title = self
                .ai
                .panel
                .active
                .as_ref()
                .filter(|session| session.id == session_id)
                .map(|session| session.title.clone())
                .ok_or_else(|| {
                    anyhow::anyhow!("{}", mochi_i18n::text("app.object_picker.session_changed"))
                })?;
            mochi_core::ai::document_mounts::AiDocumentMountService::new(workspace)
                .add_reference_mounts(vec![
                    mochi_core::ai::document_mounts::CreateReferenceMountInput {
                        session_id: session_id.to_owned(),
                        scope: mochi_core::ai::document_mounts::MountScope::Session,
                        message_id: None,
                        user_message_id: None,
                        document_path: mochi_core::paths::forward_slash_path(&path),
                        object_url: reference.url.clone(),
                        session_title,
                        snippet,
                        created_at: None,
                    },
                ])?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.refresh_right_panel();
                self.state.status_text =
                    mochi_i18n::text("app.object_picker.block_attached").into();
            }
            Err(error) => self.ai.panel.error = error.to_string(),
        }
    }

    fn ai_mount_block_message(
        &mut self,
        session_id: &str,
        message_id: &str,
        reference: &ObjectReference,
        workspace: &Path,
    ) {
        let result = (|| -> anyhow::Result<()> {
            let (path, selection) = self.block_selection_value(reference, workspace)?;
            let block_snippet =
                crate::ui::assistant::context::SelectionContext::from_value(&selection)
                    .map(|selection| selection.text.clone())
                    .unwrap_or_default();
            let (session_title, user_message_id, snippet) = {
                let (conversation, index) = self.ai_message(session_id, message_id)?;
                let question = conversation.messages[..index].iter().rev().find(|message| {
                    message.role() == "user" && mochi_core::ai::locator::visible(message)
                });
                (
                    conversation.title.clone(),
                    question.and_then(|message| message.id().map(str::to_owned)),
                    if block_snippet.is_empty() {
                        mochi_core::ai::message_ops::snippet(
                            question
                                .map(|message| message.content())
                                .unwrap_or(conversation.messages[index].content()),
                        )
                    } else {
                        mochi_core::text_util::truncate_chars(&block_snippet, 160).to_owned()
                    },
                )
            };
            mochi_core::ai::document_mounts::AiDocumentMountService::new(workspace)
                .add_reference_mounts(vec![
                    mochi_core::ai::document_mounts::CreateReferenceMountInput {
                        session_id: session_id.to_owned(),
                        scope: mochi_core::ai::document_mounts::MountScope::Message,
                        message_id: Some(message_id.to_owned()),
                        user_message_id,
                        document_path: mochi_core::paths::forward_slash_path(&path),
                        object_url: reference.url.clone(),
                        session_title,
                        snippet,
                        created_at: None,
                    },
                ])?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.refresh_right_panel();
                self.state.status_text =
                    mochi_i18n::text("app.object_picker.block_attached").into();
            }
            Err(error) => self.ai.panel.error = error.to_string(),
        }
    }

    pub(super) fn open_object_picker(&mut self, purpose: Purpose) {
        self.sync_input_scopes();
        self.poll_object_picker();
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let mut files_only = matches!(
            purpose,
            Purpose::Attach
                | Purpose::Session(_)
                | Purpose::Message(..)
                | Purpose::AgendaDocuments(_)
                | Purpose::InboxDefaultFolder
                | Purpose::InboxArchiveFolder { .. }
                | Purpose::InboxArchiveBase { .. }
        );
        let mut documents_only = files_only;
        let mut selected = Vec::new();
        let mut ancestor_options = mochi_core::agenda::documents::AncestorOptions::default();
        let mut base = None;
        match &purpose {
            Purpose::InboxDefaultFolder => {
                if let Some((_, sub_path)) = &self.views.inbox.target_subfolder {
                    selected.push(objects::build_document_reference(
                        sub_path,
                        ObjectKind::Directory,
                        Some(&root),
                        None,
                    ));
                }
            }
            Purpose::AgendaDocuments(id) => {
                if let Some(data) = self.sched.view.data.as_ref() {
                    let service = mochi_core::agenda::documents::AgendaDocumentService::new(&root);
                    selected = service
                        .docs_for_item(data, id)
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|mount| {
                            service.document_absolute_path(&mount).map(|path| {
                                objects::build_document_reference(
                                    &path,
                                    ObjectKind::Document,
                                    Some(&root),
                                    None,
                                )
                            })
                        })
                        .collect();
                }
            }
            Purpose::AgendaItems(path) => {
                if let Some(data) = self.sched.view.data.as_ref() {
                    ancestor_options =
                        mochi_core::agenda::documents::AgendaDocumentService::new(&root)
                            .ancestor_options_for_document(data, path)
                            .unwrap_or_default();
                    selected = mochi_core::agenda::documents::AgendaDocumentService::new(&root)
                        .items_for_document(data, path)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|mount| mount.manual && data.exists(&mount.item_id))
                        .map(|mount| {
                            let kind = match mount.kind {
                                mochi_core::agenda::Kind::Wish => ObjectKind::Wish,
                                mochi_core::agenda::Kind::Goal => ObjectKind::Goal,
                                mochi_core::agenda::Kind::Task => ObjectKind::Task,
                                mochi_core::agenda::Kind::Routine => ObjectKind::Routine,
                                mochi_core::agenda::Kind::Entry
                                | mochi_core::agenda::Kind::Countdown => ObjectKind::Event,
                                mochi_core::agenda::Kind::Project => ObjectKind::Project,
                            };
                            objects::build_schedule_reference(
                                &root.join("agenda"),
                                kind,
                                &mount.item_id,
                                Some(&root),
                                data.title_of(&mount.item_id).as_deref(),
                            )
                        })
                        .collect();
                }
            }
            Purpose::MindMapNode { path, node }
                if self.active_file_path().as_deref() == Some(path.as_path()) =>
            {
                if let Some((_, viewer::Content::MindMap(state))) = self.viewer_tab() {
                    if let Some(link) = state.document.node_link(node) {
                        if link.starts_with("inkcove://") {
                            selected.push(link.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
        if let Purpose::DesktopSources {
            card, page, node, ..
        } = &purpose
        {
            documents_only = true;
            if let Some(p) = self
                .desktop
                .panel
                .as_ref()
                .and_then(|panel| panel.config.cards.iter().find(|c| &c.id == card))
                .and_then(|c| c.pages.iter().find(|p| &p.id == page))
            {
                let node_sources: Vec<String> = node
                    .as_ref()
                    .and_then(|id| p.studio.nodes.iter().find(|n| &n.id == id))
                    .and_then(|n| n.data.as_ref())
                    .map(|d| d.sources.clone())
                    .unwrap_or_default();
                let page_sources: Vec<&String> = p.sources.iter().chain(p.source.iter()).collect();
                selected = (if node.is_some() {
                    node_sources.iter().collect::<Vec<_>>()
                } else {
                    page_sources
                })
                .into_iter()
                .map(|s| {
                    let path = root.join(s);
                    objects::build_document_reference(
                        &path,
                        if path.is_dir() {
                            ObjectKind::Directory
                        } else {
                            ObjectKind::Document
                        },
                        Some(&root),
                        None,
                    )
                })
                .collect();
            }
        }

        if let Purpose::Reference {
            path,
            record,
            field,
            ..
        } = &purpose
        {
            if let Some((_, state)) = self.active_base_path_and_state() {
                let field_documents = state.table().fields.iter().any(|f| {
                    &f.id == field && f.field_type == mochi_core::base::FieldType::Document
                });
                files_only |= field_documents;
                documents_only |= field_documents;
                if let Some(row) = state.table().records.iter().find(|r| &r.id == record) {
                    selected = row
                        .values
                        .get(field)
                        .and_then(|v| v.as_array())
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                }
                base = Some((path.clone(), state.document.clone()));
            }
            if let Some(state) = self.active_base_state_mut() {
                state.close_popup();
            }
        }
        let title = if matches!(purpose, Purpose::AgendaItems(_)) {
            mochi_i18n::text("agenda_documents.pick_items")
        } else if matches!(purpose, Purpose::AgendaDocuments(_)) {
            mochi_i18n::text("agenda_documents.pick_documents")
        } else if matches!(purpose, Purpose::DesktopSources { .. }) {
            mochi_i18n::text("app.object_picker.title.desktop_sources")
        } else if matches!(
            purpose,
            Purpose::InboxDefaultFolder | Purpose::InboxArchiveFolder { .. }
        ) {
            mochi_i18n::text("ui.views.inbox.archive_subfolder")
        } else if matches!(purpose, Purpose::InboxArchiveBase { .. }) {
            mochi_i18n::text("ui.views.inbox.archive_base")
        } else if matches!(purpose, Purpose::Canvas(_)) {
            mochi_i18n::text("app.object_picker.title.canvas")
        } else if matches!(purpose, Purpose::MindMapNode { .. }) {
            "挂载关联文档或对象"
        } else if files_only {
            mochi_i18n::text("app.object_picker.title.documents")
        } else {
            mochi_i18n::text("app.object_picker.title.objects")
        };
        let non_hidden_libs = self.non_hidden_library_roots();
        let desktop_sources = uses_desktop_source_cache(&purpose);
        let cache = if desktop_sources {
            &mut self.desktop_source_cache
        } else {
            &mut self.object_picker_cache
        };
        let cached = cache.get(&root);
        let description = if matches!(purpose, Purpose::AgendaItems(_)) {
            mochi_i18n::text("agenda_documents.automatic_hint")
        } else if cached.is_some() {
            mochi_i18n::text("app.object_picker.description.refreshing")
        } else {
            mochi_i18n::text("app.object_picker.description.loading")
        };
        let mut candidates = cached.cloned().unwrap_or_default();
        overlay_base(&mut candidates, &root, base.as_ref());
        filter_desktop_sources(&mut candidates, &root, &purpose, &non_hidden_libs);
        let mut state = picker::State::new(title, description, candidates, selected);
        state.update_candidates(state.candidates.clone());
        if documents_only {
            state.set_documents_only(true);
        }
        if matches!(purpose, Purpose::AgendaDocuments(_)) {
            state.set_agenda_document_files();
        }
        if matches!(purpose, Purpose::AgendaItems(_)) {
            state.set_agenda_items_only();
            state.ancestor_options = ancestor_options;
        }
        self.overlays.object_picker = Some(DialogState {
            state,
            purpose,
            previous_focus: self.focus,
            loading: true,
            workspace: root.clone(),
            base,
            files_only,
        });
        if let Some(tx) = cache.begin_refresh(&root) {
            let hwnd = self.hwnd_raw;
            work_pool::interactive()
                .spawn(move || {
                    // 扫描失败时，绝不能用空列表覆盖掉还能用的快照。
                    let result = std::fs::read_dir(&root).map(|_| {
                        if desktop_sources {
                            mochi_core::desktop_cards::collection::source_candidates(&root)
                        } else {
                            objects::collect_candidates(&root, None, None)
                        }
                    });
                    if tx.send(result).is_ok() && hwnd != 0 {
                        // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd as *mut _)),
                                platform::WM_APP_OBJECT_PICKER_READY,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                })
                .expect("submit worker task");
        }
        self.focus = Focus::Search;
        self.overlays.menu = None;
        self.drag = None;
        self.wiki_suggestions.clear_suggestion();
        self.overlays.table_picker = None;
        self.overlays.table_borders_popup = None;
    }

    pub fn poll_object_picker(&mut self) {
        if self.overlays.object_picker.as_ref().is_some_and(|dialog| {
            self.shell.workspace().map(|ws| &ws.root) != Some(&dialog.workspace)
        }) {
            self.finish_object_picker(None);
        }
        // 待处理的任务归缓存所有，关闭选择器不会丢弃正在进行的扫描。
        let updates = self
            .object_picker_cache
            .poll()
            .into_iter()
            .map(|(w, s)| (w, s, false))
            .chain(
                self.desktop_source_cache
                    .poll()
                    .into_iter()
                    .map(|(w, s)| (w, s, true)),
            )
            .collect::<Vec<_>>();
        let non_hidden_libs = self.non_hidden_library_roots();
        for (workspace, success, desktop_sources) in updates {
            let Some(dialog) = self.overlays.object_picker.as_mut().filter(|d| {
                d.workspace == workspace && uses_desktop_source_cache(&d.purpose) == desktop_sources
            }) else {
                continue;
            };
            dialog.loading = false;
            let cache = if desktop_sources {
                &self.desktop_source_cache
            } else {
                &self.object_picker_cache
            };
            if success {
                let mut candidates = cache.get(&workspace).cloned().unwrap_or_default();
                overlay_base(&mut candidates, &workspace, dialog.base.as_ref());
                filter_desktop_sources(
                    &mut candidates,
                    &workspace,
                    &dialog.purpose,
                    &non_hidden_libs,
                );
                dialog.state.update_candidates(candidates);
                let layout = picker::layout(&dialog.state, self.renderer.viewport());
                dialog.state.scroll = dialog.state.scroll.min(layout.max_scroll());
                dialog.state.description = if matches!(dialog.purpose, Purpose::AgendaItems(_)) {
                    mochi_i18n::text("agenda_documents.automatic_hint")
                } else {
                    mochi_i18n::text("app.object_picker.description.ready")
                }
                .into();
            } else if cache.get(&workspace).is_some() {
                dialog.state.description =
                    mochi_i18n::text("app.object_picker.description.refresh_failed").into();
            } else {
                dialog.state.description =
                    mochi_i18n::text("app.object_picker.description.load_failed").into();
            }
        }
    }

    pub(super) fn object_picker_click(&mut self, x: f32, y: f32) {
        let Some(dialog) = self.overlays.object_picker.as_mut() else {
            return;
        };
        let layout = picker::layout(&dialog.state, self.renderer.viewport());
        let action = dialog.state.click(&layout, x, y);
        if layout.query.contains(x, y) {
            dialog
                .state
                .query
                .click(x - layout.query.left - 12.0, shift_down());
            self.drag = Some(Drag {
                target: DragTarget::ObjectPickerQuery,
                grab_offset: 0.0,
            });
        }
        match action {
            picker::PickerAction::Cancel => self.finish_object_picker(None),
            picker::PickerAction::Confirm(urls) => self.finish_object_picker(Some(urls)),
            picker::PickerAction::GenerateDocument => self.agenda_generate_document(),
            _ => {}
        }
    }

    pub(super) fn object_picker_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(dialog) = self.overlays.object_picker.as_mut() else {
            return false;
        };
        if ctrl && key == b'V' as u16 {
            if let Some(text) = platform::read_clipboard_text() {
                dialog
                    .state
                    .query
                    .buffer
                    .insert(&text.replace(['\r', '\n'], " "));
                dialog.state.query_changed();
            }
            return true;
        }
        if ctrl && (key == b'C' as u16 || key == b'X' as u16) {
            if dialog.state.query.buffer.has_selection() {
                let copied = platform::copy_to_clipboard(dialog.state.query.buffer.selected_text());
                if copied && key == b'X' as u16 {
                    dialog.state.query.buffer.delete_backward();
                    dialog.state.query_changed();
                }
                if !copied {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.common.copy_failed"),
                    );
                }
            }
            return true;
        }
        let result = dialog.state.key(key, shift, ctrl);
        let layout = picker::layout(&dialog.state, self.renderer.viewport());
        dialog.state.reveal_selected_row(&layout);
        match result {
            picker::KeyResult::Cancel => self.finish_object_picker(None),
            picker::KeyResult::Submit => {
                let urls = dialog.state.selected_urls();
                self.finish_object_picker(Some(urls));
            }
            _ => {}
        }
        true
    }

    pub(super) fn finish_object_picker(&mut self, urls: Option<Vec<String>>) {
        self.sync_input_scopes();
        let Some(dialog) = self.overlays.object_picker.take() else {
            return;
        };
        self.focus = dialog.previous_focus;
        self.drag = None;
        self.sync_input_scopes();
        let Some(urls) = urls else { return };
        let root = self.shell.workspace().map(|ws| ws.root.clone());
        if root.as_deref() != Some(dialog.workspace.as_path()) {
            return;
        }
        let references = urls
            .iter()
            .filter_map(|url| ObjectReference::parse(url))
            .collect::<Vec<_>>();
        let paths = references
            .iter()
            .filter(|reference| reference.is_document())
            .filter_map(|reference| reference.resolve_path(root.as_deref()))
            .collect::<Vec<_>>();
        let file_paths = references
            .iter()
            .filter(|reference| reference.is_document() && reference.kind != ObjectKind::Block)
            .filter_map(|reference| reference.resolve_path(root.as_deref()))
            .collect::<Vec<_>>();
        let block_references = references
            .iter()
            .filter(|reference| reference.kind == ObjectKind::Block)
            .collect::<Vec<_>>();
        if dialog.files_only && paths.len() != urls.len() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.object_picker.workspace_documents_only"),
            );
            return;
        }
        match dialog.purpose {
            Purpose::AgendaDocuments(id) => self.agenda_finish_document_mounts(&id, &file_paths),
            Purpose::AgendaItems(path) => {
                self.agenda_finish_item_mounts(&path, &references, dialog.state.ancestor_options)
            }
            Purpose::DesktopSources {
                card,
                page,
                module,
                node,
            } => {
                let Some(root) = root else { return };
                let result = (|| -> anyhow::Result<Vec<String>> {
                    anyhow::ensure!(
                        file_paths.len() == urls.len(),
                        "{}",
                        mochi_i18n::text("app.object_picker.desktop_sources_only")
                    );
                    let canonical = root.canonicalize()?;
                    file_paths
                        .iter()
                        .map(|path| {
                            let p = path.canonicalize()?;
                            let relative =
                                mochi_core::paths::forward_slash_path(p.strip_prefix(&canonical)?);
                            mochi_core::desktop_cards::safe_source_path(&root, &relative)?;
                            anyhow::ensure!(
                                mochi_core::desktop_cards::collection::source_relative_allowed(
                                    Path::new(&relative)
                                ) && (p.is_dir()
                                    || mochi_core::desktop_cards::collection::accepts(module, &p)),
                                "{}",
                                mochi_i18n::text(
                                    "app.object_picker.sources_unsupported_by_template"
                                )
                            );
                            Ok(relative)
                        })
                        .collect()
                })();
                if let Some(panel) = self.desktop.panel.as_mut() {
                    match result {
                        Ok(sources) => {
                            if let Some(p) = panel
                                .config
                                .cards
                                .iter_mut()
                                .find(|c| c.id == card)
                                .and_then(|c| c.pages.iter_mut().find(|p| p.id == page))
                            {
                                if let Some(node) = node {
                                    if let Some(n) =
                                        p.studio.nodes.iter_mut().find(|n| n.id == node)
                                    {
                                        let target = n.target.clone();
                                        let binding = n.data.get_or_insert_with(|| {
                                            mochi_core::desktop_cards::studio::DataBinding {
                                                module: target,
                                                ..Default::default()
                                            }
                                        });
                                        binding.module = module.wire_name().into();
                                        n.target = module.wire_name().into();
                                        binding.sources = sources;
                                    }
                                } else {
                                    p.sources = sources;
                                    p.source = None;
                                }
                                panel.dirty = true;
                                panel.error = None;
                            }
                        }
                        Err(error) => panel.error = Some(error.to_string()),
                    }
                }
            }

            Purpose::Attach => {
                self.add_ai_files(file_paths);
                let Some(workspace) = root.as_deref() else {
                    self.ai.panel.error =
                        mochi_i18n::text("app.object_picker.workspace_required_for_block").into();
                    return;
                };
                for reference in block_references {
                    match self.block_selection_value(reference, workspace) {
                        Ok((_, value)) => {
                            crate::ui::assistant::context::add_pending_selection(
                                &mut self.ai.panel.pending_selections,
                                value,
                            );
                        }
                        Err(error) => self.ai.panel.error = error.to_string(),
                    }
                }
                self.invalidate_main();
            }
            Purpose::Session(id) => {
                self.ai_activate_session_surface(&id);
                if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
                    for path in file_paths {
                        self.ai_mount_session(&path);
                    }
                    if let Some(workspace) = root.as_deref() {
                        for reference in block_references {
                            self.ai_mount_block_session(&id, reference, workspace);
                        }
                    }
                }
            }
            Purpose::Message(sid, mid) => {
                self.ai_activate_session_surface(&sid);
                if !file_paths.is_empty() {
                    self.ai_mount_message(&sid, &mid, &file_paths);
                }
                if let Some(workspace) = root.as_deref() {
                    for reference in block_references {
                        self.ai_mount_block_message(&sid, &mid, reference, workspace);
                    }
                }
            }
            Purpose::Reference {
                path,
                table,
                record,
                field,
            } => {
                let target_canon = linked_base::canonical_base_path_key(&path);
                let active_matches = self
                    .active_base_path_and_state()
                    .is_some_and(|(p, _)| linked_base::canonical_base_path_key(p) == target_canon);
                if !active_matches {
                    return;
                }
                if let Some(state) = self.active_base_state_mut() {
                    if state.table().id != table {
                        return;
                    }
                    let row = state.table().records.iter().position(|r| r.id == record);
                    let column = state.table().fields.iter().position(|f| f.id == field);
                    if let (Some(row), Some(column)) = (row, column) {
                        if let Err(error) = state.set_reference_urls(row, column, urls) {
                            state.error = error;
                        }
                    }
                }
                self.after_active_base_mutation();
                self.invalidate_main();
            }
            Purpose::Insert => {
                if !urls.is_empty() {
                    if let Some(buffer) = self.shell.active_buffer_mut() {
                        buffer.insert(&format!("\n\n{}\n\n", urls.join("\n\n")));
                        self.after_doc_edit(true);
                    }
                }
            }
            Purpose::Workflow => {
                if let Some(url) = urls.first() {
                    let result = (|| {
                        let mut value: Value =
                            serde_json::from_str(self.workflows.view.field.text())
                                .map_err(|e| e.to_string())?;
                        value
                            .get_mut("inputs")
                            .and_then(Value::as_object_mut)
                            .ok_or_else(|| {
                                mochi_i18n::text("app.object_picker.workflow_inputs_object")
                                    .to_owned()
                            })?
                            .insert("object".into(), serde_json::json!(url));
                        self.workflows.view.field.set_text(
                            &serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?,
                        );
                        Ok::<_, String>(())
                    })();
                    if let Err(e) = result {
                        self.workflows.view.error = e;
                    }
                    self.focus = Focus::Workflow;
                }
            }
            Purpose::Canvas(path) => {
                if self.active_file_path().as_deref() != Some(path.as_path()) {
                    return;
                }
                let result = match self.viewer_content_mut() {
                    Some(viewer::Content::Canvas(state)) => state.add_references(urls),
                    _ => return,
                };
                match result {
                    Ok(count) => {
                        if self.save_canvas(&path) {
                            self.set_local_status(mochi_i18n::message(
                                "app.object_picker.canvas_references_added",
                                &[("count", count.to_string())],
                            ));
                        }
                        self.invalidate_main();
                    }
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.object_picker.canvas_references_add_failed",
                            &[("error", error.to_string())],
                        ),
                    ),
                }
            }
            Purpose::MindMapNode { path, node } => {
                self.apply_mindmap_picked_link(&path, &node, urls);
            }
            Purpose::InboxDefaultFolder => {
                let Some(ws_root) = root.as_deref() else {
                    return;
                };
                if urls.is_empty() {
                    self.views.inbox.target_subfolder = None;
                    self.invalidate_main();
                    return;
                }
                let picked = references
                    .iter()
                    .rev()
                    .filter(|r| r.kind == ObjectKind::Directory)
                    .find_map(|r| r.resolve_path(Some(ws_root)));
                if let Some(folder_path) = picked {
                    let root_canon = ws_root
                        .canonicalize()
                        .unwrap_or_else(|_| ws_root.to_path_buf());
                    if let Ok(canon) = folder_path.canonicalize() {
                        if mochi_core::paths::path_is_within(&root_canon, &canon) && canon.is_dir()
                        {
                            let label = canon
                                .strip_prefix(&root_canon)
                                .ok()
                                .map(mochi_core::paths::forward_slash_path)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| {
                                    folder_path
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                });
                            self.views.inbox.target_subfolder = Some((label, folder_path));
                            self.invalidate_main();
                        }
                    }
                }
            }
            Purpose::InboxArchiveFolder { item_id } => {
                let Some(ws_root) = root.as_deref() else {
                    return;
                };
                let picked = references
                    .iter()
                    .rev()
                    .filter(|r| r.kind == ObjectKind::Directory)
                    .find_map(|r| r.resolve_path(Some(ws_root)));
                if let Some(folder_path) = picked {
                    self.inbox_archive_item_to_folder(&item_id, &folder_path);
                }
            }
            Purpose::InboxArchiveBase { item_id } => {
                let Some(ws_root) = root.as_deref() else {
                    return;
                };
                let picked = references
                    .iter()
                    .rev()
                    .filter(|r| r.kind == ObjectKind::Document)
                    .find_map(|r| r.resolve_path(Some(ws_root)))
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mcb")));
                if let Some(base_path) = picked {
                    match self.inbox_archive_item_to_base(&item_id, &base_path) {
                        Ok(()) => {
                            self.views.inbox.error.clear();
                            let label = base_path
                                .strip_prefix(ws_root)
                                .ok()
                                .map(mochi_core::paths::forward_slash_path)
                                .unwrap_or_else(|| base_path.display().to_string());
                            let msg = mochi_i18n::message(
                                "app.inbox.archived_to_base",
                                &[("path", label)],
                            );
                            self.show_global_notice(&msg);
                        }
                        Err(err) => self.views.inbox.error = err,
                    }
                }
            }
        }
    }

    fn non_hidden_library_roots(&self) -> Vec<PathBuf> {
        let Some(ws) = self.shell.workspace() else {
            return Vec::new();
        };
        ws.libraries
            .iter()
            .filter(|l| l.kind != navigation::HIDDEN_TYPE_ID)
            .map(|l| {
                let p = PathBuf::from(&l.path);
                if p.is_absolute() {
                    p
                } else {
                    ws.root.join(p)
                }
            })
            .collect()
    }

    pub(super) fn pick_base_references(&mut self, row: usize, column: usize) {
        let Some((path, state)) = self.active_base_path_and_state() else {
            return;
        };
        let (Some(record), Some(field)) = (
            state.table().records.get(row),
            state.table().fields.get(column),
        ) else {
            return;
        };
        let purpose = Purpose::Reference {
            path: path.into(),
            table: state.table().id.clone(),
            record: record.id.clone(),
            field: field.id.clone(),
        };
        self.open_object_picker(purpose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 块附加是选中上下文，不是文件附件。走的是选择器确认时同一条
    /// App/Shell 路径，活动编辑器标签页特意带着未保存文本。
    #[test]
    fn attaching_blocks_uses_dirty_source_and_keeps_same_file_blocks_separate() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::Builder::new()
            .prefix("mochi-block-picker-app-")
            .tempdir()
            .unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();

            let path = root.join("note.md");
            let conversion = mochi_core::document_blocks::prepare_conversion(
                &path,
                "第一块（磁盘版本）\n\n第二块（磁盘版本）\n",
            )
            .unwrap();
            std::fs::write(&path, &conversion.converted_source).unwrap();
            let persisted = mochi_core::document_blocks::document_from_source(
                &path,
                &conversion.converted_source,
            )
            .unwrap();
            assert!(persisted.blocks.len() >= 2);
            let first_id = persisted.blocks[0].id.to_string();
            let second_id = persisted.blocks[1].id.to_string();

            // 活动标签页是选择器取材的实时唯一可信来源。
            assert!(app.shell.open_file(&path));
            let dirty = conversion
                .converted_source
                .replace("第一块（磁盘版本）", "第一块（未保存块一😀）")
                .replace("第二块（磁盘版本）", "第二块（未保存块二）");
            let buffer = app.shell.active_buffer_mut().unwrap();
            buffer.replace_range(0..buffer.text().len(), &dirty);
            assert!(buffer.dirty());

            let first_url = mochi_core::object_reference::build_block_reference(
                &path,
                &first_id,
                Some(&root),
                None,
            )
            .unwrap();
            let second_url = mochi_core::object_reference::build_block_reference(
                &path,
                &second_id,
                Some(&root),
                None,
            )
            .unwrap();
            app.overlays.object_picker = Some(DialogState {
                state: picker::State::new("选择文档块", "测试", Vec::new(), Vec::<String>::new()),
                purpose: Purpose::Attach,
                previous_focus: Focus::Main,
                loading: false,
                workspace: root.clone(),
                base: None,
                files_only: true,
            });

            app.finish_object_picker(Some(vec![first_url, second_url]));
            assert!(app.overlays.object_picker.is_none());
            assert!(app.ai.panel.pending_files.is_empty());
            let selections = crate::ui::assistant::context::pending_selection_contexts(
                &app.ai.panel.pending_selections,
            );
            assert_eq!(selections.len(), 2);
            let first = selections
                .iter()
                .find(|selection| {
                    selection
                        .blocks
                        .iter()
                        .any(|block| block.id.as_str() == first_id.as_str())
                })
                .expect("first block remains its own selection");
            let second = selections
                .iter()
                .find(|selection| {
                    selection
                        .blocks
                        .iter()
                        .any(|block| block.id.as_str() == second_id.as_str())
                })
                .expect("second block remains its own selection");
            assert_eq!(first.blocks.len(), 1);
            assert_eq!(second.blocks.len(), 1);
            assert!(first.text.contains("未保存块一😀"));
            assert!(second.text.contains("未保存块二"));
            assert!(!first.text.contains("磁盘版本"));
            assert!(!second.text.contains("磁盘版本"));
        }
        let resolved = root.canonicalize().unwrap();
        let temp = std::env::temp_dir().canonicalize().unwrap();
        assert!(
            resolved.starts_with(&temp)
                && resolved.file_name().is_some_and(|name| {
                    name.to_string_lossy()
                        .starts_with("mochi-block-picker-app-")
                })
        );
    }
}

fn uses_desktop_source_cache(purpose: &Purpose) -> bool {
    matches!(
        purpose,
        Purpose::DesktopSources { .. }
            | Purpose::InboxDefaultFolder
            | Purpose::InboxArchiveFolder { .. }
            | Purpose::InboxArchiveBase { .. }
    )
}

fn filter_desktop_sources(
    candidates: &mut Vec<ObjectCandidate>,
    root: &Path,
    purpose: &Purpose,
    non_hidden_libs: &[PathBuf],
) {
    match purpose {
        Purpose::DesktopSources { module, .. } => {
            candidates.retain(|c| {
                c.kind == ObjectKind::Directory
                    || c.kind == ObjectKind::Document
                        && ObjectReference::parse(&c.url)
                            .and_then(|r| r.resolve_path(Some(root)))
                            .is_some_and(|p| {
                                mochi_core::desktop_cards::collection::accepts(*module, &p)
                            })
            });
        }
        Purpose::InboxDefaultFolder | Purpose::InboxArchiveFolder { .. } => {
            let perms = mochi_core::ai::permission::AiPermissionService::new(root);
            let canonical_libs: Vec<PathBuf> = non_hidden_libs
                .iter()
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()))
                .collect();
            candidates.retain(|c| {
                if c.kind != ObjectKind::Directory {
                    return false;
                }
                let Some(path) =
                    ObjectReference::parse(&c.url).and_then(|r| r.resolve_path(Some(root)))
                else {
                    return false;
                };
                if !perms.is_path_visible(&path.to_string_lossy()) {
                    return false;
                }
                if canonical_libs.is_empty() {
                    return true;
                }
                let canon = path.canonicalize().unwrap_or(path);
                canonical_libs
                    .iter()
                    .any(|lib| mochi_core::paths::path_is_within(lib, &canon))
            });
        }
        Purpose::InboxArchiveBase { .. } => {
            let perms = mochi_core::ai::permission::AiPermissionService::new(root);
            candidates.retain(|c| {
                c.kind == ObjectKind::Document
                    && ObjectReference::parse(&c.url)
                        .and_then(|r| r.resolve_path(Some(root)))
                        .is_some_and(|p| {
                            p.extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
                                && perms.is_path_visible(&p.to_string_lossy())
                        })
            });
        }
        _ => {}
    }
}
