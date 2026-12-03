//! 在墨池主窗口里（右侧栏）复用桌面卡片的绘制与命中：同一张卡片，同一份数据。
//!
//! 窗口专属的状态（滚动、悬停、月历翻页、折叠、组件翻页）保存在这里；
//! 需要改配置或打开内容的点击返回 `EventKind`，交给与桌面窗口相同的事件处理。
use super::{painting, EventKind, Hit, Spec, View};
use crate::ui::{draw::DrawList, layout::Rect};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default)]
pub struct Embedded {
    /// 侧栏当前展示的卡片 ID。
    pub card: Option<String>,
    offset: usize,
    hover: Option<Hit>,
    tab_scroll: Option<usize>,
    month_offset: i32,
    collapsed: BTreeSet<String>,
    widget_offsets: BTreeMap<String, usize>,
}

impl Embedded {
    /// 换卡片时清掉只属于上一张卡片的窗口状态。
    pub fn select(&mut self, card: Option<String>) {
        if self.card != card {
            *self = Self {
                card,
                ..Self::default()
            };
        }
    }

    fn local(&self, view: &View) -> View {
        let mut view = view.clone();
        view.tab_scroll = self.tab_scroll.or(view.tab_scroll);
        view.month_offset = self.month_offset;
        view.collapsed = self.collapsed.clone();
        view.widget_offsets = self.widget_offsets.clone();
        view
    }

    pub fn paint(&self, list: &mut DrawList, spec: &Spec, view: &View, rect: Rect) {
        let view = self.local(view);
        let offset = self.offset.min(painting::scroll_max(spec, &view, rect));
        list.push_clip(rect);
        painting::paint(list, spec, &view, rect, offset, self.hover.as_ref(), None);
        list.pop_clip();
    }

    /// 返回悬停目标是否变化（需要重画）。
    pub fn pointer(&mut self, spec: &Spec, view: &View, rect: Rect, x: f32, y: f32) -> bool {
        let next = rect
            .contains(x, y)
            .then(|| painting::controls(spec, &self.local(view), rect, self.offset))
            .and_then(|hits| {
                hits.into_iter()
                    .find(|(r, _)| r.contains(x, y))
                    .map(|(_, h)| h)
            });
        let changed = next != self.hover;
        self.hover = next;
        changed
    }

    pub fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some()
    }

    pub fn scroll(&mut self, spec: &Spec, view: &View, rect: Rect, pixels: f32) -> bool {
        let max = painting::scroll_max(spec, &self.local(view), rect);
        let next = (self.offset as f32 - pixels).clamp(0.0, max as f32) as usize;
        let changed = next != self.offset;
        self.offset = next;
        self.hover = None;
        changed
    }

    /// 处理单击：只改本地显示状态的命中就地处理并返回 `None`；其余返回交给宿主的事件。
    pub fn click(
        &mut self,
        spec: &Spec,
        view: &View,
        rect: Rect,
        x: f32,
        y: f32,
    ) -> Option<EventKind> {
        let local = self.local(view);
        let hit = painting::controls(spec, &local, rect, self.offset)
            .into_iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| h)?;
        match hit {
            Hit::Page(id) => {
                self.offset = 0;
                self.widget_offsets.clear();
                Some(EventKind::Page(id))
            }
            Hit::Row(row, toggle) => Some(EventKind::Row {
                page: view.page_id.clone(),
                row,
                toggle,
            }),
            Hit::Widget(id, trigger) => Some(EventKind::Widget(id, trigger)),
            Hit::WidgetRow(node, row) => Some(EventKind::WidgetRow(node, row)),
            Hit::WidgetRowToggle(node, row) => Some(EventKind::WidgetRowToggle(node, row)),
            Hit::FolderCommand(
                command @ (super::folder::Command::Up
                | super::folder::Command::Root
                | super::folder::Command::Refresh),
            ) => {
                self.offset = 0;
                Some(EventKind::Folder {
                    page: view.page_id.clone(),
                    command,
                    paths: Vec::new(),
                })
            }
            Hit::Timer(reset) => Some(EventKind::Timer(reset)),
            Hit::Open => Some(EventKind::Open),
            Hit::CalendarExpanded => Some(EventKind::CalendarExpanded),
            Hit::TreeOpen(path) => Some(EventKind::TreeOpen(path)),
            Hit::TabScroll(delta) => {
                let mut v = local;
                super::navigation::scroll(spec, &mut v, rect, delta);
                self.tab_scroll = v.tab_scroll;
                None
            }
            Hit::Month(delta) => {
                self.month_offset = (self.month_offset + delta).clamp(-1200, 1200);
                self.offset = 0;
                None
            }
            Hit::Folder(path) | Hit::FolderGroup(path) => {
                if !self.collapsed.remove(&path) {
                    self.collapsed.insert(path);
                }
                None
            }
            Hit::WidgetScroll(node, delta) => {
                let max = view
                    .widget_rows
                    .get(&node)
                    .map_or(0, |rows| rows.len().saturating_sub(1));
                let offset = self.widget_offsets.entry(node).or_default();
                *offset = if delta > 0 {
                    offset.saturating_add(3).min(max)
                } else {
                    offset.saturating_sub(3)
                };
                None
            }
            // 文件格子、AI 对话输入等依赖桌面窗口的交互，在侧栏里统一交给“在桌面打开”。
            _ => Some(EventKind::Open),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::desktop_cards::{Appearance, Module};

    #[test]
    fn embedded_folder_commands_dispatch_folder_events_instead_of_open() {
        let spec = Spec {
            appearance: Appearance::default(),
            id: "card-1".into(),
            title: "Folder".into(),
            x: 0,
            y: 0,
            width: 320,
            height: 480,
            locked: false,
            dark: false,
            embedded: true,
        };
        let view = View {
            module: Some(Module::Folder),
            page_id: "page-folder".into(),
            subtitle: "sub/dir".into(),
            ..View::default()
        };
        let rect = Rect::from_size(0.0, 0.0, 320.0, 480.0);
        let controls = painting::controls(&spec, &view, rect, 0);
        let mut embedded = Embedded::default();

        for expected in [
            super::super::folder::Command::Up,
            super::super::folder::Command::Root,
            super::super::folder::Command::Refresh,
        ] {
            let btn = controls
                .iter()
                .find_map(|(r, h)| (*h == Hit::FolderCommand(expected.clone())).then_some(*r))
                .expect("folder toolbar button rect");
            let evt = embedded.click(
                &spec,
                &view,
                rect,
                (btn.left + btn.right) * 0.5,
                (btn.top + btn.bottom) * 0.5,
            );
            assert_eq!(
                evt,
                Some(EventKind::Folder {
                    page: "page-folder".into(),
                    command: expected,
                    paths: Vec::new(),
                })
            );
        }
    }
}
