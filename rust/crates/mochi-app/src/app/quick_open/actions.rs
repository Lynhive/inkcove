use super::*;
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum OpenMode {
    Default,
    NewTab,
    SplitRight,
}

impl OpenMode {
    pub(in crate::app) fn from_modifiers(shift: bool, ctrl: bool) -> Self {
        if ctrl && shift {
            Self::SplitRight
        } else if ctrl {
            Self::NewTab
        } else {
            Self::Default
        }
    }
}

impl App {
    pub(in crate::app) fn run_quick_open_selection(&mut self, index: usize, mode: OpenMode) {
        let Some(state) = self.overlays.command.as_ref() else {
            return;
        };
        let Some(result) = state.file_results().get(index).cloned() else {
            return;
        };
        let creation_root = state.creation_root.clone();
        if !self.commit_title() || !self.commit_table_cell() {
            self.quick_open_error(mochi_i18n::text("app.quick_open.finish_editing").to_owned());
            return;
        }
        let path = result.file.path;
        if let Some(y_str) = path.to_string_lossy().strip_prefix("#heading-y:") {
            if let Ok(y) = y_str.parse::<f32>() {
                self.close_command();
                self.shell.set_active_scroll(y);
                self.invalidate_main();
                return;
            }
        }
        if result.kind == command::FileResultKind::Create {
            let Some(root) = creation_root else { return };
            if let Err(error) = create_note(&root, &path) {
                self.quick_open_error(mochi_i18n::message(
                    "app.quick_open.create_note_failed",
                    &[("error", error.to_string())],
                ));
                self.invalidate_quick_open_catalog();
                return;
            }
            if let Some(workspace) = self.shell.workspace() {
                let created = flat_file(&path, &workspace.root);
                self.quick_open.files.push(created.clone());
                if let Some(state) = self.overlays.command.as_mut() {
                    state.files.push(created);
                }
            }
            self.shell.refresh_tree();
            self.quick_open.dirty = true;
        }
        if !path.is_file() {
            self.quick_open_error(mochi_i18n::message(
                "app.quick_open.file_missing",
                &[("path", path.display().to_string())],
            ));
            self.invalidate_quick_open_catalog();
            return;
        }
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
            && !crate::ui::interactive::is_interactive_file(&path)
        {
            self.close_command();
            platform::open_external(&path.to_string_lossy());
            return;
        }
        // Keep the panel, query and error available when opening fails.
        let panel = self.overlays.command.take();
        self.sync_input_scopes();
        let split_created = mode == OpenMode::SplitRight
            && self.split_workspace(crate::workspace_layout::SplitDirection::Right, None);
        if mode == OpenMode::SplitRight && !split_created {
            self.overlays.command = panel;
            self.focus = Focus::Command;
            self.quick_open_error(mochi_i18n::text("app.quick_open.split_failed").to_owned());
            self.sync_input_scopes();
            return;
        }
        self.capture_tab_navigation_position();
        self.protect_workspace_tabs();
        let opened = self
            .shell
            .open_file_with_mode(&path, mode != OpenMode::Default);
        if opened {
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            self.remember_split_active();
            self.invalidate_main();
            self.sync_state();
            self.persist_workspace_layout();
        } else {
            if split_created {
                self.close_split_view();
            }
            self.overlays.command = panel;
            self.focus = Focus::Command;
            self.quick_open_error(mochi_i18n::message(
                "app.quick_open.open_failed",
                &[("path", path.display().to_string())],
            ));
        }
        self.sync_input_scopes();
    }

    fn quick_open_error(&mut self, error: String) {
        if let Some(state) = self.overlays.command.as_mut() {
            state.error = Some(error);
        }
    }
}

/// Resolve every existing parent before writing, then use create_new to never overwrite
/// a file created after the candidate list was rendered.
fn create_note(root: &Path, path: &Path) -> anyhow::Result<()> {
    let relative = path.strip_prefix(root).map_err(|_| {
        anyhow::anyhow!(
            "{}",
            mochi_i18n::text("app.quick_open.path_outside_library")
        )
    })?;
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        anyhow::bail!("{}", mochi_i18n::text("app.quick_open.path_invalid"));
    }
    let canonical_root = root.canonicalize()?;
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("{}", mochi_i18n::text("app.quick_open.parent_missing")))?;
    let mut next = root.to_path_buf();
    for part in parent.strip_prefix(root)?.components() {
        next.push(part);
        match std::fs::create_dir(&next) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
        if !next.canonicalize()?.starts_with(&canonical_root) {
            anyhow::bail!(
                "{}",
                mochi_i18n::text("app.quick_open.folder_outside_library")
            );
        }
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(format!("# {stem}\n\n").as_bytes())?;
    file.sync_all()?;
    Ok(())
}
