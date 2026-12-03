//! 编辑器文档手势的临时状态及统一收尾。
use super::*;

#[derive(Default)]
pub(super) struct State {
    pub(super) image_drag: Option<editor_image_controls::ImageDrag>,
    pub(super) table_drag: Option<(usize, Rect, f32, f32)>,
    pub(super) code_drag: Option<(usize, Rect, f32, f32)>,
    pub(super) select_pointer: Option<(f32, f32)>,
    pub(super) table_column_drag: Option<editor_blocks::TableColumnDrag>,
}

impl State {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl App {
    pub fn cancel_document_pointer_edit(&mut self) -> bool {
        let cancelled = self.doc.progress_drag.take().is_some();
        if cancelled {
            self.drag = None;
            self.invalidate_main();
        }
        cancelled
    }

    pub(super) fn finish_document_pointer_drag(&mut self) {
        self.finish_editor_image_drag();
        self.craft.block_drag = None;
        self.craft.marquee = None;
        self.editor_pointer.clear();
    }

    pub(super) fn drag_editor_selection(&mut self, x: f32, y: f32) -> bool {
        let content = self.content();
        let area = self.editor_area;
        let scroll = self.shell.active_scroll();
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return false;
        };
        let before = buffer.cursor();
        let changed = match content {
            MainContent::Document => self.doc.drag_select(area, buffer, scroll, x, y),
            MainContent::Source => {
                self.source.click(area, buffer, scroll, x, y, true);
                before != buffer.cursor()
            }
            _ => false,
        };
        // 定时器只在拖选仍有进展时继续；鼠标移回正文或到达行尾后停止。
        self.editor_pointer.select_pointer =
            (changed && content == MainContent::Document).then_some((x, y));
        if changed && content == MainContent::Document {
            self.after_doc_selection_change(false);
        }
        changed
    }

    pub(super) fn editor_selection_timer(&mut self) {
        let pointer = self.editor_pointer.select_pointer.take();
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::EditorSelect)
            && self.content() == MainContent::Document
            && self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.settings_overlay.is_none()
            && self.overlays.object_picker.is_none()
            && self.overlays.global_import.is_none()
            && self.overlays.export_form.is_none()
            && self.commands.review.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
        {
            if let Some((x, y)) = pointer {
                self.drag_editor_selection(x, y);
            }
        }
    }
}
