//! 文档拖放先选择动作，再在拖放时的正文位置执行一次插入。
use super::*;
use mochi_core::document_insert;

const MAX_INSERT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Content,
    Link,
    Import,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Request {
    workspace: PathBuf,
    note: PathBuf,
    tab: u64,
    buffer: u64,
    revision: u64,
    source_mode: bool,
    caret: usize,
    paths: Vec<PathBuf>,
    previous_focus: Focus,
}

impl App {
    pub(super) fn document_drop_editable(&self) -> bool {
        // 表格、标题等尚未提交的字段不能被一次正文插入悄悄丢弃。
        self.title_editing.is_none()
            && self.table_editing.is_none()
            && self.math_editing.is_none()
            && self.code_title_editing.is_none()
            && !self.stream_preview_active()
            && self.shell.active().and_then(|tab| tab.buffer()).is_some()
            && self.active_file_path().is_some_and(|path| {
                std::fs::metadata(path)
                    .is_ok_and(|metadata| metadata.is_file() && !metadata.permissions().readonly())
            })
    }

    pub(super) fn offer_document_drop(&mut self, paths: &[PathBuf], x: f32, y: f32) -> bool {
        if paths.is_empty()
            || paths
                .iter()
                .any(|path| !path.is_absolute() || !path.is_file())
            || !self.document_drop_editable()
        {
            return false;
        }
        let Some(workspace) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            return false;
        };
        let Some(note) = self.active_file_path() else {
            return false;
        };
        let Some(tab) = self.shell.active() else {
            return false;
        };
        let Some(buffer) = tab.buffer() else {
            return false;
        };
        let mut seen = HashSet::new();
        let paths = paths
            .iter()
            .filter(|path| seen.insert(path.canonicalize().unwrap_or_else(|_| (*path).clone())))
            .cloned()
            .collect::<Vec<_>>();
        // 命中测试在临时缓冲区上执行，取消时原选区和撤销历史都保持不变。
        let mut preview = crate::ui::editor::TextBuffer::new(buffer.text());
        preview.set_cursor(buffer.cursor(), false);
        let identity = buffer.identity();
        let revision = buffer.revision();
        let tab_id = tab.id;
        let scroll = tab.scroll;
        if self.content() == MainContent::Source {
            self.source
                .ensure(self.editor_area, self.shell.active_tab().unwrap(), &preview);
            self.source
                .click(self.editor_area, &mut preview, scroll, x, y, false);
        } else {
            self.doc
                .click(self.editor_area, &mut preview, scroll, x, y, false);
        }
        let request = Request {
            workspace,
            note,
            tab: tab_id,
            buffer: identity,
            revision,
            source_mode: self.content() == MainContent::Source,
            caret: preview.cursor(),
            paths,
            previous_focus: self.focus,
        };
        let action = |action| DialogAction::DocumentDrop {
            request: Box::new(request.clone()),
            action,
        };
        let mut buttons = Vec::new();
        if request
            .paths
            .iter()
            .all(|path| document_insert::supports_content(path))
        {
            buttons.push(DialogButton {
                label: mochi_i18n::text("app.document_drop.content").into(),
                kind: ButtonKind::Primary,
                action: action(Action::Content),
            });
        }
        buttons.push(DialogButton {
            label: mochi_i18n::text("app.document_drop.link").into(),
            kind: ButtonKind::Ghost,
            action: action(Action::Link),
        });
        buttons.push(DialogButton {
            label: mochi_i18n::text("app.document_drop.import").into(),
            kind: ButtonKind::Ghost,
            action: action(Action::Import),
        });
        self.overlays.menu = None;
        self.cancel_sidebar_tree_drag();
        self.cancel_navigation_library_drag();
        self.drag = None;
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.document_drop.title").into(),
            description: request
                .paths
                .iter()
                .map(|path| {
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                })
                .collect::<Vec<_>>()
                .join(mochi_i18n::text("surfaces.import.names_separator")),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons,
            dismiss: action(Action::Cancel),
            hover: Some(0),
        });
        self.focus = Focus::Dialog;
        self.sync_input_scopes();
        true
    }

    fn validate_document_drop(&self, request: &Request) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.shell
                .workspace()
                .is_some_and(|workspace| workspace.root == request.workspace),
            mochi_i18n::text("app.document_drop.workspace_changed")
        );
        anyhow::ensure!(
            self.shell.active().is_some_and(|tab| {
                tab.id == request.tab
                    && tab.path() == Some(request.note.as_path())
                    && tab.source_mode() == request.source_mode
                    && tab.buffer().is_some_and(|buffer| {
                        buffer.identity() == request.buffer
                            && buffer.revision() == request.revision
                            && buffer.text().is_char_boundary(request.caret)
                    })
            }) && matches!(self.content(), MainContent::Document | MainContent::Source),
            mochi_i18n::text("app.document_drop.document_changed")
        );
        anyhow::ensure!(
            self.document_drop_editable(),
            mochi_i18n::text("app.document_drop.read_only")
        );
        Ok(())
    }

    pub(super) fn finish_document_drop(&mut self, request: Request, action: Action) {
        if !self.overlays.dialog.as_ref().is_some_and(|dialog| {
            matches!(&dialog.dismiss, DialogAction::DocumentDrop { request: pending, .. }
                if pending.as_ref() == &request)
        }) {
            return;
        }
        if action == Action::Cancel {
            self.close_dialog();
            self.focus = request.previous_focus;
            self.sync_input_scopes();
            return;
        }
        let result = (|| -> anyhow::Result<Option<String>> {
            anyhow::ensure!(
                self.shell
                    .workspace()
                    .is_some_and(|workspace| workspace.root == request.workspace),
                mochi_i18n::text("app.document_drop.workspace_changed")
            );
            if action == Action::Import {
                return Ok(None);
            }
            self.validate_document_drop(&request)?;
            let mut parts = Vec::new();
            let mut size = 0usize;
            for path in &request.paths {
                let text = match action {
                    Action::Content => {
                        if request.source_mode {
                            document_insert::read_content(path)?
                        } else {
                            let mut content =
                                document_insert::content_for_insertion(path, &request.note)?;
                            if path.extension().is_some_and(|extension| {
                                extension.eq_ignore_ascii_case("md")
                                    || extension.eq_ignore_ascii_case("markdown")
                                    || extension.eq_ignore_ascii_case("mc")
                            }) {
                                let body_start =
                                    crate::ui::document::parse_ranged(&content).body_start;
                                content.drain(..body_start);
                                // 正文首行的分隔线不能在空目标中重新成为元数据包络。
                                if content
                                    .lines()
                                    .next()
                                    .is_some_and(|line| line.trim_end() == "---")
                                {
                                    content.insert_str(0, "\n\n");
                                }
                            }
                            // 插入的是可见正文副本，不能复制文档元数据或持久化块身份。
                            for marker in crate::ui::block_markers::hidden_ranges(&content)
                                .into_iter()
                                .rev()
                            {
                                content.replace_range(marker, "");
                            }
                            content
                        }
                    }
                    Action::Link => {
                        let url = document_insert::file_link(path)?;
                        let label = document_insert::markdown_label(
                            &path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy(),
                        );
                        format!("[{label}](<{url}>)")
                    }
                    Action::Import | Action::Cancel => unreachable!(),
                };
                size = size
                    .saturating_add(text.len())
                    .saturating_add(if parts.is_empty() { 0 } else { 2 });
                anyhow::ensure!(
                    size <= MAX_INSERT_BYTES,
                    mochi_i18n::text("app.document_drop.too_large")
                );
                parts.push(text);
            }
            Ok(Some(parts.join("\n\n")))
        })();
        match result {
            Ok(None) => {
                self.close_dialog();
                self.focus = request.previous_focus;
                self.open_global_import(request.paths);
            }
            Ok(Some(content)) => {
                self.close_dialog();
                self.focus = Focus::Main;
                self.editor_engaged = true;
                let buffer = self.shell.active_buffer_mut().unwrap();
                buffer.set_cursor(request.caret, false);
                let content = if request.source_mode {
                    content
                } else {
                    self.separate_clipboard_blocks(&content)
                };
                let buffer = self.shell.active_buffer_mut().unwrap();
                buffer.break_undo_group();
                if request.source_mode {
                    buffer.insert(&content);
                } else {
                    crate::ui::rich::insert(buffer, &content);
                }
                buffer.break_undo_group();
                self.after_edit(true);
            }
            Err(error) => {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    let message = mochi_i18n::message(
                        "app.document_drop.insert_failed",
                        &[("error", error.to_string())],
                    );
                    // 无输入框的通用对话框使用描述行显示操作失败。
                    dialog.description = message.clone();
                    dialog.error = message;
                }
            }
        }
    }

    /// 通用对话框的 Enter 默认行为不足以选择多个拖放动作。
    pub(super) fn document_drop_key(&mut self, key: u16, shift: bool, ctrl: bool) -> Option<bool> {
        let dialog = self.overlays.dialog.as_mut()?;
        if !matches!(dialog.dismiss, DialogAction::DocumentDrop { .. }) {
            return None;
        }
        if ctrl {
            return Some(true);
        }
        let count = dialog.buttons.len();
        match key {
            0x09 | 0x25 | 0x26 | 0x27 | 0x28 => {
                let previous = key == 0x25 || key == 0x26 || key == 0x09 && shift;
                let focused = dialog.hover.unwrap_or(0);
                dialog.hover = Some(if previous {
                    (focused + count - 1) % count
                } else {
                    (focused + 1) % count
                });
            }
            0x0d | 0x20 | 0x1b => {
                let action = if key == 0x1b {
                    dialog.dismiss.clone()
                } else {
                    dialog.buttons[dialog.hover.unwrap_or(0)].action.clone()
                };
                self.run_dialog_action(action);
            }
            _ => {}
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests;
