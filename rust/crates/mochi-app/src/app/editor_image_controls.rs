//! 图片使用原始源码选区；控件始终贴合画出的图片，拖动只修改宽度或块的位置。
use super::*;
use crate::ui::document::{Block, Parsed};
use crate::ui::editor::TextBuffer;
use crate::workspace_layout::PaneId;
use std::ops::Range;

const MOVE_THRESHOLD: f32 = 7.0;
const HANDLE_SIZE: f32 = 8.0;
const HANDLE_HIT_SIZE: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    fn position(self, rect: Rect) -> (f32, f32) {
        match self {
            Self::TopLeft => (rect.left, rect.top),
            Self::TopRight => (rect.right, rect.top),
            Self::BottomLeft => (rect.left, rect.bottom),
            Self::BottomRight => (rect.right, rect.bottom),
        }
    }

    fn cursor(self) -> PCWSTR {
        use windows::Win32::UI::WindowsAndMessaging::{IDC_SIZENESW, IDC_SIZENWSE};
        match self {
            Self::TopLeft | Self::BottomRight => IDC_SIZENWSE,
            Self::TopRight | Self::BottomLeft => IDC_SIZENESW,
        }
    }
}

const CORNERS: [Corner; 4] = [
    Corner::TopLeft,
    Corner::TopRight,
    Corner::BottomLeft,
    Corner::BottomRight,
];

#[derive(Clone, Copy)]
enum ImageGesture {
    Resize {
        corner: Corner,
        rect: Rect,
        width: f32,
    },
    Move {
        activated: bool,
        target: Option<(usize, Rect)>,
    },
}

pub(super) struct ImageDrag {
    path: PathBuf,
    pane: PaneId,
    base: TextBuffer,
    revision: u64,
    start: usize,
    pointer: (f32, f32),
    gesture: ImageGesture,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImageButton {
    Preview,
    Width,
    More,
}

fn image_range(source: &str, parsed: &Parsed, start: usize) -> Option<Range<usize>> {
    let block = parsed
        .blocks
        .iter()
        .find(|block| block.start == start && matches!(block.block, Block::Image { .. }))?;
    let tail = source.get(block.end..)?;
    let newline = if tail.starts_with("\r\n") {
        2
    } else if tail.starts_with(['\n', '\r']) {
        1
    } else {
        0
    };
    Some(block.start..block.end + newline)
}

pub(super) fn select_image(buffer: &mut TextBuffer, parsed: &Parsed, start: usize) -> bool {
    let Some(range) = image_range(buffer.text(), parsed, start) else {
        return false;
    };
    buffer.set_cursor(range.start, false);
    buffer.set_cursor(range.end, true);
    true
}

fn inside_container(parsed: &Parsed, start: usize) -> bool {
    parsed.blocks.iter().any(|block| {
        matches!(&block.block, Block::Container(panel) if panel.header.start < start && start < panel.footer.end)
    })
}

fn top_level_boundary(source: &str, parsed: &Parsed, target: usize) -> bool {
    target == source.len()
        || parsed.blocks.iter().any(|block| {
            if inside_container(parsed, block.start) {
                return false;
            }
            let start = if matches!(block.block, Block::Code { .. }) {
                crate::ui::code_blocks::metadata(source, block.start)
                    .0
                    .start
            } else if matches!(block.block, Block::Table { .. }) {
                mochi_core::table_style::attached_metadata_range(source, block.start).start
            } else {
                block.start
            };
            let start = crate::ui::block_markers::standalone_marker_before(source, start)
                .map(|marker| marker.start)
                .unwrap_or(start);
            let end = match &block.block {
                Block::Container(panel) => panel.footer.end,
                _ => block.end,
            };
            let tail = source.get(end..).unwrap_or_default();
            let newline = if tail.starts_with("\r\n") {
                2
            } else if tail.starts_with(['\n', '\r']) {
                1
            } else {
                0
            };
            target == start || target == end + newline
        })
}

/// 对角指针位移投影到图片的宽高比例，竖直拖动同样可以调整宽度。
fn resized_width(rect: Rect, corner: Corner, delta: (f32, f32), available: f32) -> f32 {
    let horizontal = match corner {
        Corner::TopLeft | Corner::BottomLeft => -delta.0,
        Corner::TopRight | Corner::BottomRight => delta.0,
    };
    let vertical = match corner {
        Corner::TopLeft | Corner::TopRight => -delta.1,
        Corner::BottomLeft | Corner::BottomRight => delta.1,
    };
    let ratio = rect.height() / rect.width().max(1.0);
    let projected = (horizontal + vertical * ratio) / (1.0 + ratio * ratio);
    let maximum = available.max(1.0);
    (rect.width() + projected)
        .round()
        .clamp(48.0_f32.min(maximum), maximum)
}

fn centered_handle(position: (f32, f32), size: f32) -> Rect {
    Rect::from_size(position.0 - size / 2.0, position.1 - size / 2.0, size, size)
}

fn toolbar(image: Rect, area: Rect, clearance: f32) -> [(ImageButton, Rect); 3] {
    let widths = [68.0, 92.0, 32.0];
    let width = widths.iter().sum::<f32>() + 8.0;
    let left = (image.left + image.width() / 2.0 - width / 2.0).clamp(
        area.left + 6.0,
        (area.right - width - 6.0).max(area.left + 6.0),
    );
    let top = if clearance >= 42.0 && image.top - 42.0 >= area.top + 4.0 {
        image.top - 42.0
    } else {
        (image.top + 12.0).max(area.top + 4.0)
    };
    let mut x = left + 4.0;
    [ImageButton::Preview, ImageButton::Width, ImageButton::More].map(|button| {
        let width = match button {
            ImageButton::Preview => widths[0],
            ImageButton::Width => widths[1],
            ImageButton::More => widths[2],
        };
        let rect = Rect::from_size(x, top + 4.0, width, 28.0);
        x += width;
        (button, rect)
    })
}

/// 移动完整图片源码（包括 Mochi 身份标记），只产生一次撤销记录。
fn move_image(buffer: &mut TextBuffer, start: usize, target: usize) -> bool {
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    if inside_container(&parsed, start) {
        return false;
    }
    let Some(selection) = image_range(buffer.text(), &parsed, start) else {
        return false;
    };
    let mut range = crate::ui::block_markers::deletion_range(buffer.text(), selection.clone());
    let Some(tail) = buffer.text().get(range.end..) else {
        return false;
    };
    if buffer.text()[range.clone()].ends_with(['\n', '\r']) {
        // The normal image range already includes its own line ending.
    } else if tail.starts_with("\r\n") {
        range.end += 2;
    } else if tail.starts_with(['\n', '\r']) {
        range.end += 1;
    }
    if (range.start..=range.end).contains(&target)
        || target > buffer.text().len()
        || !buffer.text().is_char_boundary(target)
    {
        return false;
    }
    if target < range.start && buffer.text()[target..range.start].trim().is_empty()
        || target > range.end && buffer.text()[range.end..target].trim().is_empty()
    {
        return false;
    }
    // Drop targets come from top-level rendered block boundaries. Refuse a stale
    // interior target rather than splitting a source line or a container.
    if !top_level_boundary(buffer.text(), &parsed, target)
        || target != buffer.text().len()
            && (target > 0 && !buffer.text()[..target].ends_with(['\n', '\r'])
                || inside_container(&parsed, target))
    {
        return false;
    }
    let source = buffer.text();
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut payload = source[range.clone()].to_owned();
    if !payload.ends_with(['\n', '\r']) && target < source.len() {
        payload.push_str(newline);
    }
    let image_offset = selection.start - range.start;
    let (affected, replacement, selected) = if target < range.start {
        let selected = image_offset..image_offset + selection.len();
        let replacement = format!("{payload}{}", &source[target..range.start]);
        (target..range.end, replacement, selected)
    } else {
        let mut prefix = source[range.end..target].to_owned();
        if !prefix.is_empty() && !prefix.ends_with(['\n', '\r']) {
            prefix.push_str(newline);
        }
        let image_at = prefix.len() + image_offset;
        let selected = image_at..image_at + selection.len();
        (range.start..target, format!("{prefix}{payload}"), selected)
    };
    buffer.replace_range_select(affected, &replacement, selected);
    // An image formerly at EOF gains a newline when placed above another block.
    let start = buffer.selection().0;
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    select_image(buffer, &parsed, start);
    true
}

impl App {
    fn selected_editor_image(&self) -> Option<usize> {
        let buffer = self.shell.active()?.buffer()?;
        if buffer.composition().is_some() {
            return None;
        }
        let (start, end) = buffer.selection();
        let range = image_range(buffer.text(), self.doc.parsed(), start)?;
        (end == range.end
            || end
                == self
                    .doc
                    .parsed()
                    .blocks
                    .iter()
                    .find(|b| b.start == start)?
                    .end)
            .then_some(start)
    }

    fn image_handle_at(&self, x: f32, y: f32) -> Option<(usize, Corner, Rect)> {
        let selected = self.selected_editor_image().and_then(|start| {
            self.doc
                .image_rect(self.editor_area, self.shell.active_scroll(), start)
                .map(|rect| (start, rect))
        });
        let pointed =
            self.doc
                .image_control_rect(self.editor_area, self.shell.active_scroll(), x, y);
        [selected, pointed]
            .into_iter()
            .flatten()
            .find_map(|(start, rect)| {
                CORNERS.into_iter().find_map(|corner| {
                    centered_handle(corner.position(rect), HANDLE_HIT_SIZE)
                        .contains(x, y)
                        .then_some((start, corner, rect))
                })
            })
    }

    fn image_button_at(&self, x: f32, y: f32) -> Option<(usize, ImageButton)> {
        let start = self.selected_editor_image()?;
        let rect = self
            .doc
            .image_rect(self.editor_area, self.shell.active_scroll(), start)?;
        if rect.bottom < self.editor_area.top + 8.0 || rect.top > self.editor_area.bottom - 8.0 {
            return None;
        }
        self.editor_image_toolbar(start, rect)
            .into_iter()
            .find_map(|(button, rect)| rect.contains(x, y).then_some((start, button)))
    }

    fn editor_image_toolbar(&self, start: usize, rect: Rect) -> [(ImageButton, Rect); 3] {
        toolbar(
            rect,
            self.editor_area,
            self.doc
                .image_toolbar_clearance(self.editor_area, self.shell.active_scroll(), start),
        )
    }

    pub(super) fn editor_image_pointer_key(&self, x: f32, y: f32) -> Option<(usize, u8)> {
        if self.content() != MainContent::Document || !self.editor_area.contains(x, y) {
            return None;
        }
        if let Some((start, button)) = self.image_button_at(x, y) {
            return Some((start, 10 + button as u8));
        }
        if let Some((start, corner, _)) = self.image_handle_at(x, y) {
            return Some((start, 1 + corner as u8));
        }
        self.doc
            .image_at(self.editor_area, self.shell.active_scroll(), x, y)
            .map(|s| (s, 0))
    }

    pub(super) fn editor_image_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, IDC_SIZEALL};
        if self.content() != MainContent::Document {
            return None;
        }
        if let Some(drag) = self
            .editor_pointer
            .image_drag
            .as_ref()
            .filter(|d| self.image_drag_matches(d))
        {
            return Some(match drag.gesture {
                ImageGesture::Resize { corner, .. } => corner.cursor(),
                ImageGesture::Move { .. } => IDC_SIZEALL,
            });
        }
        if !self.editor_area.contains(x, y) {
            return None;
        }
        if self.image_button_at(x, y).is_some() {
            return Some(IDC_HAND);
        }
        if let Some((_, corner, _)) = self.image_handle_at(x, y) {
            return Some(corner.cursor());
        }
        self.doc
            .image_at(self.editor_area, self.shell.active_scroll(), x, y)
            .map(|_| IDC_SIZEALL)
    }

    pub(super) fn paint_editor_image_controls(&mut self, palette: &Palette) {
        let selected = self.selected_editor_image();
        let hovered = self.block_pointer.and_then(|(x, y)| {
            self.doc
                .image_control_rect(self.editor_area, self.shell.active_scroll(), x, y)
                .map(|(start, _)| start)
        });
        let moving = self.editor_pointer.image_drag.as_ref().is_some_and(|drag| {
            matches!(
                drag.gesture,
                ImageGesture::Move {
                    activated: true,
                    ..
                }
            )
        });
        if let Some((start, rect)) = selected.or(hovered).and_then(|start| {
            self.doc
                .image_rect(self.editor_area, self.shell.active_scroll(), start)
                .map(|r| (start, r))
        }) {
            // live::paint_selection owns the selected border; never stack two frames.
            if selected != Some(start) {
                self.list.rounded_border(
                    rect,
                    3.0,
                    theme::mix(palette.accent, palette.surface, 0.40),
                );
            }
            for corner in CORNERS {
                let handle = centered_handle(corner.position(rect), HANDLE_SIZE);
                self.list.rounded_rect(handle, 2.0, palette.surface);
                self.list.rounded_border(handle, 2.0, palette.accent);
            }
            if selected.is_some()
                && !moving
                && self.overlays.dialog.is_none()
                && self.overlays.menu.is_none()
                && rect.bottom >= self.editor_area.top + 8.0
                && rect.top <= self.editor_area.bottom - 8.0
            {
                let buttons = self.editor_image_toolbar(start, rect);
                let outer = Rect::new(
                    buttons[0].1.left - 4.0,
                    buttons[0].1.top - 4.0,
                    buttons[2].1.right + 4.0,
                    buttons[2].1.bottom + 4.0,
                );
                self.list.rounded_rect(outer, 6.0, palette.surface);
                self.list.rounded_border(outer, 6.0, palette.border);
                for (button, hit) in buttons {
                    if self.block_pointer.is_some_and(|(x, y)| hit.contains(x, y)) {
                        self.list.rounded_rect(hit, 4.0, palette.surface_muted);
                    }
                    match button {
                        ImageButton::Preview => self.list.text_aligned(
                            hit,
                            "预览",
                            TextStyle::Small,
                            palette.foreground,
                            Align::Center,
                        ),
                        ImageButton::Width => self.list.text_aligned(
                            hit,
                            format!("{:.0} px", rect.width()),
                            TextStyle::Small,
                            palette.foreground,
                            Align::Center,
                        ),
                        ImageButton::More => self.list.icon_centered(
                            hit,
                            Icon::MORE_HORIZONTAL,
                            16.0,
                            palette.foreground,
                        ),
                    }
                }
            }
        }
        if let Some(ImageDrag {
            gesture:
                ImageGesture::Move {
                    activated: true,
                    target: Some((_, line)),
                },
            ..
        }) = &self.editor_pointer.image_drag
        {
            self.list.rounded_rect(*line, 1.0, palette.accent);
            self.list.rounded_rect(
                Rect::from_size(line.left - 2.0, line.top - 2.0, 6.0, 6.0),
                3.0,
                palette.accent,
            );
        }
    }

    fn image_drag_matches(&self, drag: &ImageDrag) -> bool {
        self.content() == MainContent::Document
            && self.active_file_path().as_ref() == Some(&drag.path)
            && self.split.layout.focused_pane == drag.pane
            && self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .is_some_and(|b| {
                    b.identity() == drag.base.identity()
                        && b.revision() == drag.revision
                        && b.composition().is_none()
                })
    }

    pub(super) fn editor_image_drag_in_progress(&self) -> bool {
        self.editor_pointer
            .image_drag
            .as_ref()
            .is_some_and(|drag| self.image_drag_matches(drag))
    }

    pub(super) fn click_editor_image_controls(&mut self, x: f32, y: f32) -> bool {
        if let Some((start, button)) = self.image_button_at(x, y) {
            match button {
                ImageButton::Preview => {
                    self.overlays.image_preview = self.editor_image_source(start)
                }
                ImageButton::Width => self.open_image_width(start),
                ImageButton::More => {
                    self.overlays.menu = Some(Menu::open_at(
                        Self::editor_image_items(start),
                        x,
                        y,
                        self.renderer.viewport(),
                    ))
                }
            }
            return true;
        }
        if shift_down() {
            return false;
        }
        let handle = self.image_handle_at(x, y);
        let start = handle.map(|(start, _, _)| start).or_else(|| {
            self.doc
                .image_at(self.editor_area, self.shell.active_scroll(), x, y)
        });
        let Some(start) = start else {
            return false;
        };
        let Some(path) = self.active_file_path() else {
            return false;
        };
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return false;
        };
        if buffer.composition().is_some() || !select_image(buffer, self.doc.parsed(), start) {
            return false;
        }
        self.focus = Focus::Main;
        self.editor_engaged = true;
        if handle.is_none() && inside_container(self.doc.parsed(), start) {
            let scroll = self.shell.active_scroll();
            self.after_doc_selection_change(false);
            self.shell.set_active_scroll(scroll);
            return true;
        }
        let gesture = match handle {
            Some((_, corner, rect)) => ImageGesture::Resize {
                corner,
                rect,
                width: rect.width(),
            },
            None => ImageGesture::Move {
                activated: false,
                target: None,
            },
        };
        self.editor_pointer.image_drag = Some(ImageDrag {
            path,
            pane: self.split.layout.focused_pane,
            base: buffer.clone(),
            revision: buffer.revision(),
            start,
            pointer: (x, y),
            gesture,
        });
        self.drag = Some(Drag {
            target: if handle.is_some() {
                DragTarget::EditorImage
            } else {
                DragTarget::EditorImageMove
            },
            grab_offset: 0.0,
        });
        let scroll = self.shell.active_scroll();
        self.after_doc_selection_change(false);
        self.shell.set_active_scroll(scroll);
        true
    }

    pub(super) fn drag_editor_image(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.editor_pointer.image_drag.as_ref() else {
            return false;
        };
        if !self.image_drag_matches(drag) {
            return false;
        }
        let delta = (x - drag.pointer.0, y - drag.pointer.1);
        match drag.gesture {
            ImageGesture::Resize {
                corner,
                rect,
                width: previous,
            } => {
                let indent = rect.left
                    - self.editor_area.left
                    - crate::ui::editor_preferences::current().padding_left;
                let width = if delta.0.hypot(delta.1) < 1.0 {
                    rect.width()
                } else {
                    resized_width(
                        rect,
                        corner,
                        delta,
                        (crate::ui::document::content_width(self.editor_area)
                            - indent.max(0.0) * 2.0)
                            .max(1.0),
                    )
                };
                if width == previous {
                    return false;
                }
                let mut next = drag.base.clone();
                if width != rect.width()
                    && !crate::ui::editor_images::resize(
                        &mut next,
                        drag.start,
                        &format!("{width:.0}"),
                    )
                {
                    return false;
                }
                let parsed = crate::ui::document::parse_ranged(next.text());
                select_image(&mut next, &parsed, drag.start);
                let buffer = self.shell.active_buffer_mut().unwrap();
                buffer.restore_edit_snapshot(next);
                let revision = buffer.revision();
                let drag = self.editor_pointer.image_drag.as_mut().unwrap();
                drag.revision = revision;
                if let ImageGesture::Resize { width: current, .. } = &mut drag.gesture {
                    *current = width;
                }
                let scroll = self.shell.active_scroll();
                self.after_doc_edit(false);
                self.shell.set_active_scroll(scroll);
                true
            }
            ImageGesture::Move {
                activated,
                target: previous,
            } => {
                if !activated && delta.0.hypot(delta.1) < MOVE_THRESHOLD {
                    return false;
                }
                let target = self
                    .editor_area
                    .contains(x, y)
                    .then(|| {
                        self.doc
                            .image_drop_target(self.editor_area, self.shell.active_scroll(), y)
                    })
                    .flatten();
                let drag = self.editor_pointer.image_drag.as_mut().unwrap();
                drag.gesture = ImageGesture::Move {
                    activated: true,
                    target,
                };
                !activated || previous != target
            }
        }
    }

    pub(super) fn finish_editor_image_drag(&mut self) {
        let Some(drag) = self.editor_pointer.image_drag.take() else {
            return;
        };
        if self.drag.is_some_and(|drag| {
            matches!(
                drag.target,
                DragTarget::EditorImage | DragTarget::EditorImageMove
            )
        }) {
            self.drag = None;
        }
        if !self.image_drag_matches(&drag) {
            return;
        }
        if let ImageGesture::Move {
            activated: true,
            target: Some((target, _)),
        } = drag.gesture
        {
            if move_image(self.shell.active_buffer_mut().unwrap(), drag.start, target) {
                self.after_doc_edit(true);
            }
        }
    }

    pub fn cancel_editor_image_drag(&mut self) -> bool {
        let Some(drag) = self.editor_pointer.image_drag.take() else {
            return false;
        };
        if self.drag.is_some_and(|d| {
            matches!(
                d.target,
                DragTarget::EditorImage | DragTarget::EditorImageMove
            )
        }) {
            self.drag = None;
        }
        if self.image_drag_matches(&drag) {
            let scroll = self.shell.active_scroll();
            let buffer = self.shell.active_buffer_mut().unwrap();
            if matches!(drag.gesture, ImageGesture::Resize { .. }) {
                buffer.restore_edit_snapshot(drag.base);
            }
            buffer.set_cursor(drag.start, false);
            // 拖拽期间遇到的外部版本可能已被监听器按本地预览冲突保留。
            // 取消后重新协调：无本地草稿就采纳磁盘，有草稿则继续保留冲突。
            self.shell.reload_written_file(&drag.path);
            self.after_doc_edit(false);
            self.shell.set_active_scroll(scroll);
        }
        true
    }
}

#[cfg(test)]
mod tests;
