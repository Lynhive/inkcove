//! 工作区图像与扫描版 PDF 的后台 OCR 编排与检索联动：
//! 1. 新图片落盘、扫描版 PDF 打开/渲染及工作区巡检的后台 EcoQoS OCR 入队钩子；
//! 2. `Ctrl+Shift+F` 点击图片/扫描页 OCR 搜索结果后，自动滚动至对应图片或 PDF 页，
//!    并在位图上方绘制命中高亮框与提示条；
//! 3. AI 对话发送时解析当前笔记或附加笔记内的本地插图：
//!    - 视觉模型自动附带 WIC 压缩缩略图（`<= 1024px`，上限 4 张）及插图清单；
//!    - 纯文本模型附加本地插图中可识别的 OCR 文字。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use mochi_core::ai::models::AiProvider;
use mochi_core::image_ocr::{self, ImageOcrMatchLocation, ImageOcrStore, OcrNormBox};

const HIGHLIGHT_TTL: Duration = Duration::from_secs(20);
const AUTO_VISION_MAX_EDGE: u32 = 1024;
const AUTO_VISION_MAX_IMAGES: usize = 4;
const AUTO_OCR_FALLBACK_MAX_IMAGES: usize = 6;

#[derive(Default)]
pub(super) struct State {
    pub(super) highlight: Option<ActiveOcrHighlight>,
}

#[derive(Debug, Clone)]
pub(super) struct ActiveOcrHighlight {
    pub(super) doc_path: PathBuf,
    pub(super) query: String,
    pub(super) location: ImageOcrMatchLocation,
    pub(super) pending_scroll: bool,
    pub(super) created_at: Instant,
    pub(super) badge_rect: Rect,
}

impl App {
    /// 新截图/图片落盘后，投递后台 EcoQoS OCR 识别。
    pub(super) fn enqueue_ocr_for_image(&self, image_path: &Path) {
        if let Some(ws) = self.shell.workspace() {
            crate::ocr_runtime::enqueue_image_file(&ws.root, image_path);
        }
    }

    /// 打开工作区或导入文件后，后台低优先级增量扫描未建索引的本地图片。
    pub(super) fn enqueue_ocr_workspace_sweep(&self) {
        if let Some(ws) = self.shell.workspace() {
            crate::ocr_runtime::enqueue_workspace_sweep(&ws.root);
        }
    }

    /// 打开工作区内的扫描版 PDF 时，后台低优先级补齐页面 OCR 索引。
    pub(super) fn enqueue_ocr_for_pdf_loaded(&self, pdf_path: &Path, page_count: usize) {
        if let Some(ws) = self.shell.workspace() {
            crate::ocr_runtime::enqueue_pdf_document_sweep(&ws.root, pdf_path, page_count);
        }
    }

    /// PDF 单页位图渲染完成时，按需将该页送入后台 EcoQoS OCR 索引。
    pub(super) fn enqueue_ocr_for_pdf_page(
        &self,
        pdf_path: &Path,
        page_zero_based: u32,
        png_bytes: &[u8],
    ) {
        if let Some(ws) = self.shell.workspace() {
            crate::ocr_runtime::enqueue_pdf_page_png(
                &ws.root,
                pdf_path,
                page_zero_based,
                png_bytes.to_vec(),
            );
        }
    }

    /// 清除当前图像 OCR 搜索命中框选（返回之前是否存在活动框选）。
    pub(super) fn clear_image_ocr_highlight(&mut self) -> bool {
        let had = self.image_ocr.highlight.take().is_some();
        if had {
            self.invalidate_main();
        }
        had
    }

    /// 点击框选提示胶囊时关闭高亮。
    pub(super) fn click_image_ocr_badge(&mut self, x: f32, y: f32) -> bool {
        let hit = self
            .image_ocr
            .highlight
            .as_ref()
            .is_some_and(|h| !h.badge_rect.is_empty() && h.badge_rect.contains(x, y));
        if hit {
            self.image_ocr.highlight = None;
            self.invalidate_main();
            return true;
        }
        false
    }

    /// 搜索面板点击图片/扫描 PDF 命中项后：切换至目标视图、滚动到目标图片/页并激活词框高亮。
    pub(super) fn reveal_image_ocr_match(
        &mut self,
        query: String,
        location: ImageOcrMatchLocation,
    ) {
        let Some(doc_path) = self.active_file_path() else {
            return;
        };
        if !location.is_pdf_page {
            self.set_active_doc_lens(crate::ui::doc_lens::DocLens::Manuscript);
        }
        let has_real_editor_area = !self.editor_area.is_empty();
        self.image_ocr.highlight = Some(ActiveOcrHighlight {
            doc_path: doc_path.clone(),
            query,
            location: location.clone(),
            pending_scroll: true,
            created_at: Instant::now(),
            badge_rect: Rect::ZERO,
        });

        if location.is_pdf_page {
            if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&doc_path) {
                s.resume_page = None;
            }
            self.apply_pending_pdf_ocr_jump(&doc_path);
        } else {
            // 若当前已有排版视口则立即对齐滚动；否则保留 pending_scroll 待首帧排版后精确对齐
            let probe_area = if has_real_editor_area {
                self.editor_area
            } else {
                Rect::new(0.0, 0.0, 960.0, 720.0)
            };
            self.ensure_active_doc_for_ocr_jump(probe_area);
            if self.align_note_scroll_to_ocr_image(probe_area, &location)
                && has_real_editor_area
                && !self.doc.is_loading()
            {
                if let Some(h) = self.image_ocr.highlight.as_mut() {
                    h.pending_scroll = false;
                }
            }
        }
    }

    pub(super) fn unfold_headings_for_offset(&mut self, path: &Path, offset: usize) -> bool {
        let folded = self.doc.folded_headings_for(path);
        if folded.is_empty() {
            return false;
        }
        let source = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
            .unwrap_or_else(|| self.doc.display_source().to_owned());
        if source.is_empty() {
            return false;
        }
        let parsed = crate::ui::document::parse_ranged(&source);
        let headings: Vec<(usize, usize, u8)> = parsed
            .blocks
            .iter()
            .filter_map(|rb| match &rb.block {
                crate::ui::document::Block::Heading { level, .. } => {
                    Some((rb.start, rb.end, *level))
                }
                _ => None,
            })
            .collect();
        let mut to_unfold = Vec::new();
        for (i, &(h_start, h_end, level)) in headings.iter().enumerate() {
            if !folded.contains(&h_start) {
                continue;
            }
            let subtree_end = headings[i + 1..]
                .iter()
                .find(|&&(_, _, next_level)| next_level <= level)
                .map(|&(next_start, _, _)| next_start)
                .unwrap_or(source.len());
            if offset >= h_end && offset < subtree_end {
                to_unfold.push(h_start);
            }
        }
        let mut changed = false;
        for h_start in to_unfold {
            changed |= self.doc.toggle_heading_fold(path, h_start);
        }
        changed
    }

    fn ensure_active_doc_for_ocr_jump(&mut self, area: Rect) {
        let base_dir = self
            .shell
            .active()
            .and_then(|t| t.path())
            .and_then(|p| p.parent().map(Path::to_path_buf));
        self.doc.set_base_dir(base_dir.as_deref());
        if let Some(path) = self.active_file_path() {
            self.doc.set_code_document(&path);
        }
        let prev_prog = self.hwnd_raw != 0;
        self.doc.set_progressive(false);
        let tab = self.shell.active_tab();
        if let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) {
            self.doc.ensure_buffer(area, tab, buffer, None);
        } else {
            self.doc.ensure(area, tab, None, None);
        }
        if prev_prog {
            self.doc.set_progressive(true);
        }
    }

    fn align_note_scroll_to_ocr_image(
        &mut self,
        area: Rect,
        location: &ImageOcrMatchLocation,
    ) -> bool {
        let Some(start) = self.find_note_image_block_start(location) else {
            return false;
        };
        if let Some(path) = self.active_file_path() {
            if self.unfold_headings_for_offset(&path, start) {
                self.ensure_active_doc_for_ocr_jump(area);
            }
        }
        // 大文档分段模式下，若目标插图落在其他分段则先切过去
        if self.doc.is_chunked() && self.doc.image_rect(area, 0.0, start).is_none() {
            if let Some(plan) = self.doc.chunk_plan().cloned() {
                let chunk_idx = plan.chunk_at(start);
                let _ = self.doc.select_chunk(area, chunk_idx);
                self.ensure_active_doc_for_ocr_jump(area);
            }
        }
        if self.doc.is_loading() && self.doc.image_rect(area, 0.0, start).is_none() {
            let prev_prog = self.hwnd_raw != 0;
            self.doc.set_progressive(false);
            while self.doc.is_loading() && self.doc.image_rect(area, 0.0, start).is_none() {
                self.doc.advance_loading(area);
            }
            if prev_prog {
                self.doc.set_progressive(true);
            }
        }
        let Some(frame_at_zero) = self.doc.image_rect(area, 0.0, start) else {
            return false;
        };
        let doc_top = frame_at_zero.top - area.top;
        let img_h = frame_at_zero.height();
        let desired = if img_h + 56.0 < area.height() {
            doc_top - (area.height() - img_h) * 0.34
        } else {
            doc_top - 28.0
        };
        let clamped = desired.clamp(0.0, self.doc.max_scroll(area));
        self.shell.set_active_scroll(clamped);
        !self.doc.is_loading()
    }

    pub(super) fn find_note_image_block_start(
        &self,
        location: &ImageOcrMatchLocation,
    ) -> Option<usize> {
        let source = self.doc.display_source();
        let target_offset = byte_offset_for_one_based_line(source, location.note_line);
        let parsed = self.doc.parsed();

        let clean_target_src = image_ocr::normalize_image_src_for_match(&location.image_src);
        let target_resolved = (!location.resolved_path.trim().is_empty())
            .then(|| PathBuf::from(location.resolved_path.trim()));
        let note_dir = self
            .active_file_path()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());

        let mut exact_matches: Vec<(usize, usize)> = Vec::new();
        let mut local_image_starts: Vec<usize> = Vec::new();

        for rb in &parsed.blocks {
            if let crate::ui::document::Block::Image { src, .. } = &rb.block {
                let trimmed = src.trim();
                let is_remote = trimmed.starts_with("http://")
                    || trimmed.starts_with("https://")
                    || trimmed.starts_with("data:");
                if !is_remote {
                    local_image_starts.push(rb.start);
                }
                let norm_src = image_ocr::normalize_image_src_for_match(trimmed);
                let src_matches = !clean_target_src.is_empty()
                    && (norm_src == clean_target_src
                        || (cfg!(windows) && norm_src.eq_ignore_ascii_case(&clean_target_src)));
                let resolved_matches = !is_remote
                    && target_resolved.as_ref().is_some_and(|target_abs| {
                        let clean = norm_src.strip_prefix("file:///").unwrap_or(&norm_src);
                        let cand = if Path::new(clean).is_absolute() {
                            Some(image_ocr::lexical_normalize(Path::new(clean)))
                        } else if clean.starts_with('/') {
                            ws_root.as_ref().map(|ws| {
                                image_ocr::lexical_normalize(
                                    &ws.join(clean.trim_start_matches('/')),
                                )
                            })
                        } else {
                            note_dir.as_ref().map(|nd| {
                                let direct = image_ocr::lexical_normalize(&nd.join(clean));
                                if direct.exists() || clean.contains('/') {
                                    direct
                                } else {
                                    let in_assets = image_ocr::lexical_normalize(
                                        &nd.join("assets").join(clean),
                                    );
                                    if in_assets.exists() {
                                        in_assets
                                    } else {
                                        direct
                                    }
                                }
                            })
                        };
                        cand.is_some_and(|c| mochi_core::paths::paths_equal(&c, target_abs))
                    });
                if src_matches || resolved_matches {
                    exact_matches.push((rb.start.abs_diff(target_offset), rb.start));
                }
            }
        }

        if let Some(&(_, best_start)) = exact_matches.iter().min_by_key(|(dist, _)| *dist) {
            return Some(best_start);
        }
        if !clean_target_src.is_empty() || target_resolved.is_some() {
            return None;
        }
        let idx = (location.ordinal as usize).saturating_sub(1);
        local_image_starts.get(idx).copied()
    }

    /// 当扫描版 PDF 页尺寸加载完毕或视口就绪时，执行待处理的第 N 页滚动直达。
    pub(super) fn apply_pending_pdf_ocr_jump(&mut self, pdf_path: &Path) {
        let Some((target_ordinal, boxes_first_y)) = self
            .image_ocr
            .highlight
            .as_ref()
            .filter(|h| {
                h.pending_scroll
                    && h.location.is_pdf_page
                    && mochi_core::paths::paths_equal(&h.doc_path, pdf_path)
            })
            .map(|h| {
                let y = h.location.boxes.first().map(|b| b.y).unwrap_or(0.25);
                (h.location.ordinal.max(1) as usize, y)
            })
        else {
            return;
        };

        let body = if self.viewer_layout.body.is_empty() {
            Rect::new(0.0, 41.0, 960.0, 760.0)
        } else {
            self.viewer_layout.body
        };

        let mut jumped = false;
        if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(pdf_path) {
            s.resume_page = None;
            if !s.sizes.is_empty() {
                let page_idx = (target_ordinal - 1).min(s.sizes.len() - 1);
                let rects = viewer::pdf_page_rects(body, s);
                if let Some(page_rect) = rects.get(page_idx).copied() {
                    let hit_y = page_rect.top + page_rect.height() * boxes_first_y;
                    let max_scroll = (viewer::pdf_content_height(body, s) - body.height()).max(0.0);
                    let target_scroll =
                        (hit_y - body.top - body.height() * 0.35).clamp(0.0, max_scroll);
                    s.scroll = target_scroll;
                    jumped = !self.viewer_layout.body.is_empty();
                }
            }
        }
        if jumped {
            if let Some(h) = self.image_ocr.highlight.as_mut() {
                h.pending_scroll = false;
            }
            self.remember_pdf_page();
        }
    }

    /// 在笔记正文图片上方绘制词级命中高亮框与提示胶囊。
    pub(super) fn paint_note_ocr_highlight(&mut self, area: Rect, p: &Palette) {
        let Some(active_path) = self.active_file_path() else {
            return;
        };
        let expired = self
            .image_ocr
            .highlight
            .as_ref()
            .is_some_and(|h| h.created_at.elapsed() > HIGHLIGHT_TTL);
        if expired {
            self.image_ocr.highlight = None;
            return;
        }
        let Some((need_scroll, location, query)) = self
            .image_ocr
            .highlight
            .as_ref()
            .filter(|h| {
                !h.location.is_pdf_page && mochi_core::paths::paths_equal(&h.doc_path, &active_path)
            })
            .map(|h| (h.pending_scroll, h.location.clone(), h.query.clone()))
        else {
            return;
        };

        if need_scroll && self.align_note_scroll_to_ocr_image(area, &location) {
            if let Some(h) = self.image_ocr.highlight.as_mut() {
                h.pending_scroll = false;
            }
        }

        let scroll = self.shell.active_scroll();
        let Some(start) = self.find_note_image_block_start(&location) else {
            if !self.doc.is_loading() {
                self.image_ocr.highlight = None;
            }
            return;
        };
        let Some(img_rect) = self.doc.image_rect(area, scroll, start) else {
            return;
        };
        if img_rect.bottom < area.top || img_rect.top > area.bottom {
            return;
        }

        let label = if query.is_empty() {
            format!("🔍 第 {} 张插图命中 ✕", location.ordinal)
        } else {
            format!(
                "🔍 第 {} 张插图命中「{}」 ✕",
                location.ordinal,
                truncate_badge_query(&query)
            )
        };
        let badge =
            paint_ocr_boxes_and_badge(&mut self.list, area, img_rect, &location.boxes, &label, p);
        if let Some(h) = self.image_ocr.highlight.as_mut() {
            h.badge_rect = badge;
        }
    }

    /// 在扫描版 PDF 页面位图上方绘制词级命中高亮框与提示胶囊。
    pub(super) fn paint_pdf_ocr_highlight(&mut self, path: &Path, p: &Palette) {
        let expired = self
            .image_ocr
            .highlight
            .as_ref()
            .is_some_and(|h| h.created_at.elapsed() > HIGHLIGHT_TTL);
        if expired {
            self.image_ocr.highlight = None;
            return;
        }
        let need_jump = self.image_ocr.highlight.as_ref().is_some_and(|h| {
            h.pending_scroll
                && h.location.is_pdf_page
                && mochi_core::paths::paths_equal(&h.doc_path, path)
        });
        if need_jump {
            self.apply_pending_pdf_ocr_jump(path);
        }

        let Some((ordinal, boxes, query)) = self
            .image_ocr
            .highlight
            .as_ref()
            .filter(|h| h.location.is_pdf_page && mochi_core::paths::paths_equal(&h.doc_path, path))
            .map(|h| {
                (
                    h.location.ordinal.max(1) as usize,
                    h.location.boxes.clone(),
                    h.query.clone(),
                )
            })
        else {
            return;
        };

        let body = self.viewer_layout.body;
        if body.is_empty() {
            return;
        }
        let page_screen_rect = match self.shell.active().map(|t| &t.kind) {
            Some(TabKind::Viewer {
                content: viewer::Content::Pdf(s),
                ..
            }) => {
                let rects = viewer::pdf_page_rects(body, s);
                rects
                    .get(ordinal - 1)
                    .map(|r| Rect::new(r.left, r.top - s.scroll, r.right, r.bottom - s.scroll))
            }
            _ => None,
        };
        let Some(page_rect) = page_screen_rect else {
            return;
        };
        if page_rect.bottom < body.top || page_rect.top > body.bottom {
            return;
        }

        let label = if query.is_empty() {
            format!("🔍 第 {ordinal} 页扫描命中 ✕")
        } else {
            format!(
                "🔍 第 {ordinal} 页扫描命中「{}」 ✕",
                truncate_badge_query(&query)
            )
        };
        let badge = paint_ocr_boxes_and_badge(&mut self.list, body, page_rect, &boxes, &label, p);
        if let Some(h) = self.image_ocr.highlight.as_mut() {
            h.badge_rect = badge;
        }
    }

    /// AI 发送前自动感知附加 `.md / .mc` 笔记或当前活动笔记内的本地插图：
    /// - 若模型支持多模态视觉：自动压缩为 `<= 1024px` PNG 缩略图追加到 `images`（仅随本次请求发出，不污染历史会话 JSON）；
    /// - 纯文本模型最多附加 6 张本地插图中可识别的文字。
    pub(super) fn attach_auto_note_illustrations(
        &self,
        provider: &AiProvider,
        images: &mut Vec<String>,
        attachment: &mut mochi_core::ai::attachments::Prepared,
    ) {
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let perms = mochi_core::ai::permission::AiPermissionService::new(&ws.root);

        let mut candidate_notes: Vec<(PathBuf, String)> = Vec::new();
        for file_path in &self.ai.panel.pending_files {
            if is_markdown_note_path(file_path)
                && perms.is_path_visible(&file_path.to_string_lossy())
            {
                if let Some(text) = self.read_open_or_disk_note(file_path) {
                    candidate_notes.push((file_path.clone(), text));
                }
            }
        }
        if candidate_notes.is_empty() {
            if let Some(active_path) = self.active_file_path() {
                if is_markdown_note_path(&active_path)
                    && perms.is_path_visible(&active_path.to_string_lossy())
                {
                    if let Some(text) = self.read_open_or_disk_note(&active_path) {
                        candidate_notes.push((active_path, text));
                    }
                }
            }
        }
        if candidate_notes.is_empty() {
            return;
        }

        let vision_supported = provider.supports_vision();
        let store = ImageOcrStore::open_if_exists(&ws.root);
        let mut seen_images = HashSet::new();
        let mut total_bytes: usize = images
            .iter()
            .map(String::len)
            .sum::<usize>()
            .saturating_add(attachment.content.len());

        for (note_path, note_text) in candidate_notes {
            let refs = image_ocr::extract_note_images(&note_path, &ws.root, &note_text);
            let valid_refs: Vec<_> = refs
                .into_iter()
                .filter(|r| {
                    r.resolved_path.is_file()
                        && perms.is_path_visible(&r.resolved_path.to_string_lossy())
                })
                .collect();
            if valid_refs.is_empty() {
                continue;
            }

            let note_name = note_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| note_path.to_string_lossy().into_owned());

            if vision_supported {
                let remaining = mochi_core::ai::assets::MAX_IMAGES
                    .saturating_sub(images.len())
                    .min(AUTO_VISION_MAX_IMAGES);
                if remaining == 0 {
                    break;
                }
                let mut attached_lines = Vec::new();
                for img_ref in valid_refs.iter() {
                    if attached_lines.len() >= remaining {
                        break;
                    }
                    if !seen_images.insert(img_ref.resolved_path.clone()) {
                        continue;
                    }
                    if let Ok((data_url, orig_w, orig_h)) =
                        crate::ocr_runtime::thumbnail_data_url_for_file(
                            &img_ref.resolved_path,
                            AUTO_VISION_MAX_EDGE,
                        )
                    {
                        if total_bytes.saturating_add(data_url.len())
                            > mochi_core::ai::assets::MAX_REQUEST_BYTES
                        {
                            break;
                        }
                        total_bytes = total_bytes.saturating_add(data_url.len());
                        images.push(data_url);
                        let cached_ocr = store
                            .as_ref()
                            .and_then(|s| s.get(&img_ref.rel_key))
                            .map(|e| e.payload.text)
                            .filter(|t| !t.trim().is_empty());
                        let ocr_snippet = cached_ocr
                            .map(|t| format!("；图中文字摘录：{}", compact_single_line(&t, 160)))
                            .unwrap_or_default();
                        attached_lines.push(format!(
                            "- 插图 {}（第 {} 行 `{}`，原图 {}×{}，路径 `{}`{}）",
                            img_ref.ordinal,
                            img_ref.line,
                            img_ref.raw_src,
                            orig_w,
                            orig_h,
                            img_ref.resolved_path.display(),
                            ocr_snippet
                        ));
                    }
                }
                if !attached_lines.is_empty() {
                    let manifest = format!(
                        "\n\n---\n【笔记插图视觉感知】已自动附带《{}》内的 {}/{} 张本地插图缩略图（按本轮图像顺序对应）：\n{}\n（如需查看更高清原图或其余插图细节，可调用 `image_inspect` 工具。）",
                        note_name,
                        attached_lines.len(),
                        valid_refs.len(),
                        attached_lines.join("\n")
                    );
                    if total_bytes.saturating_add(manifest.len())
                        <= mochi_core::ai::assets::MAX_REQUEST_BYTES
                    {
                        total_bytes = total_bytes.saturating_add(manifest.len());
                        attachment.content.push_str(&manifest);
                    }
                }
            } else {
                // 纯文本模型自动降级：读取侧车或实时 OCR 文本拼入上下文
                let mut ocr_blocks = Vec::new();
                for img_ref in valid_refs.iter().take(AUTO_OCR_FALLBACK_MAX_IMAGES) {
                    if !seen_images.insert(img_ref.resolved_path.clone()) {
                        continue;
                    }
                    let ocr_text = store
                        .as_ref()
                        .and_then(|s| s.get(&img_ref.rel_key))
                        .map(|e| e.payload.text)
                        .or_else(|| {
                            std::fs::read(&img_ref.resolved_path)
                                .ok()
                                .and_then(|bytes| {
                                    crate::ocr_runtime::resolve_or_run_ocr(
                                        &ws.root,
                                        &img_ref.resolved_path,
                                        &bytes,
                                    )
                                })
                        })
                        .unwrap_or_default();
                    let trimmed = ocr_text.trim();
                    if !trimmed.is_empty() {
                        ocr_blocks.push(format!(
                            "- 插图 {}（第 {} 行 `{}`）：\n  {}",
                            img_ref.ordinal,
                            img_ref.line,
                            img_ref.raw_src,
                            trimmed.replace('\n', "\n  ")
                        ));
                    }
                }
                if !ocr_blocks.is_empty() {
                    let fallback = format!(
                        "\n\n---\n【笔记插图 OCR 文字感知（当前模型为纯文本模型，已自动提取插图内文字）】《{}》：\n{}",
                        note_name,
                        ocr_blocks.join("\n")
                    );
                    if total_bytes.saturating_add(fallback.len())
                        <= mochi_core::ai::assets::MAX_REQUEST_BYTES
                    {
                        total_bytes = total_bytes.saturating_add(fallback.len());
                        attachment.content.push_str(&fallback);
                    }
                }
            }
        }
    }

    fn read_open_or_disk_note(&self, path: &Path) -> Option<String> {
        for tab in self.shell.tabs() {
            if tab.path().is_some_and(|p| p == path) {
                if let Some(buf) = tab.buffer() {
                    return Some(buf.text().to_owned());
                }
            }
        }
        std::fs::read_to_string(path).ok()
    }
}

fn is_markdown_note_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mc"))
}

fn byte_offset_for_one_based_line(source: &str, line_one_based: u32) -> usize {
    if line_one_based <= 1 {
        return 0;
    }
    let mut current_line = 1u32;
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            current_line += 1;
            if current_line == line_one_based {
                return idx + 1;
            }
        }
    }
    source.len()
}

fn truncate_badge_query(q: &str) -> String {
    let trimmed = q.trim();
    mochi_core::text_util::truncate_with_ellipsis(trimmed, 16, "…")
}

fn compact_single_line(text: &str, max_chars: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    mochi_core::text_util::truncate_with_ellipsis(&joined, max_chars, "…")
}

fn paint_ocr_boxes_and_badge(
    list: &mut DrawList,
    clip_area: Rect,
    frame: Rect,
    boxes: &[OcrNormBox],
    badge_label: &str,
    p: &Palette,
) -> Rect {
    const ACCENT_BORDER: u32 = 0xEA580C;
    const GLOW_HALO: u32 = 0xF59E0B;
    const FILL_AMBER: u32 = 0xFBBF24;

    list.push_clip(clip_area);

    // 1. 命中的整张截图/页面外轮廓呼吸描边
    let frame_outline = Rect::new(
        frame.left - 1.5,
        frame.top - 1.5,
        frame.right + 1.5,
        frame.bottom + 1.5,
    );
    list.rounded_border(frame_outline, 6.0, ACCENT_BORDER);

    // 2. 命中词级归一化边界框绘制（微扩 3px×2px 让字形呼吸清晰，兼容深浅底截图）
    let fw = frame.width().max(1.0);
    let fh = frame.height().max(1.0);
    for nb in boxes {
        let b = nb.clamped();
        let raw = Rect::new(
            frame.left + b.x * fw,
            frame.top + b.y * fh,
            frame.left + (b.x + b.w) * fw,
            frame.top + (b.y + b.h) * fh,
        );
        let box_rect = Rect::new(
            (raw.left - 3.0).max(frame.left),
            (raw.top - 2.0).max(frame.top),
            (raw.right + 3.0).min(frame.right),
            (raw.bottom + 2.0).min(frame.bottom),
        );
        let halo = Rect::new(
            box_rect.left - 2.5,
            box_rect.top - 2.5,
            box_rect.right + 2.5,
            box_rect.bottom + 2.5,
        );
        list.rounded_rect_alpha(halo, 5.0, GLOW_HALO, 0.18);
        list.rounded_rect_alpha(box_rect, 3.5, FILL_AMBER, 0.28);
        list.rounded_border(box_rect, 3.5, ACCENT_BORDER);
    }

    // 3. 右上角浮动胶囊提示（可点击关闭）
    let text_w = crate::ui::text::measure(badge_label, TextStyle::Caption);
    let badge_w = (text_w + 18.0).min((frame.width() - 12.0).max(80.0));
    let badge_h = 24.0;
    let badge_top = frame.top.max(clip_area.top + 6.0) + 6.0;
    let badge_right = (frame.right - 8.0).min(clip_area.right - 8.0);
    let badge_rect = Rect::new(
        (badge_right - badge_w).max(clip_area.left + 8.0),
        badge_top,
        badge_right,
        badge_top + badge_h,
    );
    list.popover_surface(badge_rect, 12.0, p);
    list.rounded_border(badge_rect, 12.0, ACCENT_BORDER);
    list.text_aligned(
        badge_rect,
        badge_label,
        TextStyle::Caption,
        p.foreground,
        crate::ui::draw::Align::Center,
    );

    list.pop_clip();
    badge_rect
}

#[cfg(test)]
#[path = "image_ocr_tests.rs"]
mod tests;

#[cfg(test)]
mod bug22_ocr_tests {
    use super::*;

    #[test]
    fn find_note_image_normalizes_src_and_clears_when_deleted() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let assets = root.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        let img1 = assets.join("keep.png");
        let img2 = assets.join("my target.png");
        std::fs::write(&img1, b"x").unwrap();
        std::fs::write(&img2, b"x").unwrap();
        let note = root.join("note.md");
        std::fs::write(
            &note,
            "# Title\n\n![one](assets/keep.png)\n\n![two](<./assets\\my%20target.png>)\n",
        )
        .unwrap();

        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), root.clone(), false);
        assert!(app.shell.open_file(&note));
        let area = Rect::from_size(0.0, 0.0, 900.0, 640.0);
        app.editor_area = area;

        let loc = ImageOcrMatchLocation {
            ordinal: 2,
            note_line: 5,
            image_src: "assets/my target.png".into(),
            resolved_path: img2.to_string_lossy().into_owned(),
            is_pdf_page: false,
            boxes: vec![OcrNormBox {
                x: 0.2,
                y: 0.3,
                w: 0.3,
                h: 0.1,
            }],
        };
        app.reveal_image_ocr_match("CUDA".into(), loc.clone());
        let matched_start = app.find_note_image_block_start(&loc);
        assert!(matched_start.is_some());
        assert!(matched_start.unwrap() > 25);

        // Deleting the second image must return None and clear highlight instead of falling back to img1.
        if let Some(buf) = app.shell.active_buffer_mut() {
            let len = buf.text().len();
            buf.replace_range(0..len, "# Title\n\n![one](assets/keep.png)\n");
        }
        app.ensure_active_doc_for_ocr_jump(area);
        assert_eq!(app.find_note_image_block_start(&loc), None);
        app.paint_note_ocr_highlight(area, &theme::configured_palette(false));
        assert!(app.image_ocr.highlight.is_none());

        drop(app);
    }
}
