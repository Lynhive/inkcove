//! 递归工作区分屏的指针交互与窗格标题栏处理。
use super::*;
use crate::ui::layout::Edges;
use crate::ui::theme;
use crate::workspace_layout::HitTarget;

const TAB_DRAG_THRESHOLD: f32 = 5.0;
const HEADER_TAB_GAP: f32 = 4.0;
const HEADER_CONTROL_WIDTH: f32 = 60.0;
const DROP_EDGE_FRACTION: f32 = 0.23;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaneButton {
    Menu,
    ClosePane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HeaderHover {
    Tab(PaneId, u64),
    TabClose(PaneId, u64),
    TabUnpin(PaneId, u64),
    Button(PaneId, PaneButton),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropZone {
    Center,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DropTarget {
    pane: PaneId,
    zone: DropZone,
}

#[derive(Clone, Debug)]
pub(super) struct TabDrag {
    pane: PaneId,
    tab: u64,
    start_x: f32,
    start_y: f32,
    dragging: bool,
    target: Option<DropTarget>,
}

struct WorkspaceTabFacts {
    title: String,
    dirty: bool,
    pinned: bool,
    preview: bool,
}

impl TabDrag {
    fn new(pane: PaneId, tab: u64, x: f32, y: f32) -> Self {
        Self {
            pane,
            tab,
            start_x: x,
            start_y: y,
            dragging: false,
            target: None,
        }
    }
}

impl App {
    /// Paints the pane's tab strip and controls, then returns the body area.
    pub(in crate::app) fn paint_workspace_header(
        &mut self,
        pane: PaneId,
        area: Rect,
        p: &Palette,
    ) -> Rect {
        let header = Rect::new(
            area.left,
            area.top,
            area.right,
            (area.top + HEADER_HEIGHT).min(area.bottom),
        );
        let body = Rect::new(area.left, header.bottom, area.right, area.bottom);
        if header.is_empty() {
            return body;
        }
        self.split.headers.push((pane, header));
        self.list.rect(header, p.surface_muted);
        self.list.border_bottom(header, p.border);

        let Some((tab_ids, active_tab)) = self
            .split
            .layout
            .pane(pane)
            .map(|state| (state.tabs().to_vec(), state.active_tab()))
        else {
            return body;
        };
        let titles: Vec<_> = tab_ids
            .iter()
            .map(|tab| (*tab, self.workspace_tab_facts(*tab)))
            .collect();
        let widths: Vec<_> = titles
            .iter()
            .map(|(_, facts)| tab_width_for(facts))
            .collect();
        let total_width =
            widths.iter().sum::<f32>() + HEADER_TAB_GAP * widths.len().saturating_sub(1) as f32;
        let tab_region = Rect::new(
            header.left + 4.0,
            header.top + 3.0,
            (header.right - HEADER_CONTROL_WIDTH).max(header.left + 4.0),
            (header.bottom - 3.0).max(header.top + 3.0),
        );
        let max_scroll = (total_width - tab_region.width()).max(0.0);
        let mut scroll = self
            .split
            .tab_scroll
            .get(&pane)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, max_scroll);
        // Reveal a newly selected tab, but let a user scroll away from it until
        // selection or pane width changes. Apply the same logical widths used
        // below for both scrolling and hit geometry.
        let header_state = (active_tab, tab_region.width());
        if self.split.header_active.get(&pane) != Some(&header_state) {
            if let Some(index) = tab_ids.iter().position(|tab| Some(*tab) == active_tab) {
                let start = widths[..index].iter().sum::<f32>() + HEADER_TAB_GAP * index as f32;
                let visible_width = widths[index].min(tab_region.width());
                if start < scroll {
                    scroll = start;
                } else if start + visible_width > scroll + tab_region.width() {
                    scroll = start + visible_width - tab_region.width();
                }
                scroll = scroll.clamp(0.0, max_scroll);
            }
            self.split.header_active.insert(pane, header_state);
        }
        self.split.tab_scroll.insert(pane, scroll);

        if !tab_region.is_empty() {
            self.list.push_clip(tab_region);
            let mut left = tab_region.left - scroll;
            for ((tab, facts), preferred_width) in titles.iter().zip(widths) {
                let width = preferred_width.min(tab_region.width().max(36.0));
                let rect = Rect::new(
                    left,
                    header.top + 3.0,
                    left + width,
                    (header.bottom - 3.0).max(header.top + 3.0),
                );
                let close = Rect::new(
                    (rect.right - 22.0).max(rect.left),
                    rect.top + 2.0,
                    rect.right - 3.0,
                    (rect.bottom - 2.0).max(rect.top + 2.0),
                );
                let hit_rect = rect.intersect(&tab_region);
                let close = if facts.pinned || width < 62.0 {
                    Rect::ZERO
                } else {
                    close.intersect(&tab_region)
                };
                if !hit_rect.is_empty() {
                    let selected = active_tab == Some(*tab);
                    let hovered = matches!(
                        self.split.header_hover,
                        Some(
                            HeaderHover::Tab(owner, id)
                                | HeaderHover::TabClose(owner, id)
                                | HeaderHover::TabUnpin(owner, id)
                        ) if owner == pane && id == *tab
                    );
                    let close_hovered =
                        self.split.header_hover == Some(HeaderHover::TabClose(pane, *tab));
                    let pin_hovered =
                        self.split.header_hover == Some(HeaderHover::TabUnpin(pane, *tab));
                    let selected_bg = p.surface_elevated;
                    if selected {
                        self.list.rounded_rect(rect, 5.0, selected_bg);
                        self.list.rounded_border(rect, 5.0, p.border);
                        let indicator = if self.split.layout.focused_pane == pane {
                            p.accent
                        } else {
                            theme::mix(p.accent, selected_bg, 0.40)
                        };
                        let bar_left = (rect.left + 7.0).min(rect.right);
                        let bar_right = (rect.right - 7.0).max(bar_left);
                        if bar_right > bar_left {
                            self.list.rounded_rect(
                                Rect::new(
                                    bar_left,
                                    (rect.bottom - 2.0).max(rect.top),
                                    bar_right,
                                    rect.bottom,
                                ),
                                1.0,
                                indicator,
                            );
                        }
                    } else if hovered {
                        self.list.rounded_rect(
                            rect,
                            5.0,
                            theme::mix(p.surface_elevated, p.surface_muted, 0.55),
                        );
                    }
                    let marker_left = rect.left + 7.0;
                    let text_left = match (facts.pinned, facts.dirty) {
                        (true, true) => rect.left + 32.0,
                        (true, false) | (false, true) => rect.left + 23.0,
                        (false, false) => rect.left + 8.0,
                    };
                    if facts.pinned {
                        let pin_rect = Rect::new(
                            rect.left + 4.0,
                            rect.top + 2.0,
                            (rect.left + 21.0).min(rect.right),
                            (rect.bottom - 2.0).max(rect.top + 2.0),
                        );
                        let pin_hit = pin_rect.intersect(&tab_region);
                        if pin_hovered && !pin_hit.is_empty() {
                            self.list.rounded_rect(
                                pin_rect.inset(Edges::xy(0.5, 0.5)),
                                5.0,
                                theme::mix(
                                    p.foreground,
                                    if selected {
                                        selected_bg
                                    } else {
                                        p.surface_muted
                                    },
                                    0.10,
                                ),
                            );
                        }
                        self.list.icon_centered(pin_rect, Icon::PIN, 12.0, p.accent);
                        if !pin_hit.is_empty() {
                            self.split.pin_tabs.push((pane, *tab, pin_hit));
                        }
                        if facts.dirty {
                            self.list.icon_centered(
                                Rect::new(
                                    (rect.left + 21.0).min(rect.right),
                                    rect.top + 2.0,
                                    (rect.left + 30.0).min(rect.right),
                                    (rect.bottom - 2.0).max(rect.top + 2.0),
                                ),
                                Icon::CIRCLE,
                                7.0,
                                p.accent,
                            );
                        }
                    } else if facts.dirty {
                        self.list.icon_centered(
                            Rect::new(
                                marker_left,
                                rect.top + 2.0,
                                rect.left + 20.0,
                                rect.bottom - 2.0,
                            ),
                            Icon::CIRCLE,
                            8.0,
                            p.accent,
                        );
                    }
                    let text_right = if facts.pinned {
                        rect.right - 5.0
                    } else {
                        (close.left - 4.0).max(text_left)
                    };
                    let title_rect = Rect::new(text_left, rect.top, text_right, rect.bottom);
                    let title_text = crate::ui::text::ellipsize(
                        &facts.title,
                        TextStyle::Caption,
                        (text_right - text_left).max(0.0),
                    );
                    let title_color = if selected || hovered {
                        p.foreground
                    } else {
                        p.muted
                    };
                    if facts.preview {
                        self.list.text_run(
                            title_rect,
                            title_text,
                            TextStyle::Caption,
                            title_color,
                            crate::ui::draw::Align::Leading,
                            crate::ui::text::Emphasis::Italic,
                        );
                    } else {
                        self.list
                            .text(title_rect, title_text, TextStyle::Caption, title_color);
                    }
                    if !facts.pinned && width >= 62.0 && !close.is_empty() {
                        if close_hovered {
                            self.list.rounded_rect(
                                close.inset(Edges::xy(1.0, 1.0)),
                                6.0,
                                theme::mix(
                                    p.foreground,
                                    if selected {
                                        selected_bg
                                    } else {
                                        p.surface_muted
                                    },
                                    0.09,
                                ),
                            );
                        }
                        self.list.icon_centered(
                            close,
                            Icon::X,
                            12.0,
                            if close_hovered { p.foreground } else { p.muted },
                        );
                    }
                    self.split.tabs.push((pane, *tab, hit_rect, close));
                }
                left += preferred_width + HEADER_TAB_GAP;
            }
            self.list.pop_clip();
        }

        let menu_button = Rect::new(
            header.right - 55.0,
            header.top + 4.0,
            header.right - 31.0,
            (header.bottom - 4.0).max(header.top + 4.0),
        );
        let close_button = Rect::new(
            header.right - 28.0,
            header.top + 4.0,
            header.right - 4.0,
            (header.bottom - 4.0).max(header.top + 4.0),
        );
        let menu_button = menu_button.intersect(&header);
        let close_button = close_button.intersect(&header);
        for (button, rect, icon, size) in [
            (PaneButton::Menu, menu_button, Icon::MORE_HORIZONTAL, 15.0),
            (PaneButton::ClosePane, close_button, Icon::X, 13.0),
        ] {
            let hovered = self.split.header_hover == Some(HeaderHover::Button(pane, button));
            if hovered {
                self.list.rounded_rect(
                    rect.inset(Edges::xy(1.0, 1.0)),
                    6.0,
                    theme::mix(p.foreground, p.surface_muted, 0.09),
                );
            }
            self.list.icon_centered(
                rect,
                icon,
                size,
                if hovered { p.foreground } else { p.muted },
            );
        }
        self.split
            .buttons
            .push((pane, PaneButton::Menu, menu_button));
        self.split
            .buttons
            .push((pane, PaneButton::ClosePane, close_button));
        body
    }

    /// Track hover for pane tabs and their header controls. Global pointer routing
    /// calls this after each content-area move; keeping hit resolution here lets
    /// painting and clicks use the same geometry produced by the header.
    pub(in crate::app) fn workspace_header_pointer_move(&mut self, x: f32, y: f32) -> bool {
        if !self.workspace_panes_visible() {
            let changed = self.split.header_hover.take().is_some();
            return changed;
        }
        let hover = self
            .split
            .headers
            .iter()
            .find(|(_, header)| header.contains(x, y))
            .and_then(|(pane, _)| {
                header_hit_with_pins(
                    *pane,
                    x,
                    y,
                    &self.split.tabs,
                    &self.split.pin_tabs,
                    &self.split.buttons,
                )
            });
        let changed = self.split.header_hover != hover;
        self.split.header_hover = hover;
        changed
    }

    pub(in crate::app) fn clear_workspace_header_hover(&mut self) -> bool {
        self.workspace_header_pointer_move(f32::NEG_INFINITY, f32::NEG_INFINITY)
    }

    pub(in crate::app) fn workspace_header_has_action(&self, x: f32, y: f32) -> bool {
        self.workspace_panes_visible()
            && self.split.headers.iter().any(|(pane, header)| {
                header.contains(x, y)
                    && header_hit_with_pins(
                        *pane,
                        x,
                        y,
                        &self.split.tabs,
                        &self.split.pin_tabs,
                        &self.split.buttons,
                    )
                    .is_some()
            })
    }

    /// 若 `(x, y)` 位于分屏头部：点在普通标签本体（非按钮/关闭/取消固定）返回 `Some(Some(tab_id))`，
    /// 点在头部空白或按钮返回 `Some(None)`，不在任何分屏头部返回 `None`。
    pub(in crate::app) fn split_header_tab_body_at(&self, x: f32, y: f32) -> Option<Option<u64>> {
        if !self.workspace_panes_visible() {
            return None;
        }
        let (pane, _) = self
            .split
            .headers
            .iter()
            .find(|(_, header)| header.contains(x, y))
            .copied()?;
        match header_hit_with_pins(
            pane,
            x,
            y,
            &self.split.tabs,
            &self.split.pin_tabs,
            &self.split.buttons,
        ) {
            Some(HeaderHover::Tab(_, tab_id)) => Some(Some(tab_id)),
            _ => Some(None),
        }
    }

    pub(in crate::app) fn hovered_workspace_tab_rect(&self, x: f32, y: f32) -> Option<(Rect, u64)> {
        if !self.workspace_panes_visible() {
            return None;
        }
        let (pane, _) = self
            .split
            .headers
            .iter()
            .find(|(_, header)| header.contains(x, y))
            .copied()?;
        if self
            .split
            .buttons
            .iter()
            .any(|(owner, _, rect)| *owner == pane && rect.contains(x, y))
        {
            return None;
        }
        self.split
            .tabs
            .iter()
            .find(|(owner, _, rect, _)| *owner == pane && rect.contains(x, y))
            .map(|(_, tab_id, rect, _)| (*rect, *tab_id))
    }

    pub(in crate::app) fn workspace_pane_click(&mut self, x: f32, y: f32) -> bool {
        if !self.workspace_panes_visible() {
            return false;
        }

        if let Some(HitTarget::Divider(id)) = self.split.geometry.hit_test(x, y) {
            if let Some(divider) = self
                .split
                .geometry
                .dividers
                .iter()
                .find(|item| item.id == id)
            {
                let center = match divider.axis {
                    Axis::Horizontal => divider.rect.x + divider.rect.width * 0.5,
                    Axis::Vertical => divider.rect.y + divider.rect.height * 0.5,
                };
                let pointer = match divider.axis {
                    Axis::Horizontal => x,
                    Axis::Vertical => y,
                };
                self.split.divider_drag = Some(id);
                self.drag = Some(Drag {
                    target: DragTarget::Split,
                    grab_offset: pointer - center,
                });
                return true;
            }
        }

        if let Some((pane, _)) = self
            .split
            .headers
            .iter()
            .find(|(_, header)| header.contains(x, y))
            .copied()
        {
            if let Some((_, button, _)) = self
                .split
                .buttons
                .iter()
                .find(|(owner, _, rect)| *owner == pane && rect.contains(x, y))
                .copied()
            {
                match button {
                    PaneButton::Menu => self.open_workspace_pane_menu(pane, x, y),
                    PaneButton::ClosePane => {
                        if self.focus_workspace_pane(pane) {
                            self.close_split_view();
                        }
                    }
                }
                return true;
            }

            if let Some((_, tab, tab_rect, close_rect)) = self
                .split
                .tabs
                .iter()
                .find(|(owner, _, rect, _)| *owner == pane && rect.contains(x, y))
                .copied()
            {
                if self.split.pin_tabs.iter().any(|(owner, id, pin_rect)| {
                    *owner == pane && *id == tab && pin_rect.contains(x, y)
                }) {
                    if let Some(index) = self.shell.tab_index_by_id(tab) {
                        self.toggle_tab_pin_and_sync(index);
                    }
                    return true;
                }
                if close_rect.contains(x, y) {
                    self.close_workspace_tab(pane, tab);
                    return true;
                }
                if !self.select_workspace_tab(pane, tab) {
                    return true;
                }
                self.split.tab_drag = Some(TabDrag::new(pane, tab, x, y));
                self.drag = Some(Drag {
                    target: DragTarget::WorkspaceTab,
                    grab_offset: x - tab_rect.left,
                });
                return true;
            }

            if self.split.layout.focused_pane != pane && !self.focus_workspace_pane(pane) {
                return true;
            }
            return true;
        }

        match self.split.geometry.hit_test(x, y) {
            Some(HitTarget::Pane(pane)) if self.split.layout.focused_pane != pane => {
                // Focus first; returning false lets the normal content hit
                // testing continue against the newly loaded pane.
                !self.focus_workspace_pane(pane)
            }
            _ => false,
        }
    }

    pub(in crate::app) fn workspace_divider_drag(&mut self, x: f32, y: f32, grab_offset: f32) {
        let Some(id) = self.split.divider_drag else {
            return;
        };
        let Some(divider) = self
            .split
            .geometry
            .dividers
            .iter()
            .find(|divider| divider.id == id)
            .copied()
        else {
            return;
        };
        let (pointer, origin, extent, thickness) = match divider.axis {
            Axis::Horizontal => (
                x,
                divider.parent_rect.x,
                divider.parent_rect.width,
                divider.rect.width,
            ),
            Axis::Vertical => (
                y,
                divider.parent_rect.y,
                divider.parent_rect.height,
                divider.rect.height,
            ),
        };
        let available = (extent - thickness).max(1.0);
        let ratio =
            ((pointer - grab_offset - thickness * 0.5 - origin) / available).clamp(0.0, 1.0);
        if let Ok(ratio) = self.split.layout.set_divider_ratio(
            id,
            ratio,
            divider.parent_rect,
            LayoutSize::new(180.0, 120.0),
            thickness,
        ) {
            if self
                .split
                .geometry
                .dividers
                .first()
                .is_some_and(|root| root.id == id)
            {
                self.split.ratio = ratio;
            }
            self.update_workspace_geometry();
            self.invalidate_main();
        }
    }

    pub(in crate::app) fn workspace_tab_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.split.tab_drag.as_mut() else {
            return false;
        };
        if !drag.dragging && !drag_threshold_reached(drag.start_x, drag.start_y, x, y) {
            return false;
        }
        drag.dragging = true;
        let target = self.workspace_drop_target(x, y);
        if let Some(drag) = self.split.tab_drag.as_mut() {
            drag.target = target;
        }
        self.invalidate_main();
        true
    }

    pub(in crate::app) fn finish_workspace_tab_drag(&mut self, x: f32, y: f32) -> bool {
        if self.split.tab_drag.is_some() {
            let _ = self.workspace_tab_drag(x, y);
        }
        let Some(drag) = self.split.tab_drag.take() else {
            return false;
        };
        if !drag.dragging {
            return false;
        }
        if self.try_drop_dragged_tab_across_windows(drag.tab, x, y) {
            self.invalidate_main();
            return true;
        }
        if let Some(target) = drag.target {
            match target.zone {
                DropZone::Center => self.move_workspace_tab_to(drag.pane, drag.tab, target.pane, x),
                DropZone::Left => self.split_workspace_tab_to(
                    drag.pane,
                    drag.tab,
                    target.pane,
                    SplitDirection::Left,
                ),
                DropZone::Right => self.split_workspace_tab_to(
                    drag.pane,
                    drag.tab,
                    target.pane,
                    SplitDirection::Right,
                ),
                DropZone::Up => self.split_workspace_tab_to(
                    drag.pane,
                    drag.tab,
                    target.pane,
                    SplitDirection::Up,
                ),
                DropZone::Down => self.split_workspace_tab_to(
                    drag.pane,
                    drag.tab,
                    target.pane,
                    SplitDirection::Down,
                ),
            }
        }
        self.invalidate_main();
        true
    }

    pub(in crate::app) fn workspace_tab_drag_active(&self) -> bool {
        self.split
            .tab_drag
            .as_ref()
            .is_some_and(|drag| drag.dragging)
    }

    pub(in crate::app) fn cancel_workspace_tab_drag(&mut self) {
        self.split.tab_drag = None;
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::WorkspaceTab)
        {
            self.drag = None;
        }
        self.invalidate_main();
    }

    pub(in crate::app) fn cancel_workspace_pointer_drag(&mut self) -> bool {
        let workspace_tab_drag = self.split.tab_drag.is_some()
            || self
                .drag
                .is_some_and(|drag| drag.target == DragTarget::WorkspaceTab);
        let mut cancelled = false;
        if workspace_tab_drag {
            self.cancel_workspace_tab_drag();
            cancelled = true;
        }

        let split_drag_cancelled =
            self.split.single_tab_drag.take().is_some() | self.split.divider_drag.take().is_some();
        if split_drag_cancelled {
            self.invalidate_main();
        }
        cancelled | split_drag_cancelled
    }

    pub(in crate::app) fn workspace_header_wheel(&mut self, x: f32, y: f32, delta: f32) -> bool {
        let Some((pane, header)) = self
            .split
            .headers
            .iter()
            .find(|(_, header)| header.contains(x, y))
            .copied()
        else {
            return false;
        };
        let Some(layout_pane) = self.split.layout.pane(pane) else {
            return false;
        };
        let tab_widths = layout_pane
            .tabs()
            .iter()
            .map(|tab| tab_width_for(&self.workspace_tab_facts(*tab)))
            .collect::<Vec<_>>();
        let total_width = tab_widths.iter().sum::<f32>()
            + HEADER_TAB_GAP * tab_widths.len().saturating_sub(1) as f32;
        let available = (header.width() - HEADER_CONTROL_WIDTH - 8.0).max(0.0);
        let max_scroll = (total_width - available).max(0.0);
        let scroll = self.split.tab_scroll.entry(pane).or_default();
        *scroll = (*scroll - delta).clamp(0.0, max_scroll);
        self.invalidate_main();
        true
    }

    pub(in crate::app) fn close_workspace_tab(&mut self, pane: PaneId, tab: u64) -> bool {
        if self
            .shell
            .tab_index_by_id(tab)
            .is_some_and(|i| self.shell.tabs()[i].pinned)
        {
            return false;
        }
        let Some(layout_pane) = self.split.layout.pane(pane) else {
            return false;
        };
        if !layout_pane.tabs().contains(&tab) {
            return false;
        }
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let focused = self.split.layout.focused_pane == pane;
        if focused {
            self.stash_pane(pane, true);
        }
        let last_reference = self.split.layout.tab_ref_count(tab) <= 1;
        if last_reference && tab != AI_TAB {
            if let Some(index) = self.shell.tab_index_by_id(tab) {
                if self.shell.tabs()[index].pinned {
                    if focused {
                        self.load_pane(pane, true);
                    }
                    return false;
                }
                let conflict_path = self.shell.tabs()[index].path().map(Path::to_path_buf);
                if !self.shell.try_close_tab(index) {
                    if focused {
                        self.load_pane(pane, true);
                    } else {
                        self.focus_workspace_pane(pane);
                    }
                    self.select_workspace_tab(pane, tab);
                    if let Some(path) = conflict_path {
                        if self.shell.has_disk_conflict(&path) {
                            self.show_save_conflict(path);
                            self.tabs.close_after_conflict = Some(tab);
                            self.invalidate_main();
                            self.sync_state();
                            return false;
                        }
                    }
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        self.shell.status().to_owned(),
                    );
                    self.invalidate_main();
                    self.sync_state();
                    return false;
                }
            }
        }
        if self.split.layout.remove_tab(pane, tab).is_err() {
            if focused {
                self.load_pane(pane, true);
            }
            return false;
        }
        if let Some(state) = self.split.panes.get_mut(&pane) {
            state.views.remove(&tab);
            state.tab = self
                .split
                .layout
                .pane(pane)
                .and_then(|state| state.active_tab());
            if state.tab.is_none() {
                state.doc.invalidate();
                state.source.invalidate();
            }
        }
        if focused {
            self.load_pane(pane, true);
        }
        self.reconcile_split();
        self.persist_workspace_layout();
        self.sync_state();
        self.invalidate_main();
        true
    }

    pub(in crate::app) fn paint_workspace_drop(&mut self, p: &Palette) {
        let Some(drag) = self.split.tab_drag.as_ref().filter(|drag| drag.dragging) else {
            return;
        };
        let Some(target) = drag.target else {
            return;
        };
        let Some(geometry) = self
            .split
            .geometry
            .panes
            .iter()
            .find(|geometry| geometry.pane == target.pane)
        else {
            return;
        };
        let preview = drop_preview(rect(geometry.rect), target.zone);
        self.list.rect_alpha(preview, p.accent, 0.18);
        self.list.shape_border(preview, false, 1.5, p.accent);
    }

    fn workspace_tab_facts(&self, tab: u64) -> WorkspaceTabFacts {
        if tab == AI_TAB {
            return WorkspaceTabFacts {
                title: mochi_i18n::text("app.tab.ai_assistant").to_owned(),
                dirty: false,
                pinned: false,
                preview: false,
            };
        }
        self.shell
            .tab_index_by_id(tab)
            .and_then(|index| self.shell.tabs().get(index))
            .map(|tab| WorkspaceTabFacts {
                title: tab.display_title(),
                dirty: tab.dirty(),
                pinned: tab.pinned,
                preview: tab.is_preview(),
            })
            .unwrap_or_else(|| WorkspaceTabFacts {
                title: mochi_i18n::text("app.tab.closed").to_owned(),
                dirty: false,
                pinned: false,
                preview: false,
            })
    }

    fn workspace_drop_target(&self, x: f32, y: f32) -> Option<DropTarget> {
        let pane = self
            .split
            .geometry
            .panes
            .iter()
            .find(|pane| rect(pane.rect).contains(x, y))?;
        let pane_rect = rect(pane.rect);
        let header = Rect::new(
            pane_rect.left,
            pane_rect.top,
            pane_rect.right,
            (pane_rect.top + HEADER_HEIGHT).min(pane_rect.bottom),
        );
        Some(DropTarget {
            pane: pane.pane,
            zone: drop_zone(pane_rect, header, x, y),
        })
    }

    fn update_workspace_geometry(&mut self) {
        self.split.geometry = self
            .split
            .layout
            .geometry(
                bounds(self.split.full),
                LayoutSize::new(180.0, 120.0),
                6.0,
                DIVIDER_HIT_HALF_WIDTH - 3.0,
            )
            .unwrap_or_default();
    }

    fn workspace_insertion_index(&self, pane: PaneId, x: f32, exclude: Option<u64>) -> usize {
        let Some(header) = self
            .split
            .headers
            .iter()
            .find(|(owner, _)| *owner == pane)
            .map(|(_, header)| *header)
        else {
            return self
                .split
                .layout
                .pane(pane)
                .map(|pane| pane.tabs().len())
                .unwrap_or(0);
        };
        let Some(layout_pane) = self.split.layout.pane(pane) else {
            return 0;
        };
        let tab_ids = layout_pane.tabs().to_vec();
        let widths = tab_ids
            .iter()
            .map(|tab| tab_width_for(&self.workspace_tab_facts(*tab)))
            .collect::<Vec<_>>();
        let total_width =
            widths.iter().sum::<f32>() + HEADER_TAB_GAP * widths.len().saturating_sub(1) as f32;
        let available = (header.width() - HEADER_CONTROL_WIDTH - 8.0).max(0.0);
        let max_scroll = (total_width - available).max(0.0);
        let scroll = self
            .split
            .tab_scroll
            .get(&pane)
            .copied()
            .unwrap_or(0.0)
            .clamp(0.0, max_scroll);
        let mut left = header.left + 4.0 - scroll;
        let mut index = 0;
        for (tab, width) in tab_ids.iter().zip(widths) {
            let center = left + width * 0.5;
            if Some(*tab) != exclude && center < x {
                index += 1;
            }
            left += width + HEADER_TAB_GAP;
        }
        index
    }

    fn move_workspace_tab_to(&mut self, source: PaneId, tab: u64, destination: PaneId, x: f32) {
        if self.split.layout.pane(source).is_none() || self.split.layout.pane(destination).is_none()
        {
            return;
        }
        let raw_index =
            self.workspace_insertion_index(destination, x, (source == destination).then_some(tab));
        let dest_remaining_len = self
            .split
            .layout
            .pane(destination)
            .map(|p| {
                p.tabs()
                    .iter()
                    .filter(|&&id| !(source == destination && id == tab))
                    .count()
            })
            .unwrap_or(0);
        let dest_pinned_count = self
            .split
            .layout
            .pane(destination)
            .map(|p| {
                p.tabs()
                    .iter()
                    .filter(|&&id| {
                        !(source == destination && id == tab)
                            && self
                                .shell
                                .tab_index_by_id(id)
                                .is_some_and(|i| self.shell.tabs()[i].pinned)
                    })
                    .count()
            })
            .unwrap_or(0);
        let is_pinned = tab != AI_TAB
            && self
                .shell
                .tab_index_by_id(tab)
                .is_some_and(|i| self.shell.tabs()[i].pinned);
        let index = if is_pinned {
            raw_index.min(dest_pinned_count)
        } else {
            raw_index.clamp(dest_pinned_count, dest_remaining_len)
        };
        let focused = self.split.layout.focused_pane;
        self.stash_pane(focused, true);
        let moved_view = self
            .split
            .panes
            .get(&source)
            .and_then(|pane| pane.views.get(&tab))
            .cloned();
        let destination_has_tab = source != destination
            && self
                .split
                .layout
                .pane(destination)
                .is_some_and(|pane| pane.tabs().contains(&tab));
        let result = if source == destination {
            self.split.layout.reorder_tab(source, tab, index)
        } else if destination_has_tab {
            self.split.layout.remove_tab(source, tab)
        } else {
            self.split.layout.move_tab(tab, source, destination, index)
        };
        if result.is_err() {
            self.load_pane(focused, true);
            return;
        }
        if source != destination {
            let _ = self.split.layout.select_tab(destination, tab);
            if let Some(state) = self.split.panes.get_mut(&source) {
                state.views.remove(&tab);
                state.tab = self
                    .split
                    .layout
                    .pane(source)
                    .and_then(|pane| pane.active_tab());
            }
            if !destination_has_tab {
                if let Some(view) = moved_view {
                    self.split
                        .panes
                        .entry(destination)
                        .or_default()
                        .views
                        .insert(tab, view);
                }
            }
        }
        let _ = self.split.layout.focus(destination);
        self.load_pane(destination, true);
        self.protect_workspace_tabs();
        self.persist_workspace_layout();
        self.sync_state();
        self.invalidate_main();
    }

    fn split_workspace_tab_to(
        &mut self,
        source: PaneId,
        tab: u64,
        target: PaneId,
        direction: SplitDirection,
    ) {
        if self.split.layout.pane(source).is_none() || self.split.layout.pane(target).is_none() {
            return;
        }
        let focused = self.split.layout.focused_pane;
        self.stash_pane(focused, true);
        let moved_view = self
            .split
            .panes
            .get(&source)
            .and_then(|pane| pane.views.get(&tab))
            .cloned();
        let new_pane = match self.split.layout.split(target, direction, Some(tab)) {
            Ok(id) => id,
            Err(_) => {
                self.load_pane(focused, true);
                return;
            }
        };
        if self.split.layout.remove_tab(source, tab).is_err() {
            let _ = self.split.layout.remove_pane(new_pane);
            self.load_pane(focused, true);
            return;
        }
        if let Some(state) = self.split.panes.get_mut(&source) {
            state.views.remove(&tab);
            state.tab = self
                .split
                .layout
                .pane(source)
                .and_then(|pane| pane.active_tab());
        }
        let mut state = PaneState {
            tab: Some(tab),
            ..PaneState::default()
        };
        if let Some(view) = moved_view {
            state.views.insert(tab, view);
        }
        self.split.panes.insert(new_pane, state);
        let _ = self.split.layout.focus(new_pane);
        self.load_pane(new_pane, true);
        self.protect_workspace_tabs();
        self.persist_workspace_layout();
        self.sync_state();
        self.invalidate_main();
    }
}

#[cfg(test)]
fn header_hit(
    pane: PaneId,
    x: f32,
    y: f32,
    tabs: &[(PaneId, u64, Rect, Rect)],
    buttons: &[(PaneId, PaneButton, Rect)],
) -> Option<HeaderHover> {
    header_hit_with_pins(pane, x, y, tabs, &[], buttons)
}

fn header_hit_with_pins(
    pane: PaneId,
    x: f32,
    y: f32,
    tabs: &[(PaneId, u64, Rect, Rect)],
    pin_tabs: &[(PaneId, u64, Rect)],
    buttons: &[(PaneId, PaneButton, Rect)],
) -> Option<HeaderHover> {
    if let Some((_, button, _)) = buttons
        .iter()
        .find(|(owner, _, rect)| *owner == pane && rect.contains(x, y))
    {
        return Some(HeaderHover::Button(pane, *button));
    }
    let (_, tab, _, close) = tabs
        .iter()
        .find(|(owner, _, rect, _)| *owner == pane && rect.contains(x, y))?;
    if pin_tabs
        .iter()
        .any(|(owner, id, pin_rect)| *owner == pane && id == tab && pin_rect.contains(x, y))
    {
        return Some(HeaderHover::TabUnpin(pane, *tab));
    }
    Some(if close.contains(x, y) {
        HeaderHover::TabClose(pane, *tab)
    } else {
        HeaderHover::Tab(pane, *tab)
    })
}

fn tab_width(title: &str) -> f32 {
    (crate::ui::text::measure(title, TextStyle::Caption) + 46.0).clamp(82.0, 200.0)
}

fn tab_width_for(facts: &WorkspaceTabFacts) -> f32 {
    let extra = match (facts.pinned, facts.dirty) {
        (true, true) => 42.0,
        (true, false) => 32.0,
        (false, true) => 50.0,
        (false, false) => 38.0,
    };
    (crate::ui::text::measure(&facts.title, TextStyle::Caption) + extra).clamp(82.0, 200.0)
}

impl App {
    pub fn on_middle_click(&mut self, x: f32, y: f32) -> bool {
        if self.toast_overlay_blocks_pointer(x, y)
            || self.desktop_manager_captures_pointer(x, y)
            || self.has_overlay_modal()
            || self.menu_input_active()
            || self.base_detail_open()
        {
            return false;
        }
        if self.workspace_panes_visible() {
            if self.split.buttons.iter().any(|(_, _, r)| r.contains(x, y)) {
                return false;
            }
            let Some(&(pane, tab_id, _, _)) = self
                .split
                .tabs
                .iter()
                .find(|(_, _, rect, _)| rect.contains(x, y))
            else {
                return false;
            };
            let is_pinned = tab_id != AI_TAB
                && self
                    .shell
                    .tab_index_by_id(tab_id)
                    .is_some_and(|idx| self.shell.tabs()[idx].pinned);
            if !is_pinned {
                let _ = self.commit_property_chip();
                self.deactivate_active_linked_base();
                let _ = self.close_workspace_tab(pane, tab_id);
            }
            return true;
        }
        if self.tab_bar_action_blocked(x, y) {
            return false;
        }
        let chrome = self.build_chrome();
        let bar = chrome.tree.rect(chrome.tab_bar);
        let tabs = self.tab_projection();
        if tab_bar::navigation_hit(bar, x, y).is_some()
            || tab_bar::split_button_rect(bar).contains(x, y)
            || tab_bar::new_tab_button_rect(bar).contains(x, y)
        {
            return false;
        }
        let Some(hit) = tab_bar::hit_scrolled_with_fixed_width(
            tab_bar::tabs_content_area(bar),
            &tabs,
            self.state.compact_tab_bar,
            self.tab_fixed_width(),
            self.tabs.scroll,
            x,
            y,
        ) else {
            return false;
        };
        let index = match hit {
            tab_bar::Hit::Select(i) | tab_bar::Hit::Close(i) | tab_bar::Hit::Unpin(i) => i,
        };
        if index < self.shell.tabs().len() && !self.shell.tabs()[index].pinned {
            let _ = self.commit_property_chip();
            self.deactivate_active_linked_base();
            let path = self.active_file_path();
            if self.close_tab_with_conflict_ui(index) {
                if self.state.view == WorkspaceView::QuickNote && self.active_file_path() != path {
                    self.state.view = WorkspaceView::Editor;
                }
                self.remember_split_active();
                self.invalidate_main();
                self.sync_state();
            }
        }
        true
    }
}

fn drag_threshold_reached(start_x: f32, start_y: f32, x: f32, y: f32) -> bool {
    let dx = x - start_x;
    let dy = y - start_y;
    dx * dx + dy * dy >= TAB_DRAG_THRESHOLD * TAB_DRAG_THRESHOLD
}

fn drop_zone(pane: Rect, header: Rect, x: f32, y: f32) -> DropZone {
    if header.contains(x, y) {
        return DropZone::Center;
    }
    let edge_x = pane.width() * DROP_EDGE_FRACTION;
    let content_top = header.bottom;
    let content_height = (pane.bottom - content_top).max(0.0);
    let edge_y = content_height * DROP_EDGE_FRACTION;
    if x < pane.left + edge_x {
        DropZone::Left
    } else if x >= pane.right - edge_x {
        DropZone::Right
    } else if y < content_top + edge_y {
        DropZone::Up
    } else if y >= pane.bottom - edge_y {
        DropZone::Down
    } else {
        DropZone::Center
    }
}

fn drop_preview(pane: Rect, zone: DropZone) -> Rect {
    let body = Rect::new(
        pane.left,
        (pane.top + HEADER_HEIGHT).min(pane.bottom),
        pane.right,
        pane.bottom,
    );
    match zone {
        DropZone::Center => body.inset(crate::ui::layout::Edges::xy(12.0, 12.0)),
        DropZone::Left => Rect::new(
            body.left,
            body.top,
            body.left + body.width() * 0.5,
            body.bottom,
        ),
        DropZone::Right => Rect::new(
            body.left + body.width() * 0.5,
            body.top,
            body.right,
            body.bottom,
        ),
        DropZone::Up => Rect::new(
            body.left,
            body.top,
            body.right,
            body.top + body.height() * 0.5,
        ),
        DropZone::Down => Rect::new(
            body.left,
            body.top + body.height() * 0.5,
            body.right,
            body.bottom,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_header_hover_distinguishes_tabs_close_and_buttons() {
        let pane = WorkspaceLayout::new(None).focused_pane();
        let tabs = [(
            pane,
            7,
            Rect::new(0.0, 0.0, 100.0, 30.0),
            Rect::new(76.0, 4.0, 96.0, 26.0),
        )];
        let buttons = [(
            pane,
            PaneButton::ClosePane,
            Rect::new(110.0, 0.0, 140.0, 30.0),
        )];

        assert_eq!(
            header_hit(pane, 30.0, 15.0, &tabs, &buttons),
            Some(HeaderHover::Tab(pane, 7))
        );
        assert_eq!(
            header_hit(pane, 86.0, 15.0, &tabs, &buttons),
            Some(HeaderHover::TabClose(pane, 7))
        );
        assert_eq!(
            header_hit(pane, 120.0, 15.0, &tabs, &buttons),
            Some(HeaderHover::Button(pane, PaneButton::ClosePane))
        );
        assert_eq!(header_hit(pane, 105.0, 15.0, &tabs, &buttons), None);
    }

    #[test]
    fn tab_drag_waits_for_a_real_pointer_movement() {
        assert!(!drag_threshold_reached(10.0, 10.0, 13.0, 12.0));
        assert!(drag_threshold_reached(10.0, 10.0, 15.0, 10.0));
        assert!(drag_threshold_reached(10.0, 10.0, 10.0, 15.0));
    }

    #[test]
    fn header_drops_move_tabs_while_body_edges_offer_splits() {
        let pane = Rect::new(0.0, 0.0, 400.0, 300.0);
        let header = Rect::new(0.0, 0.0, 400.0, 32.0);
        assert_eq!(drop_zone(pane, header, 10.0, 12.0), DropZone::Center);
        assert_eq!(drop_zone(pane, header, 10.0, 100.0), DropZone::Left);
        assert_eq!(drop_zone(pane, header, 390.0, 100.0), DropZone::Right);
        assert_eq!(drop_zone(pane, header, 200.0, 40.0), DropZone::Up);
        assert_eq!(drop_zone(pane, header, 200.0, 290.0), DropZone::Down);
        assert_eq!(drop_zone(pane, header, 200.0, 160.0), DropZone::Center);
    }

    #[test]
    fn drop_preview_stays_inside_the_pane_body() {
        let pane = Rect::new(10.0, 20.0, 510.0, 420.0);
        let preview = drop_preview(pane, DropZone::Left);
        assert_eq!(preview.left, pane.left);
        assert_eq!(preview.right, 260.0);
        assert_eq!(preview.top, pane.top + HEADER_HEIGHT);
        assert_eq!(preview.bottom, pane.bottom);
    }
}
