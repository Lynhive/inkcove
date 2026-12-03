//! 菜单悬停仅展开子菜单分支，不直接触发叶子动作。
use super::*;

const OPEN_DELAY: u32 = 180;
const CLOSE_DELAY: u32 = 280;

#[derive(Clone, PartialEq)]
enum Target {
    SidebarTitle {
        rect: Rect,
    },
    SidebarDismiss,
    Item {
        depth: usize,
        index: usize,
        action: MenuAction,
        rect: Rect,
        open: bool,
    },
    Gear {
        hit: assistant::Hit,
        rect: Rect,
        open: bool,
    },
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<Target>,
    pub(super) timer: Option<u32>,
}

impl App {
    pub(super) fn sidebar_scope_menu_open(&self) -> bool {
        self.overlays.menu.as_ref().is_some_and(|menu| {
            !menu.items.is_empty()
                && menu.items.iter().all(|item| {
                    matches!(
                        item.action,
                        MenuAction::LibraryScope(..) | MenuAction::LeaveTreeFolder
                    )
                })
        })
    }

    pub(super) fn cancel_menu_hover(&mut self) {
        self.overlays.menu_hover = State::default();
    }

    fn menu_hover_target(&self, x: f32, y: f32) -> Option<Target> {
        if !self.menu_overlay_unobstructed() || self.drag.is_some() {
            return None;
        }
        // A lower modal cannot expose a covered parent trigger. An existing
        // menu still follows its own, higher position in the shared stack.
        if self.overlays.menu.is_none()
            && (self.automation.panel.is_some() || self.desktop_manager_modal())
        {
            return None;
        }
        if let Some(menu) = self.overlays.menu.as_ref() {
            if menu.is_scrollbar_dragging() {
                return None;
            }
            if self.sidebar_scope_menu_open() {
                // Include the four-pixel gap so entering the popup never flickers.
                let over_title = self
                    .side
                    .layout
                    .rect_of(SidebarHit::Title)
                    .is_some_and(|r| {
                        Rect::new(r.left, r.top, r.right, r.bottom + 4.0).contains(x, y)
                    });
                return if over_title || menu.contains_tree(x, y) {
                    None
                } else {
                    Some(Target::SidebarDismiss)
                };
            }
            if let Some((depth, index)) = menu.hit_path(x, y) {
                let item = Self::menu_action_at(menu, depth, index)?;
                let mut parent = menu;
                for _ in 0..depth {
                    parent = parent.submenu.as_deref()?;
                }
                let open = Self::menu_action_opens_submenu(&item.action);
                if (open && parent.submenu.is_some() && parent.submenu_source_at(0) == Some(index))
                    || (!open && parent.submenu.is_none())
                {
                    return None;
                }
                return Some(Target::Item {
                    depth,
                    index,
                    action: item.action.clone(),
                    rect: parent.item_rect(index)?,
                    open,
                });
            }
            // Padding, the search field and the small gap between menus never
            // dismiss an open branch while the pointer crosses into it.
            if menu.contains_tree(x, y) || !self.assistant_gear_child_open() {
                return None;
            }
        }
        if self.overlays.menu.is_none()
            && self.side.editing.is_none()
            && !self.shell.favorites_selected()
            && self.side.layout.hit(x, y) == Some(SidebarHit::Title)
        {
            return Some(Target::SidebarTitle {
                rect: self.side.layout.rect_of(SidebarHit::Title)?,
            });
        }
        if !self.ai.panel.show_gear || !self.ai.layout.gear_menu.is_some_and(|r| r.contains(x, y)) {
            return None;
        }
        let hit = self.ai.layout.hit(x, y)?;
        let open = matches!(
            hit,
            assistant::Hit::AgentPicker | assistant::Hit::ProviderSettings
        );
        if (open && self.assistant_picker_matches(hit))
            || (!open
                && (!self.assistant_gear_child_open() || hit == assistant::Hit::PopoverInside))
            || (hit == assistant::Hit::AgentPicker && self.ai.panel.is_streaming())
        {
            return None;
        }
        Some(Target::Gear {
            hit,
            rect: self.ai.layout.rect_of(hit)?,
            open,
        })
    }

    pub(super) fn queue_menu_hover(&mut self, x: f32, y: f32) {
        let next = self.menu_hover_target(x, y);
        if next == self.overlays.menu_hover.pending {
            return;
        }
        self.overlays.menu_hover.timer = next.as_ref().map(|target| match target {
            Target::SidebarTitle { .. } => 300,
            Target::SidebarDismiss => 120,
            Target::Item { open: true, .. } | Target::Gear { open: true, .. } => OPEN_DELAY,
            _ => CLOSE_DELAY,
        });
        self.overlays.menu_hover.pending = next;
    }

    pub(super) fn menu_hover_tick(&mut self) {
        let Some(target) = self.overlays.menu_hover.pending.take() else {
            return;
        };
        self.overlays.menu_hover.timer = None;
        let Some((x, y)) = self.window_motion.pointer_pos else {
            return;
        };
        // Revalidate both identity and geometry after keyboard input, async
        // catalog results, scrolling or a different popup opening.
        if self.menu_hover_target(x, y).as_ref() != Some(&target) {
            return;
        }
        match target {
            Target::SidebarTitle { .. } => self.open_sidebar_scope_menu(),
            Target::SidebarDismiss => self.overlays.menu = None,
            Target::Item {
                depth,
                index,
                open: true,
                ..
            } => self.activate_menu_item(depth, index),
            Target::Item { depth, .. } => {
                if let Some(menu) = self.overlays.menu.as_mut() {
                    menu.close_submenu_at(depth);
                }
            }
            Target::Gear { open: true, .. } => {
                self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y)
            }
            Target::Gear { .. } => self.overlays.menu = None,
        }
        self.invalidate_main();
    }

    pub(super) fn sync_menu_branch_hints(menu: &mut Menu<MenuAction>) {
        for item in &mut menu.items {
            item.has_submenu = !item.disabled && Self::menu_action_opens_submenu(&item.action);
            if item.icon.is_none() && item.color.is_none() && !item.hint {
                item.icon = Self::menu_action_icon(&item.action);
            }
        }
        if let Some(child) = menu.submenu.as_deref_mut() {
            Self::sync_menu_branch_hints(child);
        }
    }

    /// Action metadata is shared across every entry point; layout belongs to Menu.
    fn menu_action_icon(action: &MenuAction) -> Option<Icon> {
        Some(match action {
            MenuAction::NewWindow(..)
            | MenuAction::MoveTabToNewWindow(_)
            | MenuAction::MoveActiveTabToNewWindow
            | MenuAction::OpenTab(_) => Icon::EXTERNAL_LINK,
            MenuAction::MoveTabToWindowMenu(_)
            | MenuAction::MoveTabToWindow(..)
            | MenuAction::MoveActiveTabToWindowMenu
            | MenuAction::SwitchWindowMenu
            | MenuAction::ActivateWindow(_) => Icon::APP_WINDOW,
            MenuAction::NewFile(_) | MenuAction::NewSubdocument(_) => Icon::FILE,
            MenuAction::NewFolder(_) => Icon::FOLDER,
            MenuAction::NewMappedFolder(_) => Icon::FOLDER_COG,
            MenuAction::NewLink(_)
            | MenuAction::CopyObjectLink(_)
            | MenuAction::CopyMochiUrl(..) => Icon::LINK,
            MenuAction::EnterTreeFolder(_)
            | MenuAction::LeaveTreeFolder
            | MenuAction::ShowInExplorer(_) => Icon::FOLDER_OPEN,
            MenuAction::Rename(_) | MenuAction::RenamePath(_) => Icon::PENCIL,
            MenuAction::Delete(_) | MenuAction::DeletePath(_) => Icon::TRASH2,
            MenuAction::DuplicateFile(_)
            | MenuAction::CopyPath(_)
            | MenuAction::CopyRelativePath(_)
            | MenuAction::EditorCopy
            | MenuAction::CopyEditorImage(_) => Icon::COPY,
            MenuAction::Refresh | MenuAction::RefreshTab(_) => Icon::REFRESH_CW,
            MenuAction::CloseTab(_) | MenuAction::CloseTabs(..) | MenuAction::WorkspaceClose => {
                Icon::X
            }
            MenuAction::PinTab(_) => Icon::PIN,
            MenuAction::ToggleFavorite(_) => Icon::STAR,
            MenuAction::AgendaAttachDocument(_) => Icon::CALENDAR_DAYS,
            MenuAction::FileToAssistant(_)
            | MenuAction::SelectionToAssistant
            | MenuAction::BaseCellToAssistant(..)
            | MenuAction::WorkspaceAi => Icon::BOT,
            MenuAction::BlockAiMenu | MenuAction::SelectionAi(..) => Icon::SPARKLES,
            MenuAction::QuoteSelectionToCanvas => Icon::KANBAN,
            MenuAction::OpenQuickOpen => Icon::SEARCH,
            MenuAction::WorkflowAction(hit) => match hit {
                crate::ui::workflows::Hit::Rename | crate::ui::workflows::Hit::RenameFolder(_) => {
                    Icon::PENCIL
                }
                crate::ui::workflows::Hit::DeleteFlow
                | crate::ui::workflows::Hit::DeleteWorkflow(..)
                | crate::ui::workflows::Hit::DeleteFolder(_) => Icon::TRASH2,
                crate::ui::workflows::Hit::MoveWorkflow(..)
                | crate::ui::workflows::Hit::NewFolder => Icon::FOLDER,
                crate::ui::workflows::Hit::AttachToAssistant(_) => Icon::BOT,
                _ => return None,
            },
            _ => return None,
        })
    }
}
