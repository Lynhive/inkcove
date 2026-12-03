//! 管理全局资源包导入的校验、确认和取消流程。
use super::*;
use crate::ui::import_picker::{Folder, Hit, State};

fn import_kind_label(kind: mochi_core::transfer::Kind) -> &'static str {
    mochi_i18n::text(match kind {
        mochi_core::transfer::Kind::Workflow => "app.import.kind.workflow",
        mochi_core::transfer::Kind::Agent => "app.import.kind.agent",
        mochi_core::transfer::Kind::DesktopCards => "app.import.kind.desktop_cards",
    })
}

pub(super) struct Pending {
    workspace: PathBuf,
    paths: Vec<PathBuf>,
    previous_focus: Focus,
    pub view: State,
}

impl App {
    /// 包导入优先于普通文件复制，侧边栏拖放也一样。
    pub(super) fn offer_package_import(&mut self, paths: &[PathBuf]) -> bool {
        for (index, path) in paths.iter().enumerate() {
            let package = match mochi_core::transfer::inspect(path) {
                Ok(Some(package)) => package,
                Ok(None) => continue,
                Err(error) => {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.import.package_inspect_failed",
                            &[
                                ("path", path.display().to_string()),
                                ("error", format!("{error:#}")),
                            ],
                        ),
                    );
                    return true;
                }
            };
            let Some(workspace) = self.shell.workspace().map(|ws| ws.root.clone()) else {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.import.workspace_required"),
                );
                return true;
            };
            let label = import_kind_label(package.kind);
            let note = match package.kind {
                mochi_core::transfer::Kind::Workflow => {
                    mochi_i18n::text("app.import.workflow_note")
                }
                mochi_core::transfer::Kind::Agent => mochi_i18n::text("app.import.agent_note"),
                mochi_core::transfer::Kind::DesktopCards => {
                    mochi_i18n::text("app.import.desktop_cards_note")
                }
            };
            let mut seen = HashSet::new();
            let identity = path.canonicalize().unwrap_or_else(|_| path.clone());
            seen.insert(identity);
            let remaining = paths
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    *i != index && seen.insert(p.canonicalize().unwrap_or_else(|_| (*p).clone()))
                })
                .map(|(_, p)| p.clone())
                .collect();
            self.overlays.menu = None;
            self.cancel_sidebar_tree_drag();
            self.cancel_navigation_library_drag();
            self.drag = None;
            self.overlays.dialog = Some(Dialog {
                title: mochi_i18n::message(
                    "app.import.package_title",
                    &[("kind", label.to_owned())],
                ),
                description: mochi_i18n::message(
                    "app.import.package_confirmation",
                    &[("kind", label.to_owned()), ("name", package.name.clone())],
                ),
                field: None,
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: Some(note.into()),
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::message(
                            "app.import.package_title",
                            &[("kind", label.to_owned())],
                        ),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ImportPackage {
                            workspace,
                            package: Box::new(package),
                            remaining,
                        },
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            self.focus = Focus::Dialog;
            return true;
        }
        false
    }

    pub(super) fn confirm_package_import(
        &mut self,
        workspace: PathBuf,
        package: mochi_core::transfer::Package,
        remaining: Vec<PathBuf>,
    ) {
        let result = (|| -> anyhow::Result<()> {
            anyhow::ensure!(
                self.shell
                    .workspace()
                    .is_some_and(|ws| ws.root == workspace),
                "{}",
                mochi_i18n::text("app.import.workspace_changed")
            );
            if package.kind == mochi_core::transfer::Kind::DesktopCards {
                self.import_desktop_package(&package)?;
            } else {
                package.install(&workspace)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            if let Some(dialog) = &mut self.overlays.dialog {
                dialog.error = mochi_i18n::message(
                    "app.import.package_failed",
                    &[("error", format!("{error:#}"))],
                );
            }
            return;
        }
        self.close_dialog();
        match package.kind {
            mochi_core::transfer::Kind::Workflow => self.workflows_refresh(),
            mochi_core::transfer::Kind::Agent => self.reload_agent_config(),
            mochi_core::transfer::Kind::DesktopCards => {}
        }
        self.show_global_notice_in(
            crate::ui::notifications::Category::Document,
            mochi_i18n::message(
                "app.import.package_imported",
                &[
                    ("kind", import_kind_label(package.kind).to_owned()),
                    ("name", package.name),
                ],
            ),
        );
        if !remaining.is_empty() && !self.offer_package_import(&remaining) {
            self.open_global_import(remaining);
        }
    }

    pub(super) fn open_global_import(&mut self, paths: Vec<PathBuf>) {
        self.sync_input_scopes();
        if paths.is_empty() {
            return;
        }
        let Some(workspace) = self.shell.workspace() else {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.import.workspace_drop_required"),
            );
            return;
        };
        let roots = workspace
            .libraries
            .iter()
            .filter_map(|library| {
                let path = PathBuf::from(&library.path);
                path.is_dir()
                    .then(|| Folder::new(path, library.name.clone(), 0))
            })
            .collect();
        let preferred = self.shell.tree_root();
        let mut seen = HashSet::new();
        let paths = paths
            .into_iter()
            .filter(|path| seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone())))
            .collect::<Vec<_>>();
        let pending = Pending {
            workspace: workspace.root.clone(),
            view: State::new(roots, &paths, preferred.as_deref()),
            paths,
            previous_focus: self.focus,
        };
        self.overlays.menu = None;
        self.cancel_sidebar_tree_drag();
        self.cancel_navigation_library_drag();
        self.drag = None;
        self.overlays.global_import = Some(pending);
        self.focus = Focus::Dialog;
        if let Some(index) = self
            .overlays
            .global_import
            .as_ref()
            .and_then(|p| p.view.selected_index())
        {
            let viewport = self.renderer.viewport();
            self.overlays
                .global_import
                .as_mut()
                .unwrap()
                .view
                .select(index, viewport);
            self.toggle_import_folder(index);
        }
    }

    pub(super) fn close_global_import(&mut self) {
        self.sync_input_scopes();
        if let Some(pending) = self.overlays.global_import.take() {
            self.focus = pending.previous_focus;
        }
        self.sync_input_scopes();
    }

    fn validate_import_target(&self, target: &Path) -> anyhow::Result<()> {
        let pending = self
            .overlays
            .global_import
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("{}", mochi_i18n::text("app.import.cancelled")))?;
        let workspace = self.shell.workspace().ok_or_else(|| {
            anyhow::anyhow!("{}", mochi_i18n::text("app.import.workspace_required"))
        })?;
        anyhow::ensure!(
            workspace.root == pending.workspace,
            "{}",
            mochi_i18n::text("app.import.workspace_changed")
        );
        anyhow::ensure!(
            target.is_dir(),
            "{}",
            mochi_i18n::text("app.import.target_missing")
        );
        let library = self.shell.library_root_for_path(target).ok_or_else(|| {
            anyhow::anyhow!("{}", mochi_i18n::text("app.import.choose_library_folder"))
        })?;
        anyhow::ensure!(
            mochi_core::paths::path_is_within(&library.canonicalize()?, &target.canonicalize()?),
            "{}",
            mochi_i18n::text("app.import.target_outside_library")
        );
        anyhow::ensure!(
            mochi_core::mapped_folders::Service::new(&workspace.root)
                .for_path(target)?
                .is_none(),
            "{}",
            mochi_i18n::text("app.import.mapped_folder_not_allowed")
        );
        Ok(())
    }

    fn toggle_import_folder(&mut self, index: usize) {
        let viewport = self.renderer.viewport();
        let Some(pending) = self.overlays.global_import.as_mut() else {
            return;
        };
        let Some(folder) = pending.view.folders.get(index) else {
            return;
        };
        if folder.expanded {
            pending.view.collapse(index, viewport);
            return;
        }
        if !folder.expandable {
            return;
        }
        let path = folder.path.clone();
        let depth = folder.depth + 1;
        let children = self
            .validate_import_target(&path)
            .and_then(|_| mochi_core::files::FileService::new().build_file_tree_shallow(&path));
        let pending = self.overlays.global_import.as_mut().unwrap();
        match children {
            Ok(children) => {
                let children = children
                    .into_iter()
                    .filter(|node| node.is_directory())
                    .filter(|node| {
                        std::fs::symlink_metadata(&node.path)
                            .is_ok_and(|metadata| !metadata.file_type().is_symlink())
                    })
                    .map(|node| Folder::new(PathBuf::from(node.path), node.name, depth))
                    .collect::<Vec<_>>();
                pending.view.folders[index].expanded = !children.is_empty();
                pending.view.folders[index].expandable = !children.is_empty();
                pending.view.folders.splice(index + 1..index + 1, children);
                pending.view.error.clear();
                pending.view.hover = None;
            }
            Err(error) => {
                pending.view.error = mochi_i18n::message(
                    "app.import.read_folder_failed",
                    &[("error", error.to_string())],
                )
            }
        }
    }

    pub(super) fn import_picker_action(&mut self, hit: Hit) {
        match hit {
            Hit::Outside | Hit::Cancel => self.close_global_import(),
            Hit::Select(index) => {
                let viewport = self.renderer.viewport();
                if let Some(pending) = self.overlays.global_import.as_mut() {
                    pending.view.select(index, viewport);
                }
            }
            Hit::Toggle(index) => {
                if let Some(pending) = self.overlays.global_import.as_mut() {
                    pending.view.focus = crate::ui::import_picker::Focus::Tree;
                }
                self.toggle_import_folder(index);
            }
            Hit::Confirm => {
                let Some(target) = self
                    .overlays
                    .global_import
                    .as_ref()
                    .and_then(|p| p.view.selected.clone())
                else {
                    return;
                };
                if let Err(error) = self.validate_import_target(&target) {
                    self.overlays.global_import.as_mut().unwrap().view.error = error.to_string();
                    return;
                }
                let pending = self.overlays.global_import.take().unwrap();
                self.focus = pending.previous_focus;
                self.sync_input_scopes();
                self.request_external_import(&pending.paths, target);
            }
            Hit::Inside => {}
        }
    }

    pub(super) fn import_picker_key(
        &mut self,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        if alt && key == 0x73 {
            self.close_global_import();
            return true;
        }
        let viewport = self.renderer.viewport();
        if !ctrl && !alt {
            if let Some(action) = self
                .overlays
                .global_import
                .as_mut()
                .and_then(|p| p.view.key(key, shift, viewport))
            {
                self.import_picker_action(action);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
