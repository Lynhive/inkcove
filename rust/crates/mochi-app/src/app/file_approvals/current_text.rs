//! 审批比较必须包含结构化查看器尚未保存的本地内容。
use super::*;

impl App {
    pub(super) fn current_proposal_text(&self, path: &Path) -> Option<String> {
        self.shell
            .tabs()
            .iter()
            .find(|t| t.path().is_some_and(|open| same_approval_paths(open, path)))
            .and_then(|t| match &t.kind {
                TabKind::Viewer {
                    content: viewer::Content::MindMap(state),
                    ..
                } => {
                    if state.has_unsaved_changes() {
                        state.serialized().ok()
                    } else {
                        Some(state.raw.clone())
                    }
                }
                TabKind::Viewer {
                    content: viewer::Content::Base(state),
                    ..
                } => {
                    if state.has_unsaved_changes() {
                        mochi_core::base::serialize_base_document(&state.document).ok()
                    } else {
                        Some(state.saved_raw.clone())
                    }
                }
                _ => t.buffer().map(|buffer| buffer.text().to_owned()),
            })
            .or_else(|| std::fs::read_to_string(path).ok())
    }
}
