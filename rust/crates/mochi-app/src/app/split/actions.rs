use super::*;

impl App {
    pub(in crate::app) fn workspace_current_tab(&self) -> Option<u64> {
        if self.state.view == WorkspaceView::MochiAi {
            Some(AI_TAB)
        } else {
            self.shell.active_tab_id()
        }
    }
    pub(in crate::app) fn open_workspace_pane_menu(&mut self, pane: PaneId, x: f32, y: f32) {
        if !self.focus_workspace_pane(pane) {
            return;
        }
        let multiple = self.split.layout.pane_ids().len() > 1;
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.workspace.split.right"),
                MenuAction::WorkspaceSplit(SplitDirection::Right),
            )
            .shortcut("Ctrl+Alt+→"),
            MenuItem::new(
                mochi_i18n::text("app.workspace.split.down"),
                MenuAction::WorkspaceSplit(SplitDirection::Down),
            )
            .shortcut("Ctrl+Alt+↓"),
            MenuItem::new(
                mochi_i18n::text("app.workspace.split.left"),
                MenuAction::WorkspaceSplit(SplitDirection::Left),
            ),
            MenuItem::new(
                mochi_i18n::text("app.workspace.split.up"),
                MenuAction::WorkspaceSplit(SplitDirection::Up),
            ),
        ];
        if self.has_mochi_ai() {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.workspace.open_ai_below"),
                    MenuAction::WorkspaceAi,
                )
                .separated(),
            );
        }
        let can_move_window = self.active_tab_index_for_window_move().is_some()
            || self.state.view == WorkspaceView::MochiAi;
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.workspace.next_pane"),
                MenuAction::WorkspaceNext,
            )
            .shortcut("F6")
            .disabled(!multiple),
            MenuItem::new(
                mochi_i18n::text("app.workspace.move_tab_next_pane"),
                MenuAction::WorkspaceMoveTab,
            )
            .disabled(!multiple || self.workspace_current_tab().is_none()),
            MenuItem::new(
                mochi_i18n::text("app.workspace.close_pane_keep_tabs"),
                MenuAction::WorkspaceClose,
            )
            .shortcut("Ctrl+Alt+W")
            .disabled(!multiple)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.window.new_independent_window"),
                MenuAction::NewWindow(None, false),
            )
            .icon(Icon::APP_WINDOW)
            .shortcut("Ctrl+Shift+N")
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.window.move_active_tab_to_new_window"),
                MenuAction::MoveActiveTabToNewWindow,
            )
            .icon(Icon::EXTERNAL_LINK)
            .disabled(!can_move_window),
            MenuItem::new(
                mochi_i18n::text("app.window.move_active_tab_to_other_window"),
                MenuAction::MoveActiveTabToWindowMenu,
            )
            .icon(Icon::APP_WINDOW)
            .disabled(!can_move_window),
            MenuItem::new(
                mochi_i18n::text("app.menu.switch_window"),
                MenuAction::SwitchWindowMenu,
            )
            .icon(Icon::APP_WINDOW),
        ]);
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
    }
    pub(in crate::app) fn split_workspace_ai(&mut self) {
        // Workspace panes share the AI page; the companion keeps its own controller.
        self.ai_focus_surface(ai_surfaces::Surface::Page);
        let existing = self
            .split
            .layout
            .panes()
            .iter()
            .find(|p| p.tabs().contains(&AI_TAB))
            .map(|p| p.id());
        if let Some(id) = existing {
            self.select_workspace_tab(id, AI_TAB);
            return;
        }
        self.split_workspace(SplitDirection::Down, Some(AI_TAB));
    }
    pub(in crate::app) fn focus_workspace_ai(&mut self) -> bool {
        if self.split.layout.pane_ids().len() < 2 {
            return false;
        }
        let id = self
            .split
            .layout
            .panes()
            .iter()
            .find(|p| p.tabs().contains(&AI_TAB))
            .map(|p| p.id());
        if let Some(id) = id {
            self.ai_focus_surface(ai_surfaces::Surface::Page);
            self.select_workspace_tab(id, AI_TAB);
            self.focus = Focus::AiInput;
            return true;
        }
        false
    }
    pub(in crate::app) fn move_workspace_tab_next(&mut self) {
        let ids = self.split.layout.pane_ids();
        if ids.len() < 2 {
            return;
        }
        let from = self.split.layout.focused_pane;
        let Some(tab) = self.workspace_current_tab() else {
            return;
        };
        if !self.commit_title()
            || !self.commit_table_cell()
            || !self.commit_active_mindmap_inline_edit()
        {
            return;
        }
        let _ = self.commit_property_chip();
        self.deactivate_active_linked_base();
        let i = ids.iter().position(|id| *id == from).unwrap_or(0);
        let to = ids[(i + 1) % ids.len()];
        let is_pinned = tab != AI_TAB
            && self
                .shell
                .tab_index_by_id(tab)
                .is_some_and(|idx| self.shell.tabs()[idx].pinned);
        let dest_pinned_count = self
            .split
            .layout
            .pane(to)
            .map(|p| {
                p.tabs()
                    .iter()
                    .filter(|&&id| {
                        id != tab
                            && id != AI_TAB
                            && self
                                .shell
                                .tab_index_by_id(id)
                                .is_some_and(|idx| self.shell.tabs()[idx].pinned)
                    })
                    .count()
            })
            .unwrap_or(0);
        self.stash_pane(from, true);
        let (moved_view, moved_lens) = self
            .split
            .panes
            .get_mut(&from)
            .map(|pane| (pane.views.remove(&tab), pane.doc_lenses.tabs.remove(&tab)))
            .unwrap_or((None, None));
        if self
            .split
            .layout
            .pane(to)
            .is_some_and(|p| p.tabs().contains(&tab))
        {
            let _ = self.split.layout.remove_tab(from, tab);
            if is_pinned {
                let _ = self.split.layout.reorder_tab(to, tab, dest_pinned_count);
            }
        } else {
            let insert_at = if is_pinned {
                dest_pinned_count
            } else {
                usize::MAX
            };
            let _ = self.split.layout.move_tab(tab, from, to, insert_at);
        }
        let _ = self.split.layout.select_tab(to, tab);
        if let Some(view) = moved_view {
            self.split
                .panes
                .entry(to)
                .or_default()
                .views
                .entry(tab)
                .or_insert(view);
        }
        if let Some(lens_state) = moved_lens {
            self.split
                .panes
                .entry(to)
                .or_default()
                .doc_lenses
                .tabs
                .entry(tab)
                .or_insert(lens_state);
        }
        let _ = self.split.layout.focus(to);
        self.load_pane(to, true);
        self.sync_state();
        self.persist_workspace_layout();
    }
    pub(in crate::app) fn workspace_context_menu(&mut self, x: f32, y: f32) -> bool {
        if !self.workspace_panes_visible() {
            return false;
        }
        let Some(g) = self
            .split
            .geometry
            .panes
            .iter()
            .find(|g| g.rect.contains(x, y))
            .copied()
        else {
            return false;
        };
        if !self.focus_workspace_pane(g.pane) {
            return true;
        }
        if y <= g.rect.y + HEADER_HEIGHT {
            let tab = self
                .split
                .tabs
                .iter()
                .find(|(id, _, r, _)| *id == g.pane && r.contains(x, y))
                .map(|(_, tab, _, _)| *tab);
            if let Some(tab) = tab.filter(|tab| *tab != AI_TAB) {
                self.select_workspace_tab(g.pane, tab);
                if let Some(index) = self.shell.tab_index_by_id(tab) {
                    let mut items = self.tab_context_menu_items(index);
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.workspace.split.down"),
                            MenuAction::WorkspaceSplit(SplitDirection::Down),
                        )
                        .separated(),
                    );
                    if self.has_mochi_ai() {
                        items.push(MenuItem::new(
                            mochi_i18n::text("app.workspace.open_ai_below"),
                            MenuAction::WorkspaceAi,
                        ));
                    }
                    items.push(MenuItem::new(
                        mochi_i18n::text("app.workspace.move_tab_next_pane_short"),
                        MenuAction::WorkspaceMoveTab,
                    ));
                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                }
            } else {
                self.open_workspace_pane_menu(g.pane, x, y);
            }
            return true;
        }
        false
    }
    pub(in crate::app) fn workspace_toolbar_bottom(&self) -> f32 {
        self.split
            .panes
            .values()
            .map(|p| p.toolbar.bottom)
            .fold(self.toolbar_area.bottom, f32::max)
    }
    pub(in crate::app) fn workspace_divider_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        if !self.workspace_panes_visible() {
            return None;
        }
        let dragging = self.drag.is_some_and(|d| d.target == DragTarget::Split);
        self.split
            .geometry
            .dividers
            .iter()
            .find(|g| {
                if dragging {
                    self.split.divider_drag == Some(g.id)
                } else {
                    g.hit_rect.contains(x, y)
                }
            })
            .map(|g| {
                if g.axis == Axis::Horizontal {
                    windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE
                } else {
                    windows::Win32::UI::WindowsAndMessaging::IDC_SIZENS
                }
            })
    }
    pub(in crate::app) fn workspace_wheel(&mut self, x: f32, y: f32, delta: i16) -> bool {
        self.workspace_wheel_impl(x, y, delta, false)
    }
    pub(in crate::app) fn workspace_horizontal_wheel(
        &mut self,
        x: f32,
        y: f32,
        delta: i16,
    ) -> bool {
        self.workspace_wheel_impl(x, y, delta, true)
    }
    fn workspace_wheel_impl(&mut self, x: f32, y: f32, delta: i16, horizontal: bool) -> bool {
        if self.split.rendering
            || !self.workspace_panes_visible()
            || self
                .ai
                .float
                .is_some_and(|float| float.rect().contains(x, y))
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
            || self.base_detail_open()
        {
            return false;
        }
        if self.workspace_header_wheel(x, y, f32::from(delta) / 120.0 * 120.0) {
            return true;
        }
        let Some(id) = self
            .split
            .geometry
            .panes
            .iter()
            .find(|g| g.rect.contains(x, y))
            .map(|g| g.pane)
        else {
            return false;
        };
        let focus = self.split.layout.focused_pane;
        if id == focus {
            return false;
        }
        self.stash_pane(focus, true);
        let find = self.find.take();
        let title = self.title_editing.take();
        let code_title = self.code_title_editing.take();
        let math = self.math_editing.take();
        let cell = self.table_editing.take();
        let input_focus = self.focus;
        self.load_pane(id, true);
        self.split.rendering = true;
        if horizontal {
            self.on_horizontal_wheel(x, y, delta);
        } else {
            self.on_wheel(x, y, delta);
        }
        self.stash_pane(id, true);
        self.load_pane(focus, true);
        self.split.rendering = false;
        self.find = find;
        self.title_editing = title;
        self.code_title_editing = code_title;
        self.math_editing = math;
        self.table_editing = cell;
        self.focus = input_focus;
        true
    }
    pub(in crate::app) fn workspace_shortcut(
        &mut self,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        if key == 0x1b
            && self
                .drag
                .is_some_and(|d| d.target == DragTarget::WorkspaceTab)
        {
            self.cancel_workspace_tab_drag();
            return true;
        }
        if self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.command.is_some()
            || self.overlays.search.is_some()
            || self.overlays.settings_overlay.is_some()
            || self.base_detail_open()
            || self.overlays.table_picker.is_some()
            || self.overlays.table_borders_popup.is_some()
        {
            return false;
        }
        if !matches!(
            self.state.view,
            WorkspaceView::Editor | WorkspaceView::MochiAi
        ) {
            return false;
        }
        if key == 0x75 && !ctrl && !alt && self.workspace_panes_visible() {
            if self.focus_next_workspace_pane(shift) {
                self.focus = if self.state.view == WorkspaceView::MochiAi {
                    Focus::AiInput
                } else {
                    Focus::Main
                };
                self.editor_engaged = self.file_open();
            }
            return true;
        }
        if ctrl && alt && !shift {
            let direction = match key {
                0x25 => Some(SplitDirection::Left),
                0x27 => Some(SplitDirection::Right),
                0x26 => Some(SplitDirection::Up),
                0x28 => Some(SplitDirection::Down),
                _ => None,
            };
            if let Some(direction) = direction {
                self.split_workspace(direction, self.workspace_current_tab());
                return true;
            }
            if key == 0x57 {
                self.close_split_view();
                return true;
            }
        }
        if ctrl && !alt && self.workspace_panes_visible() {
            let pane = self.split.layout.focused_pane;
            if key == 0x57 && !shift {
                if let Some(tab) = self.workspace_current_tab() {
                    self.close_workspace_tab(pane, tab);
                }
                return true;
            }
            if key == 0x09 {
                let p = self.split.layout.pane(pane).unwrap();
                if !p.tabs().is_empty() {
                    let i = p
                        .tabs()
                        .iter()
                        .position(|id| Some(*id) == p.active_tab())
                        .unwrap_or(0);
                    let tab =
                        p.tabs()[(i + if shift { p.tabs().len() - 1 } else { 1 }) % p.tabs().len()];
                    self.select_workspace_tab(pane, tab);
                }
                return true;
            }
        }
        false
    }
}
