//! 焦点和 IME 由 App 路由，各页面共用 TextField。

use super::draw::{Align, DrawList, TextStyle};
use super::editor::TextBuffer;
use super::icons::Icon;
use super::layout::{Edges, Rect};
use super::text;
use super::theme::{self, Palette};
use crate::ui::interaction::ScrollState;

const MULTILINE_PAD_X: f32 = 12.0;
const MULTILINE_PAD_Y: f32 = 8.0;

/// 单行输入框。
///
/// 内容存储于 [`TextBuffer`] 中，光标、选区及 IME 组合串逻辑与编辑器共用，
/// 输入框只多两件事：横向滚动让光标可见、回车/Esc 交给调用方决定。
#[derive(Debug, Clone)]
pub struct TextField {
    scroll_y: f32,
    pub buffer: TextBuffer,
    pub placeholder: String,
    /// Semantic locale key for placeholders that should follow language changes.
    /// Raw/dynamic placeholders created with `new` leave this unset.
    placeholder_key: Option<&'static str>,
    placeholder_args: Vec<(&'static str, String)>,
    /// 横向滚动（像素）。文本比框宽时保证光标在视野里。
    scroll_x: f32,
    pub style: TextStyle,
    /// LaTeX 字段用公式对话框的多行编辑器和实时预览。
    pub(super) formula: bool,
    /// Script/config editors need a code-font multiline field independent of UI copy.
    code_multiline: bool,
    /// 跨多次垂直移动时保持首选列。
    vertical_goal: Option<(usize, u64, f32)>,
    manual_scroll: Option<(usize, u64)>,
    scrollbar: super::overlay_scrollbar::Interaction<()>,
}

/// 输入框上一次按键的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKey {
    /// 吃掉了，内容或光标变了。
    Edited,
    /// 回车。调用方决定是「确认」还是「提交搜索」。
    Submit,
    /// Esc。
    Cancel,
    /// 不是输入框认识的键。
    Ignored,
}

impl TextField {
    pub fn new(placeholder: impl Into<String>) -> Self {
        TextField {
            scroll_y: 0.0,
            buffer: TextBuffer::new(""),
            placeholder: placeholder.into(),
            placeholder_key: None,
            placeholder_args: Vec::new(),
            scroll_x: 0.0,
            style: TextStyle::Body,
            formula: false,
            code_multiline: false,
            vertical_goal: None,
            manual_scroll: None,
            scrollbar: super::overlay_scrollbar::Interaction::default(),
        }
    }

    /// Create a field whose placeholder is resolved at paint time, so a runtime
    /// language switch updates existing forms without rebuilding their state.
    pub fn localized(key: &'static str) -> Self {
        let mut field = Self::new("");
        field.set_localized_placeholder(key);
        field
    }

    pub fn set_localized_placeholder(&mut self, key: &'static str) {
        self.placeholder = mochi_i18n::text(key).to_owned();
        self.placeholder_key = Some(key);
        self.placeholder_args.clear();
    }

    pub fn set_localized_placeholder_message(
        &mut self,
        key: &'static str,
        args: &[(&'static str, String)],
    ) {
        self.placeholder = mochi_i18n::message(key, args);
        self.placeholder_key = Some(key);
        self.placeholder_args = args.to_vec();
    }

    fn current_placeholder(&self) -> String {
        match self.placeholder_key {
            Some(key) if self.placeholder_args.is_empty() => mochi_i18n::text(key).to_owned(),
            Some(key) => mochi_i18n::message(key, &self.placeholder_args),
            None => self.placeholder.clone(),
        }
    }

    pub fn with_text(mut self, text: &str) -> Self {
        self.buffer = TextBuffer::new(text);
        self.buffer.set_cursor(text.len(), false);
        self
    }

    pub fn formula(text: &str) -> Self {
        let mut field = Self::localized("ui.widgets.placeholder.latex_formula").with_text(text);
        field.formula = true;
        field.style = TextStyle::Mono;
        field
    }

    /// Mark this field as a code editor. Dialog layout and paint use this semantic flag
    /// instead of inferring behavior from a translated title.
    pub fn code_multiline(mut self) -> Self {
        self.code_multiline = true;
        self.style = TextStyle::DocumentMono;
        self
    }

    pub fn multiline(mut self) -> Self {
        self.code_multiline = true;
        self
    }

    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.text().is_empty() && self.buffer.composition().is_none()
    }

    pub fn clear(&mut self) {
        self.vertical_goal = None;
        self.manual_scroll = None;
        self.buffer = TextBuffer::new("");
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
    }

    pub fn set_text(&mut self, text: &str) {
        self.vertical_goal = None;
        self.manual_scroll = None;
        self.buffer = TextBuffer::new(text);
        self.buffer.set_cursor(text.len(), false);
        self.scroll_y = 0.0;
    }

    pub fn select_all(&mut self) {
        self.vertical_goal = None;
        self.buffer.select_all();
    }

    /// 插入普通字符。控制字符一律拒收，回车交由 [`Self::key`] 处理。
    pub fn char(&mut self, ch: char) -> bool {
        self.vertical_goal = None;
        if ch.is_control() {
            return false;
        }
        self.buffer.insert(&ch.to_string());
        true
    }

    /// 按键。`key` 是 Win32 虚拟键码；这里只认导航/删除/回车/Esc/全选。
    pub fn key(&mut self, key: u16, shift: bool, ctrl: bool) -> FieldKey {
        self.vertical_goal = None;
        #[cfg(windows)]
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT,
            VK_UP,
        };
        // macOS 不编译 Windows 绑定；键码是同一套数字虚拟键码（阶段 2 的 AppKit 壳
        // 另做 NSEvent.keyCode 映射，这里只保留控件自身的导航键语义）。
        #[cfg(not(windows))]
        mod vk {
            #[derive(Clone, Copy)]
            pub struct Vk(pub u16);
            pub const VK_BACK: Vk = Vk(0x08);
            pub const VK_DELETE: Vk = Vk(0x2E);
            pub const VK_DOWN: Vk = Vk(0x28);
            pub const VK_END: Vk = Vk(0x23);
            pub const VK_ESCAPE: Vk = Vk(0x1B);
            pub const VK_HOME: Vk = Vk(0x24);
            pub const VK_LEFT: Vk = Vk(0x25);
            pub const VK_RETURN: Vk = Vk(0x0D);
            pub const VK_RIGHT: Vk = Vk(0x27);
            pub const VK_UP: Vk = Vk(0x26);
            pub use Vk as _VkType;
        }
        #[cfg(not(windows))]
        use vk::{
            VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT,
            VK_UP,
        };
        match key {
            k if k == VK_RETURN.0 => FieldKey::Submit,
            k if k == VK_ESCAPE.0 => FieldKey::Cancel,
            k if k == VK_LEFT.0 => {
                self.buffer.move_left(shift);
                FieldKey::Edited
            }
            k if k == VK_RIGHT.0 => {
                self.buffer.move_right(shift);
                FieldKey::Edited
            }
            k if k == VK_HOME.0 || k == VK_UP.0 => {
                self.buffer.set_cursor(0, shift);
                FieldKey::Edited
            }
            k if k == VK_END.0 || k == VK_DOWN.0 => {
                let end = self.buffer.text().len();
                self.buffer.set_cursor(end, shift);
                FieldKey::Edited
            }
            k if k == VK_BACK.0 => {
                self.buffer.delete_backward();
                FieldKey::Edited
            }
            k if k == VK_DELETE.0 => {
                self.buffer.delete_forward();
                FieldKey::Edited
            }
            _ if ctrl && key == b'A' as u16 => {
                self.buffer.select_all();
                FieldKey::Edited
            }
            _ => FieldKey::Ignored,
        }
    }

    /// 点击定位光标。`x` 是相对文字起点（已扣掉内边距）的横坐标。
    pub fn click(&mut self, x: f32, extend: bool) {
        self.vertical_goal = None;
        let (shown, _) = self.buffer.display_text();
        let offset = offset_at_x(&shown, self.style, x + self.scroll_x);
        let source = self.buffer.source_offset_from_display(offset);
        self.buffer.set_cursor(source, extend);
    }

    /// 光标相对文字起点的横坐标（已扣掉滚动）。IME 候选窗定位要它。
    pub fn caret_x(&self) -> f32 {
        let (shown, _) = self.buffer.display_text();
        let cursor = self.buffer.display_cursor();
        text::caret_x(&shown, cursor, self.style) - self.scroll_x
    }

    fn masked(&self) -> Self {
        let source = self.text();
        let mut masked = if let Some(key) = self.placeholder_key {
            let mut field = TextField::localized(key);
            field.placeholder_args = self.placeholder_args.clone();
            field
        } else {
            TextField::new(&self.placeholder)
        };
        masked.style = self.style;
        masked.set_text(&"•".repeat(source.chars().count()));
        let (a, b) = self.buffer.selection();
        let cursor = self.buffer.cursor();
        let anchor = if cursor == a { b } else { a };
        masked
            .buffer
            .set_cursor(source[..anchor].chars().count() * '•'.len_utf8(), false);
        masked
            .buffer
            .set_cursor(source[..cursor].chars().count() * '•'.len_utf8(), true);
        masked.scroll_x = self.scroll_x;
        masked
    }

    pub fn click_masked(&mut self, x: f32, extend: bool) {
        let mut masked = self.masked();
        masked.click(x, false);
        let count = masked.text()[..masked.buffer.cursor()].chars().count();
        let offset = self
            .text()
            .char_indices()
            .nth(count)
            .map(|(i, _)| i)
            .unwrap_or(self.text().len());
        self.buffer.set_cursor(offset, extend);
    }

    pub fn paint_masked(
        &mut self,
        list: &mut DrawList,
        rect: Rect,
        focused: bool,
        p: &Palette,
        look: FieldLook,
    ) {
        let mut masked = self.masked();
        masked.paint(list, rect, focused, p, look);
        self.scroll_x = masked.scroll_x;
    }

    /// 在不可变的呈现环节之前同步单行字段的滚动。
    /// 之后指针命中测试和 IME 就能使用与绘制的光标相同的滚动值。
    pub fn sync_singleline_scroll(&mut self, width: f32) {
        let width = width.max(1.0);
        let (shown, _) = self.buffer.display_text();
        let caret_abs = text::caret_x(&shown, self.buffer.display_cursor(), self.style);
        if caret_abs - self.scroll_x > width - 2.0 {
            self.scroll_x = caret_abs - width + 2.0;
        } else if caret_abs - self.scroll_x < 0.0 {
            self.scroll_x = caret_abs;
        }
        let total = text::measure(&shown, self.style);
        self.scroll_x = ScrollState::from_overflow(total - width + 2.0).clamp(self.scroll_x);
    }

    fn multiline_text_layout(&self, width: f32) -> super::editor::EditorLayout {
        let (shown, _) = self.buffer.display_text();
        super::editor::layout(
            &shown,
            self.style,
            (width - MULTILINE_PAD_X * 2.0).max(40.0),
        )
    }

    /// 整个字段宽度下的自然高度，含文本内边距。
    /// 自动增高的输入框必须用与绘制相同的视口来测量。
    pub fn multiline_height(&self, width: f32) -> f32 {
        self.multiline_text_layout(width).height + MULTILINE_PAD_Y * 2.0
    }

    /// `rect` 是整个框（含边框与内边距）。
    fn multiline_layout(&self, rect: Rect) -> (Rect, super::editor::EditorLayout) {
        let editor_padding = super::editor::EDITOR_PADDING;
        let area = Rect::new(
            rect.left - (editor_padding - MULTILINE_PAD_X),
            rect.top - (editor_padding - MULTILINE_PAD_Y),
            rect.right + (editor_padding - MULTILINE_PAD_X),
            rect.bottom + (editor_padding - MULTILINE_PAD_Y),
        );
        (area, self.multiline_text_layout(rect.width()))
    }
    pub fn multiline_caret(&self, rect: Rect) -> Rect {
        let (area, lay) = self.multiline_layout(rect);
        super::editor::caret_rect(area, &lay, &self.buffer, self.style, self.scroll_y)
    }
    pub fn at_arrow_boundary(&self, rect: Rect, key: u16) -> bool {
        if self.buffer.composition().is_some() || self.buffer.has_selection() {
            return false;
        }
        let cursor = self.buffer.cursor();
        match key {
            0x25 => cursor == 0,
            0x27 => cursor >= self.buffer.text().len(),
            0x26 => {
                let (_, lay) = self.multiline_layout(rect);
                lay.locate(cursor, self.style).0 == 0
            }
            0x28 => {
                let (_, lay) = self.multiline_layout(rect);
                let end_line = lay.locate(self.buffer.text().len(), self.style).0;
                lay.locate(cursor, self.style).0 >= end_line
            }
            _ => false,
        }
    }
    pub fn multiline_click(&mut self, rect: Rect, x: f32, y: f32) {
        self.multiline_select(rect, x, y, false);
    }
    pub fn multiline_select(&mut self, rect: Rect, x: f32, y: f32, extend: bool) {
        self.vertical_goal = None;
        self.manual_scroll = None;
        let (_, lay) = self.multiline_layout(rect);
        let line = lay.line_at(y - rect.top - MULTILINE_PAD_Y + self.scroll_y, self.style);
        let offset = lay.offset_at(line, x - rect.left - MULTILINE_PAD_X, self.style);
        let offset = self.buffer.source_offset_from_display(offset);
        self.buffer.set_cursor(offset, extend);
    }
    pub fn multiline_scrollbar_bar(&self, rect: Rect) -> Option<super::overlay_scrollbar::Bar> {
        let (_, lay) = self.multiline_layout(rect);
        let max_scroll =
            ScrollState::from_overflow(lay.height - rect.height() + MULTILINE_PAD_Y * 2.0)
                .max_offset();
        if max_scroll <= 0.5 || rect.height() <= 16.0 || rect.width() <= 24.0 {
            return None;
        }
        super::overlay_scrollbar::Bar::new(
            rect,
            super::overlay_scrollbar::Axis::Vertical,
            max_scroll,
            self.scroll_y,
            false,
        )
    }
    pub fn multiline_scrollbar_hit(&self, rect: Rect, x: f32, y: f32) -> bool {
        self.multiline_scrollbar_bar(rect)
            .is_some_and(|bar| bar.hotzone.contains(x, y))
    }
    pub fn multiline_scrollbar_hover(&mut self, rect: Rect, x: f32, y: f32) -> bool {
        match self.multiline_scrollbar_bar(rect) {
            Some(bar) => self.scrollbar.pointer(&[((), bar)], x, y),
            None => self.scrollbar.pointer(&[], x, y),
        }
    }
    pub fn multiline_scrollbar_begin(&mut self, rect: Rect, x: f32, y: f32) -> bool {
        let Some(bar) = self.multiline_scrollbar_bar(rect) else {
            return false;
        };
        let Some(((), next)) = self.scrollbar.begin(&[((), bar)], x, y) else {
            return false;
        };
        self.scroll_y = ScrollState::from_max(bar.max).clamp(next);
        self.manual_scroll = Some((self.buffer.cursor(), self.buffer.revision()));
        true
    }
    pub fn multiline_scrollbar_drag(&mut self, rect: Rect, x: f32, y: f32) -> bool {
        let Some(bar) = self.multiline_scrollbar_bar(rect) else {
            self.scrollbar.end();
            return false;
        };
        let Some(((), next)) = self.scrollbar.drag_to(&[((), bar)], x, y) else {
            return false;
        };
        let next = ScrollState::from_max(bar.max).clamp(next);
        let changed = (self.scroll_y - next).abs() > 0.05;
        self.scroll_y = next;
        self.manual_scroll = Some((self.buffer.cursor(), self.buffer.revision()));
        changed
    }
    pub fn multiline_scrollbar_dragging(&self) -> bool {
        self.scrollbar.dragging()
    }
    pub fn multiline_scrollbar_end(&mut self) -> bool {
        self.scrollbar.end()
    }
    pub fn multiline_scrollbar_leave(&mut self) -> bool {
        self.scrollbar
            .pointer(&[], f32::NEG_INFINITY, f32::NEG_INFINITY)
    }
    pub fn multiline_key(&mut self, rect: Rect, key: u16, shift: bool, ctrl: bool) -> FieldKey {
        if key == 13 && !ctrl {
            self.vertical_goal = None;
            self.buffer.insert("\n");
            return FieldKey::Edited;
        }
        let (_, lay) = self.multiline_layout(rect);
        if key == 38 || key == 40 || (!ctrl && (key == 0x21 || key == 0x22)) {
            let cursor = self.buffer.cursor();
            let revision = self.buffer.revision();
            let x = self
                .vertical_goal
                .filter(|(at, rev, _)| *at == cursor && *rev == revision)
                .map_or_else(|| lay.locate(cursor, self.style).1, |(_, _, x)| x);
            let step = match key {
                38 => -1,
                40 => 1,
                _ => {
                    let line_h = self.style.line_height().max(1.0);
                    let page_lines = ((rect.height() - MULTILINE_PAD_Y * 2.0).max(line_h) / line_h)
                        .floor()
                        .max(1.0) as i32;
                    if key == 0x21 {
                        -page_lines
                    } else {
                        page_lines
                    }
                }
            };
            let next = lay.move_vertical(self.buffer.cursor(), step, x, self.style);
            self.buffer.set_cursor(next, shift);
            self.vertical_goal = Some((next, revision, x));
            self.manual_scroll = None;
            return FieldKey::Edited;
        }
        if !ctrl && (key == 36 || key == 35) {
            self.vertical_goal = None;
            let (i, _) = lay.locate(self.buffer.cursor(), self.style);
            let (a, b) = lay.line_bounds(i);
            self.buffer.set_cursor(if key == 36 { a } else { b }, shift);
            return FieldKey::Edited;
        }
        self.key(key, shift, ctrl)
    }
    pub fn paint_multiline(&mut self, list: &mut DrawList, rect: Rect, focused: bool, p: &Palette) {
        self.paint_multiline_with_look(list, rect, focused, p, FieldLook::dialog(p));
    }
    pub fn sync_multiline_scroll(&mut self, rect: Rect) {
        let (area, lay) = self.multiline_layout(rect);
        if self.manual_scroll == Some((self.buffer.cursor(), self.buffer.revision()))
            && self.buffer.composition().is_none()
        {
            self.scroll_y = self.scroll_y.clamp(
                0.0,
                ScrollState::from_overflow(lay.height - rect.height() + MULTILINE_PAD_Y * 2.0)
                    .max_offset(),
            );
            return;
        }
        self.manual_scroll = None;
        let caret = super::editor::caret_rect(area, &lay, &self.buffer, self.style, self.scroll_y);
        if caret.top < rect.top + MULTILINE_PAD_Y {
            self.scroll_y -= (rect.top + MULTILINE_PAD_Y) - caret.top;
        } else if caret.bottom > rect.bottom - MULTILINE_PAD_Y {
            self.scroll_y += caret.bottom - (rect.bottom - MULTILINE_PAD_Y);
        }
        self.scroll_y = self.scroll_y.clamp(
            0.0,
            ScrollState::from_overflow(lay.height - rect.height() + MULTILINE_PAD_Y * 2.0)
                .max_offset(),
        );
    }
    pub fn scroll_multiline(&mut self, rect: Rect, step: f32) {
        let (_, layout) = self.multiline_layout(rect);
        self.scroll_y = (self.scroll_y - step).clamp(
            0.0,
            (layout.height - rect.height() + MULTILINE_PAD_Y * 2.0).max(0.0),
        );
        self.manual_scroll = Some((self.buffer.cursor(), self.buffer.revision()));
    }
    #[cfg(test)]
    pub(crate) fn multiline_scroll_offset(&self) -> f32 {
        self.scroll_y
    }
    pub fn paint_multiline_with_look(
        &mut self,
        list: &mut DrawList,
        rect: Rect,
        focused: bool,
        p: &Palette,
        look: FieldLook,
    ) {
        if focused {
            // sync 保留手动位置，同时在输入框高度变化时重新限制滚动范围。
            self.sync_multiline_scroll(rect);
        }
        let (area, lay) = self.multiline_layout(rect);
        // 非焦点表面也会改变尺寸，其已有滚动位置必须保持在当前内容范围内。
        self.scroll_y = self.scroll_y.clamp(
            0.0,
            ScrollState::from_overflow(lay.height - rect.height() + MULTILINE_PAD_Y * 2.0)
                .max_offset(),
        );
        if let Some(bg) = look.background {
            list.rounded_surface(rect, look.radius, bg);
        }
        if let Some(border) = look.border {
            let color = if focused {
                look.focus_ring.unwrap_or(border)
            } else {
                border
            };
            list.rounded_border(rect, look.radius, color);
            if focused && look.focus_ring.is_some() {
                list.rounded_border(
                    rect.inset(Edges::xy(1.0, 1.0)),
                    (look.radius - 1.0).max(0.0),
                    color,
                );
            }
        }
        list.push_clip(rect);
        if self.is_empty() && !focused {
            list.text(
                Rect::new(
                    rect.left + MULTILINE_PAD_X,
                    rect.top + MULTILINE_PAD_Y,
                    rect.right - MULTILINE_PAD_X,
                    rect.top + MULTILINE_PAD_Y + self.style.line_height(),
                ),
                self.current_placeholder(),
                self.style,
                p.muted,
            );
        }
        super::editor::paint(
            list,
            area,
            &self.buffer,
            &lay,
            self.style,
            self.scroll_y,
            focused,
            p,
        );
        if let Some(bar) = self.multiline_scrollbar_bar(rect) {
            if self.scrollbar.hover.is_some() || self.scrollbar.dragging() {
                self.scrollbar.paint(list, &[((), bar)], p);
            } else {
                list.rounded_rect_alpha(
                    Rect::from_size(rect.right - 6.0, bar.thumb.top, 3.0, bar.thumb.height()),
                    1.5,
                    p.muted,
                    if focused { 0.55 } else { 0.35 },
                );
            }
        }
        list.pop_clip();
    }

    ///
    /// 样式：背景色、1px 边框、圆角，
    /// 聚焦时加一圈聚焦环。`focused` 决定画不画光标与聚焦环。
    pub fn paint(
        &mut self,
        list: &mut DrawList,
        rect: Rect,
        focused: bool,
        p: &Palette,
        look: FieldLook,
    ) {
        if rect.is_empty() {
            return;
        }
        if let Some(bg) = look.background {
            list.rounded_surface(rect, look.radius, bg);
        }
        if let Some(border) = look.border {
            list.rounded_border(
                rect,
                look.radius,
                if focused {
                    look.focus_ring.unwrap_or(border)
                } else {
                    border
                },
            );
            if focused {
                if let Some(color) = look.focus_ring {
                    list.rounded_border(
                        rect.inset(Edges::xy(1.0, 1.0)),
                        (look.radius - 1.0).max(0.0),
                        color,
                    );
                }
            }
        }

        let inner = rect.inset(Edges {
            left: look.padding_left,
            top: 0.0,
            right: look.padding_right,
            bottom: 0.0,
        });
        if inner.is_empty() {
            return;
        }
        if let Some(icon) = look.leading_icon {
            // 图标在左内边距里居中
            let box_rect = Rect::new(
                rect.left + (look.padding_left - 16.0) / 2.0,
                rect.top,
                rect.left + (look.padding_left + 16.0) / 2.0,
                rect.bottom,
            );
            list.icon_centered(box_rect, icon, 16.0, p.muted);
        }

        // 先同步滚动使光标可见再绘制，避免渲染出上一帧的旧滚动位置
        self.sync_singleline_scroll(inner.width());
        let (shown, comp) = self.buffer.display_text();
        let total = text::measure(&shown, self.style);

        list.push_clip(inner);
        let text_left = inner.left - self.scroll_x;
        if shown.is_empty() {
            list.text(
                Rect::new(inner.left, inner.top, inner.right, inner.bottom),
                self.current_placeholder(),
                self.style,
                p.muted,
            );
        } else {
            // 选区高亮
            // IME 组合串会在绘制时临时替换选区，显示文本的长度因此可能
            // 小于原始选区。此时不能再按提交文本的选区去切片，否则会越界
            // panic（例如全选英文名称后输入中文）。组合串自身会单独绘制。
            if focused && self.buffer.has_selection() && self.buffer.composition().is_none() {
                let (a, b) = self.buffer.selection();
                let x0 = text_left + text::caret_x(&shown, a, self.style);
                let x1 = text_left + text::caret_x(&shown, b, self.style);
                let pad = (inner.height() - self.style.line_height()) / 2.0;
                list.rect(
                    Rect::new(x0, inner.top + pad, x1, inner.bottom - pad),
                    theme::mix(p.accent, p.background, 0.25),
                );
            }
            list.text(
                Rect::new(text_left, inner.top, text_left + total + 4.0, inner.bottom),
                shown.clone(),
                self.style,
                p.foreground,
            );
            // 组合串下划线
            if let Some((a, b)) = comp {
                let x0 = text_left + text::caret_x(&shown, a, self.style);
                let x1 = text_left + text::caret_x(&shown, b, self.style);
                let pad = (inner.height() - self.style.line_height()) / 2.0;
                list.hline(x0, x1, inner.bottom - pad - 1.0, p.foreground);
            }
        }
        if focused {
            let x = inner.left + self.caret_x();
            let pad = (inner.height() - self.style.line_height()) / 2.0;
            list.caret(
                Rect::new(x, inner.top + pad, x + 1.0, inner.bottom - pad),
                p.foreground,
            );
        }
        list.pop_clip();
    }
}

/// 输入框外观。不同位置的输入框长得不一样（侧栏搜索框有边框和放大镜，
/// 导航轨的新建库输入框是石板蓝细边），差异全收在这里。
#[derive(Debug, Clone, Copy)]
pub struct FieldLook {
    pub radius: f32,
    pub background: Option<u32>,
    pub border: Option<u32>,
    pub focus_ring: Option<u32>,
    pub padding_left: f32,
    pub padding_right: f32,
    pub leading_icon: Option<Icon>,
}

impl FieldLook {
    /// `px-1 py-0.5 bg-surface border border-[#3C5A78] rounded`（GlobalNavigation 新建库）。
    pub fn inline(p: &Palette) -> Self {
        FieldLook {
            radius: theme::RADIUS_CONTROL,
            background: Some(p.surface),
            border: Some(p.border_strong()),
            focus_ring: Some(p.focus_ring()),
            padding_left: 4.0,
            padding_right: 4.0,
            leading_icon: None,
        }
    }

    /// `px-1 py-0.5 bg-surface border border-accent rounded`（FileTreeNode 的 InlineEditor）。
    pub fn inline_accent(p: &Palette) -> Self {
        FieldLook {
            radius: theme::RADIUS_CONTROL,
            background: Some(p.surface),
            border: Some(p.border_strong()),
            focus_ring: Some(p.focus_ring()),
            padding_left: 4.0,
            padding_right: 4.0,
            leading_icon: None,
        }
    }

    /// `px-3 py-2 text-sm border border-border rounded bg-background`（对话框里的输入框）。
    pub fn dialog(p: &Palette) -> Self {
        FieldLook {
            radius: theme::RADIUS_CONTROL,
            background: Some(p.background),
            border: Some(p.border_strong()),
            focus_ring: Some(p.focus_ring()),
            padding_left: 12.0,
            padding_right: 12.0,
            leading_icon: None,
        }
    }

    /// `pl-8 pr-8 py-1.5 bg-background border border-border rounded` + 放大镜（Sidebar 搜索框）。
    pub fn search(p: &Palette) -> Self {
        FieldLook {
            radius: theme::RADIUS_CONTROL,
            background: Some(p.background),
            border: Some(p.border_strong()),
            focus_ring: Some(p.focus_ring()),
            padding_left: 32.0,
            padding_right: 32.0,
            leading_icon: Some(Icon::SEARCH),
        }
    }

    /// 无边框、透明底（对话框里的大输入框）。
    pub fn bare() -> Self {
        FieldLook {
            radius: 0.0,
            background: None,
            border: None,
            focus_ring: None,
            padding_left: 0.0,
            padding_right: 0.0,
            leading_icon: None,
        }
    }
}

/// 一段文本里横坐标 `x` 落在哪个字节偏移上（就近原则：点在字的右半边算下一个）。
pub fn offset_at_x(s: &str, style: TextStyle, x: f32) -> usize {
    if let Some(shape) = super::measurement::shape(s, style, text::Emphasis::None) {
        return shape.hit(x).min(s.len());
    }
    let mut acc = 0.0;
    for (i, ch) in s.char_indices() {
        let w = style.advance_em(ch) * style.font_size();
        if x < acc + w / 2.0 {
            return i;
        }
        acc += w;
    }
    s.len()
}

// Compatibility export: every existing surface uses the same popup component.
pub use super::popup_menu::{Menu, MenuItem};
#[cfg(test)]
use super::popup_menu::{
    MENU_ITEM_HEIGHT, MENU_MAX_LIST_HEIGHT, MENU_PADDING, MENU_SEARCH_HEIGHT, MENU_SEPARATOR_HEIGHT,
};

// ---------- 模态对话框 ----------

/// 对话框按钮的三种样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// 独占一行、放在操作按钮上方的小型可选偏好。
    Checkbox(bool),
    /// `text-foreground hover:bg-background`。
    Ghost,
    /// 中性高对比主操作，底色和文字统一使用主题按钮令牌。
    Primary,
    /// `border border-red-500/40 text-red-600`。
    Danger,
}

mod dialog;
pub use dialog::*;

#[cfg(test)]
mod tests;
