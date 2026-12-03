//! 把对话框操作分派到对应的应用处理逻辑。
use super::*;

impl App {
    pub(super) fn run_dialog_action(&mut self, action: DialogAction) {
        match action {
            DialogAction::UninstallPlugin { workspace, id } => {
                if self
                    .shell
                    .workspace()
                    .is_some_and(|current| current.root == workspace)
                {
                    self.run_plugin_settings_action(&id, "uninstall-confirmed");
                }
            }
            DialogAction::PluginPrompt { ticket, accept } => {
                self.plugin_answer_dialog(ticket, accept)
            }
            DialogAction::DocumentDrop { request, action } => {
                self.finish_document_drop(*request, action)
            }
            DialogAction::AgendaReportOpen { path } => self.agenda_open_existing_report(path),
            DialogAction::AgendaReportRegenerate { period, date } => {
                self.agenda_generate_report(period, date)
            }
            DialogAction::ScriptButtonSave {
                path,
                start,
                original,
            } => self.save_script_button(&path, start, &original),
            DialogAction::ScriptButtonDelete {
                path,
                start,
                original,
            } => self.delete_script_button_from_dialog(&path, start, &original),
            DialogAction::EmbedHtmlSave {
                path,
                range,
                original,
            } => self.save_embed_html_dialog(&path, range, &original),
            DialogAction::ScriptButtonApprove => self.approve_script_button_action(),
            DialogAction::ScriptButtonCancel => self.cancel_document_script(),
            DialogAction::ScriptButtonWait => self.wait_document_script_review(),
            DialogAction::ScriptButtonContinue => self.continue_document_script(),
            DialogAction::ScriptSecuritySettings => self.open_document_script_security_settings(),
            DialogAction::DesktopFiles {
                card,
                page,
                command,
                paths,
                move_files,
            } => self.desktop_folder_confirm(&card, &page, command, paths, move_files),
            DialogAction::ImportPackage {
                workspace,
                package,
                remaining,
            } => {
                self.confirm_package_import(workspace, *package, remaining);
            }
            DialogAction::RememberFolderDrop => {
                if let Some(dialog) = &mut self.overlays.dialog {
                    for button in &mut dialog.buttons {
                        if let ButtonKind::Checkbox(checked) = &mut button.kind {
                            *checked = !*checked;
                        }
                    }
                }
            }
            DialogAction::ImportDropped {
                paths,
                target,
                mapping,
            } => {
                let remember = self.overlays.dialog.as_ref().is_some_and(|dialog| {
                    dialog
                        .buttons
                        .iter()
                        .any(|b| b.kind == ButtonKind::Checkbox(true))
                });
                if remember {
                    if let Some(descriptor) = app_settings::descriptor("sidebar.folderDropAction") {
                        let choice = if mapping {
                            "创建映射文件夹"
                        } else {
                            "粘贴文件夹"
                        };
                        self.app_settings
                            .write(descriptor, &SettingValue::Text(choice.into()));
                        self.load_chrome_settings();
                    }
                }
                self.close_dialog();
                self.start_external_import(paths, target, mapping);
            }
            DialogAction::WorkflowApprove {
                id,
                revision,
                enable,
                run,
            } => self.workflow_approve(&id, revision, enable, run),
            DialogAction::WorkflowDelete { id, revision } => self.workflow_delete(&id, revision),
            DialogAction::WorkflowDiscardEditor => {
                let v = &mut self.workflows.view;
                v.field.set_text(&v.field_before.clone());
                v.editor = None;
                v.error.clear();
                self.close_dialog();
            }
            DialogAction::WorkflowDiscard => {
                if let Some(store) = &self.workflows.store {
                    let _ = store.save_editor_draft(None);
                }
                self.close_dialog();
                self.workflows.view = crate::ui::workflows::State::default();
                self.workflows_refresh();
            }
            DialogAction::CreateLink(parent) => self.create_link_from_dialog(parent),
            DialogAction::QuickNavAddItem => self.submit_quick_nav_add_item(),
            DialogAction::QuickNavAddGroup => self.submit_quick_nav_add_group(),
            DialogAction::QuickNavEditItem(id) => self.submit_quick_nav_edit_item(&id),
            DialogAction::QuickNavRenameGroup(id) => self.submit_quick_nav_rename_group(&id),
            DialogAction::QuickNavDeleteGroup(id) => self.submit_quick_nav_delete_group(&id),
            DialogAction::QuickNavSetBrowser => self.submit_quick_nav_browser(),
            DialogAction::CreateTemplate(content) => {
                let name = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|dialog| dialog.field.as_ref())
                    .map(|field| field.text().to_owned())
                    .unwrap_or_default();
                let group = if self.views.templates.selected_group.is_empty() {
                    mochi_core::templates::UNGROUPED.to_owned()
                } else {
                    self.views.templates.selected_group.clone()
                };
                let result = self.shell.workspace().map(|ws| {
                    mochi_core::templates::TemplateService::new(&ws.root)
                        .create_in_group(&name, &content, &group)
                });
                match result {
                    Some(Ok(template)) => {
                        self.close_dialog();
                        self.reload_templates();
                        if self.open_file_from_ui(&template.path) {
                            self.state.view = WorkspaceView::Editor;
                            self.sync_state();
                        }
                        self.set_local_status(mochi_i18n::text("app.template.saved_editable"));
                    }
                    Some(Err(error)) => {
                        if let Some(dialog) = self.overlays.dialog.as_mut() {
                            dialog.error = error.to_string();
                        }
                    }
                    None => {}
                }
            }
            DialogAction::CreateTemplateGroup => {
                let name = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|dialog| dialog.field.as_ref())
                    .map(|field| field.text().to_owned())
                    .unwrap_or_default();
                let result = self.shell.workspace().map(|ws| {
                    mochi_core::templates::TemplateService::new(&ws.root).create_group(&name)
                });
                match result {
                    Some(Ok(())) => {
                        self.close_dialog();
                        self.reload_templates();
                        self.views.templates.selected_group = name;
                        self.set_local_status(mochi_i18n::text("app.template.group_created"));
                    }
                    Some(Err(error)) => {
                        if let Some(dialog) = self.overlays.dialog.as_mut() {
                            dialog.error = error.to_string();
                        }
                    }
                    None => {}
                }
            }
            DialogAction::CreateBase(parent) => self.create_base_from_dialog(&parent),
            DialogAction::CreateBaseFromTemplate {
                parent,
                template_id,
            } => self.create_base_from_template_dialog(&parent, &template_id),
            DialogAction::AutomationText(edit) => self.submit_automation_text(edit),
            DialogAction::BaseEdit {
                path,
                edit,
                original,
            } => self.submit_base_dialog(&path, edit, &original),
            DialogAction::AuthorizeExternalAgentLogs(kind) => {
                self.authorize_and_select_external_agent_source(kind);
            }
            DialogAction::DeleteAiRound => self.ai_confirm_delete_round(),
            DialogAction::ConflictReload(path) => {
                self.ai_cancel();
                let pending_close = self.tabs.close_after_conflict.take();
                self.close_dialog();
                if path.is_file() {
                    self.shell.reload_file(&path);
                } else {
                    self.shell.forget_tabs_under(&path);
                }
                self.complete_pending_conflict_tab_close(pending_close);
                self.invalidate_main();
                self.sync_state();
            }
            DialogAction::ConflictOverwrite(path) => {
                self.ai_cancel();
                if self.shell.force_save_file(&path) {
                    let pending_close = self.tabs.close_after_conflict.take();
                    self.close_dialog();
                    self.complete_pending_conflict_tab_close(pending_close);
                    self.invalidate_main();
                    self.sync_state();
                } else {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        self.shell.status().to_owned(),
                    );
                }
            }
            DialogAction::ConflictCopy(path) => self.conflict_copy(&path),
            DialogAction::SetShortcut(default) => {
                let value = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().trim())
                    .filter(|v| !v.is_empty())
                    .unwrap_or(default)
                    .to_owned();
                let result = crate::ui::shortcuts::prepare(default, &value).and_then(|json| {
                    if default == "Ctrl+Shift+Space" {
                        let old = crate::ui::shortcuts::Chord::parse(
                            &crate::ui::shortcuts::binding(default),
                        )?;
                        let next = crate::ui::shortcuts::Chord::parse(&value)?;
                        if let Err(e) = self.register_capture_key(next) {
                            let _ = self.register_capture_key(old);
                            return Err(mochi_i18n::message(
                                "app.shortcut.registration_failed",
                                &[("error", e.to_string())],
                            ));
                        }
                    }
                    self.settings.set("keyboard.shortcuts", &json);
                    self.settings.flush().map_err(|e| e.to_string())?;
                    crate::ui::shortcuts::load(Some(&json));
                    Ok(())
                });
                match result {
                    Ok(()) => self.close_dialog(),
                    Err(error) => {
                        if let Some(d) = self.overlays.dialog.as_mut() {
                            d.error = error;
                        }
                    }
                }
            }
            DialogAction::EnableAutomaticAiEdits => {
                if let Some(d) = app_settings::descriptor("ai.editApplyMode") {
                    self.app_settings
                        .write(d, &SettingValue::Text("auto".into()));
                    let _ = self.app_settings.flush();
                    self.apply_setting_side_effects("ai.editApplyMode");
                }
                self.close_dialog();
            }
            DialogAction::FileIcon(path) => {
                let value = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().trim().to_owned())
                    .unwrap_or_default();
                if !value.is_empty()
                    && crate::ui::icons::named(&value).is_none()
                    && value.chars().count() > 2
                {
                    if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = mochi_i18n::text("app.dialog.enter_valid_icon").into();
                    }
                    return;
                }
                self.save_file_icon(path, (!value.is_empty()).then_some(value));
                self.close_dialog();
            }
            DialogAction::CreateSubdocument(parent) => {
                let value = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text())
                    .unwrap_or("");
                let name = match sidebar::finalize_name(value, false) {
                    Ok(n) => n,
                    Err(e) => {
                        if let Some(d) = self.overlays.dialog.as_mut() {
                            d.error = e.into();
                        }
                        return;
                    }
                };
                if let Some(ws) = self.shell.workspace() {
                    match mochi_core::sub_documents::create(
                        &ws.root,
                        &parent.to_string_lossy(),
                        &name,
                        "",
                    ) {
                        Ok(path) => {
                            self.close_dialog();
                            self.shell.refresh_tree();
                            self.shell.expand(&parent);
                            self.open_file_from_ui(Path::new(&path));
                            self.invalidate_main();
                            self.sync_state();
                        }
                        Err(e) => {
                            if let Some(d) = self.overlays.dialog.as_mut() {
                                d.error = e.to_string();
                            }
                        }
                    }
                }
            }
            DialogAction::ExamText {
                path,
                block,
                question,
                note,
            } => {
                let text = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().to_owned())
                    .unwrap_or_default();
                if let Some(viewer::Content::Exam(s)) = self.viewer_content_for(&path) {
                    let id = question
                        .and_then(|q| s.question(block, q))
                        .and_then(|q| q["id"].as_str())
                        .unwrap_or("global")
                        .to_owned();
                    if note {
                        if let Some(notes) = s.notes.get_mut(block) {
                            notes.insert(id, text.into());
                        }
                    } else if !s.locked(block) {
                        if let Some(answers) = s.answers.get_mut(block) {
                            answers.insert(id, text.into());
                        }
                    }
                }
                self.close_dialog();
                self.remember_exam_drafts();
            }
            DialogAction::DeleteProvider(id) => {
                self.cancel_provider_test();
                self.cancel_provider_models();
                match mochi_core::ai::providers::remove(&self.settings, &id) {
                    Ok(()) => {
                        self.close_dialog();
                        self.reload_providers();
                    }
                    Err(e) => {
                        if let Some(d) = self.overlays.dialog.as_mut() {
                            d.error = e.to_string();
                        }
                    }
                }
            }
            DialogAction::DeleteAiSession(id) => {
                if !self.ai.panel.is_streaming() {
                    self.ai_delete_session(&id);
                }
                self.close_dialog();
            }
            DialogAction::RenameAiSession(id) => self.ai_submit_session_name(&id, false),
            DialogAction::NewAiSessionProject(id) => self.ai_submit_session_name(&id, true),
            DialogAction::SaveAiPrompt(project_id) => self.ai_submit_prompt(project_id.as_deref()),
            DialogAction::ClearAiSession(id) => {
                if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
                    self.ai_clear_session();
                }
                self.close_dialog();
            }
            DialogAction::ReplaceAiDraft { session_id, text } => {
                if self
                    .ai
                    .panel
                    .active
                    .as_ref()
                    .is_some_and(|c| c.id == session_id)
                {
                    self.ai.panel.input.set_text(&text);
                    self.focus = Focus::AiInput;
                }
                self.close_dialog();
            }
            DialogAction::PdfPage => {
                let page = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .and_then(|f| f.text().trim().parse::<usize>().ok());
                let body = self.viewer_layout.body;
                if let (Some(page), Some(viewer::Content::Pdf(s))) =
                    (page, self.viewer_content_mut())
                {
                    if page > 0 && page <= s.page_count() {
                        let rects = viewer::pdf_page_rects(body, s);
                        s.scroll = (rects[page - 1].top - body.top - viewer::PDF_LABEL_H).max(0.0);
                        self.close_dialog();
                        self.remember_pdf_page();
                        return;
                    }
                }
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = mochi_i18n::text("app.dialog.enter_valid_page_number").into();
                }
            }
            DialogAction::ContainerTitle {
                path,
                start,
                original,
            } => self.finish_container_title(&path, start, &original),
            DialogAction::PickEditorImage => {
                if let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) {
                    self.close_dialog();
                    self.import_editor_image(&path);
                }
            }
            DialogAction::ImageWidth {
                path,
                start,
                original,
                identity,
                revision,
            } => self.finish_image_width(&path, start, &original, identity, revision),
            DialogAction::InsertEditorLink {
                image,
                path,
                range,
                original,
                label,
            } => {
                let value = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().trim().to_owned())
                    .unwrap_or_default();
                if value.is_empty() {
                    if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = mochi_i18n::text("app.dialog.enter_link_address").into();
                    }
                    return;
                }
                if self.active_file_path().as_ref() != Some(&path) {
                    return;
                }
                let Some(buffer) = self.shell.active_buffer_mut() else {
                    return;
                };
                if buffer.text().get(range.0..range.1) != Some(original.as_str()) {
                    if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = mochi_i18n::text("app.dialog.selection_changed_reinsert").into();
                    }
                    return;
                }
                let label = if label.is_empty() {
                    if image {
                        String::new()
                    } else {
                        value.clone()
                    }
                } else {
                    label
                };
                let label = label
                    .replace('[', "\\[")
                    .replace(']', "\\]")
                    .replace('\n', " ");
                let url = value
                    .replace(' ', "%20")
                    .replace('(', "%28")
                    .replace(')', "%29");
                let mut markdown = format!("{}[{label}]({url})", if image { "!" } else { "" });
                if image {
                    if range.0 > 0 && !buffer.text()[..range.0].ends_with('\n') {
                        markdown.insert_str(0, "\n\n");
                    }
                    if range.1 < buffer.text().len() && !buffer.text()[range.1..].starts_with('\n')
                    {
                        markdown.push_str("\n\n");
                    }
                }
                buffer.replace_range(range.0..range.1, &markdown);
                self.close_dialog();
                self.focus = Focus::Main;
                self.editor_engaged = true;
                self.after_doc_edit(true);
            }
            DialogAction::EditEditorMath {
                path,
                range,
                original,
                display,
            } => {
                let value = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().trim().to_owned())
                    .unwrap_or_default();
                if self.active_file_path().as_ref() != Some(&path) {
                    return;
                }
                let Some(buffer) = self.shell.active_buffer_mut() else {
                    return;
                };
                if buffer.text().get(range.0..range.1) != Some(original.as_str()) {
                    return;
                }
                let Some(formula) =
                    crate::ui::math_editor::formula(buffer.text(), range.0..range.1, display)
                else {
                    return;
                };
                crate::ui::math_editor::replace(buffer, &formula, &value);
                self.close_dialog();
                self.focus = Focus::Main;
                self.editor_engaged = true;
                self.after_doc_edit(true);
            }
            DialogAction::PdfText => {
                let text = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|d| d.field.as_ref())
                    .map(|f| f.text().trim().to_owned())
                    .unwrap_or_default();
                if text.is_empty() {
                    if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = mochi_i18n::text("app.dialog.annotation_text_required").into();
                    }
                    return;
                }
                if let Some((path, mut a)) = self.pdf_text_pending.clone() {
                    a.text = Some(text);
                    a.updated_at = Self::now_ms();
                    let mut items =
                        sidecars::load_pdf_annotations(&path.to_string_lossy()).annotations;
                    if let Some(existing) = items.iter_mut().find(|v| v.id == a.id) {
                        *existing = a.clone();
                    } else {
                        items.push(a.clone());
                    }
                    if self.pdf_save_annotations(&path, items) {
                        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&path) {
                            s.annotations.selected = Some(a.id);
                        }
                        self.close_dialog();
                    } else if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = self.state.status_text.clone();
                    }
                }
            }
            DialogAction::DownloadAppUpdate => self.start_update_download(),
            DialogAction::SkipAppUpdate => {
                if let Some(update) = self.updates.update_available.take() {
                    self.settings
                        .set("updates.skippedVersion", &update.latest_version);
                    if let Err(error) = self.settings.flush() {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::System,
                            mochi_i18n::message(
                                "app.update.skip_version_save_failed",
                                &[("error", error.to_string())],
                            ),
                        );
                    } else {
                        self.set_local_status(mochi_i18n::message(
                            "app.update.version_skipped",
                            &[("version", update.latest_version)],
                        ));
                    }
                }
                self.close_dialog();
            }
            DialogAction::DismissAppUpdate => {
                self.updates.update_available = None;
                self.close_dialog();
            }
            DialogAction::Dismiss => self.close_dialog(),
            DialogAction::RenameFile(path) => {
                let raw = self
                    .overlays
                    .dialog
                    .as_ref()
                    .and_then(|dialog| dialog.field.as_ref())
                    .map(|field| field.text().to_owned())
                    .unwrap_or_default();
                if self.shell.is_mapped_folder_root(&path) {
                    match self.rename_mapped_folder_mount(&path, &raw) {
                        Ok(()) => {
                            self.close_dialog();
                            self.invalidate_main();
                            self.sync_state();
                        }
                        Err(error) => {
                            if let Some(dialog) = self.overlays.dialog.as_mut() {
                                dialog.error = error.to_string();
                            }
                        }
                    }
                    return;
                }
                let file_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let file_lc = file_name.to_ascii_lowercase();
                let extension =
                    if file_lc.len() > ".link.json".len() && file_lc.ends_with(".link.json") {
                        ".link.json".to_owned()
                    } else {
                        path.extension()
                            .map(|extension| format!(".{}", extension.to_string_lossy()))
                            .unwrap_or_default()
                    };
                let name = match sidebar::finalize_name_with_extension(&raw, false, &extension) {
                    Ok(name) => name,
                    Err(error) => {
                        if let Some(dialog) = self.overlays.dialog.as_mut() {
                            dialog.error = error.into();
                        }
                        return;
                    }
                };
                match self.shell.rename(&path, &name) {
                    Ok(_) => {
                        self.remember_split_active();
                        self.close_dialog();
                        self.invalidate_main();
                        self.sync_state();
                    }
                    Err(error) => {
                        if let Some(dialog) = self.overlays.dialog.as_mut() {
                            dialog.error = error.to_string();
                        }
                    }
                }
            }
            DialogAction::RestoreBlockDocument(path, expected) => {
                self.restore_block_document(&path, &expected)
            }
            DialogAction::CreateInDialog { parent, folder } => {
                let Some(dialog) = self.overlays.dialog.as_mut() else {
                    return;
                };
                let raw = dialog
                    .field
                    .as_ref()
                    .map(|f| f.text().to_owned())
                    .unwrap_or_default();
                match sidebar::finalize_name(&raw, folder) {
                    Err(e) => dialog.error = e.into(),
                    Ok(name) => {
                        let result = if folder {
                            self.shell.create_folder(&parent, &name).map(|_| None)
                        } else {
                            self.shell.create_file(&parent, &name).map(Some)
                        };
                        match result {
                            Ok(created) => {
                                self.close_dialog();
                                // 建好后立即打开
                                if let Some(path) = created {
                                    if self.open_file_from_ui(&path) {
                                        self.invalidate_main();
                                    }
                                }
                                self.sync_state();
                            }
                            Err(e) => {
                                if let Some(d) = self.overlays.dialog.as_mut() {
                                    d.error = e.to_string();
                                }
                            }
                        }
                    }
                }
            }
            DialogAction::DeleteToTrash(path) => {
                if self.unmap_mapped_folder_if_root(&path) {
                    return;
                }
                if !self.prepare_file_deletion(&path) {
                    return;
                }
                self.close_dialog();
                if let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                    let _ = mochi_core::time_machine::archive_to_workspace_trash(&ws_root, &path);
                }
                let result = platform::move_to_trash(HWND(self.hwnd_raw as *mut _), &path);
                if result.is_ok() {
                    self.shell.after_external_delete(&path);
                    if self.state.right_panel == RightPanel::VersionHistory {
                        let src = self.panels.version.source.clone();
                        self.load_version_history(src);
                    }
                }
                self.invalidate_main();
                self.sync_state();
                match result {
                    Ok(()) => {
                        self.state.status_text =
                            mochi_i18n::text("app.file.recycle_bin_operation_complete").into();
                    }
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.file.move_to_recycle_bin_failed",
                            &[("error", error.to_string())],
                        ),
                    ),
                }
            }
            DialogAction::DeletePermanently(path) => {
                if self.unmap_mapped_folder_if_root(&path) {
                    return;
                }
                if !self.prepare_file_deletion(&path) {
                    return;
                }
                self.close_dialog();
                let result = self.shell.delete(&path);
                self.invalidate_main();
                self.sync_state();
                match result {
                    Ok(()) => {
                        self.state.status_text =
                            mochi_i18n::text("app.file.deleted_permanently").into();
                    }
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.file.delete_failed",
                            &[("error", error.to_string())],
                        ),
                    ),
                }
            }
            DialogAction::RestoreVersion { path, oid } => {
                if !self.commit_table_cell() {
                    return;
                }
                self.close_dialog();
                let result = self.shell.restore_git_version(&path, &oid);
                self.load_version_history(Some(path));
                self.panels.version.error = result
                    .as_ref()
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_default();
                self.doc.invalidate();
                self.source.invalidate();
                self.invalidate_workspace_panes();
                self.invalidate_main();
                self.sync_state();
                match result {
                    Ok(()) => self.set_local_status(self.shell.status().to_owned()),
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.file.restore_failed",
                            &[("error", format!("{error:#}"))],
                        ),
                    ),
                }
            }
            DialogAction::RestoreRecoverySnapshot { path, id } => {
                if !self.commit_table_cell() {
                    return;
                }
                self.close_dialog();
                let result = self.shell.restore_recovery_snapshot(&path, id);
                self.load_version_history(Some(path));
                self.panels.version.error = result
                    .as_ref()
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_default();
                self.doc.invalidate();
                self.source.invalidate();
                self.invalidate_workspace_panes();
                self.invalidate_main();
                self.sync_state();
                match result {
                    Ok(()) => self.set_local_status(self.shell.status().to_owned()),
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.file.restore_failed",
                            &[("error", format!("{error:#}"))],
                        ),
                    ),
                }
            }
            DialogAction::RestoreTimeMachineEntry { path, locator } => {
                if !self.commit_table_cell() {
                    return;
                }
                self.close_dialog();
                self.restore_time_machine_entry(path, locator);
            }
            DialogAction::ReviewScheduleDiff { raw, approve } => {
                self.apply_schedule_review(raw, approve);
            }
            DialogAction::ReviewConsoleAction { raw, approve } => {
                self.apply_console_review(raw, approve)
            }
        }
    }
}
