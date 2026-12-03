//! FreeMind 思维导图查看与编辑面板。

use crate::ui::interaction::HitList;
mod chrome;
mod layout;
mod painting;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use layout::content_area;
#[cfg(test)]
pub use layout::hit_reparent_target;
pub use layout::{editing_box_and_input_rect, hit_drop_placement, layout, Layout};
pub use painting::paint;
#[cfg(test)]
pub use state::Viewport;
pub use state::{DropPlacement, ReparentDrag, State};

use super::layout::Rect;

/// 面板上的可交互区域。节点按当前可见 DFS 顺序编号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Surface,
    Toolbar,
    Node(usize),
    NodeLink(usize),
    FoldNode(usize),
    AddChild,
    AddSibling,
    Rename,
    LinkNode,
    Delete,
    ToggleFold,
    Undo,
    Redo,
    ZoomOut,
    ZoomIn,
    ResetZoom,
    FitContent,
}

impl Layout {
    /// 返回最上层的命中区域；节点与按钮覆盖空白画布。
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, hit)| *hit)
    }
}

pub(crate) fn center(rect: Rect) -> (f32, f32) {
    (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    )
}
