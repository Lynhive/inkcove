use super::*;

impl ToolHost for AppHost {
    fn supports_streaming_edits(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.get("app.ai.streamingEdits.enabled").as_deref() == Some("true"))
    }
    fn inspect_workspace_image(
        &self,
        path: &Path,
        max_edge: u32,
    ) -> Result<mochi_core::ai::tools::host::InspectedImage, String> {
        crate::ocr_runtime::inspect_image_with_wic_and_ocr(&self.root, path, max_edge)
    }
    fn supports_web_search(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| {
            s.get("app.ai.webSearch.enabled").as_deref() == Some("true")
                && load_provider(s).is_some_and(|provider| !provider.is_cli_backend())
        })
    }
    fn web_search(&self, query: &str) -> Result<serde_json::Value, String> {
        self.web_search_scoped(query, &[])
    }
    fn web_search_scoped(
        &self,
        query: &str,
        domains: &[String],
    ) -> Result<serde_json::Value, String> {
        if !self.supports_web_search() {
            return Err(mochi_i18n::text("runtime.ai.search.disabled").into());
        }
        let settings = self
            .settings
            .as_ref()
            .ok_or(mochi_i18n::text("runtime.ai.settings.unavailable"))?;
        let mut provider =
            load_provider(settings).ok_or(mochi_i18n::text("runtime.ai.provider.missing"))?;
        if let Some(model) = settings
            .get("app.ai.webSearch.model")
            .filter(|s| !s.trim().is_empty())
        {
            provider.model = model;
        }
        mochi_core::ai::web_search::search_scoped(&provider, query, domains)
    }
    fn canvas_requires_proposal(&self, path: &str) -> bool {
        self.permissions.path_requires_proposal(path) && self.should_propose(path)
    }

    fn canvas_action(
        &self,
        path: &str,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let (tx, rx) = channel();
        let mut args = args.clone();
        args["path"] = serde_json::json!(path);
        {
            let mut pending = self
                .canvas_request
                .lock()
                .map_err(|_| mochi_i18n::text("runtime.ai.canvas.lock"))?;
            if pending.is_some() {
                return Err(mochi_i18n::text("runtime.ai.canvas.busy").into());
            }
            *pending = Some(DesktopRequest {
                name: name.into(),
                args,
                deadline: std::time::Instant::now() + std::time::Duration::from_secs(25),
                reply: tx,
            });
        }
        (self.notify)();
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| mochi_i18n::text("runtime.ai.canvas.timeout").to_string())?
    }
    fn shell_whitelist(&self) -> Vec<String> {
        self.settings
            .as_ref()
            .and_then(|settings| settings.get("mochi-ai"))
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|store| store.get("state")?.get("shellWhitelist").cloned())
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }
    fn read_document_text(&self, path: &str) -> Result<String, String> {
        let snapshot = self
            .snapshot
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.context.unavailable"))?;
        if snapshot.active_document.as_ref().is_some_and(|d| {
            mochi_core::paths::to_forward_slashes(&d.path)
                .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(path))
        }) {
            if let Some(content) = &snapshot.active_text {
                return Ok(content.clone());
            }
        }
        if let Some(buffer) = snapshot.buffered_documents.iter().find(|buffer| {
            mochi_core::paths::to_forward_slashes(&buffer.document.path)
                .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(path))
        }) {
            return Ok(buffer.text.clone());
        }
        drop(snapshot);
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }
    fn list_document_blocks(&self, path: &str) -> Result<serde_json::Value, String> {
        let source = self.read_document_text(path)?;
        let document = mochi_core::document_blocks::document_from_source(Path::new(path), &source)
            .map_err(|e| {
                mochi_i18n::message(
                    "runtime.ai.blocks.parse_failed",
                    &[("error", e.to_string())],
                )
            })?;
        let persisted = document.has_persisted_ids();
        let blocks = if persisted {
            mochi_core::document_blocks::list_blocks(&document).into_iter().map(|block|serde_json::json!({"blockId":block.id,"kind":block.kind,"text":block.content,"content":block.content,"originalHash":block.hash,"sourceSpan":block.source_span,"persisted":true})).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(
            serde_json::json!({"path":path,"documentId":document.document_id,"sourceHash":document.content_hash(),"hasPersistedIds":persisted,"needsConversion":!persisted,"blockCount":document.blocks().len(),"blocks":blocks}),
        )
    }
    fn read_document_block(&self, path: &str, block_id: &str) -> Result<serde_json::Value, String> {
        let source = self.read_document_text(path)?;
        let document = mochi_core::document_blocks::document_from_source(Path::new(path), &source)
            .map_err(|e| {
                mochi_i18n::message(
                    "runtime.ai.blocks.parse_failed",
                    &[("error", e.to_string())],
                )
            })?;
        if !document.has_persisted_ids() {
            return Ok(
                serde_json::json!({"path":path,"blockId":block_id,"hasPersistedIds":false,"needsConversion":true,"message":mochi_i18n::text("runtime.ai.blocks.conversion_required")}),
            );
        }
        let block = mochi_core::document_blocks::get_block(&document, block_id).map_err(|e| {
            mochi_i18n::message("runtime.ai.blocks.read_failed", &[("error", e.to_string())])
        })?;
        Ok(
            serde_json::json!({"path":path,"documentId":document.document_id,"blockId":block.id,"kind":block.kind,"text":block.content,"content":block.content,"originalHash":block.hash,"sourceSpan":block.source_span,"persisted":true}),
        )
    }
    fn propose_document_edit(
        &self,
        edit: mochi_core::document_range::PendingDocumentEdit,
    ) -> Result<serde_json::Value, String> {
        self.permissions
            .assert_tool_action_allowed(
                mochi_core::ai::permission::AiToolAction::WriteFile,
                Some(&edit.path),
            )
            .map_err(|denied| denied.message)?;
        if self.has_persisted_blocks(&edit.path) {
            return Err(mochi_i18n::text("runtime.ai.edit.legacy_proposal").into());
        }
        let source = self.read_document_text(&edit.path)?;
        mochi_core::document_range::validate_document_edit(&source, &edit)?;
        let content = mochi_core::document_range::apply_document_edit(&source, &edit)?;
        if !self.should_propose(&edit.path) {
            if let Some((applied, backup)) = self.try_apply_clean_document_edit(&edit, &source)? {
                return Ok(serde_json::json!({
                    "status": "applied",
                    "applied": true,
                    "path": edit.path,
                    "startLine": edit.start_line,
                    "endLine": edit.end_line,
                    "summary": edit.summary,
                    "contentHash": mochi_core::document_range::hash_text(&applied),
                    "backup": backup,
                    "message": mochi_i18n::text("runtime.ai.edit.applied"),
                }));
            }
        }
        self.queue_document_range_edit(&edit, &source, &content)
    }
    fn propose_block_edit(&self, edit: BlockEditProposal) -> Result<serde_json::Value, String> {
        // 提案时重新读取。执行器已经做过预检，但这里再查一次，
        // 才能关掉「读取块」到「入队」之间编辑器并发修改的窗口。
        let source = self.read_document_text(&edit.path)?;
        let document =
            mochi_core::document_blocks::document_from_source(Path::new(&edit.path), &source)
                .map_err(|e| {
                    mochi_i18n::message(
                        "runtime.ai.blocks.parse_failed",
                        &[("error", e.to_string())],
                    )
                })?;
        if !document.has_persisted_ids() {
            return Err(mochi_i18n::text("runtime.ai.blocks.conversion_required").into());
        }
        let block =
            mochi_core::document_blocks::get_block(&document, &edit.block_id).map_err(|e| {
                mochi_i18n::message("runtime.ai.blocks.read_failed", &[("error", e.to_string())])
            })?;
        if block.content != edit.old_text || block.hash != edit.original_hash {
            return Err(mochi_i18n::text("runtime.ai.blocks.changed").into());
        }
        mochi_core::document_blocks::replace_block(
            &document,
            &edit.block_id,
            &edit.original_hash,
            &edit.new_text,
        )
        .map_err(|e| {
            mochi_i18n::message(
                "runtime.ai.blocks.invalid_edit",
                &[("error", e.to_string())],
            )
        })?;
        let block_edit = serde_json::to_value(&edit).map_err(|e| e.to_string())?;
        let operation_id = format!(
            "block-op-{}-{}",
            mochi_core::jstime::now_millis(),
            mochi_core::paths::random_base36(12)
        );
        let mut operation = serde_json::Map::new();
        operation.insert("id".into(), operation_id.clone().into());
        operation.insert("kind".into(), "block-edit".into());
        operation.insert("path".into(), edit.path.clone().into());
        operation.insert(
            "title".into(),
            mochi_i18n::message(
                "runtime.ai.blocks.edit_title",
                &[(
                    "name",
                    Path::new(&edit.path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                )],
            )
            .into(),
        );
        operation.insert("summary".into(), edit.summary.clone().into());
        operation.insert("reason".into(), "document-block".into());
        operation.insert("status".into(), "pending".into());
        operation.insert("blockEdit".into(), block_edit.clone());
        // 在操作层重复一份乐观并发字段，供旧版 UI 读取；
        // blockEdit 才是规范的结构化载荷。
        operation.insert("blockId".into(), edit.block_id.clone().into());
        operation.insert("originalHash".into(), edit.original_hash.clone().into());
        operation.insert("oldText".into(), edit.old_text.clone().into());
        operation.insert("newText".into(), edit.new_text.clone().into());
        let entry = self
            .inbox
            .add(
                serde_json::Value::Object(operation.clone()),
                None,
                Some(mochi_i18n::text("runtime.ai.assistant")),
            )
            .map_err(|e| e.to_string())?;
        (self.notify)();
        let pending_file_operation = serde_json::json!({"id":operation_id,"kind":"block-edit","path":edit.path,"blockEdit":block_edit,"blockId":edit.block_id,"originalHash":edit.original_hash,"oldText":edit.old_text,"newText":edit.new_text,"summary":edit.summary,"status":"pending","inboxId":entry.id()});
        Ok(
            serde_json::json!({"status":"pending","operationId":operation_id,"inboxId":entry.id(),"pendingBlockEdit":block_edit,"pendingFileOperation":pending_file_operation,"message":mochi_i18n::text("runtime.ai.blocks.pending")}),
        )
    }
    fn knowledge_bases(&self) -> Vec<mochi_core::ai::tools::host::KnowledgeBase> {
        let path = self.root.join(".mochi/libraries.json");
        let libraries = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<mochi_core::domain::Library>>(&s).ok())
            .unwrap_or_default();
        libraries
            .into_iter()
            .filter_map(|library| {
                let path = PathBuf::from(&library.path);
                let meta = std::fs::metadata(&path).ok()?;
                Some(mochi_core::ai::tools::host::KnowledgeBase {
                    name: library.name,
                    path: mochi_core::paths::forward_slash_path(&path),
                    kind: "directory".into(),
                    size: meta.len(),
                    mtime: Some(library.updated_at),
                    child_count: std::fs::read_dir(path)
                        .map(|r| r.flatten().count())
                        .unwrap_or(0),
                })
            })
            .collect()
    }
    fn select_knowledge_base(&self, path: &str) -> Result<(), String> {
        let path = mochi_core::paths::to_forward_slashes(path);
        let target = self
            .knowledge_bases()
            .into_iter()
            .find(|k| k.path.eq_ignore_ascii_case(&path))
            .ok_or(mochi_i18n::text("runtime.ai.library.missing"))?;
        let target = PathBuf::from(target.path);
        self.snapshot
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.context.lock"))?
            .selected_knowledge_base = Some(target.clone());
        *self
            .knowledge_request
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.interface.lock"))? = Some(target);
        (self.notify)();
        Ok(())
    }
    fn shell_requires_approval(&self) -> bool {
        !self.automatic_edit_mode()
    }
    fn propose_shell_command(
        &self,
        mut proposal: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let pending = proposal
            .get("pendingShellCommand")
            .ok_or(mochi_i18n::text("runtime.ai.command.proposal_missing"))?;
        let command = pending["command"]
            .as_str()
            .ok_or(mochi_i18n::text("runtime.ai.command.missing"))?;
        if command.len() > 65536 {
            return Err(mochi_i18n::text("runtime.ai.command.too_long").into());
        }
        let cwd = pending["cwd"]
            .as_str()
            .ok_or(mochi_i18n::text("runtime.ai.command.cwd_missing"))?;
        if pending.get("script").is_some() || pending["kind"] == "script" {
            let spec = mochi_core::script::approved_spec(pending, command, cwd)?;
            spec.working_directory(self.workspace_root())?;
        }
        if !self.shell_requires_approval() {
            self.permissions
                .assert_tool_action_allowed(
                    mochi_core::ai::permission::AiToolAction::ExecuteCommand,
                    None,
                )
                .map_err(|error| error.to_string())?;
            let result = if pending.get("script").is_some() || pending["kind"] == "script" {
                mochi_core::script::run_approved(
                    pending,
                    command,
                    cwd,
                    self.workspace_root(),
                    &self.command_cancel,
                )
            } else {
                mochi_core::shell::run_command_cancellable(
                    command,
                    Path::new(cwd),
                    pending["timeoutMs"]
                        .as_u64()
                        .filter(|ms| *ms > 0)
                        .map(|ms| ms.min(300_000)),
                    &self.command_cancel,
                )
            };
            // 返回真实输出供本轮 Agent 继续处理，不产生待批卡片或待批提示。
            let mut data = serde_json::to_value(&result).map_err(|error| error.to_string())?;
            data["command"] = command.into();
            data["cwd"] = cwd.into();
            data["autoApproved"] = true.into();
            return Ok(data);
        }
        let queue = self
            .exports
            .as_ref()
            .ok_or(mochi_i18n::text("runtime.ai.approval.queue_unavailable"))?;
        let request = queue
            .add_for_session(
                command,
                "shell",
                cwd,
                Some(pending.to_string()),
                self.active_session_id(),
            )
            .map_err(|e| e.to_string())?;
        proposal["pendingShellCommand"] = request.shell_data();
        proposal["message"] = mochi_i18n::text("runtime.ai.command.pending").into();
        (self.notify)();
        Ok(proposal)
    }
    fn fixed_setting(&self, _key: &str) -> Option<mochi_core::app_settings::SettingValue> {
        None
    }
    fn supports_desktop_cards(&self) -> bool {
        true
    }
    fn supports_console(&self) -> bool {
        true
    }
    fn console(&self, name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let (tx, rx) = channel();
        {
            let mut pending = self
                .console_request
                .lock()
                .map_err(|_| mochi_i18n::text("runtime.ai.console.lock"))?;
            if pending.is_some() {
                return Err(mochi_i18n::text("runtime.ai.console.busy").into());
            }
            *pending = Some(DesktopRequest {
                name: name.into(),
                args: args.clone(),
                deadline: std::time::Instant::now() + std::time::Duration::from_secs(25),
                reply: tx,
            });
        }
        (self.notify)();
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| mochi_i18n::text("runtime.ai.console.timeout").to_string())?
    }
    fn desktop_cards(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let (tx, rx) = channel();
        {
            let mut pending = self
                .desktop_request
                .lock()
                .map_err(|_| mochi_i18n::text("runtime.ai.desktop.lock"))?;
            if pending.is_some() {
                return Err(mochi_i18n::text("runtime.ai.desktop.busy").into());
            }
            *pending = Some(DesktopRequest {
                name: name.into(),
                args: args.clone(),
                deadline: std::time::Instant::now() + std::time::Duration::from_secs(25),
                reply: tx,
            });
        }
        (self.notify)();
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .map_err(|_| mochi_i18n::text("runtime.ai.desktop.timeout").to_string())?
    }
    fn open_settings_ui(&self, tab: &str) -> Result<(), String> {
        if !crate::ui::settings::TABS
            .iter()
            .any(|(key, _, _)| *key == tab)
        {
            return Err(mochi_i18n::text("runtime.ai.settings.unknown_tab").into());
        }
        *self
            .settings_request
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.settings.lock"))? = Some(tab.into());
        (self.notify)();
        Ok(())
    }
    fn supports_document_export(&self) -> bool {
        true
    }
    fn propose_document_export(
        &self,
        source: &str,
        format: &str,
        output: &str,
    ) -> Result<serde_json::Value, String> {
        let queue = self
            .exports
            .as_ref()
            .ok_or(mochi_i18n::text("runtime.ai.export.queue_unavailable"))?;
        let content = self.snapshot.lock().ok().and_then(|s| {
            s.active_document
                .as_ref()
                .filter(|d| {
                    mochi_core::paths::to_forward_slashes(&d.path)
                        .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(source))
                })
                .and(s.active_text.clone())
        });
        let request = queue
            .add(source, format, output, content)
            .map_err(|e| e.to_string())?;
        (self.notify)();
        Ok(
            serde_json::json!({"status":"pending","id":request.id,"sourcePath":source,"outputPath":output,"format":format,"message":mochi_i18n::text("runtime.ai.export.pending")}),
        )
    }
    fn export_document(&self, source: &str, format: &str, output: &str) -> Result<(), String> {
        if let Ok(snapshot) = self.snapshot.lock() {
            crate::ui::editor_preferences::set(snapshot.typography.clone());
        }
        let active = self.snapshot.lock().ok().and_then(|s| {
            s.active_document
                .as_ref()
                .filter(|d| {
                    mochi_core::paths::to_forward_slashes(&d.path)
                        .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(source))
                })
                .and(s.active_text.clone())
        });
        let content = match active {
            Some(text) => text,
            None => std::fs::read_to_string(source).map_err(|e| e.to_string())?,
        };
        let content = mochi_core::exports::enrichment::prepare(
            &content,
            &mochi_core::exports::enrichment::Options {
                format: format.into(),
                ..Default::default()
            },
            &[],
            |_| None,
        )
        .map_err(|e| e.to_string())?;
        match format {
            "pdf" => {
                crate::gfx::export_pdf(&content, Path::new(output), Path::new(source).parent())
            }
            "html" => mochi_core::files::FileService::new().write_file_safe(
                output,
                &mochi_core::exports::html(
                    &content,
                    &Path::new(source)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy(),
                ),
            ),
            "markdown" => mochi_core::files::FileService::new().write_file_safe(output, &content),
            _ => return Err(mochi_i18n::text("runtime.ai.export.unsupported").into()),
        }
        .map_err(|e| e.to_string())
    }
    fn workspace_root(&self) -> &Path {
        &self.root
    }

    fn selected_knowledge_base(&self) -> Option<PathBuf> {
        self.snapshot.lock().ok()?.selected_knowledge_base.clone()
    }

    fn active_document(&self) -> Option<ActiveDocument> {
        self.snapshot.lock().ok()?.active_document.clone()
    }

    fn is_path_visible(&self, absolute_path: &str) -> bool {
        self.permissions.is_path_visible(absolute_path)
    }

    fn should_propose(&self, absolute_path: &str) -> bool {
        let input_protected = self
            .snapshot
            .lock()
            .map(|snapshot| Self::document_has_uncommitted_input(&snapshot, absolute_path))
            .unwrap_or(true);

        // 用户可见的开关才是「走审批还是直接应用」的最终裁决。
        // 文件夹权限仍会由 `assert_tool_action_allowed` 强制执行：不可见路径禁止操作，
        // 只读路径禁止写入；`suggest` 规则绝不能悄悄压过
        // 用户明确确认过的自动模式。
        self.has_persisted_blocks(absolute_path) || input_protected || !self.automatic_edit_mode()
    }

    /// 需要批准的写操作进「待批准操作」收件箱，与后台任务走同一条路。
    /// 文档范围编辑会同时返回会话里的 `pendingEdit` 卡片，并把同一操作
    /// 链接到收件箱；文件仍只能通过收件箱的批准流程写入。
    fn submit_proposal(&self, op: PendingFileOperation) -> Result<serde_json::Value, String> {
        self.persist_proposal(op, None)
    }

    fn active_session_id(&self) -> Option<String> {
        self.snapshot.lock().ok()?.session_id.clone()
    }

    fn supports_temporary_documents(&self) -> bool {
        true
    }

    fn write_temporary_document(
        &self,
        draft_id: Option<&str>,
        title: &str,
        content: &str,
    ) -> Result<serde_json::Value, String> {
        let session_id = self
            .active_session_id()
            .ok_or(mochi_i18n::text("runtime.ai.draft.no_session"))?;
        if let Some(id) = draft_id {
            let current =
                mochi_core::ai::temporary_documents::TemporaryDocumentStore::new(&self.root)
                    .read(&session_id, id)?;
            let snapshot = self
                .snapshot
                .lock()
                .map_err(|_| mochi_i18n::text("runtime.ai.context.unavailable"))?;
            if snapshot
                .composing_documents
                .iter()
                .any(|path| same_document_path(path, &current.path.to_string_lossy()))
            {
                return Err(mochi_i18n::text("runtime.ai.draft.composing").into());
            }
            let active_dirty = snapshot.active_document.as_ref().is_some_and(|document| {
                same_document_path(&document.path, &current.path.to_string_lossy())
                    && document.is_dirty
            });
            let buffered_dirty = snapshot.buffered_documents.iter().any(|buffer| {
                same_document_path(&buffer.document.path, &current.path.to_string_lossy())
                    && buffer.document.is_dirty
            });
            if active_dirty || buffered_dirty {
                return Err(mochi_i18n::text("runtime.ai.draft.unsaved").into());
            }
        }
        let draft = mochi_core::ai::temporary_documents::TemporaryDocumentStore::new(&self.root)
            .write(&session_id, draft_id, title, content)?;
        self.notify_change(FileChange::Write {
            path: draft.path.to_string_lossy().into_owned(),
        });
        let preview = mochi_core::text_util::truncate_chars(&draft.content, 240).to_owned();
        Ok(serde_json::json!({
            "draftId": draft.id,
            "title": draft.title,
            "updatedAt": draft.updated_at,
            "preview": preview,
        }))
    }

    fn read_temporary_document(&self, draft_id: &str) -> Result<serde_json::Value, String> {
        let session_id = self
            .active_session_id()
            .ok_or(mochi_i18n::text("runtime.ai.draft.read_no_session"))?;
        let mut draft =
            mochi_core::ai::temporary_documents::TemporaryDocumentStore::new(&self.root)
                .read(&session_id, draft_id)?;
        // 仅以明确匹配的未保存文本覆盖 Store 返回值。投影恢复期间 Store
        // 的 metadata 承载完整新内容，不能再被旧磁盘投影覆盖。
        let path = draft.path.to_string_lossy();
        let snapshot = self
            .snapshot
            .lock()
            .map_err(|_| mochi_i18n::text("runtime.ai.context.unavailable"))?;
        if snapshot
            .composing_documents
            .iter()
            .any(|open| same_document_path(open, &path))
        {
            return Err(mochi_i18n::text("runtime.ai.draft.read_composing").into());
        }
        if snapshot
            .active_document
            .as_ref()
            .is_some_and(|document| document.is_dirty && same_document_path(&document.path, &path))
        {
            if let Some(content) = snapshot.active_text.as_ref() {
                draft.content = content.clone();
            }
        } else if let Some(buffer) = snapshot.buffered_documents.iter().find(|buffer| {
            buffer.document.is_dirty && same_document_path(&buffer.document.path, &path)
        }) {
            draft.content = buffer.text.clone();
        }
        Ok(serde_json::json!({
            "draftId": draft.id,
            "title": draft.title,
            "content": draft.content,
            "updatedAt": draft.updated_at,
        }))
    }

    fn notify_change(&self, change: FileChange) {
        let same = |a: &str, b: &str| {
            mochi_core::paths::to_forward_slashes(a)
                .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(b))
        };
        if let Ok(mut snapshot) = self.snapshot.lock() {
            match &change {
                FileChange::Write { path } => {
                    let content = std::fs::read_to_string(path).ok();
                    if snapshot
                        .active_document
                        .as_ref()
                        .is_some_and(|document| same(&document.path, path) && !document.is_dirty)
                    {
                        snapshot.active_text = content.clone();
                    }
                    for buffer in &mut snapshot.buffered_documents {
                        if !buffer.document.is_dirty && same(&buffer.document.path, path) {
                            if let Some(content) = &content {
                                buffer.text = content.clone();
                            }
                        }
                    }
                }
                FileChange::Rename { path, new_path } => {
                    if let Some(d) = snapshot
                        .active_document
                        .as_mut()
                        .filter(|d| same(&d.path, path))
                    {
                        d.path = new_path.clone();
                        d.title = Path::new(new_path)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                    }
                }
                FileChange::Delete { path }
                    if snapshot
                        .active_document
                        .as_ref()
                        .is_some_and(|d| same(&d.path, path)) =>
                {
                    snapshot.active_document = None;
                    snapshot.active_text = None;
                }
                _ => {}
            }
        }
        if let Ok(mut changes) = self.file_changes.lock() {
            changes.push(change);
        }
        (self.notify)();
    }
}
