//! 处理工作流库中的选择和上下文菜单操作。
use super::*;
use crate::ui::icons::Icon;
use std::result::Result;
#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;

impl App {
    pub(super) fn workflows_library_action(&mut self, hit: &ui::Hit) -> Result<bool, String> {
        use ui::{Editor, Hit};
        let mut items = vec![];
        match hit {
            Hit::NewFolder => {
                self.workflows.view.editing_folder = None;
                self.workflows
                    .view
                    .set_editor(Editor::Folder, String::new());
                self.focus = Focus::Workflow;
            }
            Hit::Folder(id) => {
                self.workflows.view.folder = id.clone();
                self.workflows.view.scroll = 0.;
            }
            Hit::RenameFolder(id) => {
                let folder = self
                    .workflows
                    .view
                    .folders
                    .iter()
                    .find(|f| f.id == *id)
                    .ok_or_else(|| mochi_i18n::text("app.workflows.folder_missing").to_owned())?
                    .clone();
                self.workflows.view.editing_folder = Some(folder.id);
                self.workflows.view.set_editor(Editor::Folder, folder.name);
                self.focus = Focus::Workflow;
            }
            Hit::DeleteFolder(id) => {
                self.workflows
                    .store
                    .as_ref()
                    .ok_or_else(|| mochi_i18n::text("app.workflows.workspace_required").to_owned())?
                    .delete_folder(id)?;
                if self.workflows.view.folder.as_ref() == Some(id) {
                    self.workflows.view.folder = None;
                }
                self.workflows_refresh();
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.folder_removed").into();
            }
            Hit::FolderMenu(id) => {
                items = vec![
                    MenuItem::new(
                        mochi_i18n::text("app.workflows.rename_folder"),
                        MenuAction::WorkflowAction(Hit::RenameFolder(id.clone())),
                    ),
                    MenuItem::new(
                        mochi_i18n::text("app.workflows.remove_folder_keep_workflows"),
                        MenuAction::WorkflowAction(Hit::DeleteFolder(id.clone())),
                    ),
                ];
            }
            Hit::WorkflowMenu(i) => {
                let flow =
                    self.workflows.view.workflows.get(*i).ok_or_else(|| {
                        mochi_i18n::text("app.workflows.workflow_missing").to_owned()
                    })?;
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("app.workflows.open_workflow"),
                        MenuAction::WorkflowAction(Hit::Open(*i)),
                    )
                    .icon(Icon::GIT_BRANCH),
                );
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("app.workflows.add_to_assistant"),
                        MenuAction::WorkflowAction(Hit::AttachToAssistant(flow.id.clone())),
                    )
                    .icon(Icon::BOT),
                );
                items.push(MenuItem::new(
                    mochi_i18n::text("app.workflows.move_to_overview"),
                    MenuAction::WorkflowAction(Hit::MoveWorkflow(flow.id.clone(), None)),
                ));
                for folder in &self.workflows.view.folders {
                    items.push(MenuItem::new(
                        mochi_i18n::message(
                            "app.workflows.move_to_folder",
                            &[("name", folder.name.clone())],
                        ),
                        MenuAction::WorkflowAction(Hit::MoveWorkflow(
                            flow.id.clone(),
                            Some(folder.id.clone()),
                        )),
                    ));
                }
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("ui.workflows.chrome.delete_workflow"),
                        MenuAction::WorkflowAction(Hit::DeleteWorkflow(
                            flow.id.clone(),
                            flow.revision,
                        )),
                    )
                    .icon(Icon::TRASH2)
                    .danger()
                    .separated(),
                );
            }
            Hit::DeleteWorkflow(id, revision) => {
                self.workflow_confirm_delete(id.clone(), *revision);
            }
            Hit::MoveWorkflow(id, folder) => {
                self.workflows
                    .store
                    .as_ref()
                    .ok_or_else(|| mochi_i18n::text("app.workflows.workspace_required").to_owned())?
                    .move_to_folder(id, folder.as_deref())?;
                self.workflows_refresh();
                self.workflows.view.status =
                    mochi_i18n::text("app.workflows.workflow_moved").into();
            }
            Hit::AttachToAssistant(id) => self.workflow_attach_to_assistant(id)?,
            _ => return Ok(false),
        }
        if !items.is_empty() {
            let anchor = self
                .workflows
                .view
                .hits
                .iter()
                .find(|(_, h)| h == hit)
                .map(|(r, _)| *r)
                .unwrap_or(self.workflows.view.area);
            self.overlays.menu = Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
        }
        Ok(true)
    }

    pub(in crate::app) fn workflows_context_menu(&mut self, x: f32, y: f32) {
        use ui::Hit;
        if self.workflows.view.run.is_some() {
            return;
        }
        let hit = self.workflows.view.hit(x, y);
        let action = match hit {
            Some(
                Hit::Node(i)
                | Hit::NodeMenu(i)
                | Hit::InputVariable(i, _)
                | Hit::OutputVariable(i, _)
                | Hit::Port(i, _)
                | Hit::Input(i),
            ) => {
                if let Err(error) = self.workflows_action(Hit::NodeMenu(i)) {
                    self.workflows.view.error = error;
                } else if let Some(menu) = self.overlays.menu.take() {
                    self.overlays.menu =
                        Some(Menu::open_at(menu.items, x, y, self.renderer.viewport()));
                }
                return;
            }
            Some(Hit::Edge(i) | Hit::Insert(i)) => {
                let v = &mut self.workflows.view;
                v.selected_edge = Some(i);
                v.selected_node = None;
                v.selected_binding = None;
                v.group.clear();
                Some((
                    mochi_i18n::text("app.workflows.delete_execution_edge"),
                    Hit::Delete,
                ))
            }
            Some(Hit::Binding(i, key)) => Some((
                mochi_i18n::text("app.workflows.disconnect_variable_binding"),
                Hit::RemoveBinding(i, key),
            )),
            Some(Hit::Open(i) | Hit::WorkflowMenu(i)) => {
                if let Err(error) = self.workflows_library_action(&Hit::WorkflowMenu(i)) {
                    self.workflows.view.error = error;
                } else if let Some(menu) = self.overlays.menu.take() {
                    self.overlays.menu =
                        Some(Menu::open_at(menu.items, x, y, self.renderer.viewport()));
                }
                return;
            }
            Some(Hit::Folder(Some(id)) | Hit::FolderMenu(id)) => {
                if let Err(error) = self.workflows_library_action(&Hit::FolderMenu(id)) {
                    self.workflows.view.error = error;
                } else if let Some(menu) = self.overlays.menu.take() {
                    self.overlays.menu =
                        Some(Menu::open_at(menu.items, x, y, self.renderer.viewport()));
                }
                return;
            }
            _ => None,
        };
        if let Some((label, action)) = action {
            self.overlays.menu = Some(Menu::open_at(
                vec![MenuItem::new(label, MenuAction::WorkflowAction(action))],
                x,
                y,
                self.renderer.viewport(),
            ));
        }
    }

    /// Attach an immutable JSON snapshot, so subsequent workflow edits cannot silently
    /// change the context in an existing conversation. Repeated attachment is deduplicated.
    fn workflow_attach_to_assistant(&mut self, id: &str) -> Result<(), String> {
        let saved = self
            .workflows
            .store
            .as_ref()
            .ok_or(mochi_i18n::text("app.workflows.workspace_required"))?
            .get(id)?;
        let content = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        let selection = assistant::context::SelectionContext {
            path: format!("inkcove://workflow/{id}"),
            title: Some(saved.definition.name),
            start_line: 1,
            end_line: content.lines().count().max(1),
            from: 0,
            to: content.len(),
            original_hash: assistant::context::hash_text(&content),
            text: content,
            blocks: Vec::new(),
        }
        .to_value();
        self.ai_focus_surface(ai_surfaces::Surface::Companion);
        assistant::context::add_pending_selection(&mut self.ai.panel.pending_selections, selection);
        self.state.ai_panel_open = true;
        self.set_right_panel(RightPanel::Assistant);
        self.focus = Focus::AiInput;
        Ok(())
    }
}
