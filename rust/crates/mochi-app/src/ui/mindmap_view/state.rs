//! 文档状态、编辑命令、视口和树读取。

use super::super::layout::Rect;
use mochi_core::mindmap::{Element, MindMapDocument};

const MAX_HISTORY: usize = 100;
const MIN_ZOOM: f64 = 0.15;
const MAX_ZOOM: f64 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// 视口中心在思维导图世界坐标中的位置。
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NodeEdit {
    pub path: Vec<usize>,
    pub field: crate::ui::widgets::TextField,
    pub original: String,
}

impl PartialEq for NodeEdit {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.original == other.original
            && self.field.text() == other.field.text()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropPlacement {
    IntoParent(Vec<usize>, Option<mochi_core::mindmap::NodePosition>),
    BeforeNode(Vec<usize>),
    AfterNode(Vec<usize>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReparentDrag {
    pub source_path: Vec<usize>,
    pub start: (f32, f32),
    pub pointer: (f32, f32),
    pub active: bool,
    pub target: Option<DropPlacement>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub document: MindMapDocument,
    /// 文件加载时保存的原始文本，供外部写入冲突检测使用。
    pub raw: String,
    /// 最近一次成功保存的语义快照。
    pub saved_document: MindMapDocument,
    /// 通过子节点序号组成的稳定路径；空路径指向 `<map>` 的首个根节点。
    pub selected: Option<Vec<usize>>,
    pub view: Viewport,
    /// Newly opened maps are fitted once the host knows the actual paint area.
    pub needs_initial_fit: bool,
    /// 空白区域的平移起点，由宿主在 ViewerPan 手势中更新。
    pub dragging: Option<(f32, f32)>,
    /// 正在圆角节点框内原位编辑的状态。
    pub editing: Option<NodeEdit>,
    /// 拖拽节点重挂载父级的手势状态。
    pub reparent_drag: Option<ReparentDrag>,
    pub undo: Vec<MindMapDocument>,
    pub redo: Vec<MindMapDocument>,
}

#[derive(Debug, Clone)]
pub(super) struct TreeNode {
    pub path: Vec<usize>,
    pub title: String,
    pub link: Option<String>,
    pub folded: bool,
    pub child_count: usize,
    pub position: Option<mochi_core::mindmap::NodePosition>,
    pub children: Vec<TreeNode>,
}

impl State {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let document = mochi_core::mindmap::parse(raw)?;
        Ok(Self {
            saved_document: document.clone(),
            document,
            raw: raw.to_owned(),
            selected: Some(Vec::new()),
            view: Viewport::default(),
            needs_initial_fit: true,
            dragging: None,
            editing: None,
            reparent_drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn from_document(document: MindMapDocument) -> Self {
        Self {
            saved_document: document.clone(),
            document,
            raw: String::new(),
            selected: Some(Vec::new()),
            view: Viewport::default(),
            needs_initial_fit: true,
            dragging: None,
            editing: None,
            reparent_drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn serialized(&self) -> anyhow::Result<String> {
        mochi_core::mindmap::serialize(&self.document)
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.document != self.saved_document
    }

    pub fn selected_path(&self) -> Option<&[usize]> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, index: usize) -> bool {
        let Some(path) = visible_paths(&self.document).get(index).cloned() else {
            return false;
        };
        let changed = self.selected.as_ref() != Some(&path);
        self.selected = Some(path);
        changed
    }

    pub fn rename_selected(&mut self, title: String) -> anyhow::Result<bool> {
        let Some(path) = self.selected.clone() else {
            return Ok(false);
        };
        self.change(|doc| doc.set_title(&path, &title))
    }

    pub fn begin_inline_edit(&mut self, select_all: bool) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let Some(node) = self.document.node_at(&path) else {
            return false;
        };
        let original = self
            .document
            .node_title(&path)
            .unwrap_or_else(|| title(node));
        let mut field = crate::ui::widgets::TextField::new("").multiline();
        field.style = super::layout::node_text_style(path.len());
        field.set_text(&original);
        if select_all {
            field.select_all();
        }
        self.editing = Some(NodeEdit {
            path,
            field,
            original,
        });
        true
    }

    pub fn commit_inline_edit(&mut self) -> anyhow::Result<bool> {
        let Some(edit) = self.editing.take() else {
            return Ok(false);
        };
        let shown = edit.field.buffer.display_text().0;
        let trimmed = shown.trim();
        let next_title = if trimmed.is_empty() {
            edit.original.clone()
        } else {
            trimmed.to_owned()
        };
        if next_title == edit.original {
            return Ok(false);
        }
        let path = edit.path;
        self.change(|doc| doc.set_title(&path, &next_title))
    }

    pub fn cancel_inline_edit(&mut self) -> bool {
        self.editing.take().is_some()
    }

    pub fn set_node_link(&mut self, path: &[usize], link: Option<&str>) -> anyhow::Result<bool> {
        let target = path.to_vec();
        self.change(|doc| doc.set_link(&target, link))
    }

    pub fn reparent_node(
        &mut self,
        source: &[usize],
        target_parent: &[usize],
        side: Option<mochi_core::mindmap::NodePosition>,
    ) -> anyhow::Result<bool> {
        let previous = self.document.clone();
        let mut next = previous.clone();
        let new_path = next.reparent_node(source, target_parent, side)?;
        if next == previous {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = Some(new_path);
        Ok(true)
    }

    pub fn apply_drop_placement(
        &mut self,
        source: &[usize],
        placement: DropPlacement,
    ) -> anyhow::Result<bool> {
        match placement {
            DropPlacement::IntoParent(target_parent, side) => {
                self.reparent_node(source, &target_parent, side)
            }
            DropPlacement::BeforeNode(target) => self.move_node_relative(source, &target, false),
            DropPlacement::AfterNode(target) => self.move_node_relative(source, &target, true),
        }
    }

    pub fn move_node_relative(
        &mut self,
        source: &[usize],
        target: &[usize],
        after: bool,
    ) -> anyhow::Result<bool> {
        let previous = self.document.clone();
        let mut next = previous.clone();
        let new_path = next.move_node_relative(source, target, after)?;
        if next == previous {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = Some(new_path);
        Ok(true)
    }

    pub fn move_selected_sibling(&mut self, delta: isize) -> anyhow::Result<bool> {
        let Some(path) = self.selected.clone() else {
            return Ok(false);
        };
        if path.is_empty() {
            return Ok(false);
        }
        let previous = self.document.clone();
        let mut next = previous.clone();
        let new_path = next.move_sibling_by(&path, delta)?;
        if next == previous {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = Some(new_path);
        Ok(true)
    }

    /// 二维空间方向键导航：左右切父子，上下切同侧同级。
    pub fn navigate_spatial(&mut self, area: Rect, key: u16) -> anyhow::Result<bool> {
        let Some(sel_path) = self.selected.clone() else {
            self.selected = Some(Vec::new());
            return Ok(true);
        };
        let mut geom = super::layout::layout(self, area);
        let Some(cur_idx) = geom.nodes.iter().position(|n| n.path == sel_path) else {
            self.selected = Some(Vec::new());
            return Ok(true);
        };
        let cur = geom.nodes[cur_idx].clone();
        let cur_cy = (cur.world_rect.top + cur.world_rect.bottom) * 0.5;

        if cur.depth == 0 {
            if key != 0x25 && key != 0x27 {
                return Ok(false);
            }
            let want_side = if key == 0x27 { 1i8 } else { -1i8 };
            if self.document.node_folded(&[]).unwrap_or(false)
                && !self
                    .document
                    .node_children(&[])
                    .unwrap_or_default()
                    .is_empty()
            {
                self.change(|doc| doc.set_folded(&[], false))?;
                geom = super::layout::layout(self, area);
            }
            if let Some(best) = geom
                .nodes
                .iter()
                .filter(|n| n.depth == 1 && n.side == want_side)
                .min_by(|a, b| {
                    let ay = ((a.world_rect.top + a.world_rect.bottom) * 0.5 - cur_cy).abs();
                    let by = ((b.world_rect.top + b.world_rect.bottom) * 0.5 - cur_cy).abs();
                    ay.total_cmp(&by)
                })
            {
                self.selected = Some(best.path.clone());
                return Ok(true);
            }
            return Ok(false);
        }

        let toward_parent = (cur.side >= 0 && key == 0x25) || (cur.side < 0 && key == 0x27);
        let toward_children = (cur.side >= 0 && key == 0x27) || (cur.side < 0 && key == 0x25);

        if toward_parent {
            let parent = sel_path[..sel_path.len() - 1].to_vec();
            self.selected = Some(parent);
            return Ok(true);
        }
        if toward_children {
            let has_children = !self
                .document
                .node_children(&sel_path)
                .unwrap_or_default()
                .is_empty();
            if !has_children {
                return Ok(false);
            }
            if self.document.node_folded(&sel_path).unwrap_or(false) {
                let p = sel_path.clone();
                self.change(|doc| doc.set_folded(&p, false))?;
                geom = super::layout::layout(self, area);
            }
            if let Some(best) = geom
                .nodes
                .iter()
                .filter(|n| n.parent.as_deref() == Some(sel_path.as_slice()))
                .min_by(|a, b| {
                    let ay = ((a.world_rect.top + a.world_rect.bottom) * 0.5 - cur_cy).abs();
                    let by = ((b.world_rect.top + b.world_rect.bottom) * 0.5 - cur_cy).abs();
                    ay.total_cmp(&by)
                })
            {
                self.selected = Some(best.path.clone());
                return Ok(true);
            }
            return Ok(false);
        }
        if key == 0x26 || key == 0x28 {
            let mut siblings: Vec<_> = geom
                .nodes
                .iter()
                .filter(|n| n.parent == cur.parent && n.side == cur.side)
                .collect();
            siblings.sort_by(|a, b| {
                let ay = (a.world_rect.top + a.world_rect.bottom) * 0.5;
                let by = (b.world_rect.top + b.world_rect.bottom) * 0.5;
                ay.total_cmp(&by)
            });
            if let Some(pos) = siblings.iter().position(|n| n.path == sel_path) {
                let next_pos = if key == 0x26 {
                    pos.checked_sub(1)
                } else if pos + 1 < siblings.len() {
                    Some(pos + 1)
                } else {
                    None
                };
                if let Some(np) = next_pos {
                    self.selected = Some(siblings[np].path.clone());
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn add_child(&mut self) -> anyhow::Result<bool> {
        let Some(parent) = self.selected.clone() else {
            return Ok(false);
        };
        let previous = self.document.clone();
        let mut next = previous.clone();
        let selected = next.add_child(&parent, mochi_i18n::text("surfaces.mindmap.new_node"))?;
        if previous.node_folded(&parent).unwrap_or(false) {
            next.set_folded(&parent, false)?;
        }
        if next == previous {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = Some(selected);
        Ok(true)
    }

    pub fn add_sibling(&mut self) -> anyhow::Result<bool> {
        let Some(path) = self.selected.clone() else {
            return Ok(false);
        };
        if path.is_empty() {
            return Ok(false);
        }
        let previous = self.document.clone();
        let mut next = previous.clone();
        let selected = next.add_sibling(&path, mochi_i18n::text("surfaces.mindmap.new_node"))?;
        if next == previous {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = Some(selected);
        Ok(true)
    }

    pub fn delete_selected(&mut self) -> anyhow::Result<bool> {
        let Some(path) = self.selected.clone() else {
            return Ok(false);
        };
        if path.is_empty() {
            return Ok(false);
        }
        let parent = path[..path.len() - 1].to_vec();
        self.change_select(parent, |doc| doc.remove_node(&path))
    }

    pub fn toggle_fold(&mut self) -> anyhow::Result<bool> {
        let Some(path) = self.selected.clone() else {
            return Ok(false);
        };
        let Some(children) = self.document.node_children(&path) else {
            return Ok(false);
        };
        if children.is_empty() {
            return Ok(false);
        }
        let folded = self.document.node_folded(&path).unwrap_or(false);
        self.change(|doc| doc.set_folded(&path, !folded))
    }

    pub fn undo_redo(&mut self, redo: bool) -> bool {
        self.editing = None;
        let source = if redo { &mut self.redo } else { &mut self.undo };
        let Some(previous) = source.pop() else {
            return false;
        };
        let current = std::mem::replace(&mut self.document, previous);
        if redo {
            self.undo.push(current)
        } else {
            self.redo.push(current)
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|path| self.document.node_at(path).is_none())
        {
            self.selected = None;
        }
        true
    }

    pub fn zoom_at(&mut self, body: Rect, x: f32, y: f32, factor: f64) -> bool {
        if !factor.is_finite() || factor <= 0.0 || body.is_empty() {
            return false;
        }
        self.needs_initial_fit = false;
        let (cx, cy) = crate::ui::mindmap_view::center(body);
        let old_zoom = self.view.zoom;
        let next = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (next - old_zoom).abs() < f64::EPSILON {
            return false;
        }
        let pan_x = crate::ui::zoom::anchored_pan_f64(
            -self.view.x * old_zoom,
            old_zoom,
            next,
            f64::from(x - cx),
        );
        let pan_y = crate::ui::zoom::anchored_pan_f64(
            -self.view.y * old_zoom,
            old_zoom,
            next,
            f64::from(y - cy),
        );
        self.view.zoom = next;
        self.view.x = -pan_x / next;
        self.view.y = -pan_y / next;
        true
    }

    /// dx/dy 是屏幕像素中的拖动距离，拖动内容时相机向反方向移动。
    pub fn pan_by(&mut self, dx: f32, dy: f32) -> bool {
        if !dx.is_finite() || !dy.is_finite() || self.view.zoom <= 0.0 {
            return false;
        }
        self.needs_initial_fit = false;
        self.view.x -= f64::from(dx) / self.view.zoom;
        self.view.y -= f64::from(dy) / self.view.zoom;
        true
    }

    pub fn reset_view(&mut self) -> bool {
        let changed = self.view != Viewport::default();
        self.view = Viewport::default();
        self.needs_initial_fit = false;
        changed
    }

    /// Fits a newly opened map once, after its host provides the real content area.
    pub fn prepare_view(&mut self, body: Rect) -> bool {
        if !self.needs_initial_fit || body.is_empty() {
            return false;
        }
        self.fit_to_content(body)
    }

    pub fn fit_to_content(&mut self, body: Rect) -> bool {
        if body.is_empty() {
            return false;
        }
        self.needs_initial_fit = false;
        let Some(tree) = build_tree(&self.document) else {
            return self.reset_view();
        };
        let nodes = super::layout::world_layout(&tree);
        let Some(first) = nodes.first() else {
            return self.reset_view();
        };
        let mut left = first.world_rect.left;
        let mut top = first.world_rect.top;
        let mut right = first.world_rect.right;
        let mut bottom = first.world_rect.bottom;
        for node in &nodes[1..] {
            left = left.min(node.world_rect.left);
            top = top.min(node.world_rect.top);
            right = right.max(node.world_rect.right);
            bottom = bottom.max(node.world_rect.bottom);
        }
        let width = f64::from((right - left).max(1.0));
        let height = f64::from((bottom - top).max(1.0));
        let content = super::layout::content_area(body);
        self.view.zoom = (f64::from((content.width() - 48.0).max(1.0)) / width)
            .min(f64::from((content.height() - 48.0).max(1.0)) / height)
            .clamp(MIN_ZOOM, 1.0);
        let (cx, cy) = super::center(body);
        let (visible_x, visible_y) = super::center(content);
        self.view.x = f64::from((left + right) / 2.0) - f64::from(visible_x - cx) / self.view.zoom;
        self.view.y = f64::from((top + bottom) / 2.0) - f64::from(visible_y - cy) / self.view.zoom;
        true
    }

    fn change<F>(&mut self, operation: F) -> anyhow::Result<bool>
    where
        F: FnOnce(&mut MindMapDocument) -> anyhow::Result<()>,
    {
        let previous = self.document.clone();
        let mut next = previous.clone();
        operation(&mut next)?;
        if previous == next {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        Ok(true)
    }

    fn change_select<F>(&mut self, selected: Vec<usize>, operation: F) -> anyhow::Result<bool>
    where
        F: FnOnce(&mut MindMapDocument) -> anyhow::Result<()>,
    {
        let previous = self.document.clone();
        let mut next = previous.clone();
        operation(&mut next)?;
        if previous == next {
            return Ok(false);
        }
        self.document = next;
        self.record(previous);
        self.selected = self.document.node_at(&selected).map(|_| selected);
        Ok(true)
    }

    fn record(&mut self, previous: MindMapDocument) {
        if self.undo.len() == MAX_HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(previous);
        self.redo.clear();
    }
}

pub(super) fn build_tree(document: &MindMapDocument) -> Option<TreeNode> {
    node_tree(document, None, Vec::new())
}

pub(super) fn build_tree_with_edit(
    document: &MindMapDocument,
    editing: Option<&NodeEdit>,
) -> Option<TreeNode> {
    node_tree(document, editing, Vec::new())
}

fn node_tree(
    document: &MindMapDocument,
    editing: Option<&NodeEdit>,
    path: Vec<usize>,
) -> Option<TreeNode> {
    let node = document.node_at(&path)?;
    let folded = document.node_folded(&path).unwrap_or(false);
    let child_paths = document.node_children(&path).unwrap_or_default();
    let children = if folded {
        Vec::new()
    } else {
        child_paths
            .iter()
            .cloned()
            .filter_map(|child_path| node_tree(document, editing, child_path))
            .collect()
    };
    let is_editing = editing.is_some_and(|e| e.path == path);
    let title = if let Some(edit) = editing.filter(|e| e.path == path) {
        let (shown, _) = edit.field.buffer.display_text();
        if shown.is_empty() {
            " ".to_owned()
        } else {
            shown.into_owned()
        }
    } else {
        document.node_title(&path).unwrap_or_else(|| title(node))
    };
    let link = (!is_editing)
        .then(|| document.node_link(&path).map(str::to_owned))
        .flatten();
    Some(TreeNode {
        position: document.node_position(&path),
        path,
        title,
        link,
        folded,
        child_count: child_paths.len(),
        children,
    })
}

fn visible_paths(document: &MindMapDocument) -> Vec<Vec<usize>> {
    fn append(document: &MindMapDocument, path: Vec<usize>, into: &mut Vec<Vec<usize>>) {
        if document.node_at(&path).is_none() {
            return;
        }
        into.push(path.clone());
        if document.node_folded(&path).unwrap_or(false) {
            return;
        }
        for child in document.node_children(&path).unwrap_or_default() {
            append(document, child, into);
        }
    }
    let mut paths = Vec::new();
    append(document, Vec::new(), &mut paths);
    paths
}

fn title(node: &Element) -> String {
    node.attributes
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("TEXT"))
        .map(|(_, title)| title.trim().to_owned())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| mochi_i18n::text("surfaces.mindmap.unnamed_node").into())
}

#[cfg(test)]
mod ime_tests {
    use super::*;

    #[test]
    fn commit_inline_edit_preserves_active_ime_composition_preedit() {
        let (doc, _) = mochi_core::markdown_mindmap::markdown_to_mindmap("根", "# 根\n## 子节点\n");
        let mut state = State::from_document(doc);
        state.selected = Some(vec![0]);
        assert!(state.begin_inline_edit(true));
        state
            .editing
            .as_mut()
            .unwrap()
            .field
            .buffer
            .set_composition("新标题", "新标题".len());
        assert!(state.commit_inline_edit().unwrap());
        assert_eq!(state.document.node_title(&[0]).as_deref(), Some("新标题"));
    }
}
