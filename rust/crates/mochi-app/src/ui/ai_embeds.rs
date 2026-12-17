//! AI 回复与文档中正在运行的互动演示及原生声明式图表组件。
//!
//! 占位卡由 `ai_markdown` 排版；完整内容进入视口后自动激活：
//! - 声明式组件（`mochi-widget` / `mochi-chart` / `mochi-demo`）：由 `generative_ui` 直接做纯 Rust 公式求值
//!   与 Direct2D 矢量绘制，无脚本虚拟机开销，不占用 [`MAX_ACTIVE`] 配额；
//! - HTML 互动页面（`mochi-interactive` / `html`）：创建 QuickJS 运行时，同时最多运行 [`MAX_ACTIVE`] 个，
//!   离开视口暂停计时器，持续不可见超过 [`HIDDEN_GRACE`] 后释放，再次回到视口时自动恢复（除非用户点击停止）。
use super::{generative_ui, interactive, layout::Rect, theme};
use crate::ui::interaction::hit_region;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const MAX_ACTIVE: usize = 4;
const MAX_WIDGETS: usize = 64;
pub const HIDDEN_GRACE: Duration = Duration::from_secs(20);
/// 运行中 HTML 演示右上角“停止”按钮的边长。
const STOP: f32 = 26.0;

/// 一个演示在会话中的身份：消息键与代码块锚点。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub session: Option<String>,
    pub message: String,
    pub anchor: usize,
}

#[derive(Clone, PartialEq)]
enum EntryKind {
    Html(interactive::State),
    Widget(generative_ui::WidgetHandle),
}

struct Entry {
    key: Key,
    source: Rc<str>,
    kind: EntryKind,
    /// 本帧绘制的可见位置；不可见时为空。
    rect: Cell<Option<Rect>>,
    /// 本帧之前最后一次可见的时间。
    seen: Cell<Instant>,
    /// 最近一次进入隐藏状态的时间；可见时为空。
    hidden_since: Cell<Option<Instant>>,
    painted: Cell<bool>,
}

/// 指针在演示上的命中结果。
pub enum Target {
    Stop(Key),
    Page(interactive::State, Rect),
    Widget(generative_ui::WidgetHandle, Rect),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverState {
    Html(usize, interactive::Hit),
    Widget(usize, generative_ui::Hit),
}

#[derive(Default)]
pub struct Pool {
    entries: RefCell<Vec<Entry>>,
    /// 用户主动点击右上角停止按钮关闭的 HTML 演示，不再随重绘自动重启。
    stopped: RefCell<HashSet<Key>>,
    /// 按下左键时的演示：拖动与松开都发给它。
    pressed: RefCell<Option<EntryKind>>,
    /// 最近点击的 HTML 页面，接收键盘事件。
    focused: RefCell<Option<interactive::State>>,
    hover: Cell<Option<HoverState>>,
}

fn is_widget_source(source: &str) -> bool {
    let trimmed = source.trim_start();
    !trimmed.starts_with('<') && (trimmed.starts_with('{') || generative_ui::is_spec_ready(trimmed))
}

impl Pool {
    /// 手动运行一个演示（含恢复已停止的演示）。已在运行时什么也不做。
    pub fn activate(&self, key: Key, title: &str, source: &str) {
        self.stopped.borrow_mut().remove(&key);
        self.insert_or_migrate(key, title, source, true);
    }

    /// 演示进入视口时自动运行。若用户已主动停止该演示，或当前视口已满 [`MAX_ACTIVE`] 个可见 HTML 演示，则保持静默。
    pub fn auto_activate(&self, key: Key, title: &str, source: &str) {
        if self.stopped.borrow().contains(&key) {
            return;
        }
        self.insert_or_migrate(key, title, source, false);
    }

    fn insert_or_migrate(&self, key: Key, title: &str, source: &str, force_evict: bool) {
        let mut entries = self.entries.borrow_mut();
        if entries.iter().any(|e| e.key == key) {
            return;
        }
        // 流式消息落盘时，`scroll_key` 从 `"streaming"` 变为 `"id:<msg_id>"`；
        // 原地迁移已创建的条目，使滑块/图例/画布状态平滑延续不重置。
        if key.message != "streaming" {
            let streaming_key = Key {
                session: key.session.clone(),
                message: "streaming".into(),
                anchor: key.anchor,
            };
            if let Some(existing) = entries
                .iter_mut()
                .find(|e| e.key == streaming_key && e.source.as_ref() == source)
            {
                existing.key = key;
                return;
            }
        }

        if is_widget_source(source) {
            while entries
                .iter()
                .filter(|e| matches!(e.kind, EntryKind::Widget(_)))
                .count()
                >= MAX_WIDGETS
            {
                let Some(victim) = entries
                    .iter()
                    .position(|e| {
                        matches!(e.kind, EntryKind::Widget(_))
                            && !e.painted.get()
                            && e.rect.get().is_none()
                    })
                    .or_else(|| {
                        force_evict.then(|| {
                            entries
                                .iter()
                                .position(|e| matches!(e.kind, EntryKind::Widget(_)))
                                .unwrap_or(0)
                        })
                    })
                else {
                    return;
                };
                let old = entries.remove(victim);
                self.forget(&old.kind);
            }
            entries.push(Entry {
                key,
                source: Rc::from(source),
                kind: EntryKind::Widget(generative_ui::WidgetHandle::new(title, source)),
                rect: Cell::new(None),
                seen: Cell::new(Instant::now()),
                hidden_since: Cell::new(Some(Instant::now())),
                painted: Cell::new(false),
            });
            return;
        }

        while entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Html(_)))
            .count()
            >= MAX_ACTIVE
        {
            let hidden_html = entries.iter().position(|e| {
                matches!(e.kind, EntryKind::Html(_)) && !e.painted.get() && e.rect.get().is_none()
            });
            let victim = match hidden_html {
                Some(idx) => idx,
                None if force_evict => entries
                    .iter()
                    .position(|e| matches!(e.kind, EntryKind::Html(_)))
                    .unwrap_or(0),
                None => return,
            };
            let old = entries.remove(victim);
            self.forget(&old.kind);
        }
        entries.push(Entry {
            key,
            source: Rc::from(source),
            kind: EntryKind::Html(interactive::State::embedded(title, source)),
            rect: Cell::new(None),
            seen: Cell::new(Instant::now()),
            hidden_since: Cell::new(Some(Instant::now())),
            painted: Cell::new(false),
        });
    }

    pub fn stop(&self, key: &Key) {
        self.stopped.borrow_mut().insert(key.clone());
        let mut entries = self.entries.borrow_mut();
        if let Some(index) = entries.iter().position(|e| &e.key == key) {
            let old = entries.remove(index);
            self.forget(&old.kind);
        }
    }

    fn forget(&self, kind: &EntryKind) {
        {
            let mut pressed = self.pressed.borrow_mut();
            if pressed.as_ref() == Some(kind) {
                *pressed = None;
            }
        }
        if let EntryKind::Html(state) = kind {
            let mut focused = self.focused.borrow_mut();
            if focused.as_ref() == Some(state) {
                *focused = None;
            }
        }
        self.hover.set(None);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.borrow().is_empty()
    }

    pub fn is_active(&self, key: &Key) -> bool {
        self.entries.borrow().iter().any(|e| &e.key == key)
    }

    pub fn get(&self, key: &Key) -> Option<interactive::State> {
        self.entries
            .borrow()
            .iter()
            .find(|e| &e.key == key)
            .and_then(|e| match &e.kind {
                EntryKind::Html(state) => Some(state.clone()),
                EntryKind::Widget(_) => None,
            })
    }

    pub fn get_widget(&self, key: &Key) -> Option<generative_ui::WidgetHandle> {
        self.entries
            .borrow()
            .iter()
            .find(|e| &e.key == key)
            .and_then(|e| match &e.kind {
                EntryKind::Widget(w) => Some(w.clone()),
                EntryKind::Html(_) => None,
            })
    }

    /// C-009 #33 证据：查看当前池里的生成式组件（只读句柄，状态共享）。
    pub fn widgets(&self) -> Vec<generative_ui::WidgetHandle> {
        self.entries
            .borrow()
            .iter()
            .filter_map(|entry| match &entry.kind {
                EntryKind::Widget(widget) => Some(widget.clone()),
                EntryKind::Html(_) => None,
            })
            .collect()
    }

    /// 绘制演示，并记录它本帧的位置。`clip` 是消息列表的可见区域。
    pub fn paint(
        &self,
        key: &Key,
        list: &mut super::draw::DrawList,
        rect: Rect,
        clip: Rect,
        p: &super::theme::Palette,
    ) {
        let entries = self.entries.borrow();
        let Some((index, entry)) = entries.iter().enumerate().find(|(_, e)| &e.key == key) else {
            return;
        };
        let visible = rect.intersect(&clip);
        if visible.width() <= 0.0 || visible.height() <= 0.0 {
            return;
        }
        entry.painted.set(true);
        entry.rect.set(Some(visible));
        entry.hidden_since.set(None);
        list.push_clip(clip);
        match &entry.kind {
            EntryKind::Html(state) => {
                let hover = match self.hover.get() {
                    Some(HoverState::Html(i, hit)) if i == index => Some(hit),
                    _ => None,
                };
                state.paint(list, rect, hover, p);
                let stop = stop_rect(rect);
                list.rounded_rect(stop, theme::RADIUS_SMALL, p.surface_elevated);
                list.rounded_border(stop, theme::RADIUS_SMALL, p.border);
                list.icon_centered(stop, super::icons::Icon::SQUARE, 11.0, p.muted);
            }
            EntryKind::Widget(widget) => {
                widget.paint(list, rect, p);
            }
        }
        list.pop_clip();
    }

    /// 一帧绘制结束：没画出来的演示记为不可见，长时间不可见的释放。
    pub fn end_frame(&self) {
        let now = Instant::now();
        {
            let entries = self.entries.borrow();
            for entry in entries.iter() {
                if entry.painted.get() {
                    entry.seen.set(now);
                    entry.hidden_since.set(None);
                } else {
                    entry.rect.set(None);
                    if entry.hidden_since.get().is_none() {
                        if let EntryKind::Html(state) = &entry.kind {
                            state.run_gc();
                        }
                        entry.hidden_since.set(Some(now.max(entry.seen.get())));
                    }
                }
                entry.painted.set(false);
            }
        }
        self.reclaim_at(now);
    }

    /// 窗口隐藏或最小化时立即暂停所有嵌入项；下一次绘制时恢复可见调度。
    pub fn hide(&self) {
        let now = Instant::now();
        let entries = self.entries.borrow();
        for entry in entries.iter() {
            entry.rect.set(None);
            entry.painted.set(false);
            if entry.hidden_since.get().is_none() {
                if let EntryKind::Html(state) = &entry.kind {
                    state.run_gc();
                }
                entry.hidden_since.set(Some(now.max(entry.seen.get())));
            }
        }
        self.hover.set(None);
    }

    /// 仅回收已隐藏超过宽限期的条目，不执行页面脚本。
    pub fn reclaim(&self) {
        self.reclaim_at(Instant::now());
    }

    /// 到最近一个隐藏条目回收期限的毫秒数。
    pub fn reclaim_delay(&self) -> Option<u32> {
        let now = Instant::now();
        self.entries
            .borrow()
            .iter()
            .filter_map(|entry| {
                let hidden_since = entry.hidden_since.get()?;
                let deadline = hidden_since + HIDDEN_GRACE;
                let remaining = deadline.saturating_duration_since(now);
                let millis = remaining.as_millis();
                let rounded_up = if remaining.subsec_nanos() % 1_000_000 == 0 {
                    millis
                } else {
                    millis + 1
                };
                Some(rounded_up.clamp(1, u32::MAX as u128) as u32)
            })
            .min()
    }

    fn reclaim_at(&self, now: Instant) {
        let mut released = Vec::new();
        self.entries.borrow_mut().retain(|entry| {
            let Some(hidden_since) = entry.hidden_since.get() else {
                return true;
            };
            if now.saturating_duration_since(hidden_since) < HIDDEN_GRACE {
                return true;
            }
            released.push(entry.kind.clone());
            false
        });
        for kind in released {
            self.forget(&kind);
        }
    }

    /// 指针下的演示。
    pub fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        let entries = self.entries.borrow();
        let entry = hit_region(entries.iter(), x, y, |entry| {
            entry.rect.get().unwrap_or_default()
        })?;
        let full = entry.state_area()?;
        match &entry.kind {
            EntryKind::Html(state) => {
                if stop_rect(full).contains(x, y) {
                    return Some(Target::Stop(entry.key.clone()));
                }
                Some(Target::Page(state.clone(), full))
            }
            EntryKind::Widget(widget) => Some(Target::Widget(widget.clone(), full)),
        }
    }

    /// 指针落在运行中的演示上时返回是否命中了可交互控件。
    /// `Some(true)` 对应手型光标，`Some(false)` 对应箭头光标，`None` 表示不在任何运行中演示内。
    pub fn cursor_interactive(&self, x: f32, y: f32) -> Option<bool> {
        match self.target_at(x, y)? {
            Target::Stop(_) => Some(true),
            Target::Page(state, area) => {
                let (entries, _, _) = state.layout_entries(area);
                Some(
                    hit_region(entries.into_iter().rev(), x, y, |(rect, _)| *rect).is_some_and(
                        |(_, hit)| {
                            !matches!(
                                hit,
                                interactive::Hit::Element(_, interactive::Control::Canvas)
                            )
                        },
                    ),
                )
            }
            Target::Widget(widget, area) => Some(
                widget
                    .hit_at(area, x, y)
                    .is_some_and(generative_ui::Hit::uses_hand_cursor),
            ),
        }
    }

    /// 按下左键。返回真表示事件已被演示使用。
    pub fn press(&self, x: f32, y: f32) -> bool {
        match self.target_at(x, y) {
            Some(Target::Stop(key)) => {
                self.stop(&key);
                true
            }
            Some(Target::Page(state, area)) => {
                *self.focused.borrow_mut() = Some(state.clone());
                let (entries, _, _) = state.layout_entries(area);
                if let Some((_, hit)) =
                    hit_region(entries.into_iter().rev(), x, y, |(rect, _)| *rect)
                {
                    if state.press(hit, x, y) {
                        *self.pressed.borrow_mut() = Some(EntryKind::Html(state));
                    }
                }
                true
            }
            Some(Target::Widget(widget, area)) => {
                self.blur();
                if widget.press(area, x, y) {
                    *self.pressed.borrow_mut() = Some(EntryKind::Widget(widget));
                }
                true
            }
            None => {
                self.blur();
                false
            }
        }
    }

    pub fn drag_to(&self, x: f32, y: f32) -> bool {
        self.pressed
            .borrow()
            .as_ref()
            .is_some_and(|kind| match kind {
                EntryKind::Html(state) => state.drag_to(x, y),
                EntryKind::Widget(widget) => widget.drag_to(x, y),
            })
    }

    /// 松开左键。返回真表示有演示在等待这次松开。
    pub fn release(&self, at: Option<(f32, f32)>) -> bool {
        let Some(kind) = self.pressed.borrow_mut().take() else {
            return false;
        };
        match kind {
            EntryKind::Html(state) => {
                state.release(at);
            }
            EntryKind::Widget(widget) => {
                widget.release();
            }
        }
        true
    }

    pub fn has_pressed(&self) -> bool {
        self.pressed.borrow().is_some()
    }

    /// 指针移动：更新悬停控件，并向画布/图表派发悬停坐标。
    pub fn hover(&self, x: f32, y: f32) -> bool {
        let entries = self.entries.borrow();
        let mut next = None;
        let mut changed = false;
        let mut hovered_idx = None;
        for (index, entry) in entries.iter().enumerate() {
            let Some(visible) = entry.rect.get() else {
                continue;
            };
            if !visible.contains(x, y) {
                continue;
            }
            hovered_idx = Some(index);
            match &entry.kind {
                EntryKind::Html(state) => {
                    if let Some(area) = state.last_area() {
                        let (hits, _, _) = state.layout_entries(area);
                        next = hit_region(hits.into_iter().rev(), x, y, |(rect, _)| *rect)
                            .map(|(_, hit)| HoverState::Html(index, hit));
                    }
                    changed |= state.hover(x, y);
                }
                EntryKind::Widget(widget) => {
                    if let Some(area) = widget.last_area() {
                        next = widget
                            .hit_at(area, x, y)
                            .map(|hit| HoverState::Widget(index, hit));
                        changed |= widget.hover(area, x, y);
                    }
                }
            }
            break;
        }
        // 清理指针已移出的声明式图表悬停准星
        for (index, entry) in entries.iter().enumerate() {
            if Some(index) != hovered_idx {
                if let EntryKind::Widget(widget) = &entry.kind {
                    changed |= widget.clear_hover();
                }
            }
        }
        if self.hover.get() != next {
            self.hover.set(next);
            changed = true;
        }
        changed
    }

    /// 滚轮：HTML 页面内容比卡片高时由页面滚动。
    pub fn wheel(&self, x: f32, y: f32, notches: f32) -> bool {
        let entries = self.entries.borrow();
        let Some(entry) = hit_region(entries.iter(), x, y, |entry| {
            entry.rect.get().unwrap_or_default()
        }) else {
            return false;
        };
        match &entry.kind {
            EntryKind::Html(state) if state.scrollable() => {
                state.scroll_by(notches);
                true
            }
            _ => false,
        }
    }

    pub fn blur(&self) {
        *self.focused.borrow_mut() = None;
    }

    pub fn key_down(&self, vk: u16, shift: bool) -> bool {
        let focused = self.focused.borrow().clone();
        focused.is_some_and(|state| state.key_down(vk, shift))
    }

    /// 可见演示中最近的计时器；不可见的演示不调度，等于暂停。
    pub fn next_delay(&self) -> Option<u32> {
        let page_delay = self
            .entries
            .borrow()
            .iter()
            .filter(|e| e.rect.get().is_some())
            .filter_map(|e| match &e.kind {
                EntryKind::Html(state) => state.next_delay(),
                EntryKind::Widget(_) => None,
            })
            .min();
        page_delay.into_iter().chain(self.reclaim_delay()).min()
    }

    pub fn tick(&self) -> bool {
        self.reclaim();
        let states: Vec<_> = self
            .entries
            .borrow()
            .iter()
            .filter(|e| e.rect.get().is_some())
            .filter_map(|e| match &e.kind {
                EntryKind::Html(state) => Some(state.clone()),
                EntryKind::Widget(_) => None,
            })
            .collect();
        let mut changed = false;
        for state in &states {
            changed |= state.tick();
        }
        changed
    }

    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
        self.stopped.borrow_mut().clear();
        *self.pressed.borrow_mut() = None;
        *self.focused.borrow_mut() = None;
        self.hover.set(None);
    }

    /// 文档编辑后只释放被删除或内容已改变的演示，保留其他演示的进度。
    pub fn retain(&self, keep: impl Fn(&Key) -> bool) {
        self.stopped.borrow_mut().retain(|key| keep(key));
        let mut released = Vec::new();
        self.entries.borrow_mut().retain(|entry| {
            if keep(&entry.key) {
                true
            } else {
                released.push(entry.kind.clone());
                false
            }
        });
        for kind in released {
            self.forget(&kind);
        }
    }

    /// 运行中的演示数量（测试与资源统计用）。
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }
}

impl Entry {
    /// 演示完整的卡片区域（可能有一部分在视口外）。
    fn state_area(&self) -> Option<Rect> {
        match &self.kind {
            EntryKind::Html(state) => state.last_area(),
            EntryKind::Widget(widget) => widget.last_area(),
        }
    }
}

fn stop_rect(area: Rect) -> Rect {
    Rect::new(
        area.right - 8.0 - STOP,
        area.top + 8.0,
        area.right - 8.0,
        area.top + 8.0 + STOP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{draw::DrawList, theme::configured_palette};

    fn key(message: &str) -> Key {
        Key {
            session: Some("session".into()),
            message: message.into(),
            anchor: 0,
        }
    }

    fn add_html(pool: &Pool, key: Key, source: &str) -> interactive::State {
        pool.activate(key.clone(), "test", source);
        pool.get(&key).expect("HTML entry")
    }

    fn paint(pool: &Pool, key: &Key) {
        let mut list = DrawList::new();
        let rect = Rect::new(0.0, 0.0, 360.0, 240.0);
        pool.paint(key, &mut list, rect, rect, &configured_palette(false));
    }

    #[test]
    fn hidden_html_deadline_is_scheduled_without_a_frame() {
        let pool = Pool::default();
        let key = key("hidden");
        add_html(&pool, key, "<p>idle</p>");

        let reclaim_delay = pool.reclaim_delay().expect("hidden deadline");
        assert!(reclaim_delay > 0 && reclaim_delay <= HIDDEN_GRACE.as_millis() as u32);
        let next_delay = pool.next_delay().expect("hidden deadline is scheduled");
        assert!(next_delay > 0 && next_delay <= HIDDEN_GRACE.as_millis() as u32);
    }

    #[test]
    fn hide_marks_visible_entries_hidden_and_preserves_the_deadline() {
        let pool = Pool::default();
        let key = key("visible");
        add_html(&pool, key.clone(), "<p>idle</p>");
        paint(&pool, &key);

        let hidden_at = {
            let entries = pool.entries.borrow();
            let entry = entries.iter().find(|entry| entry.key == key).unwrap();
            assert!(entry.rect.get().is_some());
            assert!(entry.hidden_since.get().is_none());
            entry.seen.get()
        };

        pool.hide();
        let hidden_since = {
            let entries = pool.entries.borrow();
            let entry = entries.iter().find(|entry| entry.key == key).unwrap();
            assert!(entry.rect.get().is_none());
            assert!(!entry.painted.get());
            entry.hidden_since.get().expect("hide time")
        };
        assert!(hidden_since >= hidden_at);

        pool.end_frame();
        let same_hidden_since = pool.entries.borrow()[0]
            .hidden_since
            .get()
            .expect("hidden time persists until repaint");
        assert_eq!(same_hidden_since, hidden_since);
    }

    #[test]
    fn expired_hidden_html_is_reclaimed_by_tick_and_forgotten() {
        let pool = Pool::default();
        let key = key("expired");
        let state = add_html(&pool, key.clone(), "<p>idle</p>");
        *pool.focused.borrow_mut() = Some(state.clone());
        *pool.pressed.borrow_mut() = Some(EntryKind::Html(state));
        pool.entries.borrow()[0].hidden_since.set(Some(
            Instant::now() - HIDDEN_GRACE - Duration::from_millis(1),
        ));

        pool.tick();

        assert!(!pool.is_active(&key));
        assert!(!pool.has_pressed());
        assert!(pool.focused.borrow().is_none());
    }

    #[test]
    fn tick_runs_every_visible_html_page() {
        let pool = Pool::default();
        let source = |id: &str| {
            format!(
                "<p id='{id}'>waiting</p><script>setTimeout(() => {{ document.getElementById('{id}').textContent = 'done'; }}, 1);</script>"
            )
        };
        let first_key = key("first");
        let second_key = key("second");
        let first = add_html(&pool, first_key.clone(), &source("first"));
        let second = add_html(&pool, second_key.clone(), &source("second"));
        paint(&pool, &first_key);
        paint(&pool, &second_key);

        std::thread::sleep(Duration::from_millis(12));
        assert!(pool.tick());

        assert!(first.dom().text_content().contains("done"));
        assert!(second.dom().text_content().contains("done"));
    }

    #[test]
    fn hidden_page_stops_ticking_until_painted_again() {
        let pool = Pool::default();
        let key = key("paused");
        let state = add_html(
            &pool,
            key.clone(),
            "<p id='timer'>waiting</p><script>setTimeout(() => { document.getElementById('timer').textContent = 'done'; }, 1);</script>",
        );
        paint(&pool, &key);
        pool.hide();

        std::thread::sleep(Duration::from_millis(12));
        assert!(!pool.tick());
        assert!(state.dom().text_content().contains("waiting"));

        paint(&pool, &key);
        assert!(pool.tick());
        assert!(state.dom().text_content().contains("done"));
    }

    #[test]
    fn shared_wakes_only_run_due_html_virtual_machines() {
        let pool = Pool::default();
        let animated_key = key("animated");
        let static_key = key("static");
        let future_key = key("future");
        let animated = add_html(
            &pool,
            animated_key.clone(),
            "<p>animated</p><script>function frame() { requestAnimationFrame(frame); } requestAnimationFrame(frame);</script>",
        );
        let static_page = add_html(&pool, static_key.clone(), "<p>static</p>");
        let future = add_html(
            &pool,
            future_key.clone(),
            "<p>future</p><script>setTimeout(() => {}, 60000);</script>",
        );
        paint(&pool, &animated_key);
        paint(&pool, &static_key);
        paint(&pool, &future_key);

        assert!(pool.next_delay().is_some());
        let animated_before = animated.script_vm_calls();
        let static_before = static_page.script_vm_calls();
        let future_before = future.script_vm_calls();

        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(18));
            pool.tick();
            pool.next_delay();
        }

        let animated_after = animated.script_vm_calls();
        assert_eq!(animated_after.0 - animated_before.0, 3);
        assert_eq!(static_page.script_vm_calls(), static_before);
        assert_eq!(future.script_vm_calls(), future_before);
    }
}
