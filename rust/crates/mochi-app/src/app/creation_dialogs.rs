//! 处理重命名、删除、创建文档和选择模板等对话框。
use super::*;

impl App {
    pub(super) fn open_rename_dialog(&mut self, path: PathBuf) {
        self.sync_input_scopes();
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut field = TextField::localized("app.dialog.document_name");
        field.set_text(&name);
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.dialog.rename_document_title").into(),
            description: mochi_i18n::text("app.dialog.extension_will_be_preserved").into(),
            field: Some(field),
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
                    label: mochi_i18n::text("app.common.rename").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::RenameFile(path),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn open_delete_dialog(&mut self, path: PathBuf) {
        self.sync_input_scopes();
        let is_dir = path.is_dir();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::message(
                "app.dialog.delete_item_title",
                &[(
                    "item_type",
                    mochi_i18n::text(if is_dir {
                        "app.file.kind.folder"
                    } else {
                        "app.file.kind.file"
                    })
                    .to_owned(),
                )],
            ),
            description: mochi_i18n::message(
                "app.dialog.move_item_to_recycle_bin",
                &[("name", name.to_string())],
            ),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: Some(
                mochi_i18n::text(if is_dir {
                    "app.dialog.recycle_folder_note"
                } else {
                    "app.dialog.recycle_file_note"
                })
                .into(),
            ),
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.dialog.delete_permanently").into(),
                    kind: ButtonKind::Danger,
                    action: DialogAction::DeletePermanently(path.clone()),
                },
                DialogButton {
                    label: mochi_i18n::text("app.dialog.move_to_recycle_bin").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::DeleteToTrash(path),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn save_file_icon(&mut self, path: PathBuf, value: Option<String>) {
        let key = format!("file.icon:{}", path.to_string_lossy());
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            self.file_icons.insert(path, value.clone());
            self.settings.set(&key, &value);
        } else {
            self.file_icons.remove(&path);
            self.settings.remove(&key);
        }
        let _ = self.settings.flush();
    }

    /// 立即创建默认名称的文档；同名时使用文件服务的编号规则让路。
    pub(super) fn create_default_document(&mut self, parent: PathBuf) {
        let desired = format!(
            "{}{}",
            mochi_i18n::text("app.file.untitled_document"),
            sidebar::default_document_extension()
        );
        let result = mochi_core::files::get_unique_file_path(&parent, &desired).and_then(|path| {
            let name = path
                .file_name()
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text(
                        "app.file.cannot_make_default_document_name"
                    ))
                })?
                .to_string_lossy()
                .into_owned();
            self.shell.create_file(&parent, &name)
        });
        match result {
            Ok(path) => {
                if self.open_file_from_ui(&path) {
                    self.invalidate_main();
                }
                self.sync_state();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.file.create_document_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    pub(super) fn open_template_picker(&mut self, parent: PathBuf) {
        let templates = self
            .shell
            .workspace()
            .and_then(|ws| {
                let service = mochi_core::templates::TemplateService::new(&ws.root);
                service.ensure_builtins().and_then(|_| service.list()).ok()
            })
            .unwrap_or_default();
        self.overlays.template_picker =
            Some(crate::ui::template_picker::Picker::new(parent, templates));
        self.focus = Focus::Dialog;
    }

    pub(super) fn on_template_picker_click(&mut self, x: f32, y: f32) {
        let Some(picker) = self.overlays.template_picker.as_ref() else {
            return;
        };
        let hit = picker.hit(self.renderer.viewport(), x, y);
        self.activate_template_picker(hit);
    }

    pub(super) fn activate_template_picker(&mut self, hit: crate::ui::template_picker::Hit) {
        self.sync_input_scopes();
        let Some(picker) = self.overlays.template_picker.as_ref() else {
            return;
        };
        match hit {
            crate::ui::template_picker::Hit::Blank => {
                let parent = picker.parent.clone();
                self.overlays.template_picker = None;
                self.focus = Focus::Main;
                self.sync_input_scopes();
                self.create_default_document(parent);
            }
            crate::ui::template_picker::Hit::Template(index) => {
                let parent = picker.parent.clone();
                let template = picker.templates.get(index).cloned();
                self.overlays.template_picker = None;
                self.focus = Focus::Main;
                self.sync_input_scopes();
                if let Some(template) = template {
                    self.create_document_from_template(parent, template);
                }
            }
            crate::ui::template_picker::Hit::Cancel | crate::ui::template_picker::Hit::Outside => {
                self.overlays.template_picker = None;
                self.focus = Focus::Main;
            }
            crate::ui::template_picker::Hit::Inside => {}
        }
    }

    pub(super) fn create_document_from_template(
        &mut self,
        parent: PathBuf,
        template: mochi_core::templates::Template,
    ) {
        let result = self
            .shell
            .workspace()
            .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.workspace.open_first")))
            .and_then(|ws| {
                mochi_core::templates::TemplateService::new(&ws.root)
                    .instantiate(&template, &parent)
            });
        match result {
            Ok(path) => {
                self.shell.place_new_document(&path);
                self.shell.refresh_tree();
                if self.open_file_from_ui(&path) {
                    self.state.view = WorkspaceView::Editor;
                    self.invalidate_main();
                }
                self.sync_state();
                self.set_local_status(mochi_i18n::message(
                    "app.file.created_from_template",
                    &[(
                        "name",
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )],
                ));
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.file.create_document_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    /// 创建一个空的空间容器，后续添加的成员以对象引用形式关联。
    pub(super) fn create_default_canvas(&mut self, parent: PathBuf) {
        let desired = format!(
            "{}.{}",
            mochi_i18n::text("app.file.untitled_canvas"),
            mochi_core::canvas::EXTENSION
        );
        let result = mochi_core::files::get_unique_file_path(&parent, &desired).and_then(|path| {
            let name = path
                .file_name()
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.file.cannot_make_default_canvas_name"))
                })?
                .to_string_lossy()
                .into_owned();
            self.shell.create_canvas(&parent, &name)
        });
        match result {
            Ok(path) => {
                if self.open_file_from_ui(&path) {
                    self.invalidate_main();
                }
                self.sync_state();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.file.create_canvas_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    pub(super) fn create_default_mindmap(&mut self, parent: PathBuf) {
        let desired = format!("{}.mm", mochi_i18n::text("app.file.untitled_mind_map"));
        let result = mochi_core::files::get_unique_file_path(&parent, &desired).and_then(|path| {
            let name = path
                .file_name()
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text(
                        "app.file.cannot_make_default_mind_map_name"
                    ))
                })?
                .to_string_lossy()
                .into_owned();
            self.shell.create_mindmap(&parent, &name)
        });
        match result {
            Ok(path) => {
                if self.open_file_from_ui(&path) {
                    self.invalidate_main();
                }
                self.sync_state();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.file.create_mind_map_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    pub(super) fn open_create_dialog(&mut self, parent: PathBuf, folder: bool) {
        let dir_name = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut field = TextField::localized(if folder {
            "app.dialog.folder_name"
        } else {
            "app.dialog.file_name_extension_hint"
        });
        if !folder {
            field.set_localized_placeholder_message(
                "app.dialog.file_name_extension_hint",
                &[(
                    "extension",
                    sidebar::default_document_extension().to_owned(),
                )],
            );
        }
        if folder {
            field.set_text(sidebar::default_new_folder_name());
            field.select_all();
        }
        field.style = TextStyle::Label;
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text(if folder {
                "app.dialog.new_folder_title"
            } else {
                "app.dialog.new_file_title"
            })
            .into(),
            description: mochi_i18n::message(
                "app.dialog.create_item_in_folder",
                &[
                    ("folder", dir_name),
                    (
                        "item_type",
                        mochi_i18n::text(if folder {
                            "app.file.kind.folder"
                        } else {
                            "app.file.kind.file"
                        })
                        .to_owned(),
                    ),
                ],
            ),
            field: Some(field),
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
                    label: mochi_i18n::text("app.common.create").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::CreateInDialog { parent, folder },
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn on_dialog_click(&mut self, x: f32, y: f32) {
        let viewport = self.renderer.viewport();
        let Some(dialog) = self.overlays.dialog.as_mut() else {
            return;
        };
        if let Some(grab_offset) = dialog.begin_note_scrollbar_drag(viewport, x, y) {
            self.drag = Some(Drag {
                target: DragTarget::DialogNoteScrollbar,
                grab_offset,
            });
            return;
        }
        if let Some(url) = dialog.note_link_at(viewport, x, y) {
            platform::open_external(&url);
            return;
        }
        match dialog.hit(viewport, x, y) {
            DialogHit::Close | DialogHit::Outside => {
                let action = dialog.dismiss.clone();
                self.run_dialog_action(action);
            }
            DialogHit::Button(i) => {
                let action = dialog.buttons[i].action.clone();
                self.run_dialog_action(action);
            }
            DialogHit::Field(idx) => {
                if dialog.is_multiline_editor() {
                    let rect = dialog.field_rect(viewport).unwrap();
                    let field = dialog.field.as_mut().unwrap();
                    if field.multiline_scrollbar_begin(rect, x, y) {
                        self.drag = Some(Drag {
                            target: DragTarget::DialogFieldScrollbar,
                            grab_offset: 0.0,
                        });
                        return;
                    }
                    field.multiline_select(rect, x, y, shift_down());
                    self.drag = Some(Drag {
                        target: DragTarget::DialogFieldSelect,
                        grab_offset: 0.0,
                    });
                    return;
                }
                let extend = dialog.active_field_index() == idx && shift_down();
                dialog.focus_field(idx);
                let left = dialog.field_text_left_at(viewport, idx);
                if let (Some(f), Some(left)) = (dialog.field_at_mut(idx), left) {
                    f.click(x - left, extend);
                }
            }
            DialogHit::Inside => {}
        }
    }

    pub(super) fn create_link_from_dialog(&mut self, parent: PathBuf) {
        let Some(dialog) = self.overlays.dialog.as_mut() else {
            return;
        };
        let name = dialog.field_text(0).trim().to_owned();
        let url = dialog.field_text(1).trim().to_owned();
        if name.is_empty() {
            dialog.error = mochi_i18n::text("app.dialog.enter_display_name").into();
            dialog.focus_field(0);
            return;
        }
        if !url.starts_with("https://") && !url.starts_with("http://") {
            dialog.error = mochi_i18n::text("app.dialog.enter_http_url").into();
            dialog.focus_field(1);
            return;
        }
        self.file_jobs
            .submit(parent.clone(), self.hwnd_raw, move || {
                mochi_core::link_files::create(&parent, &url, Some(&name))
                    .map(crate::file_runtime::Payload::Created)
            });
        self.close_dialog();
    }

    pub(super) fn close_dialog(&mut self) {
        self.sync_input_scopes();
        if self.drag.is_some_and(|drag| {
            matches!(
                drag.target,
                DragTarget::DialogFieldSelect
                    | DragTarget::DialogFieldScrollbar
                    | DragTarget::DialogNoteScrollbar
            )
        }) {
            self.drag = None;
        }
        self.pending_ai_delete = None;
        self.tabs.close_after_conflict = None;
        self.overlays.dialog = None;
        self.pdf_text_pending = None;
        self.focus = Focus::Main;
        self.sync_input_scopes();
    }
}
