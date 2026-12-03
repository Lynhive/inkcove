//! 通用模态对话框组件（支持确认、单字段输入、多字段带标签表单与 Markdown 说明）。

use super::*;
use crate::ui::interaction::ScrollState;
use crate::ui::{ai_markdown, math_editor};

#[derive(Debug, Clone, PartialEq)]
pub struct DialogButton<A: Clone> {
    pub label: String,
    pub kind: ButtonKind,
    pub action: A,
}

/// 多字段通用对话框中的单个带标签输入项。
#[derive(Debug, Clone)]
pub struct DialogField {
    pub label: String,
    pub field: TextField,
}

impl DialogField {
    pub fn new(label: impl Into<String>, field: TextField) -> Self {
        Self {
            label: label.into(),
            field,
        }
    }
}

/// 通用模态对话框：支持确认提示、单输入提示以及带标签的多字段表单（`Tab` / `Shift+Tab` 焦点循环）。
#[derive(Debug, Clone)]
pub struct Dialog<A: Clone> {
    pub title: String,
    pub description: String,
    pub field: Option<TextField>,
    pub fields: Vec<DialogField>,
    pub active_field: usize,
    pub error: String,
    /// 普通警告说明，或可滚动的 Markdown 更新日志。
    pub note: Option<DialogNote>,
    pub buttons: Vec<DialogButton<A>>,
    /// 点空白/×/Esc 时的动作。
    pub dismiss: A,
    pub hover: Option<usize>,
}

pub const DIALOG_WIDTH: f32 = 400.0;
pub const DIALOG_FORM_WIDTH: f32 = 440.0;
pub const DIALOG_CLOSE_HOVER: usize = usize::MAX;

#[derive(Debug, Clone)]
pub enum DialogNote {
    Plain(String),
    Markdown { source: String, scroll: f32 },
}

impl From<String> for DialogNote {
    fn from(source: String) -> Self {
        Self::Plain(source)
    }
}

impl From<&str> for DialogNote {
    fn from(source: &str) -> Self {
        Self::Plain(source.into())
    }
}

impl std::ops::Deref for DialogNote {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Self::Plain(source) | Self::Markdown { source, .. } => source,
        }
    }
}
pub(super) const DIALOG_PADDING: f32 = 24.0;
const BUTTON_HEIGHT: f32 = 36.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogHit {
    Close,
    Field(usize),
    Button(usize),
    /// 对话框内部但不在任何控件上。
    Inside,
    /// 遮罩层。
    Outside,
}

impl<A: Clone> Dialog<A> {
    pub fn confirm(
        title: impl Into<String>,
        description: impl Into<String>,
        note: Option<DialogNote>,
        buttons: Vec<DialogButton<A>>,
        dismiss: A,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note,
            buttons,
            dismiss,
            hover: None,
        }
    }

    pub fn prompt(
        title: impl Into<String>,
        description: impl Into<String>,
        field: TextField,
        buttons: Vec<DialogButton<A>>,
        dismiss: A,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            field: Some(field),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons,
            dismiss,
            hover: None,
        }
    }

    pub fn form(
        title: impl Into<String>,
        description: impl Into<String>,
        fields: Vec<DialogField>,
        buttons: Vec<DialogButton<A>>,
        dismiss: A,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            field: None,
            fields,
            active_field: 0,
            error: String::new(),
            note: None,
            buttons,
            dismiss,
            hover: None,
        }
    }

    pub fn outer_width(&self) -> f32 {
        if self.fields.is_empty() {
            DIALOG_WIDTH
        } else {
            DIALOG_FORM_WIDTH
        }
    }

    pub fn field_count(&self) -> usize {
        if !self.fields.is_empty() {
            self.fields.len()
        } else {
            usize::from(self.field.is_some())
        }
    }

    pub fn active_field_index(&self) -> usize {
        self.active_field.min(self.field_count().saturating_sub(1))
    }

    pub fn field_at(&self, index: usize) -> Option<&TextField> {
        if !self.fields.is_empty() {
            self.fields.get(index).map(|df| &df.field)
        } else if index == 0 {
            self.field.as_ref()
        } else {
            None
        }
    }

    pub fn field_at_mut(&mut self, index: usize) -> Option<&mut TextField> {
        if !self.fields.is_empty() {
            self.fields.get_mut(index).map(|df| &mut df.field)
        } else if index == 0 {
            self.field.as_mut()
        } else {
            None
        }
    }

    pub fn focused_field(&self) -> Option<&TextField> {
        self.field_at(self.active_field_index())
    }

    pub fn focused_field_mut(&mut self) -> Option<&mut TextField> {
        let idx = self.active_field_index();
        self.field_at_mut(idx)
    }

    pub fn field_text(&self, index: usize) -> &str {
        self.field_at(index).map(|f| f.text()).unwrap_or("")
    }

    pub fn focus_field(&mut self, index: usize) {
        if index < self.field_count() {
            self.active_field = index;
        }
    }

    pub fn cycle_field(&mut self, reverse: bool) -> bool {
        let count = self.field_count();
        if count <= 1 {
            return false;
        }
        let cur = self.active_field_index();
        self.active_field = if reverse {
            (cur + count - 1) % count
        } else {
            (cur + 1) % count
        };
        true
    }

    pub fn primary_buffer_identity(&self) -> Option<u64> {
        self.field_at(0).map(|f| f.buffer.identity())
    }

    pub(super) fn markdown_layout(&self) -> Option<std::rc::Rc<ai_markdown::Layout>> {
        match self.note.as_ref()? {
            DialogNote::Markdown { source, .. } => Some(ai_markdown::layout(
                source,
                self.outer_width() - DIALOG_PADDING * 2.0 - 32.0,
                true,
            )),
            _ => None,
        }
    }

    fn note_height(&self, viewport: Rect) -> f32 {
        if let Some(layout) = self.markdown_layout() {
            (layout.height + 24.0)
                .min(480.0)
                .min((viewport.height() - 220.0).max(48.0))
        } else {
            self.note_lines().len().max(1) as f32 * 20.0 + 24.0
        }
    }

    pub fn scroll_note(&mut self, viewport: Rect, x: f32, y: f32, delta: f32) {
        let Some(layout) = self.markdown_layout() else {
            return;
        };
        let Some(rect) = self.parts(viewport).2 else {
            return;
        };
        if rect.contains(x, y) {
            if let Some(DialogNote::Markdown { scroll, .. }) = self.note.as_mut() {
                *scroll = ScrollState::from_overflow(layout.height - rect.height() + 24.0)
                    .clamp(*scroll - delta);
            }
        }
    }

    pub fn note_link_at(&self, viewport: Rect, x: f32, y: f32) -> Option<String> {
        let layout = self.markdown_layout()?;
        let rect = self.parts(viewport).2?;
        let clip = Rect::new(
            rect.left + 12.0,
            rect.top + 12.0,
            rect.right - 20.0,
            rect.bottom - 12.0,
        );
        if !clip.contains(x, y) {
            return None;
        }
        let Some(DialogNote::Markdown { scroll, .. }) = &self.note else {
            return None;
        };
        let scroll = ScrollState::new(layout.height, clip.height()).clamp(*scroll);
        layout
            .link_at(x - clip.left, y - clip.top + scroll, None)
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))
    }

    pub fn is_math_editor(&self) -> bool {
        self.fields.is_empty() && self.field.as_ref().is_some_and(|field| field.formula)
    }
    pub fn is_multiline_editor(&self) -> bool {
        self.fields.is_empty()
            && (self.is_math_editor()
                || self
                    .field
                    .as_ref()
                    .is_some_and(|field| field.code_multiline))
    }

    fn note_lines(&self) -> Vec<String> {
        let width = self.outer_width();
        self.note
            .as_deref()
            .map(|note| {
                note.split('\n')
                    .flat_map(|line| {
                        text::wrap_runs(
                            &[text::Run::plain(line)],
                            TextStyle::Label,
                            width - DIALOG_PADDING * 2.0 - 56.0,
                        )
                        .into_iter()
                        .map(|runs| runs.into_iter().map(|r| r.text).collect::<String>())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn action_button_rows(&self) -> usize {
        let inner_w = (self.outer_width() - DIALOG_PADDING * 2.0).max(48.0);
        let mut rows = 1usize;
        let mut used = 0.0f32;
        for b in self.buttons.iter().rev() {
            if matches!(b.kind, ButtonKind::Checkbox(_)) {
                continue;
            }
            let w = (text::measure(&b.label, TextStyle::Label) + 32.0).min(inner_w);
            if used > 0.0 && used + w > inner_w {
                rows += 1;
                used = 0.0;
            }
            used += w + 8.0;
        }
        rows
    }

    fn form_fields_height(&self) -> f32 {
        if !self.fields.is_empty() {
            let mut h = 0.0;
            for (i, df) in self.fields.iter().enumerate() {
                if !df.label.is_empty() {
                    h += 24.0;
                }
                h += 38.0;
                h += if i + 1 == self.fields.len() {
                    16.0
                } else {
                    12.0
                };
            }
            if !self.error.is_empty() {
                h += 18.0;
            }
            h
        } else if self.field.is_some() {
            38.0 + 16.0 + if self.error.is_empty() { 0.0 } else { 18.0 }
        } else {
            0.0
        }
    }

    /// 内容高度包含标题、描述、可选单/多输入框及错误、说明框和按钮，并计入各段间距。
    pub fn rect(&self, viewport: Rect) -> Rect {
        if self.is_multiline_editor() {
            return math_editor::layout(viewport).dialog;
        }
        let width = self.outer_width();
        let mut h = DIALOG_PADDING * 2.0 + TextStyle::Large.line_height().max(28.0) + 8.0;
        if !self.description.is_empty() {
            h += 20.0 + 16.0;
        }
        h += self.form_fields_height();
        if self.note.is_some() {
            h += self.note_height(viewport) + 20.0;
        }
        let btn_rows = self.action_button_rows();
        h += btn_rows as f32 * BUTTON_HEIGHT + btn_rows.saturating_sub(1) as f32 * 8.0;
        h += self
            .buttons
            .iter()
            .filter(|b| matches!(b.kind, ButtonKind::Checkbox(_)))
            .count() as f32
            * 28.0;
        let left = ((viewport.left + viewport.right) / 2.0 - width / 2.0).round();
        let top = ((viewport.top + viewport.bottom) / 2.0 - h / 2.0).round();
        Rect::from_size(left, top, width, h)
    }

    pub fn field_rects(&self, viewport: Rect) -> Vec<Rect> {
        if self.is_multiline_editor() {
            return self.parts(viewport).1.into_iter().collect();
        }
        let r = self.rect(viewport);
        let mut y = r.top + DIALOG_PADDING + TextStyle::Large.line_height().max(28.0) + 8.0;
        if !self.description.is_empty() {
            y += 20.0 + 16.0;
        }
        if !self.fields.is_empty() {
            let mut out = Vec::with_capacity(self.fields.len());
            for (i, df) in self.fields.iter().enumerate() {
                if !df.label.is_empty() {
                    y += 24.0;
                }
                let fr = Rect::new(
                    r.left + DIALOG_PADDING,
                    y,
                    r.right - DIALOG_PADDING,
                    y + 38.0,
                );
                out.push(fr);
                y += 38.0
                    + if i + 1 == self.fields.len() {
                        16.0
                    } else {
                        12.0
                    };
            }
            out
        } else if self.field.is_some() {
            vec![Rect::new(
                r.left + DIALOG_PADDING,
                y,
                r.right - DIALOG_PADDING,
                y + 38.0,
            )]
        } else {
            Vec::new()
        }
    }

    pub fn field_rect_at(&self, viewport: Rect, index: usize) -> Option<Rect> {
        self.field_rects(viewport).into_iter().nth(index)
    }

    pub fn field_text_left_at(&self, viewport: Rect, index: usize) -> Option<f32> {
        self.field_rect_at(viewport, index).map(|f| f.left + 12.0)
    }

    pub(crate) fn parts(
        &self,
        viewport: Rect,
    ) -> (Rect, Option<Rect>, Option<Rect>, Vec<Rect>, Rect) {
        if self.is_multiline_editor() {
            let layout = math_editor::layout(viewport);
            let mut x = layout.dialog.right - DIALOG_PADDING;
            let mut buttons = self
                .buttons
                .iter()
                .rev()
                .map(|button| {
                    let width = text::measure(&button.label, TextStyle::Label) + 32.0;
                    let rect = Rect::from_size(x - width, layout.footer, width, BUTTON_HEIGHT);
                    x -= width + 8.0;
                    rect
                })
                .collect::<Vec<_>>();
            buttons.reverse();
            return (
                layout.title,
                Some(if self.is_math_editor() {
                    layout.editor
                } else {
                    Rect::new(
                        layout.dialog.left + 24.0,
                        layout.dialog.top + 100.0,
                        layout.dialog.right - 24.0,
                        layout.footer - 32.0,
                    )
                }),
                None,
                buttons,
                layout.close,
            );
        }
        let r = self.rect(viewport);
        let mut y = r.top + DIALOG_PADDING;
        let title = Rect::new(
            r.left + DIALOG_PADDING,
            y,
            r.right - DIALOG_PADDING - 32.0,
            y + TextStyle::Large.line_height().max(28.0),
        );
        y += title.height() + 8.0;
        if !self.description.is_empty() {
            y += 20.0 + 16.0;
        }
        let active_field_rect = if !self.fields.is_empty() {
            let rects = self.field_rects(viewport);
            y += self.form_fields_height();
            rects.get(self.active_field_index()).copied()
        } else {
            self.field.as_ref().map(|_| {
                let f = Rect::new(
                    r.left + DIALOG_PADDING,
                    y,
                    r.right - DIALOG_PADDING,
                    y + 38.0,
                );
                y += 38.0 + 16.0;
                if !self.error.is_empty() {
                    y += 18.0;
                }
                f
            })
        };
        let note = self.note.as_ref().map(|_| {
            let height = self.note_height(viewport);
            let n = Rect::new(
                r.left + DIALOG_PADDING,
                y,
                r.right - DIALOG_PADDING,
                y + height,
            );
            y += height + 20.0;
            n
        });
        let mut buttons = Vec::new();
        let checkboxes = self
            .buttons
            .iter()
            .filter(|b| matches!(b.kind, ButtonKind::Checkbox(_)))
            .count();
        let mut checkbox_y = y + checkboxes as f32 * 28.0;
        let inner_left = r.left + DIALOG_PADDING;
        let inner_right = r.right - DIALOG_PADDING;
        let max_btn_w = (inner_right - inner_left).max(48.0);
        let mut btn_y = checkbox_y;
        let mut x = inner_right;
        for b in self.buttons.iter().rev() {
            if matches!(b.kind, ButtonKind::Checkbox(_)) {
                checkbox_y -= 28.0;
                buttons.push(Rect::new(
                    inner_left,
                    checkbox_y,
                    inner_right,
                    checkbox_y + 24.0,
                ));
                continue;
            }
            let w = (text::measure(&b.label, TextStyle::Label) + 32.0).min(max_btn_w);
            if x < inner_right && x - w < inner_left {
                x = inner_right;
                btn_y += BUTTON_HEIGHT + 8.0;
            }
            buttons.push(Rect::new(x - w, btn_y, x, btn_y + BUTTON_HEIGHT));
            x -= w + 8.0;
        }
        buttons.reverse();
        let close = Rect::new(
            r.right - 16.0 - theme::MIN_HIT_SIZE,
            r.top + 16.0,
            r.right - 16.0,
            r.top + 16.0 + theme::MIN_HIT_SIZE,
        );
        (title, active_field_rect, note, buttons, close)
    }

    pub fn hit(&self, viewport: Rect, x: f32, y: f32) -> DialogHit {
        let r = self.rect(viewport);
        if !r.contains(x, y) {
            return DialogHit::Outside;
        }
        let (_, _, _, buttons, close) = self.parts(viewport);
        if close.contains(x, y) {
            return DialogHit::Close;
        }
        for (idx, fr) in self.field_rects(viewport).into_iter().enumerate() {
            if fr.contains(x, y) {
                return DialogHit::Field(idx);
            }
        }
        if let Some(i) = buttons.iter().position(|b| b.contains(x, y)) {
            return DialogHit::Button(i);
        }
        DialogHit::Inside
    }

    pub fn set_hover(&mut self, viewport: Rect, x: f32, y: f32) -> bool {
        let scrollbar_changed = if self.is_multiline_editor() {
            if let (Some(rect), Some(field)) = (self.field_rect(viewport), self.field.as_mut()) {
                field.multiline_scrollbar_hover(rect, x, y)
            } else {
                false
            }
        } else {
            false
        };
        let next = match self.hit(viewport, x, y) {
            DialogHit::Close => Some(DIALOG_CLOSE_HOVER),
            DialogHit::Button(i) => Some(i),
            _ => None,
        };
        let changed = next != self.hover;
        self.hover = next;
        changed || scrollbar_changed
    }

    pub fn multiline_scrollbar_hit(&self, viewport: Rect, x: f32, y: f32) -> bool {
        self.is_multiline_editor()
            && self
                .field_rect(viewport)
                .zip(self.field.as_ref())
                .is_some_and(|(rect, field)| field.multiline_scrollbar_hit(rect, x, y))
    }

    pub fn note_scrollbar_bar(&self, viewport: Rect) -> Option<crate::ui::overlay_scrollbar::Bar> {
        let layout = self.markdown_layout()?;
        let nr = self.parts(viewport).2?;
        let DialogNote::Markdown { scroll, .. } = self.note.as_ref()? else {
            return None;
        };
        let clip_h = (nr.height() - 24.0).max(0.0);
        let max_scroll = ScrollState::new(layout.height, clip_h).max_offset();
        if max_scroll <= 0.5 || clip_h <= 16.0 {
            return None;
        }
        crate::ui::overlay_scrollbar::Bar::new(
            Rect::new(nr.left, nr.top + 9.0, nr.right, nr.bottom - 9.0),
            crate::ui::overlay_scrollbar::Axis::Vertical,
            max_scroll,
            *scroll,
            false,
        )
    }

    pub fn note_scrollbar_hit(&self, viewport: Rect, x: f32, y: f32) -> bool {
        self.note_scrollbar_bar(viewport)
            .is_some_and(|bar| bar.hotzone.contains(x, y))
    }

    pub fn begin_note_scrollbar_drag(&mut self, viewport: Rect, x: f32, y: f32) -> Option<f32> {
        let bar = self.note_scrollbar_bar(viewport)?;
        if !bar.hotzone.contains(x, y) {
            return None;
        }
        let grab = if y >= bar.thumb.top && y <= bar.thumb.bottom {
            y - bar.thumb.top
        } else {
            bar.thumb.height() * 0.5
        };
        let _ = self.drag_note_scrollbar(viewport, y, grab);
        Some(grab)
    }

    pub fn drag_note_scrollbar(&mut self, viewport: Rect, y: f32, grab_offset: f32) -> bool {
        let Some(bar) = self.note_scrollbar_bar(viewport) else {
            return false;
        };
        let travel = (bar.track.height() - bar.thumb.height()).max(1.0);
        let ratio = ((y - bar.track.top - grab_offset) / travel).clamp(0.0, 1.0);
        let next = ScrollState::from_max(bar.max).clamp(ratio * bar.max);
        let Some(DialogNote::Markdown { scroll, .. }) = self.note.as_mut() else {
            return false;
        };
        let changed = (*scroll - next).abs() > 0.05;
        *scroll = next;
        changed
    }

    pub fn end_scrollbar_drag(&mut self) -> bool {
        self.field
            .as_mut()
            .is_some_and(TextField::multiline_scrollbar_end)
    }

    pub fn pointer_leave(&mut self) -> bool {
        let hover_changed = self.hover.take().is_some();
        let bar_changed = self
            .field
            .as_mut()
            .is_some_and(TextField::multiline_scrollbar_leave);
        hover_changed || bar_changed
    }

    /// 当前聚焦输入框文字起点（IME 与点击定位）。
    pub fn field_text_left(&self, viewport: Rect) -> Option<f32> {
        self.parts(viewport).1.map(|f| f.left + 12.0)
    }

    pub fn field_rect(&self, viewport: Rect) -> Option<Rect> {
        self.parts(viewport).1
    }

    pub fn paint(&mut self, list: &mut DrawList, viewport: Rect, p: &Palette) {
        if viewport.is_empty() {
            return;
        }
        list.modal_overlay(viewport, p);
        let r = self.rect(viewport);
        list.rounded_rect(r, theme::RADIUS_DIALOG, p.surface);
        list.rounded_border(r, theme::RADIUS_DIALOG, p.border);
        let (title, single_field_rect, note, buttons, close) = self.parts(viewport);
        list.text(
            title,
            text::ellipsize(&self.title, TextStyle::Large, title.width()),
            TextStyle::Large,
            p.foreground,
        );
        let close_hover = self.hover == Some(DIALOG_CLOSE_HOVER);
        if close_hover {
            list.hover_fill(close, 5.0, p);
        }
        list.icon_centered(
            close,
            Icon::X,
            16.0,
            if close_hover { p.foreground } else { p.muted },
        );
        if !self.description.is_empty() {
            let d = Rect::new(
                title.left,
                title.bottom + 8.0,
                r.right - DIALOG_PADDING,
                title.bottom + 8.0 + 20.0,
            );
            list.text(
                d,
                text::ellipsize(&self.description, TextStyle::Label, d.width()),
                TextStyle::Label,
                p.muted,
            );
        }
        if !self.fields.is_empty() {
            let rects = self.field_rects(viewport);
            let active_idx = self.active_field_index();
            let mut last_bottom = title.bottom;
            for (idx, (df, fr)) in self.fields.iter_mut().zip(rects).enumerate() {
                if !df.label.is_empty() {
                    list.text(
                        Rect::new(fr.left, fr.top - 22.0, fr.right, fr.top - 2.0),
                        &df.label,
                        TextStyle::Label,
                        p.muted,
                    );
                }
                df.field.style = TextStyle::Label;
                df.field
                    .paint(list, fr, idx == active_idx, p, FieldLook::dialog(p));
                last_bottom = fr.bottom;
            }
            if !self.error.is_empty() {
                list.text(
                    Rect::new(
                        r.left + DIALOG_PADDING,
                        last_bottom + 4.0,
                        r.right - DIALOG_PADDING,
                        last_bottom + 20.0,
                    ),
                    self.error.clone(),
                    TextStyle::Caption,
                    p.danger,
                );
            }
        } else {
            let math_editor = self.is_math_editor();
            if let (Some(f), Some(fr)) = (self.field.as_mut(), single_field_rect) {
                if math_editor {
                    math_editor::paint(list, viewport, f, p);
                } else if f.code_multiline {
                    f.paint_multiline(list, fr, true, p);
                } else {
                    f.style = TextStyle::Label;
                    f.paint(list, fr, true, p, FieldLook::dialog(p));
                }
                if !self.error.is_empty() {
                    list.text(
                        Rect::new(fr.left, fr.bottom + 4.0, fr.right, fr.bottom + 4.0 + 16.0),
                        self.error.clone(),
                        TextStyle::Caption,
                        p.danger,
                    );
                }
            }
        }
        if let (Some(_), Some(nr)) = (&self.note, note) {
            list.rounded_rect(nr, theme::RADIUS_CONTROL, p.background);
            if let (Some(layout), Some(DialogNote::Markdown { scroll, .. })) =
                (self.markdown_layout(), &self.note)
            {
                let clip = Rect::new(
                    nr.left + 12.0,
                    nr.top + 12.0,
                    nr.right - 20.0,
                    nr.bottom - 12.0,
                );
                let max_scroll = ScrollState::new(layout.height, clip.height()).max_offset();
                let scroll = ScrollState::from_max(max_scroll).clamp(*scroll);
                layout.paint_scrolled(
                    list,
                    (clip.left, clip.top - scroll),
                    clip,
                    p,
                    None,
                    false,
                    None,
                    None,
                );
                if max_scroll > 0.0 {
                    let thumb_height = (clip.height() * clip.height() / layout.height)
                        .max(16.0)
                        .min(clip.height());
                    let top = clip.top + (clip.height() - thumb_height) * scroll / max_scroll;
                    list.rounded_rect(
                        Rect::from_size(nr.right - 8.0, top, 3.0, thumb_height),
                        1.5,
                        p.muted,
                    );
                }
            } else {
                list.icon_centered(
                    Rect::new(nr.left + 12.0, nr.top + 12.0, nr.left + 32.0, nr.top + 32.0),
                    Icon::ALERT_TRIANGLE,
                    20.0,
                    p.warning,
                );
                for (i, line) in self.note_lines().into_iter().enumerate() {
                    let top = nr.top + 12.0 + i as f32 * 20.0;
                    list.text(
                        Rect::new(nr.left + 44.0, top, nr.right - 12.0, top + 20.0),
                        line,
                        TextStyle::Label,
                        p.muted,
                    );
                }
            }
        }
        for (i, (b, br)) in self.buttons.iter().zip(&buttons).enumerate() {
            let hover = self.hover == Some(i);
            match b.kind {
                ButtonKind::Checkbox(checked) => {
                    let box_rect = Rect::from_size(br.left, br.top + 4.0, 14.0, 14.0);
                    if checked {
                        list.rounded_rect(box_rect, theme::RADIUS_SMALL, p.accent_subtle());
                    }
                    list.rounded_border(box_rect, theme::RADIUS_SMALL, p.border_strong());
                    if checked {
                        list.icon_centered(box_rect, Icon::CHECK, 12.0, p.accent_text());
                    }
                    list.text(
                        Rect::new(br.left + 22.0, br.top, br.right, br.bottom),
                        &b.label,
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                ButtonKind::Ghost => {
                    if hover {
                        list.rounded_rect(*br, theme::RADIUS_CONTROL, p.background);
                    }
                    list.text_aligned(
                        *br,
                        b.label.clone(),
                        TextStyle::Label,
                        p.foreground,
                        Align::Center,
                    );
                }
                ButtonKind::Primary => {
                    list.glass_button(*br, theme::RADIUS_CONTROL, p, hover);
                    list.text_aligned(
                        *br,
                        b.label.clone(),
                        TextStyle::Label,
                        p.button_foreground(),
                        Align::Center,
                    );
                }
                ButtonKind::Danger => {
                    if hover {
                        list.rounded_rect(
                            *br,
                            theme::RADIUS_CONTROL,
                            theme::mix(p.danger, p.surface, 0.10),
                        );
                    }
                    list.rounded_border(
                        *br,
                        theme::RADIUS_CONTROL,
                        theme::mix(p.danger, p.surface, 0.40),
                    );
                    list.text_aligned(
                        *br,
                        b.label.clone(),
                        TextStyle::Label,
                        p.danger,
                        Align::Center,
                    );
                }
            }
        }
    }
}
