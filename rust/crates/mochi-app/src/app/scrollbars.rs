use super::*;
use crate::ui::overlay_scrollbar::{Axis, Bar, Interaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Document,
    Pane(crate::workspace_layout::PaneId),
    Outline,
    Files,
    AiMemory,
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, App, PathBuf, PathBuf) {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let file = root.join("scroll.md");
        let text = (0..100)
            .map(|n| format!("## 标题 {n}\n\n正文内容，需要保持稳定的布局。\n\n"))
            .collect::<String>();
        std::fs::write(&file, text).unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.editorLayout.cardEnabled", "false");
        app.load_chrome_settings();
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        app.state.view = WorkspaceView::Editor;
        assert!(app.shell.open_file_with_mode(&file, true));
        app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        (root_dir, app, root, file)
    }
    fn bar(app: &App, target: Target) -> Bar {
        app.scrollbars
            .bars
            .iter()
            .find(|(id, _)| *id == target)
            .unwrap()
            .1
    }

    #[test]
    fn document_hover_does_not_reflow_and_drag_does_not_edit_or_select() {
        let (_temp_dir, mut app, _root, file) = fixture();
        let original = std::fs::read_to_string(&file).unwrap();
        for source in [false, true] {
            if app.shell.active().unwrap().source_mode() != source {
                app.toggle_source_mode();
            }
            app.shell.set_active_scroll(0.0);
            app.paint(HWND::default()).unwrap();
            let area = app.editor_area;
            let thumb = bar(&app, Target::Document).thumb;
            let selection = app.shell.active_buffer_mut().unwrap().selection();
            app.on_mouse_move(area.left + 100.0, area.top + 100.0);
            assert_eq!(app.scrollbars.interaction.hover, None);
            assert!(app.on_mouse_move(thumb.right - 1.0, thumb.top + 2.0));
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.editor_area, area);
            assert_eq!(app.scrollbars.interaction.hover, Some(Target::Document));
            app.on_click(thumb.right - 1.0, thumb.top + 2.0);
            assert!(app.is_dragging());
            app.on_mouse_move(area.right + 100.0, area.bottom + 100.0);
            assert!(app.shell.active_scroll() > 0.0);
            assert_eq!(
                app.shell.active_buffer_mut().unwrap().selection(),
                selection
            );
            app.end_drag_at(area.right + 100.0, area.bottom + 100.0);
            assert!(!app.is_dragging());
            app.focus = Focus::Main;
            app.editor_engaged = true;
            app.on_double_click(thumb.right - 1.0, thumb.top + 2.0);
            assert_eq!(
                app.shell.active_buffer_mut().unwrap().selection(),
                selection
            );
            app.on_pointer_leave();
            assert_eq!(app.scrollbars.interaction.hover, None);
            assert_eq!(app.shell.active_buffer_mut().unwrap().text(), original);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        }
        drop(app);
    }

    #[test]
    fn split_scrollbars_keep_independent_offsets_and_focus() {
        let (_temp_dir, mut app, _root, file) = fixture();
        app.split_to_right(file);
        app.paint(HWND::default()).unwrap();
        let focused = app.split.layout.focused_pane;
        let other = app
            .split
            .layout
            .pane_ids()
            .into_iter()
            .find(|id| *id != focused)
            .unwrap();
        let active = app.shell.active_scroll();
        let b = bar(&app, Target::Pane(other));
        app.on_click(b.thumb.right - 1.0, b.thumb.top + 2.0);
        assert!(app.scrollbars.interaction.dragging());
        app.end_drag_at(b.track.right, b.track.bottom + 100.0);
        assert!(app.split.panes[&other].scroll > 0.0);
        assert_eq!(app.shell.active_scroll(), active);
        assert_eq!(app.split.layout.focused_pane, focused);
        assert!(app.drag.is_none());
        drop(app);
    }

    #[test]
    fn outline_drag_reaches_last_row_without_jumping_document_and_capture_cancel_stops_drag() {
        let (_temp_dir, mut app, _root, _) = fixture();
        app.outline.viewport.area = Rect::new(1100.0, 100.0, 1380.0, 750.0);
        let p = theme::configured_palette(false);
        app.paint_scrollbars(&p);
        let b = bar(&app, Target::Outline);
        assert_eq!(
            b.max,
            outline::max_scroll(app.outline.viewport.area, app.doc.headings().len()) as f32
                * outline::scroll_step()
        );
        let scroll = app.shell.active_scroll();
        assert!(app.begin_scrollbar_drag(b.thumb.right - 1.0, b.thumb.top + 2.0));
        app.scrollbar_pointer(b.track.right, b.track.bottom + 100.0);
        assert_eq!(
            app.outline.viewport.scroll,
            outline::max_scroll(app.outline.viewport.area, app.doc.headings().len())
        );
        assert_eq!(app.shell.active_scroll(), scroll);
        assert!(app.cancel_scrollbar_drag());
        let end = app.outline.viewport.scroll;
        app.on_mouse_move(b.track.right, b.track.top);
        assert_eq!(app.outline.viewport.scroll, end);
        drop(app);
    }

    #[test]
    fn all_outline_placements_have_overlay_tracks_and_short_document_has_none() {
        let (_temp_dir, mut app, root, _) = fixture();
        for placement in ["editor-right", "left-sidebar", "ai-sidebar"] {
            app.settings.set("app.outline.placement", placement);
            app.state.ai_panel_open = false;
            app.state.outline_in_ai_sidebar = placement == "ai-sidebar";
            app.state.right_panel = RightPanel::Outline;
            app.outline.sidebar_active = placement == "left-sidebar";
            app.paint(HWND::default()).unwrap();
            let b = bar(&app, Target::Outline);
            assert_eq!(b.hotzone.right, app.outline.viewport.area.right);
            assert_eq!(b.hotzone.top, outline::body(app.outline.viewport.area).top);
            assert_eq!(b.thumb.width(), 6.0);
        }
        let short = root.join("short.md");
        std::fs::write(&short, "一行内容").unwrap();
        assert!(app.shell.open_file_with_mode(&short, true));
        app.invalidate_main();
        app.paint(HWND::default()).unwrap();
        assert!(!app
            .scrollbars
            .bars
            .iter()
            .any(|(id, _)| matches!(id, Target::Document | Target::Outline)));
        drop(app);
    }

    #[test]
    fn scrolling_chunked_document_keeps_current_chunk_and_full_buffer() {
        let (_temp_dir, mut app, root, _) = fixture();
        let source = (0..240)
            .map(|i| format!("## 标题{i}\n\n**词义** 中文😀\n\n"))
            .collect::<String>();
        let path = root.join("chunks.md");
        std::fs::write(&path, &source).unwrap();
        assert!(app.shell.open_file_with_mode(&path, true));
        app.invalidate_main();
        app.paint(HWND::default()).unwrap();
        assert!(app.doc.is_chunked());
        let index = app.doc.chunk_index();
        let count = app.doc.chunk_plan().unwrap().chunks.len();
        assert!(count > 1);
        let b = bar(&app, Target::Document);
        app.on_click(b.thumb.right - 1.0, b.thumb.top + 2.0);
        app.end_drag_at(b.track.right, b.track.bottom + 100.0);
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.doc.chunk_index(), index);
        assert_eq!(app.doc.chunk_plan().unwrap().chunks.len(), count);
        assert!(app.doc.is_chunked());
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), source);
        drop(app);
    }
}

#[derive(Default)]
pub(super) struct State {
    pub interaction: Interaction<Target>,
    bars: Vec<(Target, Bar)>,
}

impl App {
    fn scrollbars_enabled(&self) -> bool {
        self.overlays.dialog.is_none()
            && self.overlays.menu.is_none()
            && self.overlays.settings_overlay.is_none()
            && self.overlays.template_picker.is_none()
            && self.overlays.global_import.is_none()
            && self.automation.panel.is_none()
            && self.overlays.object_picker.is_none()
            && self.overlays.image_preview.is_none()
            && self.overlays.export_form.is_none()
            && self.commands.review.is_none()
            && self.overlays.mapped_folder.is_none()
            && self.overlays.search.is_none()
            && self.overlays.command.is_none()
            && self.overlays.table_picker.is_none()
            && self.overlays.table_borders_popup.is_none()
            && !self.base_detail_open()
    }

    pub(super) fn paint_scrollbars(&mut self, palette: &Palette) {
        let mut bars = std::mem::take(&mut self.scrollbars.bars);
        bars.clear();
        let mut add = |id, area, max, offset| {
            if let Some(bar) = Bar::new(area, Axis::Vertical, max, offset, false) {
                bars.push((id, bar));
            }
        };
        if matches!(self.content(), MainContent::Document | MainContent::Source) {
            let max = if self.content() == MainContent::Source {
                self.source.max_scroll(self.editor_area)
            } else {
                self.doc.max_scroll(self.editor_area)
            };
            let mut track_area = self.editor_area;
            // 浮动控件仍保持原有的点击优先级，只缩短
            // 覆盖式滚动条的轨道，不改变文档视口和换行。
            for control in [
                self.outline.viewport.toggle,
                if self.find.is_some() {
                    self.find_layout.card
                } else {
                    Rect::ZERO
                },
            ] {
                let edge = Rect::new(
                    track_area.right - crate::ui::overlay_scrollbar::hotzone_width(),
                    track_area.top,
                    track_area.right,
                    track_area.bottom,
                );
                if !edge.intersect(&control).is_empty() {
                    track_area.top = (control.bottom + 3.0).min(track_area.bottom);
                }
            }
            add(
                Target::Document,
                track_area,
                max,
                self.shell.active_scroll(),
            );
        }
        if self.workspace_panes_visible() {
            for (id, pane) in &self.split.panes {
                if *id == self.split.layout.focused_pane || pane.area.is_empty() {
                    continue;
                }
                let text = pane
                    .tab
                    .and_then(|t| self.shell.tab_index_by_id(t))
                    .is_some_and(|i| self.shell.tabs()[i].buffer().is_some());
                if !text {
                    continue;
                }
                let max = if pane.source_mode {
                    pane.source.max_scroll(pane.area)
                } else {
                    pane.doc.max_scroll(pane.area)
                };
                add(Target::Pane(*id), pane.area, max, pane.scroll);
            }
        }
        if !self.outline.viewport.area.is_empty() && self.link_source().is_some() {
            let body = outline::body(self.outline.viewport.area);
            let max = outline::max_scroll(self.outline.viewport.area, self.active_outline_count());
            add(
                Target::Outline,
                body,
                max as f32 * outline::scroll_step(),
                self.outline.viewport.scroll as f32 * outline::scroll_step(),
            );
        }
        if self.state.sidebar_visible
            && !self.state.view.hides_left_panel()
            && !self.side.layout.content.is_empty()
        {
            add(
                Target::Files,
                self.side.layout.content,
                self.side.layout.max_scroll(),
                self.side.scroll,
            );
        }
        if self.ai_memory_active() && !self.memory_page.layout.body.is_empty() {
            add(
                Target::AiMemory,
                Rect::new(
                    self.editor_area.left,
                    self.memory_page.layout.body.top,
                    self.editor_area.right,
                    self.memory_page.layout.body.bottom,
                ),
                self.memory_page.layout.max_scroll(),
                self.memory_page.scroll,
            );
        }
        self.scrollbars.bars = bars;
        if self.scrollbars_enabled() {
            if let Some((x, y)) = self.block_pointer {
                self.scrollbars
                    .interaction
                    .pointer(&self.scrollbars.bars, x, y);
            }
            self.scrollbars
                .interaction
                .paint(&mut self.list, &self.scrollbars.bars, palette);
        } else {
            self.scrollbars.interaction.hover = None;
            self.scrollbars.interaction.end();
        }
    }
    fn apply_scrollbar_offset(&mut self, target: Target, value: f32) {
        match target {
            Target::Document => self.shell.set_active_scroll(value),
            Target::Pane(id) => {
                if let Some(pane) = self.split.panes.get_mut(&id) {
                    pane.scroll = value;
                    if let Some(view) = pane.tab.and_then(|t| pane.views.get_mut(&t)) {
                        view.scroll = value;
                    }
                }
            }
            Target::Outline => {
                self.outline
                    .viewport
                    .set_scroll((value / outline::scroll_step()).round() as usize);
            }
            Target::Files => self.side.scroll = value,
            Target::AiMemory => self.memory_page.scroll = value,
        }
    }
    pub(super) fn begin_scrollbar_drag(&mut self, x: f32, y: f32) -> bool {
        if !self.scrollbars_enabled() {
            return false;
        }
        let Some((id, value)) = self
            .scrollbars
            .interaction
            .begin(&self.scrollbars.bars, x, y)
        else {
            return false;
        };
        self.block_pointer = Some((x, y));
        self.apply_scrollbar_offset(id, value);
        true
    }
    pub(super) fn scrollbar_pointer(&mut self, x: f32, y: f32) -> bool {
        if !self.scrollbars_enabled() {
            return self.scrollbars.interaction.hover.take().is_some()
                | self.scrollbars.interaction.end();
        }
        let changed = self
            .scrollbars
            .interaction
            .pointer(&self.scrollbars.bars, x, y);
        if let Some((id, value)) = self
            .scrollbars
            .interaction
            .drag_to(&self.scrollbars.bars, x, y)
        {
            self.block_pointer = Some((x, y));
            self.apply_scrollbar_offset(id, value);
            return true;
        }
        changed
    }
    pub(super) fn scrollbar_hit(&self, x: f32, y: f32) -> bool {
        self.scrollbars_enabled()
            && (self.scrollbars.interaction.dragging()
                || Interaction::hit(&self.scrollbars.bars, x, y).is_some())
    }
    pub fn cancel_scrollbar_drag(&mut self) -> bool {
        let mut changed =
            self.notifications.view.scrollbar.end() | self.scrollbars.interaction.end();
        if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
            changed |= state.cancel_scrollbar_drag();
        }
        changed
    }
    pub(super) fn reset_scrollbars(&mut self) {
        self.scrollbars = State::default();
    }
}
