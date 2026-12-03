//! FreeMind 思维导图的节点圆角框原位编辑、二维空间导航、拖拽重挂载与 `inkcove://` 文档链接。
use super::*;
use crate::ui::mindmap_view::{self, Hit, ReparentDrag};

#[cfg(test)]
mod tests;

const REPARENT_DRAG_THRESHOLD: f32 = 6.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MindMapMenuAction {
    RenameInline,
    AddChild,
    AddSibling,
    MoveUp,
    MoveDown,
    PickLink,
    PasteLink(String),
    OpenLink(String),
    CopyLink(String),
    ClearLink,
    DeleteNode,
}

impl App {
    pub(super) fn has_active_mindmap(&self) -> bool {
        self.doc_lens_mindmap_active()
            || matches!(self.viewer_tab(), Some((_, viewer::Content::MindMap(_))))
    }

    pub(super) fn active_mindmap_state(&self) -> Option<&mindmap_view::State> {
        if self.doc_lens_mindmap_active() {
            return self.doc_lens_mindmap_state();
        }
        match self.viewer_tab() {
            Some((_, viewer::Content::MindMap(state))) => Some(state),
            _ => None,
        }
    }

    pub(super) fn active_mindmap_state_mut(&mut self) -> Option<&mut mindmap_view::State> {
        if self.doc_lens_mindmap_active() {
            return self.doc_lens_mindmap_state_mut();
        }
        match self.viewer_content_mut() {
            Some(viewer::Content::MindMap(state)) => Some(state),
            _ => None,
        }
    }

    fn persist_active_mindmap_change(&mut self) {
        if self.doc_lens_mindmap_active() {
            self.sync_markdown_from_mindmap_lens();
        } else if !self.shell.save_active() {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                self.shell.status().to_owned(),
            );
        }
    }

    pub(super) fn mindmap_surface_open(&self) -> bool {
        self.state.view == WorkspaceView::Editor
            && !self.has_overlay_modal()
            && !self.desktop_manager_active()
            && self.has_active_mindmap()
    }

    pub(super) fn mindmap_input_active(&self) -> bool {
        self.focus == Focus::Main && self.mindmap_surface_open()
    }

    pub(super) fn active_mindmap_inline_field_mut(&mut self) -> Option<&mut TextField> {
        self.active_mindmap_state_mut()
            .and_then(|state| state.editing.as_mut().map(|e| &mut e.field))
    }

    pub(super) fn mindmap_inline_rects(&self) -> Option<(Rect, Rect)> {
        let state = self.active_mindmap_state()?;
        let layout = mindmap_view::layout(state, self.editor_area);
        mindmap_view::editing_box_and_input_rect(state, &layout)
    }

    pub(super) fn mindmap_inline_input_rect(&self) -> Option<Rect> {
        self.mindmap_inline_rects().map(|(_, input)| input)
    }

    pub(super) fn begin_mindmap_inline_edit(&mut self, select_all: bool) -> bool {
        if !self.commit_active_mindmap_inline_edit() {
            return false;
        }
        let started = self
            .active_mindmap_state_mut()
            .is_some_and(|state| state.begin_inline_edit(select_all));
        if started {
            self.focus = Focus::MindMapNode;
            self.invalidate_main();
        }
        started
    }

    pub(super) fn commit_active_mindmap_inline_edit(&mut self) -> bool {
        let has_editing = self
            .active_mindmap_state()
            .is_some_and(|state| state.editing.is_some());
        if !has_editing {
            if self.focus == Focus::MindMapNode {
                self.focus = Focus::Main;
            }
            return true;
        }
        let result = self
            .active_mindmap_state_mut()
            .map_or(Ok(false), |state| state.commit_inline_edit());
        match result {
            Ok(true) => {
                self.persist_active_mindmap_change();
                if self.focus == Focus::MindMapNode {
                    self.focus = Focus::Main;
                }
                self.invalidate_main();
                true
            }
            Ok(false) => {
                if self.focus == Focus::MindMapNode {
                    self.focus = Focus::Main;
                }
                self.invalidate_main();
                true
            }
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
                );
                false
            }
        }
    }

    pub(super) fn cancel_mindmap_inline_edit(&mut self) {
        if let Some(state) = self.active_mindmap_state_mut() {
            state.cancel_inline_edit();
        }
        if self.focus == Focus::MindMapNode {
            self.focus = Focus::Main;
        }
        self.invalidate_main();
    }

    pub(super) fn mindmap_focused_node_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(has_composition) = self
            .active_mindmap_inline_field_mut()
            .map(|f| f.buffer.composition().is_some())
        else {
            self.focus = Focus::Main;
            return false;
        };
        if key == 0x1b {
            if has_composition {
                if let Some(field) = self.active_mindmap_inline_field_mut() {
                    field.buffer.cancel_composition();
                }
                self.invalidate_main();
                return true;
            }
            self.cancel_mindmap_inline_edit();
            return true;
        }
        if key == 0x0d {
            if has_composition {
                return true;
            }
            if shift || ctrl {
                let rect = self.mindmap_inline_input_rect().unwrap_or_default();
                if let Some(field) = self.active_mindmap_inline_field_mut() {
                    field.buffer.insert("\n");
                    if !rect.is_empty() {
                        field.sync_multiline_scroll(rect);
                    }
                }
                self.invalidate_main();
                return true;
            }
            self.commit_active_mindmap_inline_edit();
            return true;
        }
        if key == 0x09 && !ctrl {
            if self.commit_active_mindmap_inline_edit() {
                self.mindmap_click(if shift {
                    Hit::AddSibling
                } else {
                    Hit::AddChild
                });
            }
            return true;
        }
        let rect = self.mindmap_inline_input_rect().unwrap_or_default();
        let edited = self.active_mindmap_inline_field_mut().is_some_and(|field| {
            match field.multiline_key(rect, key, shift, ctrl) {
                FieldKey::Edited => {
                    if !rect.is_empty() {
                        field.sync_multiline_scroll(rect);
                    }
                    true
                }
                FieldKey::Cancel => false,
                FieldKey::Submit => true,
                FieldKey::Ignored => false,
            }
        });
        if edited {
            self.invalidate_main();
        }
        edited
    }

    pub(super) fn on_mindmap_pointer_down(&mut self, x: f32, y: f32) -> bool {
        if !self.has_active_mindmap() {
            return false;
        }
        if self.focus == Focus::MindMapNode {
            if let Some((box_rect, input_rect)) = self.mindmap_inline_rects() {
                if self.editor_area.contains(x, y) && box_rect.contains(x, y) {
                    if let Some(field) = self.active_mindmap_inline_field_mut() {
                        field.multiline_select(input_rect, x, y, shift_down());
                        field.sync_multiline_scroll(input_rect);
                    }
                    self.drag = Some(Drag {
                        target: DragTarget::MindMapNodeSelect,
                        grab_offset: 0.0,
                    });
                    self.invalidate_main();
                    return true;
                }
            }
            if !self.commit_active_mindmap_inline_edit() {
                return true;
            }
        }

        let editor_area = self.editor_area;
        let (hit, node_link, selected_non_root) = {
            let Some(state) = self.active_mindmap_state() else {
                return false;
            };
            let layout = mindmap_view::layout(state, editor_area);
            let Some(hit) = layout.hit(x, y) else {
                return true;
            };
            let link = match hit {
                Hit::NodeLink(index) => layout.nodes.get(index).and_then(|n| n.link.clone()),
                _ => None,
            };
            let non_root = match hit {
                Hit::Node(index) => layout
                    .nodes
                    .get(index)
                    .map(|n| n.path.clone())
                    .filter(|path| !path.is_empty()),
                _ => None,
            };
            (hit, link, non_root)
        };

        match hit {
            Hit::NodeLink(index) => {
                if let Some(state) = self.active_mindmap_state_mut() {
                    state.select(index);
                }
                self.focus = Focus::Main;
                self.invalidate_main();
                if let Some(url) = node_link {
                    self.open_link(&url);
                }
            }
            Hit::LinkNode => {
                self.open_mindmap_link_picker();
            }
            Hit::Node(index) => {
                self.mindmap_click(Hit::Node(index));
                if let Some(source_path) = selected_non_root {
                    if let Some(state) = self.active_mindmap_state_mut() {
                        state.reparent_drag = Some(ReparentDrag {
                            source_path,
                            start: (x, y),
                            pointer: (x, y),
                            active: false,
                            target: None,
                        });
                        self.drag = Some(Drag {
                            target: DragTarget::MindMapNodeDrag,
                            grab_offset: 0.0,
                        });
                    }
                }
            }
            Hit::Surface => {
                self.mindmap_click(Hit::Surface);
                if let Some(state) = self.active_mindmap_state_mut() {
                    state.dragging = Some((x, y));
                    self.drag = Some(Drag {
                        target: DragTarget::ViewerPan,
                        grab_offset: 0.0,
                    });
                }
            }
            other => self.mindmap_click(other),
        }
        true
    }

    pub(super) fn drag_mindmap_node_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(rect) = self.mindmap_inline_input_rect() else {
            return false;
        };
        let Some(field) = self.active_mindmap_inline_field_mut() else {
            return false;
        };
        field.multiline_select(rect, x, y, true);
        field.sync_multiline_scroll(rect);
        self.invalidate_main();
        true
    }

    pub(super) fn update_mindmap_reparent_drag(&mut self, x: f32, y: f32) -> bool {
        let area = self.editor_area;
        let Some(state) = self.active_mindmap_state_mut() else {
            return false;
        };
        let Some(mut drag) = state.reparent_drag.take() else {
            return false;
        };
        drag.pointer = (x, y);
        if !drag.active && (x - drag.start.0).hypot(y - drag.start.1) >= REPARENT_DRAG_THRESHOLD {
            drag.active = true;
        }
        if drag.active {
            let layout = mindmap_view::layout(state, area);
            drag.target = mindmap_view::hit_drop_placement(&layout, state, &drag.source_path, x, y);
        }
        let active = drag.active;
        state.reparent_drag = Some(drag);
        if active {
            self.invalidate_main();
        }
        active
    }

    pub(super) fn finish_mindmap_reparent_drag(&mut self) {
        let outcome = {
            let Some(state) = self.active_mindmap_state_mut() else {
                return;
            };
            let Some(drag) = state.reparent_drag.take() else {
                return;
            };
            if !drag.active {
                return;
            }
            drag.target
                .map(|placement| state.apply_drop_placement(&drag.source_path, placement))
        };
        match outcome {
            Some(Ok(true)) => {
                self.persist_active_mindmap_change();
                self.reveal_mindmap_selection();
            }
            Some(Err(error)) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
                );
            }
            _ => {}
        }
        self.invalidate_main();
    }

    pub(super) fn cancel_mindmap_reparent_drag(&mut self) -> bool {
        let cancelled = self
            .active_mindmap_state_mut()
            .is_some_and(|state| state.reparent_drag.take().is_some());
        if cancelled {
            if self.drag.map(|d| d.target) == Some(DragTarget::MindMapNodeDrag) {
                self.drag = None;
            }
            self.invalidate_main();
        }
        cancelled
    }

    pub(super) fn mindmap_cursor(&self, x: f32, y: f32) -> Option<windows::core::PCWSTR> {
        use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, IDC_IBEAM, IDC_SIZEALL};
        let state = self.active_mindmap_state()?;
        if state.reparent_drag.as_ref().is_some_and(|d| d.active) {
            return Some(IDC_SIZEALL);
        }
        let layout = mindmap_view::layout(state, self.editor_area);
        if self.focus == Focus::MindMapNode {
            if let Some((box_rect, _)) = mindmap_view::editing_box_and_input_rect(state, &layout) {
                if box_rect.contains(x, y) {
                    return Some(IDC_IBEAM);
                }
            }
        }
        match layout.hit(x, y)? {
            Hit::Surface | Hit::Toolbar => None,
            Hit::Node(_) => None,
            _ => Some(IDC_HAND),
        }
    }

    pub(super) fn mindmap_click(&mut self, hit: Hit) {
        if !self.commit_active_mindmap_inline_edit() {
            return;
        }
        self.focus = Focus::Main;
        if hit == Hit::Rename {
            self.begin_mindmap_inline_edit(true);
            return;
        }
        if hit == Hit::LinkNode {
            self.open_mindmap_link_picker();
            return;
        }
        let area = if self.doc_lens_mindmap_active() || self.viewer_layout.body.is_empty() {
            self.editor_area
        } else {
            self.viewer_layout.body
        };
        let mut open_url = None;
        let result = {
            let Some(state) = self.active_mindmap_state_mut() else {
                return;
            };
            match hit {
                Hit::AddChild => state.add_child(),
                Hit::AddSibling => {
                    if state.selected_path() == Some(&[][..]) {
                        state.add_child()
                    } else {
                        state.add_sibling()
                    }
                }
                Hit::Delete => state.delete_selected(),
                Hit::ToggleFold => state.toggle_fold(),
                Hit::Undo => Ok(state.undo_redo(false)),
                Hit::Redo => Ok(state.undo_redo(true)),
                Hit::Node(index) => {
                    state.select(index);
                    Ok(false)
                }
                Hit::NodeLink(index) => {
                    state.select(index);
                    let layout = mindmap_view::layout(state, area);
                    open_url = layout.nodes.get(index).and_then(|n| n.link.clone());
                    Ok(false)
                }
                Hit::FoldNode(index) => {
                    state.select(index);
                    state.toggle_fold()
                }
                Hit::ZoomIn | Hit::ZoomOut => {
                    state.zoom_at(
                        area,
                        (area.left + area.right) / 2.0,
                        (area.top + area.bottom) / 2.0,
                        if hit == Hit::ZoomIn { 1.2 } else { 1.0 / 1.2 },
                    );
                    Ok(false)
                }
                Hit::ResetZoom => {
                    state.reset_view();
                    Ok(false)
                }
                Hit::FitContent => {
                    state.fit_to_content(area);
                    Ok(false)
                }
                Hit::Surface | Hit::Toolbar | Hit::Rename | Hit::LinkNode => Ok(false),
            }
        };
        let changed = matches!(result, Ok(true));
        match result {
            Ok(true) => self.persist_active_mindmap_change(),
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
            ),
            _ => {}
        }
        self.invalidate_main();
        if let Some(url) = open_url {
            self.open_link(&url);
            return;
        }
        if changed && matches!(hit, Hit::AddChild | Hit::AddSibling) {
            self.reveal_mindmap_selection();
            self.begin_mindmap_inline_edit(true);
        }
    }

    pub(super) fn mindmap_move_sibling(&mut self, delta: isize) -> bool {
        if !self.mindmap_surface_open() || !self.commit_active_mindmap_inline_edit() {
            return false;
        }
        let result = self
            .active_mindmap_state_mut()
            .map_or(Ok(false), |state| state.move_selected_sibling(delta));
        match result {
            Ok(true) => {
                self.persist_active_mindmap_change();
                self.reveal_mindmap_selection();
                self.invalidate_main();
                true
            }
            Ok(false) => true,
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
                );
                true
            }
        }
    }

    pub(super) fn mindmap_double_click(&mut self, x: f32, y: f32) -> bool {
        if !self.mindmap_surface_open() {
            return false;
        }
        if let Some(state) = self.active_mindmap_state_mut() {
            state.reparent_drag = None;
        }
        self.drag = None;
        if !self.commit_active_mindmap_inline_edit() {
            return true;
        }
        let editor_area = self.editor_area;
        let Some(state) = self.active_mindmap_state() else {
            return false;
        };
        let layout = mindmap_view::layout(state, editor_area);
        let Some(hit) = layout.hit(x, y) else {
            return false;
        };
        match hit {
            Hit::Node(index) => {
                self.mindmap_click(Hit::Node(index));
                self.begin_mindmap_inline_edit(true);
                true
            }
            _ => false,
        }
    }

    pub(super) fn mindmap_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if !self.mindmap_input_active() {
            return false;
        }
        let hit = if ctrl {
            match key {
                0x26 => return self.mindmap_move_sibling(-1),
                0x28 => return self.mindmap_move_sibling(1),
                0x5a => {
                    if shift {
                        Hit::Redo
                    } else {
                        Hit::Undo
                    }
                }
                0x59 => Hit::Redo,
                0xbb | 0x6b => Hit::ZoomIn,
                0xbd | 0x6d => Hit::ZoomOut,
                0x30 => Hit::ResetZoom,
                _ => return false,
            }
        } else {
            match key {
                0x09 | 0x2d => Hit::AddChild,
                0x0d => Hit::AddSibling,
                0x71 => Hit::Rename,
                0x2e => Hit::Delete,
                0x20 => Hit::ToggleFold,
                0x31 if shift => Hit::FitContent,
                0x25..=0x28 => {
                    self.mindmap_navigate(key);
                    return true;
                }
                _ => return false,
            }
        };
        self.mindmap_click(hit);
        true
    }

    fn mindmap_navigate(&mut self, key: u16) {
        let area = self.editor_area;
        let outcome = {
            let Some(state) = self.active_mindmap_state_mut() else {
                return;
            };
            let prev_doc = state.document.clone();
            let res = state.navigate_spatial(area, key);
            let mutated = state.document != prev_doc;
            (res, mutated)
        };
        match outcome {
            (Ok(true), mutated) => {
                if mutated {
                    self.persist_active_mindmap_change();
                }
                self.reveal_mindmap_selection();
                self.invalidate_main();
            }
            (Err(error), _) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
            ),
            _ => {}
        }
    }

    fn reveal_mindmap_selection(&mut self) {
        let area = self.editor_area;
        let Some(state) = self.active_mindmap_state_mut() else {
            return;
        };
        let layout = mindmap_view::layout(state, area);
        let Some(node) = layout
            .nodes
            .iter()
            .find(|node| Some(node.path.as_slice()) == state.selected_path())
        else {
            return;
        };
        let body = mindmap_view::content_area(layout.body);
        let dx = if node.rect.left < body.left + 16.0 {
            body.left + 16.0 - node.rect.left
        } else if node.rect.right > body.right - 16.0 {
            body.right - 16.0 - node.rect.right
        } else {
            0.0
        };
        let dy = if node.rect.top < body.top + 16.0 {
            body.top + 16.0 - node.rect.top
        } else if node.rect.bottom > body.bottom - 16.0 {
            body.bottom - 16.0 - node.rect.bottom
        } else {
            0.0
        };
        state.pan_by(dx, dy);
    }

    pub(super) fn open_mindmap_link_picker(&mut self) {
        if !self.commit_active_mindmap_inline_edit() {
            return;
        }
        let Some((path, viewer::Content::MindMap(state))) = self.viewer_tab() else {
            return;
        };
        let Some(node) = state.selected_path().map(<[usize]>::to_vec) else {
            return;
        };
        let purpose = super::object_picker_host::Purpose::MindMapNode {
            path: path.to_path_buf(),
            node,
        };
        self.open_object_picker(purpose);
    }

    pub(super) fn apply_mindmap_picked_link(
        &mut self,
        path: &Path,
        node: &[usize],
        urls: Vec<String>,
    ) {
        if self.active_file_path().as_deref() != Some(path) {
            return;
        }
        let next_link = urls.first().map(String::as_str);
        self.set_selected_or_path_mindmap_link(node, next_link);
    }

    pub(super) fn set_selected_or_path_mindmap_link(&mut self, node: &[usize], link: Option<&str>) {
        let result = match self.active_mindmap_state_mut() {
            Some(state) => state.set_node_link(node, link),
            None => return,
        };
        match result {
            Ok(true) => {
                self.persist_active_mindmap_change();
                self.invalidate_main();
            }
            Ok(false) => {}
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.mindmap.edit_failed", &[("error", error.to_string())]),
            ),
        }
    }

    pub(super) fn mindmap_catalog_menu_items() -> Vec<MenuItem<MenuAction>> {
        vec![
            MenuItem::new(
                "原位编辑标题",
                MenuAction::MindMapNode(MindMapMenuAction::RenameInline),
            )
            .icon(Icon::PENCIL_LINE),
            MenuItem::new(
                "挂载文档/对象链接…",
                MenuAction::MindMapNode(MindMapMenuAction::PickLink),
            )
            .icon(Icon::LINK2),
        ]
    }

    pub(super) fn open_mindmap_context_menu(&mut self, x: f32, y: f32) -> bool {
        if !self.editor_area.contains(x, y) || !self.has_active_mindmap() {
            return false;
        }
        if !self.commit_active_mindmap_inline_edit() {
            return true;
        }
        let is_standalone_mm = matches!(self.viewer_tab(), Some((_, viewer::Content::MindMap(_))));
        let editor_area = self.editor_area;
        let (index, is_root, current_link) = {
            let Some(state) = self.active_mindmap_state() else {
                return false;
            };
            let layout = mindmap_view::layout(state, editor_area);
            let Some(hit) = layout.hit(x, y) else {
                return false;
            };
            let idx = match hit {
                Hit::Node(index) | Hit::NodeLink(index) => index,
                _ => return false,
            };
            let Some(node) = layout.nodes.get(idx) else {
                return false;
            };
            (
                idx,
                node.path.is_empty(),
                state.document.node_link(&node.path).map(str::to_owned),
            )
        };
        if let Some(state) = self.active_mindmap_state_mut() {
            state.select(index);
        }
        let mut items = vec![
            MenuItem::new(
                "原位编辑标题",
                MenuAction::MindMapNode(MindMapMenuAction::RenameInline),
            )
            .icon(Icon::PENCIL_LINE)
            .shortcut("F2"),
            MenuItem::new(
                mochi_i18n::text("surfaces.mindmap.add_child"),
                MenuAction::MindMapNode(MindMapMenuAction::AddChild),
            )
            .icon(Icon::PLUS)
            .shortcut("Tab"),
        ];
        if !is_root {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("surfaces.mindmap.add_sibling"),
                    MenuAction::MindMapNode(MindMapMenuAction::AddSibling),
                )
                .icon(Icon::GIT_BRANCH)
                .shortcut("Enter"),
            );
            items.push(
                MenuItem::new(
                    "上移同级分支",
                    MenuAction::MindMapNode(MindMapMenuAction::MoveUp),
                )
                .icon(Icon::ARROW_UP)
                .shortcut("Ctrl+↑")
                .separated(),
            );
            items.push(
                MenuItem::new(
                    "下移同级分支",
                    MenuAction::MindMapNode(MindMapMenuAction::MoveDown),
                )
                .icon(Icon::ARROW_DOWN)
                .shortcut("Ctrl+↓"),
            );
        }
        if is_standalone_mm {
            items.push(
                MenuItem::new(
                    "挂载文档/对象链接…",
                    MenuAction::MindMapNode(MindMapMenuAction::PickLink),
                )
                .icon(Icon::LINK2)
                .separated(),
            );
            if let Some(clip) = platform::read_clipboard_text()
                .map(|text| text.trim().to_owned())
                .filter(|text| {
                    !text.contains(['\r', '\n'])
                        && (text.starts_with("inkcove://")
                            || text.starts_with("http://")
                            || text.starts_with("https://"))
                })
            {
                items.push(
                    MenuItem::new(
                        "粘贴剪贴板链接",
                        MenuAction::MindMapNode(MindMapMenuAction::PasteLink(clip)),
                    )
                    .icon(Icon::CLIPBOARD_PASTE),
                );
            }
            if let Some(link) = current_link {
                items.push(
                    MenuItem::new(
                        "打开关联链接",
                        MenuAction::MindMapNode(MindMapMenuAction::OpenLink(link.clone())),
                    )
                    .icon(Icon::EXTERNAL_LINK)
                    .separated(),
                );
                items.push(
                    MenuItem::new(
                        "复制关联链接",
                        MenuAction::MindMapNode(MindMapMenuAction::CopyLink(link)),
                    )
                    .icon(Icon::COPY),
                );
                items.push(
                    MenuItem::new(
                        "移除关联链接",
                        MenuAction::MindMapNode(MindMapMenuAction::ClearLink),
                    )
                    .icon(Icon::UNLINK),
                );
            }
        }
        if !is_root {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("surfaces.mindmap.delete"),
                    MenuAction::MindMapNode(MindMapMenuAction::DeleteNode),
                )
                .icon(Icon::TRASH2)
                .separated()
                .danger(),
            );
        }
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
        self.invalidate_main();
        true
    }

    pub(super) fn run_mindmap_menu_action(&mut self, action: MindMapMenuAction) {
        match action {
            MindMapMenuAction::RenameInline => {
                self.begin_mindmap_inline_edit(true);
            }
            MindMapMenuAction::AddChild => self.mindmap_click(Hit::AddChild),
            MindMapMenuAction::AddSibling => self.mindmap_click(Hit::AddSibling),
            MindMapMenuAction::MoveUp => {
                let _ = self.mindmap_move_sibling(-1);
            }
            MindMapMenuAction::MoveDown => {
                let _ = self.mindmap_move_sibling(1);
            }
            MindMapMenuAction::PickLink => self.open_mindmap_link_picker(),
            MindMapMenuAction::PasteLink(url) => {
                if let Some(path) = self
                    .active_mindmap_state()
                    .and_then(|s| s.selected_path().map(<[usize]>::to_vec))
                {
                    self.set_selected_or_path_mindmap_link(&path, Some(url.as_str()));
                }
            }
            MindMapMenuAction::OpenLink(url) => self.open_link(&url),
            MindMapMenuAction::CopyLink(url) => {
                let _ = platform::copy_to_clipboard(&url);
            }
            MindMapMenuAction::ClearLink => {
                if let Some(path) = self
                    .active_mindmap_state()
                    .and_then(|s| s.selected_path().map(<[usize]>::to_vec))
                {
                    self.set_selected_or_path_mindmap_link(&path, None);
                }
            }
            MindMapMenuAction::DeleteNode => self.mindmap_click(Hit::Delete),
        }
    }
}
