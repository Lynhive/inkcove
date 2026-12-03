//! 独立叠放在现有对话框之上的只读完整通知详情浮层。
use super::{
    draw::{Align, DrawList, TextStyle},
    editor::{self, EditorLayout},
    icons::Icon,
    layout::Rect,
    text,
    theme::Palette,
};
use crate::ui::interaction::ScrollState;
use std::{cell::RefCell, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    Copy,
    Body,
    Backdrop,
}

pub struct Layout {
    pub rect: Rect,
    pub body: Rect,
    pub close: Rect,
    pub copy: Rect,
    pub close_button: Rect,
}

pub struct Details {
    pub message: String,
    pub hover: Option<Hit>,
    pub focus: Hit,
    error: bool,
    progress: Option<(usize, usize)>,
    scroll: f32,
    keyboard_focus: bool,
    content: RefCell<Option<Content>>,
}

struct Content {
    message: String,
    width: f32,
    font_size: f32,
    line_height: f32,
    measurement_epoch: u64,
    layout: Arc<EditorLayout>,
}

pub type ToastDetails = Details;

impl Details {
    pub fn new(message: String, error: bool, progress: Option<(usize, usize)>) -> Self {
        Self {
            message,
            hover: None,
            focus: Hit::Body,
            error,
            progress,
            scroll: 0.0,
            keyboard_focus: false,
            content: RefCell::new(None),
        }
    }

    pub fn layout(&self, viewport: Rect) -> Layout {
        self.geometry(viewport).0
    }

    fn content_layout(&self, width: f32) -> Arc<EditorLayout> {
        let style = TextStyle::Body;
        let font_size = style.font_size();
        let line_height = style.line_height();
        let measurement_epoch = super::measurement::epoch();
        let mut cached = self.content.borrow_mut();
        if let Some(content) = cached.as_ref() {
            if content.message == self.message
                && content.width == width
                && content.font_size == font_size
                && content.line_height == line_height
                && content.measurement_epoch == measurement_epoch
            {
                return content.layout.clone();
            }
        }
        let layout = Arc::new(editor::layout(&self.message, style, width));
        *cached = Some(Content {
            message: self.message.clone(),
            width,
            font_size,
            line_height,
            measurement_epoch,
            layout: layout.clone(),
        });
        layout
    }

    fn geometry(&self, viewport: Rect) -> (Layout, Arc<EditorLayout>) {
        let max_width = 640.0_f32.min((viewport.width() - 32.0).max(0.0));
        // 宽度只需估算到上限；完整内容的换行由同一份正文布局负责。
        let sample_end = self
            .message
            .char_indices()
            .nth(1024)
            .map_or(self.message.len(), |(i, _)| i);
        let natural_width = self.message[..sample_end]
            .lines()
            .map(|line| text::measure(line, TextStyle::Body))
            .fold(0.0_f32, f32::max);
        let width = (natural_width + 60.0).clamp(360.0, 640.0).min(max_width);
        let inset = 24.0_f32.min(width * 0.08);
        let body_width = (width - inset * 2.0 - 12.0).max(1.0);
        let content = self.content_layout(body_width);
        let header_height = TextStyle::Large.line_height().max(28.0)
            + 28.0
            + if self.progress.is_some() { 24.0 } else { 0.0 };
        let height = (header_height + content.height + 66.0)
            .min(560.0)
            .min((viewport.height() - 32.0).max(0.0));
        let rect = Rect::from_size(
            viewport.left + (viewport.width() - width) * 0.5,
            viewport.top + (viewport.height() - height) * 0.5,
            width,
            height,
        );
        let footer = (rect.bottom - 54.0).max(rect.top);
        let button_width = 88.0_f32.min((width - inset * 2.0 - 8.0).max(0.0) / 2.0);
        let close_button = Rect::from_size(
            rect.right - inset - button_width,
            footer + 6.0,
            button_width,
            32.0,
        )
        .intersect(&rect);
        let copy = Rect::from_size(
            close_button.left - 8.0 - button_width,
            footer + 6.0,
            button_width,
            32.0,
        )
        .intersect(&rect);
        let body_top = (rect.top + header_height).min(footer);
        (
            Layout {
                rect,
                body: Rect::new(
                    rect.left + inset,
                    body_top,
                    rect.right - inset,
                    (footer - 12.0).max(body_top),
                ),
                close: Rect::from_size(rect.right - 40.0, rect.top + 12.0, 28.0, 28.0)
                    .intersect(&rect),
                copy,
                close_button,
            },
            content,
        )
    }

    pub fn hit(&self, viewport: Rect, x: f32, y: f32) -> Option<Hit> {
        let l = self.layout(viewport);
        if l.close.contains(x, y) || l.close_button.contains(x, y) {
            Some(Hit::Close)
        } else if l.copy.contains(x, y) {
            Some(Hit::Copy)
        } else if l.body.contains(x, y) {
            Some(Hit::Body)
        } else if !l.rect.contains(x, y) {
            Some(Hit::Backdrop)
        } else {
            None
        }
    }

    /// Pixel delta uses the same positive-up convention as the global wheel router.
    pub fn scroll(&mut self, viewport: Rect, delta: f32) {
        let (layout, content) = self.geometry(viewport);
        self.scroll =
            ScrollState::new(content.height, layout.body.height()).clamp(self.scroll - delta);
    }

    pub fn key(&mut self, viewport: Rect, key: u16, shift: bool, ctrl: bool) -> Option<Hit> {
        if key == 0x1b {
            return Some(Hit::Close);
        }
        if ctrl && key == 0x43 {
            return Some(Hit::Copy);
        }
        if key == 0x09 && !ctrl {
            self.keyboard_focus = true;
            self.focus = match (self.focus, shift) {
                (Hit::Body | Hit::Backdrop, false) | (Hit::Close, true) => Hit::Copy,
                (Hit::Copy, false) | (Hit::Body | Hit::Backdrop, true) => Hit::Close,
                _ => Hit::Body,
            };
            return None;
        }
        if matches!(key, 0x0d | 0x20) && matches!(self.focus, Hit::Copy | Hit::Close) && !ctrl {
            return Some(self.focus);
        }
        let page = (self.layout(viewport).body.height() - 24.0).max(24.0);
        let delta = match key {
            0x26 => 40.0,
            0x28 => -40.0,
            0x21 => page,
            0x22 => -page,
            0x24 => 1.0e9,
            0x23 => -1.0e9,
            0x20 if !ctrl => {
                if shift {
                    page
                } else {
                    -page
                }
            }
            _ => return None,
        };
        self.scroll(viewport, delta);
        None
    }

    pub fn paint(&mut self, list: &mut DrawList, viewport: Rect, p: &Palette) {
        let (l, content) = self.geometry(viewport);
        self.scroll = ScrollState::new(content.height, l.body.height()).clamp(self.scroll);
        list.modal_overlay(viewport, p);
        list.dialog_surface(l.rect, p);
        list.push_clip(l.rect);
        let title = mochi_i18n::text(if self.error {
            "surfaces.toast.error_details_title"
        } else {
            "surfaces.toast.details_title"
        });
        let title_rect = Rect::new(
            l.body.left,
            l.rect.top + 16.0,
            l.close.left - 8.0,
            l.rect.top + 16.0 + TextStyle::Large.line_height().max(28.0),
        );
        list.text(
            title_rect,
            text::ellipsize(title, TextStyle::Large, title_rect.width()),
            TextStyle::Large,
            if self.error { p.danger } else { p.foreground },
        );
        if self.hover == Some(Hit::Close) {
            list.hover_fill(l.close, 5.0, p);
        }
        list.icon_centered(l.close, Icon::X, 16.0, p.muted);
        if let Some((done, total)) = self.progress {
            list.text(
                Rect::new(
                    l.body.left,
                    l.body.top - 26.0,
                    l.body.right,
                    l.body.top - 4.0,
                ),
                format!("{done} / {total}"),
                TextStyle::Caption,
                p.muted,
            );
        }
        if self.focus == Hit::Body && self.keyboard_focus {
            list.rounded_border(l.body, 4.0, p.focus_ring());
        }
        list.push_clip(l.body);
        let line_height = TextStyle::Body.line_height();
        let first = content
            .lines
            .partition_point(|line| line.y + line_height <= self.scroll);
        for line in content.lines.iter().skip(first) {
            let top = l.body.top + line.y - self.scroll;
            if top >= l.body.bottom {
                break;
            }
            list.text(
                Rect::new(l.body.left, top, l.body.right - 12.0, top + line_height),
                line.runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>(),
                TextStyle::Body,
                p.foreground,
            );
        }
        list.pop_clip();
        if content.height > l.body.height() && l.body.height() > 0.0 {
            let track = Rect::new(l.body.right - 4.0, l.body.top, l.body.right, l.body.bottom);
            let height = (track.height() * track.height() / content.height)
                .max(28.0)
                .min(track.height());
            let fraction = self.scroll / (content.height - l.body.height());
            list.rounded_rect_alpha(
                Rect::from_size(
                    track.left,
                    track.top + (track.height() - height) * fraction,
                    4.0,
                    height,
                ),
                2.0,
                p.foreground,
                0.28,
            );
        }
        for (rect, hit, key) in [
            (l.copy, Hit::Copy, "surfaces.toast.copy_full"),
            (l.close_button, Hit::Close, "surfaces.toast.close"),
        ] {
            if hit == Hit::Close {
                list.rounded_rect(rect, 6.0, p.surface_muted);
            }
            if self.hover == Some(hit) {
                list.hover_fill(rect, 6.0, p);
            }
            if self.focus == hit {
                list.rounded_border(rect, 6.0, p.focus_ring());
            }
            list.text_aligned(
                rect,
                text::ellipsize(
                    mochi_i18n::text(key),
                    TextStyle::Label,
                    (rect.width() - 12.0).max(0.0),
                ),
                TextStyle::Label,
                p.foreground,
                Align::Center,
            );
        }
        list.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{draw::DrawCmd, theme};

    #[test]
    fn details_fit_short_text_and_cap_long_text_to_the_viewport() {
        let viewport = Rect::new(20.0, 30.0, 820.0, 630.0);
        let short = Details::new("无法保存文件".into(), true, None);
        let long = Details::new("完整通知内容\n".repeat(200), false, None);
        let short = short.layout(viewport);
        let long = long.layout(viewport);
        assert!(short.rect.width() < 640.0);
        assert!(short.rect.height() < 180.0);
        assert!(long.rect.height() > short.rect.height());
        assert_eq!(long.rect.height(), 560.0);
        for layout in [short, long] {
            assert_eq!(viewport.intersect(&layout.rect), layout.rect);
            assert_eq!((layout.rect.left + layout.rect.right) * 0.5, 420.0);
            assert_eq!((layout.rect.top + layout.rect.bottom) * 0.5, 330.0);
        }
    }

    #[test]
    fn details_body_is_plain_text_with_no_caret_or_default_focus_outline() {
        let mut details = Details::new("Could not save **literal text**".into(), true, None);
        let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
        let body = details.layout(viewport).body;
        let mut list = DrawList::new();
        details.paint(&mut list, viewport, theme::tokens().palette(false));
        assert!(list.cmds().iter().any(|cmd| matches!(cmd,
            DrawCmd::Text { text, .. } if text == "Could not save **literal text**"
        )));
        assert!(!list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Caret { .. })));
        assert!(!list.cmds().iter().any(|cmd| matches!(cmd,
            DrawCmd::RoundedBorder { rect, .. } if *rect == body
        )));
        assert!(list.finish().is_ok());
    }

    #[test]
    fn details_scroll_to_the_full_tail_and_preserve_copy_close_and_tab_keys() {
        let message = "完整通知内容\n".repeat(200) + "END-OF-NOTICE";
        let mut details = Details::new(message.clone(), false, None);
        let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
        assert_eq!(details.key(viewport, 0x23, false, false), None);
        assert!(details.scroll > 0.0);
        let mut list = DrawList::new();
        details.paint(&mut list, viewport, theme::tokens().palette(false));
        assert!(list.cmds().iter().any(|cmd| matches!(cmd,
            DrawCmd::Text { text, .. } if text == "END-OF-NOTICE"
        )));
        assert_eq!(details.key(viewport, 0x43, false, true), Some(Hit::Copy));
        for focus in [Hit::Copy, Hit::Close, Hit::Body] {
            details.key(viewport, 0x09, false, false);
            assert_eq!(details.focus, focus);
        }
        assert_eq!(details.key(viewport, 0x1b, false, false), Some(Hit::Close));
        details.key(viewport, 0x24, false, false);
        assert_eq!(details.scroll, 0.0);
        assert_eq!(details.message, message);
        assert!(list.finish().is_ok());
    }

    #[test]
    fn narrow_details_keep_controls_inside_and_reuse_text_layout() {
        let details = Details::new("通知内容\n".repeat(100), false, Some((12, 48)));
        let viewport = Rect::new(20.0, 30.0, 300.0, 270.0);
        let (layout, content) = details.geometry(viewport);
        let (_, second) = details.geometry(viewport);
        assert!(Arc::ptr_eq(&content, &second));
        for rect in [layout.body, layout.close, layout.copy, layout.close_button] {
            assert_eq!(layout.rect.intersect(&rect), rect);
        }
        for (rect, hit) in [(layout.close, Hit::Close), (layout.copy, Hit::Copy)] {
            assert_eq!(
                details.hit(viewport, rect.left + 1.0, rect.top + 1.0),
                Some(hit)
            );
        }
    }
}
