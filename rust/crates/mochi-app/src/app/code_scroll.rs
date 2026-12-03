//! 工作区代码卡片的横向拖动。
use super::*;

impl App {
    pub(super) fn begin_code_scroll_drag(&mut self, x: f32, y: f32) -> bool {
        for (start, track, thumb, max) in self
            .doc
            .code_scrollbars(self.editor_area, self.shell.active_scroll())
        {
            if !track.contains(x, y) {
                continue;
            }
            let grab_offset = if thumb.contains(x, y) {
                x - thumb.left
            } else {
                thumb.width() / 2.0
            };
            self.editor_pointer.code_drag = Some((start, track, thumb.width(), max));
            self.drag = Some(Drag {
                target: DragTarget::EditorCode,
                grab_offset,
            });
            self.drag_code_scroll(x, grab_offset);
            return true;
        }
        false
    }

    pub(super) fn drag_code_scroll(&mut self, x: f32, grab_offset: f32) -> bool {
        let Some((start, track, thumb_width, max)) = self.editor_pointer.code_drag else {
            return false;
        };
        self.doc.set_code_scroll(
            start,
            ((x - track.left - grab_offset) / (track.width() - thumb_width).max(1.0) * max)
                .clamp(0.0, max),
        );
        true
    }
}
