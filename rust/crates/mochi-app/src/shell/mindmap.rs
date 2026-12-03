//! 思维导图沿用文件标签的安全保存、版本记录与外部修改冲突处理。
use super::*;
use crate::ui::{mindmap_view, viewer};

impl Shell {
    pub(super) fn save_mindmap_tab(&mut self, index: usize, force: bool) -> bool {
        let Some(TabKind::Viewer {
            path,
            content: viewer::Content::MindMap(state),
        }) = self.tabs.get_mut(index).map(|t| &mut t.kind)
        else {
            return false;
        };
        if !force {
            match std::fs::read_to_string(&*path) {
                Ok(raw) if raw != state.raw => {
                    match mindmap_view::State::parse(&raw) {
                        Ok(next) if next.document == state.document => {
                            state.raw = raw;
                            state.saved_document = state.document.clone();
                            return true;
                        }
                        Ok(next) if !state.has_unsaved_changes() => {
                            *state = next;
                            return true;
                        }
                        Ok(_) => self.status =
                            "保存失败：思维导图已被外部修改，本地编辑已保留；请按 Ctrl+S 选择版本"
                                .into(),
                        Err(error) => {
                            self.status = format!("磁盘思维导图格式无效，本地编辑已保留：{error}")
                        }
                    }
                    return false;
                }
                Err(error) => {
                    self.status = format!("保存失败：文件已移动、删除或不可读：{error}");
                    return false;
                }
                _ => {}
            }
        }
        if !state.has_unsaved_changes() && !force {
            return true;
        }
        let result = state.serialized().and_then(|raw| {
            FileService::new().write_file_safe(&*path, &raw)?;
            Ok(raw)
        });
        match result {
            Ok(raw) => {
                state.raw = raw.clone();
                state.saved_document = state.document.clone();
                if let Some(workspace) = &self.workspace {
                    workspace.git.mark_write(path.clone());
                }
                self.sync_clean_navigation_copies(index, &raw);
                true
            }
            Err(error) => {
                self.status = format!("保存思维导图失败：{error}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
