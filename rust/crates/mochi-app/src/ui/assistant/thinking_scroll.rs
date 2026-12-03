//! 每条回复的中间过程共用独立视口，流式和历史轨迹采用同一上限。
use super::*;
use crate::ui::interaction::ScrollState;
use std::collections::HashMap;

const MAX_HEIGHT: f32 = 160.0;
pub(super) const SCROLLBAR_W: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    session: Option<String>,
    message: String,
}

#[derive(Debug, Clone)]
pub struct ProcessLayout {
    key: Key,
    live: bool,
    /// x 为窗口坐标，y 为消息视口内的内容坐标；不含固定的折叠标题。
    pub viewport: Rect,
    pub content_height: f32,
    pub offset: f32,
    pub bounded: bool,
}

impl ProcessLayout {
    pub(super) fn new(
        state: &super::State,
        message: String,
        live: bool,
        rect: Rect,
        content_height: f32,
        available_height: f32,
    ) -> Self {
        let key = Key {
            session: state
                .active
                .as_ref()
                .map(|conversation| conversation.id.clone()),
            message,
        };
        // 整张过程卡（含标题）沿用原先实时思考的 30% / 160px 上限。
        let cap = (available_height * 0.3).clamp(72.0, MAX_HEIGHT);
        let height = content_height.min((cap - TRACE_HEADER_H).max(1.0));
        let max = ScrollState::new(content_height, height).max_offset();
        Self {
            offset: state.thinking_scroll.offset_for(&key, max, live),
            key,
            live,
            viewport: Rect::new(rect.left, rect.top, rect.right, rect.top + height),
            content_height,
            bounded: max > 0.0,
        }
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.viewport.height()).max_offset()
    }

    pub fn screen_rect(&self, layout: &Layout, scroll: f32) -> Rect {
        let shift = layout.messages_rect.top - scroll;
        Rect::new(
            self.viewport.left,
            self.viewport.top + shift,
            self.viewport.right,
            self.viewport.bottom + shift,
        )
    }

    pub fn track(&self) -> Rect {
        Rect::new(
            self.viewport.right - SCROLLBAR_W,
            self.viewport.top,
            self.viewport.right,
            self.viewport.bottom,
        )
    }

    pub fn thumb(&self, offset: f32) -> Rect {
        let track = self.track();
        let height = (track.height() * track.height() / self.content_height.max(1.0))
            .max(24.0)
            .min(track.height());
        let top = track.top
            + (track.height() - height) * ScrollState::from_max(self.max_scroll()).clamp(offset)
                / self.max_scroll().max(1.0);
        Rect::new(track.left + 4.0, top, track.right - 3.0, top + height)
    }
}

struct Position {
    offset: f32,
    follow_tail: bool,
}

#[derive(Default)]
pub struct State {
    session: Option<Option<String>>,
    positions: HashMap<Key, Position>,
    hover: Option<Key>,
    drag: Option<(Key, f32)>,
}

impl State {
    fn offset_for(&self, key: &Key, max: f32, live: bool) -> f32 {
        self.positions
            .get(key)
            .map_or(if live { max } else { 0.0 }, |position| {
                if live && position.follow_tail {
                    max
                } else {
                    ScrollState::from_max(max).clamp(position.offset)
                }
            })
    }

    fn regions(layout: &Layout) -> impl Iterator<Item = &ProcessLayout> {
        layout
            .messages
            .iter()
            .filter_map(|message| message.process_layout.as_ref())
            .filter(|process| process.bounded)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn sync(&mut self, layout: &Layout) {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session != &layout.session_id)
        {
            self.reset();
        }
        self.session = Some(layout.session_id.clone());
        for process in Self::regions(layout) {
            let offset = self.offset_for(&process.key, process.max_scroll(), process.live);
            self.positions
                .entry(process.key.clone())
                .or_insert(Position {
                    offset,
                    follow_tail: process.live,
                })
                .offset = offset;
        }
        // 折叠保留阅读位置，但不能保留失去可见滚动条的拖拽捕获。
        if self
            .drag
            .as_ref()
            .is_some_and(|(key, _)| !Self::regions(layout).any(|process| &process.key == key))
        {
            self.drag = None;
        }
        if self
            .hover
            .as_ref()
            .is_some_and(|key| !Self::regions(layout).any(|process| &process.key == key))
        {
            self.hover = None;
        }
    }

    fn at(layout: &Layout, scroll: f32, x: f32, y: f32, track: bool) -> Option<&ProcessLayout> {
        if !layout.messages_rect.contains(x, y)
            || layout.popover.is_some_and(|rect| rect.contains(x, y))
        {
            return None;
        }
        Self::regions(layout).find(|process| {
            let mut rect = process.screen_rect(layout, scroll);
            if !track {
                rect.top -= TRACE_HEADER_H;
            }
            rect.contains(x, y) && (!track || x >= rect.right - SCROLLBAR_W)
        })
    }

    pub fn wheel(&mut self, layout: &Layout, scroll: f32, x: f32, y: f32, pixels: f32) -> bool {
        self.sync(layout);
        let Some(process) = Self::at(layout, scroll, x, y, false) else {
            return false;
        };
        if !pixels.is_finite() {
            return false;
        }
        let position = self.positions.get_mut(&process.key).unwrap();
        position.offset =
            ScrollState::from_max(process.max_scroll()).clamp(position.offset + pixels);
        position.follow_tail = position.offset >= process.max_scroll() - 1.0;
        true
    }

    pub fn click(&mut self, layout: &Layout, scroll: f32, x: f32, y: f32) -> bool {
        self.sync(layout);
        let Some(process) = Self::at(layout, scroll, x, y, true) else {
            return false;
        };
        let local_y = y - layout.messages_rect.top + scroll;
        let position = self.positions.get_mut(&process.key).unwrap();
        let thumb = process.thumb(position.offset);
        if local_y >= thumb.top && local_y < thumb.bottom {
            self.drag = Some((process.key.clone(), local_y - thumb.top));
            position.follow_tail = false;
        } else {
            let direction = if local_y < thumb.top { -1.0 } else { 1.0 };
            position.offset = ScrollState::from_max(process.max_scroll())
                .clamp(position.offset + direction * process.viewport.height());
            position.follow_tail = position.offset >= process.max_scroll() - 1.0;
        }
        self.hover = Some(process.key.clone());
        true
    }

    pub fn pointer(&mut self, layout: &Layout, scroll: f32, x: f32, y: f32) -> bool {
        let hover = Self::at(layout, scroll, x, y, true).map(|process| process.key.clone());
        let changed = self.hover != hover;
        self.hover = hover;
        changed
    }

    pub fn hovered(&self, process: &ProcessLayout) -> bool {
        self.hover.as_ref() == Some(&process.key)
            || self
                .drag
                .as_ref()
                .is_some_and(|(key, _)| key == &process.key)
    }
    pub fn clear_hover(&mut self) -> bool {
        self.hover.take().is_some()
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    pub fn drag_to(&mut self, layout: &Layout, scroll: f32, y: f32) -> bool {
        self.sync(layout);
        let Some((key, grab)) = &self.drag else {
            return false;
        };
        let Some(process) = Self::regions(layout).find(|process| &process.key == key) else {
            return false;
        };
        if !y.is_finite() {
            return false;
        }
        let track = process.track();
        let travel = (track.height() - process.thumb(0.0).height()).max(1.0);
        let position = self.positions.get_mut(key).unwrap();
        position.offset = ScrollState::from_max(process.max_scroll()).clamp(
            (y - layout.messages_rect.top + scroll - track.top - grab) / travel
                * process.max_scroll(),
        );
        position.follow_tail = position.offset >= process.max_scroll() - 1.0;
        true
    }
}

#[cfg(test)]
#[path = "thinking_scroll_tests.rs"]
mod tests;
