//! 处理 PDF 标注的保存、删除、定位和指针交互。
use super::*;

const PDF_NEAR_PAGE_CACHE_COUNT: usize = 2;
const PDF_NEAR_PAGE_CACHE_BUDGET: usize = 32 * 1024 * 1024;

fn pdf_page_cache_evictions(s: &viewer::PdfState, wanted: &[usize]) -> Vec<usize> {
    let wanted_set: std::collections::HashSet<usize> = wanted.iter().copied().collect();
    let mut candidates = s
        .ready
        .iter()
        .enumerate()
        .filter(|(i, ready)| ready.is_some() && !wanted_set.contains(i))
        .map(|(i, _)| {
            let distance = wanted
                .iter()
                .map(|page| page.abs_diff(i))
                .min()
                .unwrap_or(usize::MAX);
            (distance, i)
        })
        .collect::<Vec<_>>();
    candidates.sort_unstable();

    let mut retained = std::collections::HashSet::new();
    let mut retained_bytes = 0usize;
    for (distance, i) in candidates {
        if distance != 1 || retained.len() >= PDF_NEAR_PAGE_CACHE_COUNT {
            continue;
        }
        let bytes = s.cached_png_bytes.get(i).copied().unwrap_or(0);
        if bytes == 0 || bytes > PDF_NEAR_PAGE_CACHE_BUDGET - retained_bytes {
            continue;
        }
        retained.insert(i);
        retained_bytes += bytes;
    }

    (0..s.ready.len())
        .filter(|i| {
            !wanted_set.contains(i)
                && !retained.contains(i)
                && (s.ready[*i].is_some()
                    || s.requested.get(*i).copied().unwrap_or(false)
                    || s.cached_png_bytes.get(*i).copied().unwrap_or(0) > 0)
        })
        .collect()
}

pub(super) fn pdf_bitmap_prefix(path: &Path) -> String {
    format!("mem://pdf/{}#", path.to_string_lossy())
}

fn pdf_page_request_matches(s: &viewer::PdfState, page: usize, scale: f32) -> bool {
    s.requested.get(page).copied() == Some(true)
        && s.requested_scale
            .get(page)
            .copied()
            .flatten()
            .is_some_and(|requested| requested.to_bits() == scale.to_bits())
}

impl App {
    pub(super) fn pdf_save_annotations(
        &mut self,
        path: &Path,
        items: Vec<sidecars::PdfAnnotation>,
    ) -> bool {
        match sidecars::save_pdf_annotations(&path.to_string_lossy(), items.clone()) {
            Ok(_) => {
                if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(path) {
                    s.annotations.items = items;
                }
                self.state.status_text = mochi_i18n::text("app.pdf.annotation_saved").into();
                true
            }
            Err(e) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.pdf.annotation_save_failed",
                        &[("error", e.to_string())],
                    ),
                );
                false
            }
        }
    }

    pub(super) fn pdf_delete_selected(&mut self) {
        let Some((path, viewer::Content::Pdf(s))) = self.viewer_tab() else {
            return;
        };
        let Some(id) = s.annotations.selected.clone() else {
            return;
        };
        let path = path.to_path_buf();
        let items = s
            .annotations
            .items
            .iter()
            .filter(|a| a.id != id)
            .cloned()
            .collect();
        if self.pdf_save_annotations(&path, items) {
            if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
                s.annotations.selected = None;
            }
        }
    }

    pub(super) fn pdf_text_dialog(&mut self, path: PathBuf, a: sidecars::PdfAnnotation) {
        let mut field = TextField::localized("app.pdf.annotation_text");
        field.set_text(a.text.as_deref().unwrap_or(""));
        self.pdf_text_pending = Some((path, a));
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.pdf.annotation_text_title").into(),
            description: String::new(),
            field: Some(field),
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.save").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::PdfText,
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn pdf_pointer_down(&mut self, x: f32, y: f32) {
        if !crate::ui::settings_values::boolean("editorLayout.annotationsVisible", true) {
            return;
        }
        let body = self.viewer_layout.body;
        let Some((path, viewer::Content::Pdf(s))) = self.viewer_tab() else {
            return;
        };
        let path = path.to_path_buf();
        let found = viewer::pdf_page_rects(body, s)
            .into_iter()
            .enumerate()
            .find_map(|(i, r)| {
                let r = Rect::new(r.left, r.top - s.scroll, r.right, r.bottom - s.scroll);
                r.contains(x, y).then_some((i as i64 + 1, r))
            });
        let Some((page, r)) = found else { return };
        let selected = pdf_annotations::hit(&s.annotations, r, page, x, y);
        let tool = s.annotations.tool;
        let point = pdf_annotations::position(r, x, y);
        self.focus = Focus::Main;
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            s.annotations.selected = selected.clone();
            if selected.is_some() || tool == pdf_annotations::Tool::Select {
                return;
            }
            if tool != pdf_annotations::Tool::Text {
                s.annotations.begin(page, point, uuid_v4(), Self::now_ms());
            }
        }
        if tool == pdf_annotations::Tool::Text {
            self.pdf_text_dialog(
                path,
                pdf_annotations::new_annotation(tool, page, point, uuid_v4(), Self::now_ms()),
            );
        } else {
            self.drag = Some(Drag {
                target: DragTarget::PdfAnnotation,
                grab_offset: 0.0,
            });
        }
    }

    pub(super) fn pdf_drag_to(&mut self, x: f32, y: f32) -> bool {
        let body = self.viewer_layout.body;
        let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() else {
            return false;
        };
        let Some(d) = &s.annotations.draft else {
            return false;
        };
        let Some(r) = viewer::pdf_page_rects(body, s)
            .get((d.page - 1) as usize)
            .copied()
        else {
            return false;
        };
        let page = Rect::new(r.left, r.top - s.scroll, r.right, r.bottom - s.scroll);
        s.annotations.move_to(pdf_annotations::position(page, x, y));
        true
    }

    pub(super) fn pdf_locate_annotation(&mut self, id: &str) {
        let body = self.viewer_layout.body;
        let max = self.viewer_layout.max_scroll();
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            if let Some(a) = s.annotations.items.iter().find(|a| a.id == id) {
                if let Some(r) = viewer::pdf_page_rects(body, s).get((a.page - 1) as usize) {
                    s.scroll = (r.top - body.top - viewer::PDF_LABEL_H).clamp(0.0, max);
                    s.annotations.selected = Some(id.into());
                }
            }
        }
        self.focus = Focus::Main;
    }

    pub(super) fn ensure_pdf_job(&mut self, path: &Path) {
        if self.pdf_jobs.contains_key(path) {
            return;
        }
        let document_path = match self.viewer_content_for(path) {
            Some(viewer::Content::Pdf(s)) => s.document_path.clone(),
            _ => None,
        };
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            && document_path.is_none()
        {
            if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(path) {
                if s.converting {
                    return;
                }
                s.converting = true;
            }
            let path = path.to_path_buf();
            self.file_jobs.submit(path.clone(), self.hwnd_raw, move || {
                mochi_core::office::convert_pdf(&path, false)
                    .map(crate::file_runtime::Payload::Office)
            });
            return;
        }
        let (handle, rx) = crate::pdf::open(
            path.to_path_buf(),
            document_path.unwrap_or_else(|| path.to_path_buf()),
            self.hwnd_raw,
        );
        let has_ocr_jump = self.image_ocr.highlight.as_ref().is_some_and(|h| {
            h.pending_scroll
                && h.location.is_pdf_page
                && mochi_core::paths::paths_equal(&h.doc_path, path)
        });
        let resume = if has_ocr_jump {
            None
        } else {
            self.settings
                .get(&format!("pdf.last-page:{}", path.to_string_lossy()))
                .and_then(|v| v.parse::<usize>().ok())
        };
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(path) {
            s.resume_page = resume;
        }
        self.pdf_jobs.insert(path.to_path_buf(), (handle, rx));
    }

    pub(super) fn pdf_zoom_by(&mut self, path: &Path, body: Rect, factor: f32) -> bool {
        let changed = match self.viewer_content_for(path) {
            Some(viewer::Content::Pdf(s)) => s.zoom_by(body, factor),
            _ => false,
        };
        if changed {
            self.renderer
                .forget_bytes_with_prefix(&pdf_bitmap_prefix(path));
        }
        changed
    }

    fn apply_pdf_page_result(
        &mut self,
        path: &Path,
        page: usize,
        scale: f32,
        png: Vec<u8>,
        width: u32,
        height: u32,
    ) -> bool {
        let accepted = matches!(
            self.viewer_content_for(path),
            Some(viewer::Content::Pdf(s)) if pdf_page_request_matches(s, page, scale)
        );
        if !accepted {
            return false;
        }

        let key = viewer::PdfState::page_key(path, page);
        let png_bytes = png.len();
        self.renderer.register_bytes(&key, png);
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(path) {
            if let Some(slot) = s.ready.get_mut(page) {
                *slot = Some((width, height));
                s.cached_png_bytes[page] = png_bytes;
            }
        }
        true
    }

    /// 把可见页（含前后各一页）交给工作线程渲染。渲染倍率 = 显示宽度 / 页宽 × DPI 缩放，
    /// 这样在 144 DPI 屏上 800 DIP 宽的页面渲成 1200 像素，不糊。
    pub(super) fn request_visible_pdf_pages(&mut self, area: Rect) {
        let active_pdf_ocr = self.viewer_tab().and_then(|(p, _)| {
            self.image_ocr
                .highlight
                .as_ref()
                .is_some_and(|h| {
                    h.pending_scroll
                        && h.location.is_pdf_page
                        && mochi_core::paths::paths_equal(&h.doc_path, p)
                })
                .then(|| p.to_path_buf())
        });
        if let Some(ref ocr_pdf) = active_pdf_ocr {
            if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
                s.resume_page = None;
            }
            self.apply_pending_pdf_ocr_jump(ocr_pdf);
        }
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            if !s.loading {
                if let Some(page) = s.resume_page.take() {
                    let body = viewer::layout(area, &viewer::Content::Pdf(s.clone())).body;
                    if let Some(r) = viewer::pdf_page_rects(body, s).get(page.saturating_sub(1)) {
                        s.scroll = (r.top - body.top - viewer::PDF_LABEL_H).max(0.0);
                    }
                }
            }
        }
        let dpi_scale = if self.hwnd_raw != 0 {
            // SAFETY: 只读查询窗口 DPI，无效句柄由 Win32 安全返回 0。
            let dpi = unsafe {
                windows::Win32::UI::HiDpi::GetDpiForWindow(HWND(self.hwnd_raw as *mut _))
            };
            (dpi.max(96) as f32 / 96.0).max(1.0)
        } else {
            1.0
        };
        let Some((path, viewer::Content::Pdf(s))) = self.viewer_tab() else {
            return;
        };
        if s.loading || s.error.is_some() {
            return;
        }
        let path = path.to_path_buf();
        let lay = viewer::layout(area, &viewer::Content::Pdf(s.clone()));
        let body = lay.body;
        let wanted = viewer::pdf_visible_pages(body, s);
        let evicted = pdf_page_cache_evictions(s, &wanted);
        let rects = viewer::pdf_page_rects(body, s);
        let mut to_request = Vec::new();
        for i in wanted {
            if s.requested.get(i).copied().unwrap_or(true) {
                continue;
            }
            let (w, _) = s.sizes[i];
            let scale = (rects[i].width() / w.max(1.0)) * dpi_scale;
            to_request.push((i, scale));
        }
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            for i in &evicted {
                s.ready[*i] = None;
                s.requested[*i] = false;
                s.requested_scale[*i] = None;
                s.cached_png_bytes[*i] = 0;
            }
        }
        for i in evicted {
            self.renderer
                .forget_bytes(&viewer::PdfState::page_key(&path, i));
        }
        if to_request.is_empty() {
            return;
        }
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            for (i, scale) in &to_request {
                s.requested[*i] = true;
                s.requested_scale[*i] = Some(*scale);
            }
        }
        if let Some((handle, _)) = self.pdf_jobs.get(&path) {
            for (i, scale) in to_request {
                handle.request(i as u32, scale);
            }
        }
    }

    /// `WM_APP_PDF_EVENT`：把所有工作线程的事件收干。
    pub fn on_pdf_event(&mut self) {
        let mut events = Vec::new();
        for (_, (_, rx)) in self.pdf_jobs.iter() {
            while let Ok(e) = rx.try_recv() {
                events.push(e);
            }
        }
        for e in events {
            match e {
                crate::pdf::PdfEvent::Loaded { path, sizes } => {
                    let page_count = sizes.len();
                    let has_pending_ocr = self.image_ocr.highlight.as_ref().is_some_and(|h| {
                        h.pending_scroll
                            && h.location.is_pdf_page
                            && mochi_core::paths::paths_equal(&h.doc_path, &path)
                    });
                    if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&path) {
                        s.loaded(sizes);
                        if has_pending_ocr {
                            s.resume_page = None;
                        }
                    }
                    if !cfg!(test) {
                        self.enqueue_ocr_for_pdf_loaded(&path, page_count);
                    }
                    self.apply_pending_pdf_ocr_jump(&path);
                }
                crate::pdf::PdfEvent::Page {
                    path,
                    index,
                    scale,
                    png,
                    width,
                    height,
                } => {
                    if !cfg!(test) {
                        self.enqueue_ocr_for_pdf_page(&path, index, &png);
                    }
                    let page = index as usize;
                    if !self.apply_pdf_page_result(&path, page, scale, png, width, height) {
                        continue;
                    }
                }
                crate::pdf::PdfEvent::Failed {
                    path,
                    page,
                    scale,
                    message,
                } => {
                    if let (Some(page), Some(scale)) = (page, scale) {
                        let page = page as usize;
                        let accepted = matches!(
                            self.viewer_content_for(&path),
                            Some(viewer::Content::Pdf(s))
                                if pdf_page_request_matches(s, page, scale)
                        );
                        if !accepted {
                            continue;
                        }
                        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&path) {
                            s.requested[page] = false;
                            s.requested_scale[page] = None;
                        }
                    } else if page.is_some() || scale.is_some() {
                        continue;
                    }
                    if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&path) {
                        s.loading = false;
                        s.error = Some(message);
                    }
                }
            }
        }
    }

    /// 某个路径的查看器内容（不一定是当前激活的标签）。
    pub(super) fn viewer_content_for(&mut self, path: &Path) -> Option<&mut viewer::Content> {
        self.shell
            .tabs_mut()
            .iter_mut()
            .find_map(|t| match &mut t.kind {
                TabKind::Viewer { path: p, content }
                    if p == path || mochi_core::paths::paths_equal(p.as_path(), path) =>
                {
                    Some(content)
                }
                _ => None,
            })
    }

    /// 关掉标签后释放对应的 PDF 工作线程与位图。`sync_state` 每次都调。
    pub(super) fn prune_pdf_jobs(&mut self) {
        let open: HashSet<PathBuf> = self
            .shell
            .tabs()
            .iter()
            .filter_map(|t| t.path().map(Path::to_path_buf))
            .collect();
        let stale: Vec<PathBuf> = self
            .pdf_jobs
            .keys()
            .filter(|p| !open.contains(*p))
            .cloned()
            .collect();
        for p in stale {
            self.pdf_jobs.remove(&p);
            self.renderer
                .forget_bytes_with_prefix(&pdf_bitmap_prefix(&p));
        }
    }

    /// 翻页：把目标页的顶滚到视口顶。
    pub(super) fn pdf_go_to_page(&mut self, delta: i32) {
        let body = self.viewer_layout.body;
        let max = self.viewer_layout.max_scroll();
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
            let n = s.page_count();
            if n == 0 {
                return;
            }
            let current = viewer::pdf_current_page(body, s) as i32 - 1;
            let target = (current + delta).clamp(0, n as i32 - 1) as usize;
            let rects = viewer::pdf_page_rects(body, s);
            s.scroll = (rects[target].top - viewer::PDF_LABEL_H - body.top).clamp(0.0, max);
        }
        self.remember_pdf_page();
    }

    pub(super) fn remember_pdf_page(&mut self) {
        if let Some((path, viewer::Content::Pdf(s))) = self.viewer_tab() {
            if s.page_count() > 0 {
                self.settings.set(
                    &format!("pdf.last-page:{}", path.to_string_lossy()),
                    &viewer::pdf_current_page(self.viewer_layout.body, s).to_string(),
                );
                let _ = self.settings.flush();
            }
        }
    }

    /// 拖动平移中。返回是否需要重画。
    pub(super) fn on_viewer_pan(&mut self, x: f32, y: f32) -> bool {
        if self.interactive_drag(x, y) {
            return true;
        }
        if let Some(state) = self.active_mindmap_state_mut() {
            if let Some((sx, sy)) = state.dragging {
                state.pan_by(x - sx, y - sy);
                state.dragging = Some((x, y));
                return true;
            }
        }
        if let Some(viewer::Content::Image(s)) = self.viewer_content_mut() {
            if let Some((sx, sy)) = s.dragging {
                s.offset = (x - sx, y - sy);
                return true;
            }
        }
        false
    }

    pub(super) fn on_viewer_wheel(&mut self, x: f32, y: f32, notches: f32) {
        if self.editor_area.contains(x, y) {
            let area = self.editor_area;
            let horizontal = shift_down();
            // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
            let ctrl = unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                    windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32,
                ) < 0
            };
            if let Some(viewer::Content::Base(state)) = self.viewer_content_mut() {
                if ctrl && !horizontal && state.zoom_at(area, notches, x, y) {
                    return;
                }
                state.scroll(area, notches, horizontal);
                return;
            }
        }
        if !self.viewer_layout.body.contains(x, y) {
            return;
        }
        let max = self.viewer_layout.max_scroll();
        let body = self.viewer_layout.body;
        // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
        let ctrl = unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32,
            ) < 0
        };
        let horizontal = shift_down();
        let area = self.editor_area;
        if ctrl {
            if let Some((path, viewer::Content::Pdf(_))) = self.viewer_tab() {
                let path = path.to_path_buf();
                self.pdf_zoom_by(&path, body, if notches > 0.0 { 1.1 } else { 1.0 / 1.1 });
                self.remember_pdf_page();
                return;
            }
        }
        match self.viewer_content_mut() {
            Some(viewer::Content::Interactive(s)) => s.scroll_by(notches),
            Some(viewer::Content::Base(s)) => s.scroll(area, notches, horizontal),
            Some(viewer::Content::Exam(s)) => {
                s.scroll =
                    (s.scroll - notches * 90.0).clamp(0.0, exam_view::layout(s, area).max_scroll())
            }
            Some(viewer::Content::Spreadsheet(s)) => {
                let lay = sheet_view::layout(s, area);
                if horizontal {
                    s.scroll_x = (s.scroll_x - notches * 160.0 * 3.0).clamp(0.0, lay.max_x);
                } else {
                    s.scroll_y = (s.scroll_y - notches * 30.0 * 3.0).clamp(0.0, lay.max_y);
                }
            }
            Some(viewer::Content::Canvas(_)) if ctrl => {
                self.canvas_zoom_at(x, y, 1.2_f64.powf(f64::from(notches)));
            }
            Some(viewer::Content::Canvas(_)) => self.canvas_scroll(notches, horizontal),
            Some(viewer::Content::MindMap(state)) => {
                if ctrl {
                    state.zoom_at(body, x, y, 1.2_f64.powf(f64::from(notches)));
                } else if horizontal {
                    state.pan_by(notches * 90.0, 0.0);
                } else {
                    state.pan_by(0.0, notches * 90.0);
                }
            }
            Some(viewer::Content::Image(s)) => {
                if notches > 0.0 {
                    s.zoom_in();
                } else {
                    s.zoom_out();
                }
            }
            Some(viewer::Content::Code(c)) => {
                c.scroll = (c.scroll - notches * 24.0 * 3.0).clamp(0.0, max);
            }
            Some(viewer::Content::Link(s)) => {
                s.scroll = (s.scroll - notches * 72.0).clamp(0.0, max)
            }
            Some(viewer::Content::Pdf(s)) => {
                s.scroll = (s.scroll - notches * 40.0 * 3.0).clamp(0.0, max);
            }
            _ => {}
        }
        self.remember_pdf_page();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_pdf_fixture() -> (tempfile::TempDir, App, PathBuf) {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let pdf = root.join("scan.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), root, false);
        assert!(app.shell.open_file(&pdf));
        (root_dir, app, pdf)
    }

    #[test]
    fn pdf_cache_window_keeps_near_pages_within_count_and_byte_budget() {
        let mut state = viewer::PdfState::new();
        state.loaded(vec![(600.0, 800.0); 12]);
        for i in 0..state.page_count() {
            state.ready[i] = Some((600, 800));
            state.requested[i] = true;
            state.requested_scale[i] = Some(1.0);
            state.cached_png_bytes[i] = 4 * 1024 * 1024;
        }

        let wanted = [5, 6];
        let evicted = pdf_page_cache_evictions(&state, &wanted);
        let retained = (0..state.page_count())
            .filter(|i| !evicted.contains(i))
            .collect::<Vec<_>>();
        assert_eq!(retained, vec![4, 5, 6, 7]);

        for bytes in &mut state.cached_png_bytes {
            *bytes = 20 * 1024 * 1024;
        }
        let evicted = pdf_page_cache_evictions(&state, &wanted);
        let retained_near_pages = (0..state.page_count())
            .filter(|i| !wanted.contains(i) && !evicted.contains(i))
            .collect::<Vec<_>>();
        let retained_near_bytes = retained_near_pages
            .iter()
            .map(|i| state.cached_png_bytes[*i])
            .sum::<usize>();
        assert!(retained_near_pages.len() <= PDF_NEAR_PAGE_CACHE_COUNT);
        assert!(retained_near_bytes <= PDF_NEAR_PAGE_CACHE_BUDGET);
    }

    #[test]
    fn pdf_bitmap_keys_distinguish_same_named_files_in_different_paths() {
        let first = viewer::PdfState::page_key(Path::new(r"D:\one\report.pdf"), 0);
        let second = viewer::PdfState::page_key(Path::new(r"D:\two\report.pdf"), 0);
        assert_ne!(first, second);
    }

    #[test]
    fn pdf_page_result_rejects_a_late_old_scale_before_registering_bytes() {
        let (_root, mut app, pdf) = open_pdf_fixture();
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            s.loaded(vec![(600.0, 800.0)]);
            s.requested[0] = true;
            s.requested_scale[0] = Some(1.5);
        }

        assert!(!app.apply_pdf_page_result(&pdf, 0, 1.0, b"old".to_vec(), 600, 800));
        let key = viewer::PdfState::page_key(&pdf, 0);
        assert!(!app.renderer.has_bytes(&key));
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            assert_eq!(s.ready[0], None);
            assert_eq!(s.cached_png_bytes[0], 0);
            assert!(s.requested[0]);
            assert_eq!(s.requested_scale[0], Some(1.5));
        }

        assert!(app.apply_pdf_page_result(&pdf, 0, 1.5, b"new".to_vec(), 900, 1200));
        assert!(app.renderer.has_bytes(&key));
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            assert_eq!(s.ready[0], Some((900, 1200)));
            assert_eq!(s.cached_png_bytes[0], 3);
            s.ready[0] = None;
            s.requested[0] = false;
            s.requested_scale[0] = None;
            s.cached_png_bytes[0] = 0;
        }
        app.renderer.forget_bytes(&key);
        assert!(!app.apply_pdf_page_result(&pdf, 0, 1.5, b"evicted".to_vec(), 900, 1200));
        assert!(!app.renderer.has_bytes(&key));
    }

    #[test]
    fn pdf_scroll_jitter_reuses_neighbor_pages_without_re_rendering_them() {
        let (_root, mut app, pdf) = open_pdf_fixture();
        let area = Rect::from_size(0.0, 0.0, 960.0, 720.0);
        let body = if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            s.loaded(vec![(600.0, 800.0); 20]);
            let body = viewer::layout(area, &viewer::Content::Pdf(s.clone())).body;
            let page_top = viewer::pdf_page_rects(body, s)[7].top;
            s.scroll = (page_top - body.top - viewer::PDF_LABEL_H).max(0.0);
            for i in 0..s.page_count() {
                s.ready[i] = Some((600, 800));
                s.requested[i] = true;
                s.requested_scale[i] = Some(1.0);
                s.cached_png_bytes[i] = 4;
            }
            body
        } else {
            panic!("expected pdf tab");
        };
        for i in 0..20 {
            app.renderer
                .register_bytes(&viewer::PdfState::page_key(&pdf, i), vec![i as u8; 4]);
        }
        let old_wanted = match app.viewer_content_for(&pdf) {
            Some(viewer::Content::Pdf(s)) => viewer::pdf_visible_pages(body, s),
            _ => panic!("expected pdf tab"),
        };

        app.request_visible_pdf_pages(area);
        let cached_ahead_page = old_wanted.last().copied().unwrap() + 1;
        assert!(!old_wanted.contains(&cached_ahead_page));
        let new_wanted = if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            let next_top = viewer::pdf_page_rects(body, s)[8].top;
            s.scroll = (next_top - body.top - viewer::PDF_LABEL_H).max(0.0);
            viewer::pdf_visible_pages(body, s)
        } else {
            panic!("expected pdf tab");
        };
        assert!(new_wanted.contains(&cached_ahead_page));

        app.request_visible_pdf_pages(area);
        for i in old_wanted
            .iter()
            .copied()
            .filter(|i| new_wanted.contains(i))
        {
            assert!(app.renderer.has_bytes(&viewer::PdfState::page_key(&pdf, i)));
            if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
                assert!(s.ready[i].is_some());
                assert!(s.requested[i]);
            }
        }
        assert!(app
            .renderer
            .has_bytes(&viewer::PdfState::page_key(&pdf, cached_ahead_page)));
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            assert!(s.requested[cached_ahead_page]);
        }
    }

    #[test]
    fn pdf_zoom_releases_old_sources_and_requests_pages_at_the_new_scale() {
        let (_root, mut app, pdf) = open_pdf_fixture();
        let area = Rect::from_size(0.0, 0.0, 960.0, 720.0);
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            s.loaded(vec![(600.0, 800.0); 5]);
            for i in 0..s.page_count() {
                s.ready[i] = Some((600, 800));
                s.requested[i] = true;
                s.requested_scale[i] = Some(1.0);
                s.cached_png_bytes[i] = 3;
            }
        }
        for i in 0..5 {
            app.renderer
                .register_bytes(&viewer::PdfState::page_key(&pdf, i), b"old".to_vec());
        }

        assert!(app.pdf_zoom_by(&pdf, Rect::new(0.0, 41.0, 960.0, 720.0), 1.1));
        for i in 0..5 {
            assert!(!app.renderer.has_bytes(&viewer::PdfState::page_key(&pdf, i)));
        }
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            assert!(s.ready.iter().all(Option::is_none));
            assert!(s.requested.iter().all(|requested| !*requested));
            assert!(s.requested_scale.iter().all(Option::is_none));
        }

        app.request_visible_pdf_pages(area);
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            let body = viewer::layout(area, &viewer::Content::Pdf(s.clone())).body;
            for i in viewer::pdf_visible_pages(body, s) {
                assert!(s.requested[i]);
                assert!(s.requested_scale[i].is_some_and(|scale| scale > 1.0));
            }
        }
    }

    #[test]
    fn pdf_ocr_jump_clears_resume_page_so_next_frame_never_snaps_to_page_one() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let pdf = root.join("scan.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();

        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        app.settings
            .set(&format!("pdf.last-page:{}", pdf.to_string_lossy()), "1");
        let _ = app.open_workspace(HWND::default(), root.clone(), false);
        assert!(app.shell.open_file(&pdf));

        let area = Rect::from_size(0.0, 0.0, 960.0, 720.0);
        app.viewer_layout.body = Rect::new(0.0, 41.0, 960.0, 720.0);
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            s.loaded(vec![(600.0, 800.0); 5]);
            s.resume_page = Some(1);
        }

        app.reveal_image_ocr_match(
            "theorem".into(),
            mochi_core::image_ocr::ImageOcrMatchLocation {
                ordinal: 4,
                note_line: 1,
                image_src: String::new(),
                resolved_path: pdf.to_string_lossy().into_owned(),
                is_pdf_page: true,
                boxes: vec![mochi_core::image_ocr::OcrNormBox {
                    x: 0.1,
                    y: 0.5,
                    w: 0.3,
                    h: 0.05,
                }],
            },
        );

        let jumped_scroll = match app.viewer_content_for(&pdf) {
            Some(viewer::Content::Pdf(s)) => {
                assert_eq!(s.resume_page, None);
                s.scroll
            }
            _ => panic!("expected pdf tab"),
        };
        assert!(jumped_scroll > 1500.0);

        app.request_visible_pdf_pages(area);
        if let Some(viewer::Content::Pdf(s)) = app.viewer_content_for(&pdf) {
            assert!((s.scroll - jumped_scroll).abs() < 1.0);
        }

        drop(app);
    }
}
