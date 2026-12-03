//! 在子选择器展开期间保持 AI 助手齿轮设置弹层处于打开状态。
use super::*;

impl App {
    pub(super) fn assistant_picker_matches(&self, hit: assistant::Hit) -> bool {
        self.overlays.menu.as_ref().is_some_and(|menu| {
            menu.items.iter().any(|item| match hit {
                assistant::Hit::ProviderSettings => item.action == MenuAction::AddCodexProvider,
                assistant::Hit::AgentPicker => matches!(
                    item.action,
                    MenuAction::SelectAgent(_) | MenuAction::OpenAgentDefinitions
                ),
                _ => false,
            })
        })
    }
    pub(super) fn open_assistant_picker(&mut self, items: Vec<MenuItem<MenuAction>>, anchor: Rect) {
        let viewport = self.renderer.viewport();
        self.overlays.menu = Some(
            match self.ai.layout.gear_menu.filter(|_| self.ai.panel.show_gear) {
                Some(parent) => Menu::open_beside(items, parent, anchor, viewport),
                None => Menu::open_anchored(items, anchor, viewport),
            },
        );
    }

    pub(super) fn assistant_gear_child_open(&self) -> bool {
        self.ai.panel.show_gear
            && self.overlays.menu.as_ref().is_some_and(|menu| {
                menu.items.iter().any(|item| {
                    matches!(
                        item.action,
                        MenuAction::AddCodexProvider
                            | MenuAction::SelectAgent(_)
                            | MenuAction::OpenAgentDefinitions
                    )
                })
            })
    }

    /// Only the visible gear and its trigger can receive clicks through a
    /// child menu. Other content remains blocked until the menu is dismissed.
    pub(super) fn assistant_gear_parent_hit(&self, x: f32, y: f32) -> bool {
        self.assistant_gear_child_open()
            && (self
                .ai
                .layout
                .gear_menu
                .is_some_and(|rect| rect.contains(x, y))
                || self
                    .ai
                    .layout
                    .rect_of(assistant::Hit::Settings)
                    .is_some_and(|rect| rect.contains(x, y)))
    }

    /// 菜单归最初打开齿轮的键盘表面。绘制和子菜单悬停可暂时切到
    /// 另一个控制器；读取真实父层时不改变用户的表面或输入焦点。
    pub(super) fn assistant_menu_gear_rect(&mut self) -> Option<Rect> {
        self.overlays.menu.as_ref()?;
        let previous = self.ai_current_surface();
        self.ai_activate_surface(self.ai_surfaces.focused);
        let gear = self
            .ai
            .layout
            .gear_menu
            .filter(|_| self.assistant_gear_child_open());
        if let Some(parent) = gear {
            let hit = if self.assistant_picker_matches(assistant::Hit::ProviderSettings) {
                assistant::Hit::ProviderSettings
            } else {
                assistant::Hit::AgentPicker
            };
            if let Some(anchor) = self.ai.layout.rect_of(hit) {
                let viewport = self.renderer.viewport();
                if let Some(menu) = self.overlays.menu.as_mut() {
                    menu.reanchor_beside(parent, anchor, viewport);
                }
            }
        }
        self.ai_activate_surface(previous);
        gear
    }

    /// 通用视口约束会重新定位子菜单。助手菜单在每次重布局后继续
    /// 避开可交互的齿轮父层，所有已打开的分支共用同一规则。
    pub(super) fn avoid_assistant_gear_submenus(
        menu: &mut Menu<MenuAction>,
        gear: Rect,
        viewport: Rect,
    ) {
        menu.avoid_overlap(gear, viewport);
    }

    pub(super) fn assistant_gear_scrollbar_dragging(&self) -> bool {
        self.ai.panel.show_gear
            && !self.ai.panel.show_conversations
            && self
                .ai
                .panel
                .gear_menu_state
                .as_ref()
                .or(self.ai.layout.gear_actions.as_ref())
                .is_some_and(Menu::is_scrollbar_dragging)
    }

    fn assistant_gear_menu_mut(&mut self) -> Option<&mut Menu<assistant::Hit>> {
        if !self.ai.panel.show_gear || self.ai.panel.show_conversations {
            return None;
        }
        if self.ai.panel.gear_menu_state.is_none() {
            self.ai.panel.gear_menu_state = self.ai.layout.gear_actions.clone();
        }
        self.ai.panel.gear_menu_state.as_mut()
    }

    fn assistant_gear_menu_changed(&mut self) {
        self.ai.layout.gear_actions = self.ai.panel.gear_menu_state.clone();
        self.ai.panel.hover_hit = None;
        self.cancel_menu_hover();
        if self.assistant_gear_child_open() {
            self.overlays.menu = None;
        }
    }

    pub(super) fn scroll_assistant_gear_menu(&mut self, x: f32, y: f32, delta: f32) -> bool {
        let used = self
            .assistant_gear_menu_mut()
            .is_some_and(|menu| menu.scroll_at(x, y, delta));
        if used {
            self.assistant_gear_menu_changed();
        }
        used
    }

    pub(super) fn begin_assistant_gear_scrollbar_drag(&mut self, x: f32, y: f32) -> bool {
        let used = self
            .assistant_gear_menu_mut()
            .is_some_and(|menu| menu.begin_scrollbar_drag(x, y));
        if used {
            self.assistant_gear_menu_changed();
        }
        used
    }

    pub(super) fn move_assistant_gear_scrollbar(&mut self, x: f32, y: f32) -> bool {
        if !self.assistant_gear_scrollbar_dragging() {
            return false;
        }
        if let Some(menu) = self.assistant_gear_menu_mut() {
            menu.pointer_move(x, y);
        }
        self.assistant_gear_menu_changed();
        true
    }

    pub(super) fn end_assistant_gear_scrollbar_drag(&mut self) {
        if let Some(menu) = self.ai.panel.gear_menu_state.as_mut() {
            menu.end_scrollbar_drag();
        }
        if let Some(menu) = self.ai.layout.gear_actions.as_mut() {
            menu.end_scrollbar_drag();
        }
    }

    pub(super) fn assistant_gear_key(&mut self, hwnd: HWND, key: u16) -> bool {
        if self.overlays.menu.is_some() || !matches!(key, 0x1b | 0x26 | 0x28 | 0x0d | 0x27) {
            return false;
        }
        let previous = self.ai_current_surface();
        self.ai_activate_surface(self.ai_surfaces.focused);
        if !self.ai.panel.show_gear || self.ai.panel.show_conversations {
            self.ai_activate_surface(previous);
            return false;
        }
        self.cancel_menu_hover();
        let hover = self.ai.panel.hover_hit;
        if let Some(menu) = self.assistant_gear_menu_mut() {
            menu.hover = menu
                .items
                .iter()
                .position(|item| !item.disabled && Some(item.action) == hover);
        }
        if key == 0x1b {
            self.ai.panel.show_gear = false;
        } else if key == 0x26 || key == 0x28 {
            let selected = self.assistant_gear_menu_mut().and_then(|menu| {
                menu.move_selection(if key == 0x26 { -1 } else { 1 });
                menu.hover
                    .and_then(|index| menu.items.get(index))
                    .map(|item| item.action)
            });
            self.ai.panel.hover_hit = selected;
            self.ai.layout.gear_actions = self.ai.panel.gear_menu_state.clone();
        } else {
            let selected = self
                .assistant_gear_menu_mut()
                .and_then(|menu| {
                    let index = menu.hover?;
                    let item = menu.items.get(index)?;
                    if item.disabled || (key == 0x27 && !item.has_submenu) {
                        return None;
                    }
                    menu.item_rect(index)
                        .map(|rect| rect.intersect(&menu.list_rect()))
                })
                .filter(|rect| !rect.is_empty());
            self.ai.layout.gear_actions = self.ai.panel.gear_menu_state.clone();
            if let Some(rect) = selected {
                self.on_assistant_click_routed(
                    hwnd,
                    (rect.left + rect.right) / 2.0,
                    (rect.top + rect.bottom) / 2.0,
                );
            }
        }
        self.ai_activate_surface(previous);
        true
    }

    pub(super) fn open_cli_choice_menu(
        &mut self,
        items: Vec<MenuItem<MenuAction>>,
        action: MenuAction,
        search: Option<&str>,
    ) {
        // Direct callers (including offline previews) can reuse an already
        // visible provider menu, just like pointer and keyboard activation.
        let target = self.overlays.menu_submenu_target.or_else(|| {
            self.overlays
                .menu
                .as_ref()
                .filter(|menu| {
                    menu.items
                        .iter()
                        .any(|item| item.action == MenuAction::AddCodexProvider)
                })
                .and_then(|menu| {
                    menu.items
                        .iter()
                        .position(|item| item.action == action && !item.disabled)
                        .map(|index| (0, index))
                })
        });
        let viewport = self.renderer.viewport();
        let gear = self.assistant_menu_gear_rect();
        if let (Some((depth, index)), Some(menu)) = (target, self.overlays.menu.as_mut()) {
            if let Some(placeholder) = search {
                menu.open_searchable_submenu_at(depth, index, items, viewport, placeholder);
            } else {
                menu.open_submenu_at(depth, index, items, viewport);
            }
            if let Some(gear) = gear {
                Self::avoid_assistant_gear_submenus(menu, gear, viewport);
            }
            return;
        }
        let anchor = self.cli_menu_anchor();
        self.overlays.menu = Some(if let Some(placeholder) = search {
            Menu::open_searchable_anchored(items, anchor, viewport, placeholder)
        } else {
            Menu::open_anchored(items, anchor, viewport)
        });
    }
}
