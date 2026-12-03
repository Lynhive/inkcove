//! 管理数据表视图、详情弹窗及其交互。
use super::*;

impl App {
    pub(super) fn base_detail_open(&self) -> bool {
        self.active_base_state()
            .is_some_and(|state| state.detail.is_some())
    }
    pub(super) fn base_menu_scope_key(&mut self, key: u16, ctrl: bool, alt: bool) -> bool {
        let area = self.base_interaction_area();
        let key = if alt && key == 0x73 { 0x1b } else { key };
        if (ctrl || alt) && key != 0x1b {
            return false;
        }
        let hit = match self.active_base_state_mut() {
            Some(state) if state.menu_input_active() => state.menu_navigation_key(area, key),
            _ => return false,
        };
        if let Some(hit) = hit {
            self.on_base_click(hit);
        }
        true
    }

    pub(super) fn base_interaction_area(&self) -> Rect {
        self.active_base_target()
            .map(|(_, _, area)| area)
            .unwrap_or(self.editor_area)
    }
    pub(super) fn paint_base_modal(&mut self, palette: &theme::Palette) {
        if !self.base_detail_open() {
            if self.focus == Focus::BaseDetailBody {
                let _ = self.commit_active_base_detail_body();
                self.focus = Focus::Main;
            }
            return;
        }
        self.sync_active_base_detail_body();
        let viewport = self.renderer.viewport();
        if let Some(TabKind::Viewer {
            content: viewer::Content::Base(state),
            ..
        }) = self.shell.active().map(|tab| &tab.kind)
        {
            if state.detail.is_some() {
                base_view::paint_modal(&mut self.list, viewport, state, palette);
                return;
            }
        }
        if let Some(key) = self.active_linked_base_key() {
            if let Some(entry) = self.linked_base.entries.get(key) {
                if entry.state.detail.is_some() {
                    base_view::paint_modal(&mut self.list, viewport, &entry.state, palette);
                }
            }
        }
    }
    pub(super) fn open_base_dialog(&mut self, parent: PathBuf) {
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.base.create_title").into(),
            description: mochi_i18n::text("app.base.create_description").into(),
            field: Some(TextField::localized("app.file.name_placeholder")),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.choose_template").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::CreateBase(parent),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
    pub(super) fn create_base_from_dialog(&mut self, parent: &Path) {
        let value = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.field.as_ref())
            .map(|field| field.text().trim())
            .unwrap_or("");
        if let Err(error) = sidebar::finalize_name(value, true) {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = error.into();
            }
            return;
        }
        let mut field = TextField::localized("app.file.name_placeholder");
        field.set_text(value);
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.base.template_title").into(),
            description: mochi_i18n::text("app.base.template_description").into(),
            field: Some(field),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: Some(mochi_i18n::text("app.base.template_note").into()),
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.template.blank").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::CreateBaseFromTemplate {
                        parent: parent.to_path_buf(),
                        template_id: "blank".into(),
                    },
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.template.development").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::CreateBaseFromTemplate {
                        parent: parent.to_path_buf(),
                        template_id: "product-development".into(),
                    },
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.template.project").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::CreateBaseFromTemplate {
                        parent: parent.to_path_buf(),
                        template_id: "project-management".into(),
                    },
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.template.content").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::CreateBaseFromTemplate {
                        parent: parent.to_path_buf(),
                        template_id: "content-planning".into(),
                    },
                },
                DialogButton {
                    label: mochi_i18n::text("app.base.template.folder_projection").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::CreateBaseFromTemplate {
                        parent: parent.to_path_buf(),
                        template_id: "folder-projection".into(),
                    },
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn create_base_from_template_dialog(&mut self, parent: &Path, template_id: &str) {
        let value = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().trim())
            .unwrap_or("");
        let name = match sidebar::finalize_name(value, true) {
            Ok(name) => {
                if name.to_ascii_lowercase().ends_with(".mcb") {
                    name
                } else {
                    format!("{name}.mcb")
                }
            }
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error.into();
                }
                return;
            }
        };
        if template_id == "folder-projection" {
            self.create_folder_projection_base_from_dialog(parent, &name);
            return;
        }
        let Some(template) = mochi_core::base_templates::BaseTemplateKind::from_id(template_id)
        else {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = mochi_i18n::text("app.base.template_missing").into();
            }
            return;
        };
        match self.shell.create_base_file(parent, &name, template) {
            Ok(path) => {
                self.close_dialog();
                self.open_file_from_ui(&path);
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
                self.sync_state();
            }
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error.to_string();
                }
            }
        }
    }
    pub(super) fn on_base_click(&mut self, hit: base_view::Hit) {
        if hit == base_view::Hit::Automations {
            if !self.has_automations() {
                self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Automations);
                return;
            }
            self.open_automations();
            return;
        }
        if hit == base_view::Hit::Save {
            if self.active_linked_base_key().is_some() {
                if self.commit_active_base_inline_edit() {
                    self.persist_active_linked_base();
                    self.sync_state();
                }
            } else {
                self.save_active();
                self.sync_state();
            }
            return;
        }
        let Some((path, state)) = self.active_base_path_and_state() else {
            return;
        };
        let path = path.to_path_buf();
        let original =
            mochi_core::base::serialize_base_document(&state.document).unwrap_or_default();
        let (prompt, action) = match self.active_base_state_mut() {
            Some(s) => {
                let prompt = s.activate(hit);
                let action = s.action.take();
                (prompt, action)
            }
            None => (None, None),
        };
        if let Some(action) = action {
            match action {
                base_view::Action::ExportXlsx => {
                    self.export_base_xlsx();
                    return;
                }
                base_view::Action::Automations => {
                    self.open_automations();
                    return;
                }
                base_view::Action::Open(url) => {
                    self.open_link(&url);
                    return;
                }
                base_view::Action::CopyRecord(record, field) => {
                    if let Some((path, state)) = self.active_base_path_and_state() {
                        if let Some(record) = state.table().records.get(record) {
                            let root = self
                                .shell
                                .workspace()
                                .map(|workspace| workspace.root.as_path());
                            let field = field
                                .and_then(|field| state.table().fields.get(field))
                                .map(|field| field.id.as_str());
                            let url = mochi_url::build_mochi_record_url(
                                path,
                                &state.table().id,
                                &record.id,
                                field,
                                root,
                            );
                            let copied = platform::copy_to_clipboard(&url);
                            if !copied {
                                self.show_global_error_in(
                                    crate::ui::notifications::Category::Document,
                                    mochi_i18n::text("app.common.copy_failed"),
                                );
                            }
                        }
                    }
                }
                base_view::Action::CreateTemporaryDocument => {
                    match mochi_core::object_reference::temporary_documents_dir(&path).and_then(
                        |folder| {
                            std::fs::create_dir_all(&folder)?;
                            Ok(folder)
                        },
                    ) {
                        Ok(folder) => self.open_create_dialog(folder, false),
                        Err(error) => self.show_global_error_in(
                            crate::ui::notifications::Category::Document,
                            mochi_i18n::message(
                                "app.base.temporary_directory_failed",
                                &[("error", error.to_string())],
                            ),
                        ),
                    }
                    return;
                }
                base_view::Action::LoadReferences(record, field) => {
                    self.pick_base_references(record, field);
                    // 引用选择由共享对象选择器处理。
                    return;
                }
                base_view::Action::OpenRecordSubDoc(record_index) => {
                    self.open_record_sub_document(record_index);
                    return;
                }
                base_view::Action::FocusInlineEdit => {
                    self.focus = Focus::BaseCell;
                }
                base_view::Action::OpenRightPanelEdit => {
                    self.state.ai_panel_open = true;
                    self.set_right_panel(RightPanel::BaseCellEditor);
                    if self.active_base_inline_field_mut().is_some() {
                        self.focus = Focus::BaseCell;
                    }
                }
                base_view::Action::FocusDetailBody => {
                    self.sync_active_base_detail_body();
                    self.focus = Focus::BaseDetailBody;
                }
            }
        }
        if matches!(
            hit,
            base_view::Hit::Body | base_view::Hit::DetailBackdrop | base_view::Hit::CloseDetail
        ) && matches!(self.focus, Focus::BaseCell | Focus::BaseDetailBody)
        {
            let _ = self.commit_active_base_detail_body();
            self.focus = Focus::Main;
        }
        if let Some(prompt) = prompt {
            let destructive_conversion = matches!(prompt.edit, base_view::Edit::FieldType(..));
            let is_cell_edit = matches!(prompt.edit, base_view::Edit::Cell(..));
            let field = prompt.value.map(|text| {
                let mut field = if is_cell_edit {
                    TextField::new("").multiline()
                } else {
                    TextField::new("")
                };
                field.set_text(&text);
                field.style = TextStyle::Table;
                field
            });
            self.overlays.dialog = Some(Dialog {
                title: prompt.title,
                description: prompt.description,
                field,
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: None,
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: if destructive_conversion {
                            mochi_i18n::text("app.base.change_and_clear")
                        } else {
                            mochi_i18n::text("app.common.ok")
                        }
                        .into(),
                        kind: if destructive_conversion {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        },
                        action: DialogAction::BaseEdit {
                            path,
                            edit: prompt.edit,
                            original,
                        },
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            self.focus = Focus::Dialog;
        }
        self.after_active_base_mutation();
        self.sync_state();
    }
    pub(super) fn active_base_inline_field_mut(&mut self) -> Option<&mut TextField> {
        self.active_base_state_mut()?
            .inline_edit
            .as_mut()
            .map(|e| &mut e.field_input)
    }

    pub(super) fn submit_base_dialog(
        &mut self,
        path: &Path,
        edit: base_view::Edit,
        original: &str,
    ) {
        let value = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().to_owned())
            .unwrap_or_default();
        let target_canon = linked_base::canonical_base_path_key(path);
        let active_linked_matches = self
            .linked_base
            .active_key()
            .and_then(|k| self.linked_base.entries.get(k))
            .is_some_and(|e| linked_base::canonical_base_path_key(&e.path) == target_canon);
        let mut submitted_via_linked = false;
        let result = if active_linked_matches {
            submitted_via_linked = true;
            let key = self
                .linked_base
                .active_key()
                .map(str::to_owned)
                .unwrap_or_default();
            match self.linked_base.entries.get_mut(&key) {
                Some(entry) => {
                    if mochi_core::base::serialize_base_document(&entry.state.document)
                        .is_ok_and(|raw| raw == original)
                    {
                        entry.state.submit(edit, &value)
                    } else {
                        Err(mochi_i18n::text("app.base.changed_reopen_dialog").into())
                    }
                }
                None => Err(mochi_i18n::text("app.base.file_closed").into()),
            }
        } else if let Some(viewer::Content::Base(s)) = self.viewer_content_for(path) {
            if mochi_core::base::serialize_base_document(&s.document)
                .is_ok_and(|raw| raw == original)
            {
                s.submit(edit, &value)
            } else {
                Err(mochi_i18n::text("app.base.changed_reopen_dialog").into())
            }
        } else if let Some(entry) = self
            .linked_base
            .entries
            .values_mut()
            .find(|e| linked_base::canonical_base_path_key(&e.path) == target_canon)
        {
            submitted_via_linked = true;
            if mochi_core::base::serialize_base_document(&entry.state.document)
                .is_ok_and(|raw| raw == original)
            {
                entry.state.submit(edit, &value)
            } else {
                Err(mochi_i18n::text("app.base.changed_reopen_dialog").into())
            }
        } else {
            Err(mochi_i18n::text("app.base.file_closed").into())
        };
        match result {
            Ok(()) => {
                self.close_dialog();
                if submitted_via_linked {
                    let _ = self.sync_folder_base_mutations(path);
                    let _ = self.persist_linked_base_by_path(path);
                } else if !self.sync_folder_base_mutations(path) {
                    self.sync_linked_bases_from_open_tab(path);
                    self.schedule_autosave();
                } else {
                    self.sync_linked_bases_from_open_tab(path);
                }
                self.sync_state();
                self.set_local_status(mochi_i18n::text("app.base.form_submitted_saving"));
            }
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error;
                }
            }
        }
    }

    pub(super) fn open_record_sub_document(&mut self, record_index: usize) {
        let _ = self.commit_active_base_detail_body();
        let folder_note = self
            .active_base_path_and_state()
            .and_then(|(base_path, state)| {
                mochi_core::folder_base::record_note_path(base_path, &state.document, record_index)
            });
        if let Some(note_path) = folder_note {
            if let Some(s) = self.active_base_state_mut() {
                s.close_popup();
                s.detail = None;
            }
            self.deactivate_active_linked_base();
            if note_path.exists() && self.open_file_from_ui(&note_path) {
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
                self.sync_state();
            }
            return;
        }
        let Some((base_path, state)) = self.active_base_path_and_state() else {
            return;
        };
        let Some(workspace_root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return;
        };
        let table = state.table();
        let Some(record) = table.records.get(record_index) else {
            return;
        };
        let title = table
            .fields
            .first()
            .map(|f| {
                mochi_core::base::format_cell_value(
                    f,
                    &mochi_core::base::resolved_cell_value(table, record, f),
                )
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "记录笔记".to_string());
        let sub_name = mochi_core::base::record_sub_document_name(&table.id, &record.id);
        let base_path_str = base_path.to_string_lossy().into_owned();
        let sidecar_dir = PathBuf::from(mochi_core::sub_documents::sidecar_path(&base_path_str));
        let sub_path = sidecar_dir.join(&sub_name);
        let mut created_new = false;
        let target_path = if sub_path.exists() {
            sub_path
        } else {
            let initial = format!("# {title}\n\n");
            match mochi_core::sub_documents::create(
                &workspace_root,
                &base_path_str,
                &sub_name,
                &initial,
            ) {
                Ok(created) => {
                    created_new = true;
                    PathBuf::from(created)
                }
                Err(error) => {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        error.to_string(),
                    );
                    return;
                }
            }
        };
        if let Some(s) = self.active_base_state_mut() {
            s.close_popup();
            s.detail = None;
        }
        self.deactivate_active_linked_base();
        if created_new {
            self.shell.refresh_tree();
        }
        if self.open_file_from_ui(&target_path) {
            self.state.view = WorkspaceView::Editor;
            self.invalidate_main();
            self.sync_state();
        }
    }

    pub(super) fn on_base_pointer_down(&mut self, x: f32, y: f32) -> bool {
        let area = self.base_interaction_area();
        match self.viewer_content_mut() {
            Some(viewer::Content::Base(state)) => state.pointer_down(area, x, y),
            _ => false,
        }
    }
    pub(crate) fn on_base_pointer_up(&mut self) -> bool {
        match self.viewer_content_mut() {
            Some(viewer::Content::Base(state)) => state.pointer_up(),
            _ => false,
        }
    }
    pub(super) fn on_base_pointer(&mut self, x: f32, y: f32) -> bool {
        if self.state.view != WorkspaceView::Editor
            || self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
        {
            return false;
        }
        let area = self.base_interaction_area();
        match self.viewer_content_mut() {
            Some(viewer::Content::Base(state)) => state.pointer(area, x, y),
            _ => false,
        }
    }
    pub(super) fn reveal_base(&mut self, location: mochi_core::base::BaseLocation) {
        if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
            if let Err(error) = state.reveal(location) {
                state.error = error;
            }
        }
    }
    pub(super) fn open_base_schedule_reference(
        &mut self,
        _kind: ResourceKind,
        id: &str,
        path: &Path,
    ) {
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let norm = |p: &Path| {
            mochi_core::paths::forward_slash_path(p)
                .trim_end_matches('/')
                .to_lowercase()
        };
        let target = norm(path);
        let owned = [
            mochi_core::paths::SCHEDULE_DIR_NAME,
            mochi_core::agenda::store::DIR_NAME,
        ]
        .iter()
        .any(|dir| norm(&root.join(dir)) == target);
        if !owned {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.base.schedule_link_outside_workspace"),
            );
            return;
        }
        self.agenda_open(id);
    }

    pub(super) fn base_right_editor_rects(body: Rect) -> (Rect, Rect, Rect) {
        let header = Rect::new(
            body.left,
            body.top,
            body.right,
            (body.top + 42.0).min(body.bottom),
        );
        let editor = Rect::new(
            body.left + 12.0,
            (body.top + 50.0).min(body.bottom),
            (body.right - 12.0).max(body.left + 24.0),
            (body.bottom - 50.0).max((body.top + 82.0).min(body.bottom)),
        );
        let save_btn = Rect::new(
            (body.right - 88.0).max(body.left + 12.0),
            (body.bottom - 38.0).max(body.top + 8.0),
            (body.right - 12.0).max(body.left + 24.0),
            (body.bottom - 8.0).max(body.top + 16.0),
        );
        (header, editor, save_btn)
    }

    pub(super) fn base_inline_input_rect(&mut self) -> Option<Rect> {
        let (mode, area) = {
            let (_, s, area) = self.active_base_target()?;
            let mode = s
                .inline_edit
                .as_ref()
                .map(|e| e.mode)
                .unwrap_or(s.cell_edit_mode);
            (mode, area)
        };
        match mode {
            base_view::CellEditMode::Anchored => {
                let s = self.active_base_state()?;
                base_view::layout(s, area).anchored_edit
            }
            base_view::CellEditMode::TopBar => {
                let s = self.active_base_state()?;
                base_view::layout(s, area).top_bar_input
            }
            base_view::CellEditMode::RightPanel => {
                let chrome = self.build_chrome();
                let body = chrome.tree.rect(chrome.right_sidebar_body);
                let (_, editor, _) = Self::base_right_editor_rects(body);
                Some(editor)
            }
            base_view::CellEditMode::Modal => None,
        }
    }

    pub(super) fn on_base_click_at(&mut self, hit: base_view::Hit, x: f32, y: f32) {
        if let base_view::Hit::Cell(r, f) = hit {
            if shift_down() {
                let handled_range = match self.active_base_state_mut() {
                    Some(s) if !s.has_popup() && s.detail.is_none() && s.selected.is_some() => {
                        let _ = s.commit_inline_edit();
                        s.selection_end = Some((r, f));
                        true
                    }
                    _ => false,
                };
                if handled_range {
                    if self.focus == Focus::BaseCell {
                        self.focus = Focus::Main;
                    }
                    self.after_active_base_mutation();
                    self.sync_state();
                    return;
                }
            }
        }
        self.on_base_click(hit);
        match hit {
            base_view::Hit::DetailBodyInput => {
                if let Some(rect) = self.base_detail_body_rect() {
                    let ext = shift_down();
                    if let Some(field) = self.active_base_detail_body_field_mut() {
                        field.multiline_select(rect, x, y, ext);
                        field.sync_multiline_scroll(rect);
                    }
                    self.drag = Some(Drag {
                        target: DragTarget::BaseDetailBodySelect,
                        grab_offset: 0.0,
                    });
                }
            }
            base_view::Hit::AnchoredInput | base_view::Hit::TopBarInput => {
                if let Some(rect) = self.base_inline_input_rect() {
                    let ext = shift_down();
                    if let Some(field) = self.active_base_inline_field_mut() {
                        field.multiline_select(rect, x, y, ext);
                        field.sync_multiline_scroll(rect);
                    }
                    self.drag = Some(Drag {
                        target: DragTarget::BaseCellSelect,
                        grab_offset: 0.0,
                    });
                }
            }
            base_view::Hit::Cell(r, f) => {
                let is_anchored_editing = self.active_base_state().is_some_and(|s| {
                    !s.has_popup()
                        && s.inline_edit.as_ref().is_some_and(|e| {
                            e.mode == base_view::CellEditMode::Anchored
                                && e.record == r
                                && e.field == f
                        })
                });
                if is_anchored_editing {
                    if let Some(rect) = self.base_inline_input_rect() {
                        if let Some(field) = self.active_base_inline_field_mut() {
                            field.multiline_select(rect, x, y, false);
                            field.sync_multiline_scroll(rect);
                        }
                    }
                }
                let can_drag_grid = self.overlays.dialog.is_none()
                    && self
                        .active_base_state()
                        .is_some_and(|s| !s.has_popup() && s.detail.is_none() && s.is_grid_view());
                if can_drag_grid {
                    self.drag = Some(Drag {
                        target: DragTarget::BaseGridSelect,
                        grab_offset: 0.0,
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn drag_base_cell_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(rect) = self.base_inline_input_rect() else {
            return false;
        };
        let Some(field) = self.active_base_inline_field_mut() else {
            return false;
        };
        field.multiline_select(rect, x, y, true);
        field.sync_multiline_scroll(rect);
        true
    }

    pub(super) fn drag_base_grid_selection(&mut self, x: f32, y: f32) -> bool {
        let area = self.base_interaction_area();
        let hit_cell = match self.active_base_state() {
            Some(s) if !s.has_popup() && s.detail.is_none() => {
                match base_view::layout(s, area).hit(x, y) {
                    Some(base_view::Hit::Cell(r2, f2)) => Some((r2, f2)),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((r2, f2)) = hit_cell {
            let switched_to_range = match self.active_base_state_mut() {
                Some(s) => {
                    if let Some(sel) = s.selected {
                        if sel != (r2, f2) || s.selection_end.is_some() {
                            let _ = s.commit_inline_edit();
                            let next_end = if sel == (r2, f2) {
                                None
                            } else {
                                Some((r2, f2))
                            };
                            let changed = s.selection_end != next_end;
                            s.selection_end = next_end;
                            Some(changed)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
                None => None,
            };
            if let Some(changed) = switched_to_range {
                if self.focus == Focus::BaseCell {
                    self.focus = Focus::Main;
                }
                self.after_active_base_mutation();
                return changed;
            }
        }
        let anchored_active = self.active_base_state().is_some_and(|s| {
            s.selection_end.is_none()
                && s.inline_edit
                    .as_ref()
                    .is_some_and(|e| e.mode == base_view::CellEditMode::Anchored)
        });
        if anchored_active {
            return self.drag_base_cell_selection(x, y);
        }
        false
    }

    pub(super) fn paint_base_right_cell_editor_panel(&mut self, body: Rect, p: &Palette) {
        let focused = self.focus == Focus::BaseCell;
        let (coord, field_name, editable, mut inline_field, preview) = {
            let Some(s) = self.active_base_state() else {
                self.list.text_aligned(
                    body,
                    "当前未打开多维表格",
                    TextStyle::Caption,
                    p.muted,
                    crate::ui::draw::Align::Center,
                );
                return;
            };
            let coord = s
                .selected
                .map(|(r, f)| base_view::cell_coordinate_label(s, r, f))
                .unwrap_or_else(|| "—".to_owned());
            let field_name = s
                .selected
                .and_then(|(_, f)| s.table().fields.get(f))
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "未选中单元格".to_owned());
            let editable = s
                .selected
                .is_some_and(|(r, f)| s.editing && s.is_text_editable_cell(r, f));
            let inline_field = s
                .inline_edit
                .as_ref()
                .filter(|e| e.mode == base_view::CellEditMode::RightPanel)
                .map(|e| e.field_input.clone());
            let preview = if inline_field.is_none() {
                s.selected.and_then(|(r, f)| {
                    let t = s.table();
                    let field = t.fields.get(f)?;
                    let record = t.records.get(r)?;
                    let val = mochi_core::base::resolved_cell_value(t, record, field);
                    Some(mochi_core::base::format_cell_value(field, &val))
                })
            } else {
                None
            };
            (coord, field_name, editable, inline_field, preview)
        };
        let (header, editor_rect, save_btn) = Self::base_right_editor_rects(body);
        self.list.rect(header, p.surface_muted);
        self.list
            .hline(header.left, header.right, header.bottom, p.border);
        let coord_badge = Rect::new(
            header.left + 12.0,
            header.top + 9.0,
            (header.left + 64.0).min(header.right),
            (header.bottom - 9.0).max(header.top + 9.0),
        );
        self.list.rect(coord_badge, p.background);
        self.list.rounded_border(coord_badge, 0.0, p.border);
        self.list.text_aligned(
            coord_badge,
            &coord,
            TextStyle::Caption,
            p.accent_text(),
            crate::ui::draw::Align::Center,
        );
        self.list.text(
            Rect::new(
                coord_badge.right + 8.0,
                header.top,
                (header.right - 96.0).max(coord_badge.right + 8.0),
                header.bottom,
            ),
            crate::ui::text::ellipsize(
                &field_name,
                TextStyle::Caption,
                (header.width() - 176.0).max(32.0),
            ),
            TextStyle::Caption,
            p.foreground,
        );
        self.list.text_aligned(
            Rect::new(
                (header.right - 92.0).max(header.left),
                header.top,
                header.right - 12.0,
                header.bottom,
            ),
            "Ctrl+Enter 保存",
            TextStyle::Tiny,
            p.muted,
            crate::ui::draw::Align::Trailing,
        );
        if let Some(field) = inline_field.as_mut() {
            field.paint_multiline_with_look(
                &mut self.list,
                editor_rect,
                focused,
                p,
                crate::ui::widgets::FieldLook::dialog(p),
            );
        } else {
            self.list.rect(editor_rect, p.background);
            self.list.rounded_border(editor_rect, 0.0, p.border);
            let (text_str, color) = match preview.as_deref() {
                Some(txt) if !txt.is_empty() => (txt, p.foreground),
                _ if editable => ("点击此处直接输入多行内容…", p.muted),
                _ => ("请在表格中选中文本单元格后在此编辑", p.muted),
            };
            self.list.push_clip(editor_rect);
            let avail_w = (editor_rect.width() - 20.0).max(24.0);
            let line_h = TextStyle::Table.line_height();
            let mut y = editor_rect.top + 8.0;
            for hard_line in text_str.split('\n') {
                let hard_line = hard_line.strip_suffix('\r').unwrap_or(hard_line);
                for runs in crate::ui::text::wrap_source(hard_line, TextStyle::Table, avail_w) {
                    if y + line_h > editor_rect.bottom - 6.0 {
                        break;
                    }
                    let line_text = runs.iter().map(|run| run.text.as_str()).collect::<String>();
                    self.list.text(
                        Rect::new(
                            editor_rect.left + 10.0,
                            y,
                            editor_rect.right - 10.0,
                            y + line_h,
                        ),
                        line_text,
                        TextStyle::Table,
                        color,
                    );
                    y += line_h;
                }
            }
            self.list.pop_clip();
        }
        let footer_top = (body.bottom - 44.0).max(editor_rect.bottom);
        self.list.hline(body.left, body.right, footer_top, p.border);
        if editable || inline_field.is_some() {
            self.list.solid_button(save_btn, 0.0, p.accent);
            self.list.text_aligned(
                save_btn,
                "保存",
                TextStyle::Caption,
                p.accent_foreground,
                crate::ui::draw::Align::Center,
            );
        } else {
            self.list.rect(save_btn, p.surface_muted);
            self.list.rounded_border(save_btn, 0.0, p.border);
            self.list.text_aligned(
                save_btn,
                "保存",
                TextStyle::Caption,
                p.muted,
                crate::ui::draw::Align::Center,
            );
        }
    }

    pub(super) fn on_base_right_cell_editor_click(&mut self, x: f32, y: f32) -> bool {
        let chrome = self.build_chrome();
        let body = chrome.tree.rect(chrome.right_sidebar_body);
        if !body.contains(x, y) {
            return false;
        }
        let (_, editor_rect, save_btn) = Self::base_right_editor_rects(body);
        if save_btn.contains(x, y) {
            let committed = match self.active_base_state_mut() {
                Some(s) => s.commit_inline_edit().unwrap_or(false),
                None => false,
            };
            if committed {
                self.focus = Focus::Main;
                self.after_active_base_mutation();
                self.sync_state();
            }
            return true;
        }
        if editor_rect.contains(x, y) {
            let ext = shift_down();
            let started = match self.active_base_state_mut() {
                Some(s) if s.editing => {
                    if s.inline_edit
                        .as_ref()
                        .is_some_and(|e| e.mode != base_view::CellEditMode::RightPanel)
                    {
                        let _ = s.commit_inline_edit();
                    }
                    s.cell_edit_mode = base_view::CellEditMode::RightPanel;
                    if s.inline_edit.is_none() {
                        if let Some((r, f)) = s.selected {
                            if s.is_text_editable_cell(r, f) {
                                s.begin_inline_edit(r, f, base_view::CellEditMode::RightPanel);
                            }
                        }
                    }
                    s.inline_edit.is_some()
                }
                _ => false,
            };
            if started {
                self.focus = Focus::BaseCell;
                if let Some(field) = self.active_base_inline_field_mut() {
                    field.multiline_select(editor_rect, x, y, ext);
                    field.sync_multiline_scroll(editor_rect);
                }
                self.drag = Some(Drag {
                    target: DragTarget::BaseCellSelect,
                    grab_offset: 0.0,
                });
            }
            return true;
        }
        true
    }

    pub(super) fn commit_active_base_inline_edit(&mut self) -> bool {
        let outcome = match self.active_base_state_mut() {
            Some(s) if s.inline_edit.is_some() => s.commit_inline_edit(),
            _ => return true,
        };
        match outcome {
            Ok(changed) => {
                if changed {
                    if let Some((path, _)) = self.active_base_path_and_state() {
                        let path = path.to_path_buf();
                        let _ = self.sync_folder_base_mutations(&path);
                    }
                }
                if changed && self.active_linked_base_key().is_some() {
                    self.persist_active_linked_base();
                }
                if self.focus == Focus::BaseCell {
                    self.focus = Focus::Main;
                }
                true
            }
            Err(_) => {
                self.focus = Focus::BaseCell;
                self.sync_state();
                false
            }
        }
    }

    pub(super) fn base_focused_cell_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if key == 27 {
            if let Some(s) = self.active_base_state_mut() {
                s.cancel_inline_edit();
            }
            self.focus = Focus::Main;
            return true;
        }
        if key == 13 {
            let mode = self
                .active_base_state()
                .and_then(|s| s.inline_edit.as_ref().map(|e| e.mode));
            let insert_newline = match mode {
                Some(base_view::CellEditMode::RightPanel) => !ctrl,
                _ => shift || ctrl,
            };
            if insert_newline {
                let rect = self.base_inline_input_rect().unwrap_or_default();
                if let Some(f) = self.active_base_inline_field_mut() {
                    f.buffer.insert("\n");
                    if !rect.is_empty() {
                        f.sync_multiline_scroll(rect);
                    }
                }
                return true;
            }
            let area = self.base_interaction_area();
            let mut committed_change = false;
            let mut commit_failed = false;
            let mut keep_cell_focus = false;
            if let Some(s) = self.active_base_state_mut() {
                let old = s.selected;
                let edit_mode = mode.unwrap_or(s.cell_edit_mode);
                match s.commit_inline_edit() {
                    Ok(changed) => {
                        committed_change = changed;
                        if s.is_grid_view() && s.detail.is_none() {
                            if let Some((nr, nf)) = s.move_grid_cursor(area, 1, 0, false) {
                                if Some((nr, nf)) != old
                                    && s.editing
                                    && s.is_text_editable_cell(nr, nf)
                                    && edit_mode != base_view::CellEditMode::Modal
                                {
                                    s.begin_inline_edit(nr, nf, edit_mode);
                                    keep_cell_focus = true;
                                }
                            }
                        }
                    }
                    Err(_) => {
                        commit_failed = true;
                    }
                }
            }
            if commit_failed {
                self.focus = Focus::BaseCell;
                self.sync_state();
                return true;
            }
            if committed_change {
                self.after_active_base_mutation();
            }
            self.focus = if keep_cell_focus {
                Focus::BaseCell
            } else {
                Focus::Main
            };
            self.sync_state();
            return true;
        }
        if key == 9 {
            let area = self.base_interaction_area();
            let mut committed_change = false;
            let mut commit_failed = false;
            let mut keep_cell_focus = false;
            if let Some(s) = self.active_base_state_mut() {
                let old = s.selected;
                let edit_mode = s.inline_edit.as_ref().map_or(s.cell_edit_mode, |e| e.mode);
                match s.commit_inline_edit() {
                    Ok(changed) => {
                        committed_change = changed;
                        if s.is_grid_view() && s.detail.is_none() {
                            if let Some((nr, nf)) = s.step_horizontal_cursor(area, shift) {
                                if Some((nr, nf)) != old
                                    && s.editing
                                    && s.is_text_editable_cell(nr, nf)
                                    && edit_mode != base_view::CellEditMode::Modal
                                {
                                    s.begin_inline_edit(nr, nf, edit_mode);
                                    keep_cell_focus = true;
                                }
                            }
                        }
                    }
                    Err(_) => {
                        commit_failed = true;
                    }
                }
            }
            if commit_failed {
                self.focus = Focus::BaseCell;
                self.sync_state();
                return true;
            }
            if committed_change {
                self.after_active_base_mutation();
            }
            self.focus = if keep_cell_focus {
                Focus::BaseCell
            } else {
                Focus::Main
            };
            self.sync_state();
            return true;
        }
        let rect = self.base_inline_input_rect().unwrap_or_default();
        if !shift && !ctrl && matches!(key, 0x25..=0x28) {
            let roam = self.active_base_state().is_some_and(|s| {
                s.is_grid_view()
                    && s.detail.is_none()
                    && s.inline_edit.as_ref().is_some_and(|e| {
                        e.mode == base_view::CellEditMode::Anchored
                            && e.field_input.at_arrow_boundary(rect, key)
                    })
            });
            if roam {
                let (dr, dc) = match key {
                    0x25 => (0, -1),
                    0x26 => (-1, 0),
                    0x27 => (0, 1),
                    0x28 => (1, 0),
                    _ => (0, 0),
                };
                let area = self.base_interaction_area();
                let mut committed_change = false;
                let mut commit_failed = false;
                if let Some(s) = self.active_base_state_mut() {
                    match s.commit_inline_edit() {
                        Ok(changed) => {
                            committed_change = changed;
                            s.move_grid_cursor(area, dr, dc, false);
                        }
                        Err(_) => {
                            commit_failed = true;
                        }
                    }
                }
                if commit_failed {
                    self.focus = Focus::BaseCell;
                    self.sync_state();
                    return true;
                }
                if committed_change {
                    self.after_active_base_mutation();
                }
                self.focus = Focus::Main;
                self.sync_state();
                return true;
            }
        }
        self.active_base_inline_field_mut().is_some_and(|f| {
            let handled = !matches!(
                f.multiline_key(rect, key, shift, ctrl),
                crate::ui::widgets::FieldKey::Ignored
            );
            if handled && !rect.is_empty() {
                f.sync_multiline_scroll(rect);
            }
            handled
        })
    }

    pub(super) fn base_main_cursor_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if ctrl
            || self.state.view != WorkspaceView::Editor
            || self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.search.is_some()
        {
            return false;
        }
        if key == 0x1b && self.active_linked_base_key().is_some() {
            if let Some(s) = self.active_base_state_mut() {
                s.close_popup();
                s.selection_end = None;
            }
            self.linked_base.set_active(None);
            self.invalidate_main();
            return true;
        }
        let area = self.base_interaction_area();
        let (is_grid, selected, checkbox_selected) = match self.active_base_state() {
            Some(s) if !s.has_popup() && s.detail.is_none() && s.is_grid_view() => {
                let sel = s.selected;
                let is_cb = sel.is_some_and(|(_, f)| {
                    s.editing
                        && s.table().fields.get(f).is_some_and(|fld| {
                            fld.field_type == mochi_core::base::FieldType::Checkbox
                        })
                });
                (true, sel, is_cb)
            }
            _ => (false, None, false),
        };
        if !is_grid {
            return false;
        }
        match key {
            0x25..=0x28 => {
                let (dr, dc) = match key {
                    0x25 => (0, -1),
                    0x26 => (-1, 0),
                    0x27 => (0, 1),
                    0x28 => (1, 0),
                    _ => return false,
                };
                if let Some(s) = self.active_base_state_mut() {
                    if s.move_grid_cursor(area, dr, dc, shift).is_some() {
                        self.sync_state();
                        return true;
                    }
                }
                false
            }
            0x09 => {
                if let Some(s) = self.active_base_state_mut() {
                    if s.step_horizontal_cursor(area, shift).is_some() {
                        self.sync_state();
                        return true;
                    }
                }
                false
            }
            0x0D | 0x71 if !shift => {
                let target = selected.or_else(|| {
                    self.active_base_state_mut()
                        .and_then(|s| s.move_grid_cursor(area, 0, 0, false))
                });
                if let Some((r, f)) = target {
                    self.on_base_click(base_view::Hit::Cell(r, f));
                    return true;
                }
                false
            }
            0x20 if !shift && checkbox_selected => {
                if let Some((r, f)) = selected {
                    self.on_base_click(base_view::Hit::Cell(r, f));
                    return true;
                }
                false
            }
            0x08 | 0x2E if !shift => {
                let cleared = self
                    .active_base_state_mut()
                    .is_some_and(|s| s.clear_selected_cells());
                if cleared {
                    self.after_active_base_mutation();
                    self.sync_state();
                    return true;
                }
                false
            }
            _ => false,
        }
    }
}
