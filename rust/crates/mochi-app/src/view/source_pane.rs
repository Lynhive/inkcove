//! 维护和绘制文档源码视图，并提供光标和滚动位置。
use super::*;

/// 源码编辑面。缓存上次排版快照与内容代数；同标签同宽度下编辑走增量段落重排，
/// 避免大文件每次按键触发全量 DirectWrite 折行。
#[derive(Default)]
pub struct SourcePane {
    pub(super) layout: editor::EditorLayout,
    pub(super) key: Option<(usize, u32, u64, bool)>,
    pub(super) last_tab_width: Option<(usize, u32)>,
    pub(super) last_shown: String,
    /// 上下移动光标时保持不变的目标横坐标。
    pub(super) desired_x: f32,
    /// Keep the visual side of a shared soft-wrap offset for this buffer state.
    visual_cursor: Option<(u64, u64, usize, editor::CaretAffinity)>,
}

#[cfg(test)]
mod tests;

impl SourcePane {
    pub fn invalidate(&mut self) {
        self.key = None;
        self.last_tab_width = None;
    }

    pub fn ensure(&mut self, area: Rect, tab: usize, buffer: &TextBuffer) {
        if self
            .visual_cursor
            .is_some_and(|(identity, revision, offset, _)| {
                identity != buffer.identity()
                    || revision != buffer.revision()
                    || offset != buffer.cursor()
            })
        {
            self.visual_cursor = None;
        }
        let width = editor::content_width(area);
        let width_key = width.round() as u32;
        let has_composition = buffer.composition().is_some();
        let key = (tab, width_key, buffer.revision(), has_composition);
        if self.key == Some(key) && !has_composition {
            return;
        }
        let (shown, _) = buffer.display_text();
        if self.last_tab_width == Some((tab, width_key)) && !self.layout.lines.is_empty() {
            if self.last_shown.as_str() != shown.as_ref() {
                self.layout
                    .update_incremental(&self.last_shown, &shown, theme::EDIT_STYLE, width);
                self.last_shown.clear();
                self.last_shown.push_str(&shown);
            }
        } else {
            self.layout = editor::layout(&shown, theme::EDIT_STYLE, width);
            self.last_shown.clear();
            self.last_shown.push_str(&shown);
            self.last_tab_width = Some((tab, width_key));
        }
        self.key = Some(key);
    }

    pub fn paint(
        &self,
        list: &mut DrawList,
        area: Rect,
        buffer: &TextBuffer,
        scroll: f32,
        focused: bool,
        p: &Palette,
    ) {
        let preferences = crate::ui::editor_preferences::current();
        if preferences.notebook_mode && !area.is_empty() {
            list.push_clip(area);
            let top = area.top + editor::EDITOR_PADDING - scroll;
            let height = theme::EDIT_STYLE.line_height();
            let first = self
                .layout
                .lines
                .partition_point(|line| top + line.y + height < area.top);
            let end = self
                .layout
                .lines
                .partition_point(|line| top + line.y <= area.bottom);
            for line in &self.layout.lines[first.min(end)..end] {
                crate::ui::notebook::paint_rule(
                    list,
                    Rect::new(
                        area.left + editor::EDITOR_PADDING,
                        top + line.y,
                        area.right - editor::EDITOR_PADDING,
                        top + line.y + height,
                    ),
                    preferences.notebook_line_style,
                    p,
                );
            }
            list.pop_clip();
        }
        editor::paint_with_affinity(
            list,
            area,
            buffer,
            &self.layout,
            theme::EDIT_STYLE,
            scroll,
            focused,
            p,
            self.caret_affinity(buffer),
        );
    }

    pub fn caret_rect(&self, area: Rect, buffer: &TextBuffer, scroll: f32) -> Rect {
        editor::caret_rect_with_affinity(
            area,
            &self.layout,
            buffer,
            theme::EDIT_STYLE,
            scroll,
            self.caret_affinity(buffer),
        )
    }

    pub fn max_scroll(&self, area: Rect) -> f32 {
        editor::max_scroll(&self.layout, area)
    }

    /// 点击定位光标。
    pub fn click(
        &mut self,
        area: Rect,
        buffer: &mut TextBuffer,
        scroll: f32,
        x: f32,
        y: f32,
        extend: bool,
    ) {
        let had_composition = buffer.composition().is_some();
        buffer.cancel_composition();
        let style = theme::EDIT_STYLE;
        if had_composition {
            let width = editor::content_width(area);
            let shown = buffer.text();
            if self.last_shown.as_str() != shown {
                self.layout
                    .update_incremental(&self.last_shown, shown, style, width);
                self.last_shown.clear();
                self.last_shown.push_str(shown);
            }
            self.key = None;
        }
        let line = self
            .layout
            .line_at(y - area.top - editor::EDITOR_PADDING + scroll, style);
        let offset = self
            .layout
            .offset_at(line, x - area.left - editor::EDITOR_PADDING, style);
        buffer.set_cursor(offset, extend);
        let affinity = self.layout.affinity_at(line, offset);
        self.remember_cursor(buffer, affinity);
        self.desired_x = self.layout.locate_with_affinity(offset, affinity, style).1;
    }

    fn caret_affinity(&self, buffer: &TextBuffer) -> editor::CaretAffinity {
        self.visual_cursor
            .filter(|&(identity, revision, offset, _)| {
                identity == buffer.identity()
                    && revision == buffer.revision()
                    && offset == buffer.cursor()
                    && buffer.composition().is_none()
            })
            .map_or(editor::CaretAffinity::Upstream, |(_, _, _, affinity)| {
                affinity
            })
    }

    fn remember_cursor(&mut self, buffer: &TextBuffer, affinity: editor::CaretAffinity) {
        self.visual_cursor = Some((
            buffer.identity(),
            buffer.revision(),
            buffer.cursor(),
            affinity,
        ));
    }

    /// 重设目标横坐标。左右移动或编辑之后调（必须在重排之后）。
    pub fn sync_desired_x(&mut self, cursor: usize) {
        let affinity = self
            .visual_cursor
            .filter(|&(_, _, offset, _)| offset == cursor)
            .map_or(editor::CaretAffinity::Upstream, |(_, _, _, affinity)| {
                affinity
            });
        self.desired_x = self
            .layout
            .locate_with_affinity(cursor, affinity, theme::EDIT_STYLE)
            .1;
    }

    /// 编辑相关的按键。
    ///
    /// 显式传入 `buffer` 以解耦 `SourcePane` 与 `Shell`：两者作为 `App` 上独立字段可同时分别借用，
    /// 避免合并在一个结构体中时只能通过 `mem::take` 搬运排版结果。
    pub fn handle_key(
        &mut self,
        buffer: &mut TextBuffer,
        key: u16,
        shift: bool,
        ctrl: bool,
    ) -> KeyOutcome {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB,
            VK_UP,
        };
        let style = theme::EDIT_STYLE;

        match key {
            k if k == VK_LEFT.0 => {
                buffer.move_left(shift);
                self.remember_cursor(buffer, editor::CaretAffinity::Downstream);
                KeyOutcome::MOVED
            }
            k if k == VK_RIGHT.0 => {
                buffer.move_right(shift);
                self.remember_cursor(buffer, editor::CaretAffinity::Upstream);
                KeyOutcome::MOVED
            }
            k if k == VK_UP.0 || k == VK_DOWN.0 => {
                let delta = if k == VK_UP.0 { -1 } else { 1 };
                let (next, affinity) = self.layout.move_vertical_with_affinity(
                    buffer.cursor(),
                    self.caret_affinity(buffer),
                    delta,
                    self.desired_x,
                    style,
                );
                buffer.set_cursor(next, shift);
                self.remember_cursor(buffer, affinity);
                KeyOutcome::MOVED_VERTICALLY
            }
            k if k == VK_HOME.0 => {
                let (line, _) = self.layout.locate_with_affinity(
                    buffer.cursor(),
                    self.caret_affinity(buffer),
                    style,
                );
                let (start, _) = self.layout.line_bounds(line);
                buffer.set_cursor(if ctrl { 0 } else { start }, shift);
                self.remember_cursor(buffer, editor::CaretAffinity::Downstream);
                KeyOutcome::MOVED
            }
            k if k == VK_END.0 => {
                let (line, _) = self.layout.locate_with_affinity(
                    buffer.cursor(),
                    self.caret_affinity(buffer),
                    style,
                );
                let (_, end) = self.layout.line_bounds(line);
                buffer.set_cursor(if ctrl { buffer.text().len() } else { end }, shift);
                self.remember_cursor(buffer, editor::CaretAffinity::Upstream);
                KeyOutcome::MOVED
            }
            k if k == VK_BACK.0 => {
                buffer.delete_backward();
                KeyOutcome::EDITED
            }
            k if k == VK_DELETE.0 => {
                buffer.delete_forward();
                KeyOutcome::EDITED
            }
            k if k == VK_RETURN.0 => {
                buffer.insert("\n");
                KeyOutcome::EDITED
            }
            k if k == VK_TAB.0 => {
                buffer.indent_lines(None, shift);
                KeyOutcome::EDITED
            }
            _ if ctrl && key == b'A' as u16 => {
                buffer.select_all();
                self.remember_cursor(buffer, editor::CaretAffinity::Upstream);
                KeyOutcome::MOVED
            }
            _ => KeyOutcome::IGNORED,
        }
    }
}
