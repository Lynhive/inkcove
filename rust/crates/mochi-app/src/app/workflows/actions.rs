//! 处理工作流保存和编辑器操作。
use super::*;
use serde_json::{json, Value};
use std::result::Result;

impl App {
    fn workflows_save(&mut self) -> Result<(), String> {
        if matches!(
            self.workflows.view.editor,
            Some(
                ui::Editor::Definition
                    | ui::Editor::Trigger
                    | ui::Editor::Rename
                    | ui::Editor::Import
            )
        ) && self.workflows.view.field.text() != self.workflows.view.field_before
        {
            self.workflow_apply()?;
        }
        self.workflows.view.apply_node()?;
        let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
            "app.workflows.action.open_workspace_first",
        ))?;
        let draft = self
            .workflows
            .view
            .draft
            .as_ref()
            .ok_or(mochi_i18n::text("app.workflows.action.open_workflow_first"))?;
        let saved = store.save(
            draft,
            self.workflows.view.selected.as_ref().map(|s| s.revision),
        )?;
        self.workflows.view.selected = Some(saved);
        self.workflows.view.dirty = false;
        self.workflows.view.status = mochi_i18n::text("app.workflows.action.saved").into();
        self.workflows.view.error.clear();
        Ok(())
    }
    pub(in crate::app) fn workflows_action(&mut self, hit: ui::Hit) -> Result<(), String> {
        use ui::{Editor, Hit};
        if self.workflows.view.run.is_some()
            && !matches!(
                hit,
                Hit::Node(_)
                    | Hit::Edge(_)
                    | Hit::Port(..)
                    | Hit::Input(_)
                    | Hit::CloseRun
                    | Hit::CancelRun
                    | Hit::CloseEditor
                    | Hit::CopyResult
                    | Hit::ResultPage(_)
                    | Hit::Fit
                    | Hit::ZoomIn
                    | Hit::ZoomOut
                    | Hit::ResetZoom
                    | Hit::Minimap
                    | Hit::Map
                    | Hit::Resize
                    | Hit::History
                    | Hit::RunHistory(_)
                    | Hit::ResultOverview
                    | Hit::ResultTab(_)
                    | Hit::OpenArtifact(_)
                    | Hit::ClosePanel
                    | Hit::Add
            )
        {
            return Err(mochi_i18n::text("app.workflows.action.run_snapshot_read_only").into());
        }
        if self.workflows_library_action(&hit)? {
            return Ok(());
        }
        if !matches!(hit, Hit::Back | Hit::CloseEditor | Hit::BackToForm) {
            self.workflows.view.apply_node()?;
        }
        if !matches!(
            hit,
            Hit::Node(_)
                | Hit::Port(..)
                | Hit::Input(_)
                | Hit::Edge(_)
                | Hit::OutputVariable(..)
                | Hit::InputVariable(..)
                | Hit::Binding(..)
                | Hit::Kind(_)
                | Hit::Resize
        ) {
            self.workflows.view.drag = None;
        }
        match hit {
            Hit::Validate => {
                core::validate(
                    self.workflows
                        .view
                        .draft
                        .as_ref()
                        .ok_or(mochi_i18n::text("app.workflows.action.open_workflow_first"))?,
                )?;
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Automation,
                    mochi_i18n::text("app.workflows.action.validation_passed"),
                );
            }
            Hit::Section(section) => {
                let v = &mut self.workflows.view;
                if !v.folded.remove(&section) {
                    v.folded.insert(section);
                }
                v.form_scroll = 0.;
            }
            Hit::ConfigTab(history) => {
                self.workflows.view.node_history = history;
                self.workflows.view.form_scroll = 0.;
                if history {
                    let id = self
                        .workflows
                        .view
                        .draft
                        .as_ref()
                        .ok_or(mochi_i18n::text("app.workflows.action.select_workflow"))?
                        .id
                        .clone();
                    self.workflows.view.history = self
                        .workflows
                        .store
                        .as_ref()
                        .ok_or(mochi_i18n::text(
                            "app.workflows.action.workspace_unavailable",
                        ))?
                        .history(&id)?;
                    self.workflows.view.history_open = true;
                    self.workflows.view.panel_scroll = 0.;
                    self.workflows.view.editor = None;
                }
            }
            Hit::More => {
                let items = [
                    ("app.workflows.action.menu.settings", Hit::Settings),
                    ("app.workflows.action.menu.enable_schedule", Hit::Authorize),
                    ("app.workflows.action.menu.run_input", Hit::RunOptions),
                    ("app.workflows.action.menu.trigger", Hit::Trigger),
                    ("app.workflows.action.menu.history", Hit::History),
                    ("app.workflows.action.menu.import_json", Hit::Definition),
                    ("app.workflows.action.menu.export_zip", Hit::Export),
                    ("app.workflows.action.menu.back", Hit::Back),
                ]
                .into_iter()
                .map(|(key, hit)| {
                    MenuItem::new(mochi_i18n::text(key), MenuAction::WorkflowAction(hit))
                })
                .collect();
                let anchor = self
                    .workflows
                    .view
                    .hits
                    .iter()
                    .find(|(_, hit)| *hit == Hit::More)
                    .map(|(r, _)| *r)
                    .unwrap_or(self.workflows.view.area);
                self.overlays.menu =
                    Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
            }
            Hit::NodeMenu(i) => {
                let r = self
                    .workflows
                    .view
                    .hits
                    .iter()
                    .find(|(_, hit)| *hit == Hit::NodeMenu(i))
                    .map(|(rect, _)| *rect)
                    .unwrap_or_else(|| {
                        let (x, y) = self.workflows.view.pointer;
                        Rect::from_size(x, y, 0., 0.)
                    });
                self.workflows.view.select_node(i);
                self.overlays.menu = Some(Menu::open_anchored(
                    vec![
                        MenuItem::new(
                            mochi_i18n::text("app.workflows.action.duplicate_node"),
                            MenuAction::WorkflowAction(Hit::Duplicate),
                        ),
                        MenuItem::new(
                            mochi_i18n::text("app.workflows.action.delete_node"),
                            MenuAction::WorkflowAction(Hit::Delete),
                        ),
                    ],
                    r,
                    self.renderer.viewport(),
                ));
            }
            Hit::Choice(path, value) => {
                self.workflows.view.edit_parameter(&path)?;
                self.workflows.view.field.set_text(&value);
                self.workflows.view.apply_node()?;
                self.focus = Focus::Main;
            }
            Hit::RemoveBinding(target, key) => self.workflows.view.remove_binding(target, &key),
            Hit::SetVariable(node_id, path, reference) => {
                if self
                    .workflows
                    .view
                    .selected_node
                    .and_then(|i| self.workflows.view.draft.as_ref()?.nodes.get(i))
                    .is_none_or(|n| n.id != node_id)
                {
                    return Err(mochi_i18n::text(
                        "app.workflows.action.node_changed_reselect_variable",
                    )
                    .into());
                }
                self.workflows.view.edit_parameter(&path)?;
                self.workflows.view.field.set_text(&reference);
                self.workflows.view.apply_node()?;
                self.focus = Focus::Main;
            }
            Hit::Variables => {
                let path = self.workflows.view.parameter.clone();
                if path.is_empty() {
                    return Err(mochi_i18n::text(
                        "app.workflows.action.select_input_variable_first",
                    )
                    .into());
                }
                return self.workflows_action(Hit::VariablePicker(path));
            }
            Hit::VariablePicker(path) => {
                self.workflows.view.edit_parameter(&path)?;
                self.focus = Focus::Main;
                let v = &self.workflows.view;
                let node_id = v.draft.as_ref().unwrap().nodes[v.selected_node.unwrap()]
                    .id
                    .clone();
                let mut items = vec![MenuItem::new(
                    mochi_i18n::text("app.workflows.action.enter_custom_value"),
                    MenuAction::WorkflowAction(Hit::Parameter(path.clone())),
                )];
                items.extend(v.variable_options().into_iter().map(|(label, value)| {
                    MenuItem::new(
                        label,
                        MenuAction::WorkflowAction(Hit::SetVariable(
                            node_id.clone(),
                            path.clone(),
                            value,
                        )),
                    )
                }));
                let r = v
                    .hits
                    .iter()
                    .find(|(_, h)| *h == Hit::VariablePicker(path.clone()))
                    .map(|(r, _)| *r)
                    .unwrap_or(v.inspector);
                self.overlays.menu = Some(Menu::open_searchable_anchored(
                    items,
                    r,
                    self.renderer.viewport(),
                    mochi_i18n::text("app.workflows.action.search_nodes_variables"),
                ));
            }
            Hit::Parameter(path) => {
                self.workflows.view.edit_parameter(&path)?;
                self.focus = Focus::Workflow;
                let boolean = self
                    .workflows
                    .view
                    .selected_node
                    .and_then(|i| self.workflows.view.draft.as_ref()?.nodes.get(i))
                    .and_then(|n| serde_json::to_value(n).ok())
                    .is_some_and(|n| n.pointer(&path).is_some_and(Value::is_boolean));
                if boolean && !path.starts_with("/inputs/") {
                    let value = if self.workflows.view.field.text() == "true" {
                        "false"
                    } else {
                        "true"
                    };
                    self.workflows.view.field.set_text(value);
                    self.workflows.view.apply_node()?;
                    self.focus = Focus::Main;
                    return Ok(());
                }
                let choices = ui::parameter_choices(&path);
                if !choices.is_empty() {
                    let items = choices
                        .into_iter()
                        .map(|(value, label)| {
                            MenuItem::new(
                                label,
                                MenuAction::WorkflowAction(Hit::Choice(path.clone(), value.into())),
                            )
                        })
                        .collect();
                    let r = self
                        .workflows
                        .view
                        .hits
                        .iter()
                        .find(|(_, h)| *h == Hit::Parameter(path.clone()))
                        .map(|(r, _)| *r)
                        .unwrap_or(self.workflows.view.inspector);
                    self.overlays.menu =
                        Some(Menu::open_anchored(items, r, self.renderer.viewport()));
                    return Ok(());
                }
                if path == "/config/provider_id" {
                    let v = &self.workflows.view;
                    let id = v.draft.as_ref().unwrap().nodes[v.selected_node.unwrap()]
                        .id
                        .clone();
                    let mut items = vec![
                        MenuItem::new(
                            mochi_i18n::text("app.workflows.action.current_default_provider"),
                            MenuAction::WorkflowProvider(id.clone(), Some(String::new())),
                        ),
                        MenuItem::new(
                            mochi_i18n::text("app.workflows.action.enter_provider_id"),
                            MenuAction::WorkflowProvider(id.clone(), None),
                        ),
                    ];
                    for provider in mochi_core::ai::providers::list(&self.settings) {
                        items.push(MenuItem::new(
                            format!("{} · {}", provider.name, provider.model),
                            MenuAction::WorkflowProvider(id.clone(), Some(provider.id)),
                        ));
                    }
                    let r = v
                        .hits
                        .iter()
                        .find(|(_, h)| *h == Hit::Parameter(path.clone()))
                        .map(|(r, _)| *r)
                        .unwrap_or(v.inspector);
                    self.overlays.menu = Some(Menu::open_searchable_anchored(
                        items,
                        r,
                        self.renderer.viewport(),
                        mochi_i18n::text("app.workflows.action.search_configured_models"),
                    ));
                }
            }
            Hit::Advanced => {
                if let Some(i) = self.workflows.view.selected_node {
                    self.workflows.view.select_node(i);
                    self.workflows.view.advanced = true;
                    self.focus = Focus::Workflow;
                }
            }
            Hit::BackToForm => {
                self.workflows.view.back_to_form()?;
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.action.parameter_applied").into();
                self.focus = Focus::Main;
            }
            Hit::NodeActions => {
                use crate::ui::icons::Icon;
                let v = &self.workflows.view;
                let anchor = v
                    .hits
                    .iter()
                    .find(|(_, hit)| *hit == Hit::NodeActions)
                    .map(|(r, _)| *r)
                    .unwrap_or(v.inspector);
                self.overlays.menu = Some(Menu::open_anchored(
                    vec![
                        MenuItem::new(
                            mochi_i18n::text("ui.workflows.form.duplicate_node"),
                            MenuAction::WorkflowAction(Hit::Duplicate),
                        )
                        .icon(Icon::COPY),
                        MenuItem::new(
                            mochi_i18n::text("ui.workflows.common.reference_object"),
                            MenuAction::WorkflowAction(Hit::PickObject),
                        )
                        .icon(Icon::LINK2),
                        MenuItem::new(
                            mochi_i18n::text("ui.workflows.form.insert_variable"),
                            MenuAction::WorkflowAction(Hit::Variables),
                        )
                        .icon(Icon::GIT_BRANCH)
                        .disabled(v.parameter.is_empty()),
                        MenuItem::new(
                            mochi_i18n::text("app.workflows.action.delete_node"),
                            MenuAction::WorkflowAction(Hit::Delete),
                        )
                        .icon(Icon::TRASH2)
                        .danger()
                        .separated(),
                    ],
                    anchor,
                    self.renderer.viewport(),
                ));
            }
            Hit::Duplicate => self.workflows.view.duplicate_node(),
            Hit::AutoLayout => self.workflows.view.auto_layout(),
            Hit::Minimap => self.workflows.view.minimap = !self.workflows.view.minimap,
            Hit::ResetZoom => {
                let v = &mut self.workflows.view;
                let r = v.canvas;
                v.zoom_at(
                    (r.left + r.right) / 2.,
                    (r.top + r.bottom) / 2.,
                    1. / v.zoom,
                );
            }
            Hit::OpenArtifact(ref value) => {
                let root = self.workflows.root.as_ref().ok_or(mochi_i18n::text(
                    "app.workflows.action.workspace_unavailable",
                ))?;
                let path = Path::new(value);
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    root.join(path)
                };
                if !path.is_file() {
                    return Err(mochi_i18n::message(
                        "app.workflows.action.generated_file_missing",
                        &[("path", path.display().to_string())],
                    ));
                }
                self.workflows_persist_draft();
                if self.open_file_from_ui(&path) {
                    self.state.view = WorkspaceView::Editor;
                }
            }
            Hit::ClosePanel => {
                self.workflows.view.history_open = false;
                self.workflows.view.settings_open = false;
                self.workflows.view.editor = None;
                self.workflows.view.selected_node = None;
                self.workflows.view.result_hidden = true;
            }
            Hit::ResultOverview => {
                let v = &mut self.workflows.view;
                v.history_open = false;
                v.selected_node = None;
                v.editor = None;
                v.result_tab = 0;
                v.result_hidden = false;
                v.panel_scroll = 0.;
                v.refresh_result_text();
            }
            Hit::ResultTab(tab) => {
                let v = &mut self.workflows.view;
                v.result_tab = tab;
                v.panel_scroll = 0.;
                v.refresh_result_text();
                if tab == 2 {
                    v.show_result_page();
                } else {
                    v.editor = None;
                }
            }
            Hit::Settings => {
                self.workflows.view.panel_scroll = 0.;
                self.workflows.view.settings_open = !self.workflows.view.settings_open;
                self.workflows.view.editor = None;
                self.workflows.view.history_open = false;
            }
            Hit::PaletteSearch => {
                self.workflows.view.searching = true;
                self.focus = Focus::Workflow;
            }
            Hit::Insert(i) => {
                self.workflows.view.insert_edge = Some(i);
                self.workflows.view.palette = true;
                self.workflows.view.scroll = 0.;
            }
            Hit::ImportFile => {
                if let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) {
                    let text = mochi_core::transfer::read_content(
                        &path,
                        mochi_core::transfer::Kind::Workflow,
                    )
                    .map_err(|e| e.to_string())?;
                    self.workflows.view.set_editor(Editor::Import, text);
                    self.focus = Focus::Workflow;
                }
            }
            Hit::ResultPage(next) => {
                let v = &mut self.workflows.view;
                let pages = v.result_text.chars().count().div_ceil(8000).max(1);
                v.result_page = if next {
                    (v.result_page + 1).min(pages - 1)
                } else {
                    v.result_page.saturating_sub(1)
                };
                v.show_result_page();
            }
            Hit::Sample(weekly) => {
                let flow = if weekly {
                    core::templates::weekly_documents()
                } else {
                    core::templates::daily_web()
                };
                let saved = self
                    .workflows
                    .store
                    .as_ref()
                    .ok_or(mochi_i18n::text(
                        "app.workflows.action.open_workspace_first",
                    ))?
                    .save(&flow, None)?;
                self.workflows.view.open(saved);
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Automation,
                    mochi_i18n::text("app.workflows.action.sample_defaults_notice"),
                );
            }
            Hit::CopyResult if !platform::copy_to_clipboard(&self.workflows.view.result_text) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Automation,
                    mochi_i18n::text("app.common.copy_failed"),
                );
            }
            Hit::CopyResult => {}
            Hit::New => {
                let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
                    "app.workflows.action.open_workspace_first",
                ))?;
                let saved = store.save(&core::Workflow::blank(), None)?;
                store
                    .move_to_folder(&saved.definition.id, self.workflows.view.folder.as_deref())?;
                self.workflows.view.open(saved);
            }
            Hit::Open(i) => {
                if let Some(saved) = self.workflows.view.workflows.get(i).cloned() {
                    self.workflows.view.open(
                        self.workflows
                            .store
                            .as_ref()
                            .ok_or(mochi_i18n::text(
                                "app.workflows.action.workspace_unavailable",
                            ))?
                            .get(&saved.id)?,
                    );
                }
            }
            Hit::Back => {
                if self.workflows.view.dirty
                    || self.workflows.view.field.text() != self.workflows.view.field_before
                {
                    self.workflow_dialog(
                        "app.workflows.action.discard_changes.title",
                        "app.workflows.action.discard_changes.description",
                        DialogAction::WorkflowDiscard,
                    );
                } else {
                    let folder = self.workflows.view.folder.clone();
                    self.workflows.view = ui::State::default();
                    self.workflows.view.folder = folder;
                    self.workflows_refresh();
                }
            }
            Hit::Save => self.workflows_save()?,
            Hit::Import => {
                self.workflows
                    .view
                    .set_editor(Editor::Import, String::new());
                self.focus = Focus::Workflow;
            }
            Hit::Definition => {
                let draft = self
                    .workflows
                    .view
                    .draft
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.select_workflow"))?;
                self.workflows.view.set_editor(
                    Editor::Definition,
                    serde_json::to_string_pretty(draft).map_err(|e| e.to_string())?,
                );
                self.focus = Focus::Workflow;
            }
            Hit::Export => {
                self.workflows.view.apply_node()?;
                let draft = self
                    .workflows
                    .view
                    .draft
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.select_workflow"))?;
                let text = serde_json::to_string_pretty(draft).map_err(|e| e.to_string())?;
                if let Some(path) = platform::save_file(
                    HWND(self.hwnd_raw as *mut _),
                    &format!("{}.inkcove-workflow.zip", draft.id),
                ) {
                    mochi_core::transfer::Package {
                        kind: mochi_core::transfer::Kind::Workflow,
                        name: draft.name.clone(),
                        content: text,
                    }
                    .write(&path)
                    .map_err(|e| e.to_string())?;
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::Automation,
                        mochi_i18n::message(
                            "app.workflows.action.exported",
                            &[("path", path.display().to_string())],
                        ),
                    );
                }
            }
            Hit::Run => {
                if self.workflows.view.editor == Some(Editor::RunInput) {
                    return self.workflow_apply();
                }
                if self.workflows.view.dirty
                    || self.workflows.view.field.text() != self.workflows.view.field_before
                {
                    self.workflows_save()?;
                }
                self.workflows.pending_input = None;
                self.workflow_confirm(true, false)?;
            }
            Hit::RunOptions => {
                if self.workflows.view.dirty
                    || self.workflows.view.field.text() != self.workflows.view.field_before
                {
                    self.workflows_save()?;
                }
                let defaults = self
                    .workflows
                    .view
                    .draft
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.select_workflow"))?
                    .defaults
                    .clone();
                self.workflows.view.set_editor(
                    Editor::RunInput,
                    serde_json::to_string_pretty(&defaults).unwrap_or_default(),
                );
                self.focus = Focus::Workflow;
            }
            Hit::Authorize => {
                if self.workflows.view.dirty
                    || self.workflows.view.field.text() != self.workflows.view.field_before
                {
                    self.workflows_save()?;
                }
                self.workflow_confirm(false, true)?;
            }
            Hit::Pause => {
                let id = &self
                    .workflows
                    .view
                    .selected
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.save_first"))?
                    .definition
                    .id;
                let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
                    "app.workflows.action.workspace_unavailable",
                ))?;
                store.pause(id)?;
                self.workflows.view.selected = Some(store.get(id)?);
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.action.schedule_paused").into();
            }
            Hit::History => {
                self.workflows.view.history_open = !self.workflows.view.history_open;
                self.workflows.view.panel_scroll = 0.;
                self.workflows.view.editor = None;
                self.workflows.view.selected_node = None;
                let id = &self
                    .workflows
                    .view
                    .selected
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.save_first"))?
                    .definition
                    .id;
                self.workflows.view.history = self
                    .workflows
                    .store
                    .as_ref()
                    .ok_or(mochi_i18n::text(
                        "app.workflows.action.workspace_unavailable",
                    ))?
                    .history(id)?;
            }
            Hit::RunHistory(i) => {
                let id = self
                    .workflows
                    .view
                    .history
                    .get(i)
                    .ok_or(mochi_i18n::text("app.workflows.action.run_record_missing"))?
                    .id
                    .clone();
                let run = self
                    .workflows
                    .store
                    .as_ref()
                    .ok_or(mochi_i18n::text(
                        "app.workflows.action.workspace_unavailable",
                    ))?
                    .run(&id)?;
                self.workflows.view.show_run(run);
            }
            Hit::CloseRun => {
                self.workflows.view.palette = self.workflows.view.run_palette;
                self.workflows.view.panel_scroll = 0.;
                self.workflows.view.history_open = false;
                self.workflows.view.needs_fit = true;
                self.workflows.view.run = None;
                self.workflows.view.editor = None;
                self.workflows.view.selected_node = None;
            }
            Hit::CancelRun => {
                let run = self
                    .workflows
                    .view
                    .run
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.no_run_record"))?;
                self.workflows
                    .store
                    .as_ref()
                    .ok_or(mochi_i18n::text(
                        "app.workflows.action.workspace_unavailable",
                    ))?
                    .cancel(&run.id)?;
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Automation,
                    mochi_i18n::text("app.workflows.action.stop_requested"),
                );
            }
            Hit::Trigger | Hit::Rename => {
                let editor = if hit == Hit::Trigger {
                    Editor::Trigger
                } else {
                    Editor::Rename
                };
                let v = &mut self.workflows.view;
                if v.draft.is_none() {
                    return Err(mochi_i18n::text("app.workflows.action.select_workflow").into());
                }
                v.set_editor(editor, String::new());
                v.parameter.clear();
                v.form_scroll = 0.;
                v.advanced = false;
                v.history_open = false;
                v.status.clear();
                v.edit_parameter(if editor == Editor::Rename {
                    "/workflow/name"
                } else {
                    "/workflow/trigger/type"
                })?;
                self.focus = if editor == Editor::Rename {
                    Focus::Workflow
                } else {
                    Focus::Main
                };
            }
            Hit::Apply => self.workflow_apply()?,
            Hit::CloseEditor if self.workflows.view.editor == Some(Editor::Folder) => {
                self.workflows.view.editor = None;
                self.workflows.view.field_before = self.workflows.view.field.text().into();
                self.focus = Focus::Main;
            }
            Hit::CloseEditor => {
                if self.workflows.view.editor != Some(Editor::Result)
                    && self.workflows.view.field.text() != self.workflows.view.field_before
                {
                    self.workflow_dialog(
                        "app.workflows.action.discard_parameter_edit.title",
                        "app.workflows.action.discard_parameter_edit.description",
                        DialogAction::WorkflowDiscardEditor,
                    );
                } else {
                    self.workflows.view.editor = None;
                    self.workflows.view.selected_node = None;
                    self.focus = Focus::Main;
                }
            }
            Hit::Add => {
                self.workflows.view.insert_edge = None;
                self.workflows.view.palette = !self.workflows.view.palette;
                self.workflows.view.scroll = 0.;
            }
            Hit::Kind(_) => {}
            Hit::Undo => self.workflows.view.undo(false),
            Hit::Redo => self.workflows.view.undo(true),
            Hit::Fit => self.workflows.view.fit(),
            Hit::ZoomIn | Hit::ZoomOut => {
                let r = self.workflows.view.canvas;
                self.workflows.view.zoom_at(
                    (r.left + r.right) * 0.5,
                    (r.top + r.bottom) * 0.5,
                    if hit == Hit::ZoomIn { 1.15 } else { 1. / 1.15 },
                );
            }
            Hit::Delete => self.workflows.view.remove_selected(),
            Hit::DeleteFlow => {
                let saved = self
                    .workflows
                    .view
                    .selected
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.select_workflow"))?;
                self.workflow_confirm_delete(saved.definition.id.clone(), saved.revision);
            }
            Hit::PickObject => {
                if let Some(i) = self.workflows.view.selected_node {
                    self.workflows.view.select_node(i);
                    self.workflows.view.advanced = true;
                }
                self.open_object_picker(super::super::object_picker_host::Purpose::Workflow);
            }
            _ => {}
        }
        Ok(())
    }
    fn workflow_apply(&mut self) -> Result<(), String> {
        use ui::Editor;
        let text = self.workflows.view.field.text().to_owned();
        let editor = self.workflows.view.editor;
        if text.len() > 524288 {
            return Err(mochi_i18n::text("app.workflows.action.json_too_large").into());
        }
        match editor {
            Some(Editor::Folder) => {
                let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
                    "app.workflows.action.open_workspace_first",
                ))?;
                store.save_folder(self.workflows.view.editing_folder.as_deref(), &text)?;
                self.workflows.view.editor = None;
                self.workflows.view.field_before = text;
                self.workflows_refresh();
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.action.folder_saved").into();
                self.focus = Focus::Main;
            }
            Some(Editor::Node | Editor::Parameter) => {
                self.workflows.view.apply_node()?;
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.action.parameter_applied").into();
            }
            Some(Editor::Definition) => {
                let mut flow: core::Workflow =
                    serde_json::from_str(&text).map_err(|e| e.to_string())?;
                flow.id = self
                    .workflows
                    .view
                    .draft
                    .as_ref()
                    .ok_or(mochi_i18n::text("app.workflows.action.workflow_missing"))?
                    .id
                    .clone();
                core::validate(&flow)?;
                self.workflows.view.checkpoint();
                self.workflows.view.draft = Some(flow);
                self.workflows.view.editor = None;
                self.workflows.view.selected_node = None;
            }
            Some(Editor::Import) => {
                let saved = self
                    .workflows
                    .store
                    .as_ref()
                    .ok_or(mochi_i18n::text(
                        "app.workflows.action.open_workspace_first",
                    ))?
                    .import(&text)?;
                self.workflows
                    .store
                    .as_ref()
                    .unwrap()
                    .move_to_folder(&saved.definition.id, self.workflows.view.folder.as_deref())?;
                self.workflows.view.open(saved);
            }
            Some(Editor::Trigger | Editor::Rename) => {
                self.workflows.view.apply_parameter()?;
                self.workflows.view.editor = None;
            }
            Some(Editor::RunInput) => {
                let input: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if !input.is_object() {
                    return Err(
                        mochi_i18n::text("app.workflows.action.input_must_be_json_object").into(),
                    );
                }
                self.workflows.pending_input = Some(input);
                self.workflow_confirm(true, false)?;
            }
            _ => {}
        }
        self.workflows.view.error.clear();
        Ok(())
    }
    fn workflow_confirm(&mut self, run: bool, enable: bool) -> Result<(), String> {
        let saved = self
            .workflows
            .view
            .selected
            .clone()
            .ok_or(mochi_i18n::text("app.workflows.action.save_first"))?;
        let enable = enable && !matches!(saved.definition.trigger, core::Trigger::Manual);
        if run {
            return self.workflow_start();
        }
        let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
            "app.workflows.action.workspace_unavailable",
        ))?;
        store.set_schedule(
            &saved.definition.id,
            saved.revision,
            enable || saved.enabled,
        )?;
        self.workflows.view.selected = Some(store.get(&saved.definition.id)?);
        self.workflows.view.status = mochi_i18n::text(if enable {
            "app.workflows.action.schedule_enabled"
        } else {
            "app.workflows.action.workflow_ready"
        })
        .into();
        Ok(())
    }
    pub(super) fn workflow_confirm_delete(&mut self, id: String, revision: i64) {
        self.workflow_dialog(
            "app.workflows.action.delete_workflow.title",
            "app.workflows.action.delete_workflow.description",
            DialogAction::WorkflowDelete { id, revision },
        );
    }

    fn workflow_dialog(&mut self, title: &str, description: &str, action: DialogAction) {
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text(title).into(),
            description: mochi_i18n::text("app.workflows.action.confirm_scope").into(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: Some(mochi_i18n::text(description).into()),
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.workflows.action.confirm").into(),
                    kind: ButtonKind::Primary,
                    action,
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
    pub(in crate::app) fn workflow_approve(
        &mut self,
        id: &str,
        revision: i64,
        enable: bool,
        run: bool,
    ) {
        let result = (|| {
            let store = self.workflows.store.as_ref().ok_or(mochi_i18n::text(
                "app.workflows.action.workspace_unavailable",
            ))?;
            store.set_schedule(id, revision, enable)?;
            self.workflows.view.selected = Some(store.get(id)?);
            if run {
                self.workflow_start()?;
            }
            Ok::<_, String>(())
        })();
        self.close_dialog();
        if let Err(e) = result {
            self.workflows.view.error = e;
        }
    }
    fn workflow_start(&mut self) -> Result<(), String> {
        let id = &self
            .workflows
            .view
            .selected
            .as_ref()
            .ok_or(mochi_i18n::text("app.workflows.action.save_first"))?
            .definition
            .id;
        let run = self
            .workflows
            .store
            .as_ref()
            .ok_or(mochi_i18n::text(
                "app.workflows.action.workspace_unavailable",
            ))?
            .enqueue(
                id,
                self.workflows.pending_input.take().unwrap_or(json!({})),
                "manual",
                None,
            )?
            .ok_or(mochi_i18n::text(
                "app.workflows.action.workflow_already_running",
            ))?;
        self.workflows.view.show_run(run);
        self.focus = Focus::Main;
        Ok(())
    }
    pub(in crate::app) fn workflow_delete(&mut self, id: &str, revision: i64) {
        let result = (|| {
            self.workflows
                .store
                .as_ref()
                .ok_or(mochi_i18n::text(
                    "app.workflows.action.workspace_unavailable",
                ))?
                .delete(id, revision)
        })();
        self.close_dialog();
        match result {
            Ok(()) => {
                if self
                    .workflows
                    .view
                    .selected
                    .as_ref()
                    .is_some_and(|saved| saved.definition.id == id)
                {
                    let folder = self.workflows.view.folder.clone();
                    self.workflows.view = ui::State::default();
                    self.workflows.view.folder = folder;
                }
                self.workflows_refresh();
            }
            Err(e) => self.workflows.view.error = e,
        }
    }
}
