use super::*;

impl App {
    pub(super) fn prepare_document_html_snapshot(&mut self, folder: &Path) -> anyhow::Result<()> {
        use anyhow::ensure;
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/document-html.mc"
        ));
        let path = folder.join("滑动窗口.mc");
        std::fs::write(&path, source)?;
        ensure!(self.shell.open_file(&path));
        self.sync_state();
        self.paint(HWND::default())?;
        let start = self
            .doc
            .parsed()
            .blocks
            .iter()
            .find(|block| matches!(block.block, crate::ui::document::Block::Interactive(_)))
            .map(|block| block.start)
            .ok_or_else(|| anyhow::anyhow!("document HTML block missing"))?;
        let state = self
            .doc
            .embed_state_at(start)
            .ok_or_else(|| anyhow::anyhow!("document HTML runtime missing"))?;
        ensure!(state.started());
        let demo_scroll = (state.last_area().unwrap().top - self.editor_area.top - 72.0).max(0.0);
        self.shell.set_active_scroll(demo_scroll);
        self.paint(HWND::default())?;
        for _ in 0..3 {
            let button = state.element_by_id("step").unwrap();
            let (entries, _, _) = state.layout_entries(state.last_area().unwrap());
            let (rect, _) = entries
                .into_iter()
                .find(|(_, hit)| {
                    *hit == crate::ui::interactive::Hit::Element(
                        button,
                        crate::ui::interactive::Control::Button,
                    )
                })
                .ok_or_else(|| anyhow::anyhow!("document HTML button missing"))?;
            let (x, y) = (
                (rect.left + rect.right) * 0.5,
                (rect.top + rect.bottom) * 0.5,
            );
            self.on_click(x, y);
            self.end_drag_at(x, y);
            self.paint(HWND::default())?;
        }
        ensure!(state.errors().is_empty(), "{:?}", state.errors());
        ensure!(
            state.dom().text_content().contains("窗口和 8"),
            "demo text: {}; area: {:?}; editor: {:?}",
            state.dom().text_content(),
            state.last_area(),
            self.editor_area
        );
        ensure!(
            self.shell
                .active()
                .and_then(|tab| tab.buffer())
                .is_some_and(|buffer| buffer.text() == source),
            "interaction must not edit the document"
        );
        // 插入入口产生真实的文档块，撤销后恢复全部原文和既有演示进度。
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.set_cursor(buffer.text().len(), false);
        }
        self.insert_html_demo();
        self.paint(HWND::default())?;
        ensure!(
            self.doc
                .parsed()
                .blocks
                .iter()
                .filter(|block| matches!(block.block, crate::ui::document::Block::Interactive(_)))
                .count()
                == 2
        );
        ensure!(self.shell.active_buffer_mut().unwrap().undo());
        self.after_doc_edit(true);
        self.shell.set_active_scroll(demo_scroll);
        self.paint(HWND::default())?;
        ensure!(
            self.shell
                .active()
                .and_then(|tab| tab.buffer())
                .unwrap()
                .text()
                == source
        );
        ensure!(self.doc.embed_state_at(start).unwrap() == state);
        // 源码入口弹出独立的多行 HTML 源码编辑框，保持当前富文本文档模式不跳全局源码。
        let body = state.last_area().unwrap();
        self.on_click(body.right - 100.0, body.top - 18.0);
        ensure!(self.content() == MainContent::Document);
        ensure!(self
            .overlays
            .dialog
            .as_ref()
            .is_some_and(|d| d.is_multiline_editor()));
        self.close_dialog();
        self.focus = Focus::Main;
        self.shell.set_active_scroll(demo_scroll);
        self.paint(HWND::default())?;
        ensure!(self.content() == MainContent::Document);
        ensure!(self.save_active());
        ensure!(std::fs::read_to_string(&path)? == source);
        Ok(())
    }

    pub(super) fn document_embed_click(&mut self, x: f32, y: f32) -> bool {
        self.doc.embeds.blur();
        if self.doc_lens_mindmap_active()
            || self.content() != MainContent::Document
            || !self.editor_area.contains(x, y)
        {
            return false;
        }
        let in_deck = self.doc_lens_presentation_active();
        let scroll = if in_deck {
            self.active_presentation_scroll()
        } else {
            self.shell.active_scroll()
        };
        if let Some(action) = self.doc.embed_action(self.editor_area, scroll, x, y) {
            match action {
                crate::view::EmbedAction::Source(range) => {
                    let base_offset = if in_deck {
                        let off = self.active_presentation_slide_byte_offset();
                        self.set_active_doc_lens(crate::ui::doc_lens::DocLens::Manuscript);
                        off
                    } else {
                        0
                    };
                    self.open_embed_html_editor(
                        (base_offset + range.start)..(base_offset + range.end),
                    );
                    return true;
                }
                crate::view::EmbedAction::Select(range) => {
                    if !in_deck {
                        if let Some(buffer) = self.shell.active_buffer_mut() {
                            buffer.set_cursor(range.start, false);
                            buffer.set_cursor(range.end, true);
                        }
                        self.editor_engaged = true;
                    }
                }
                crate::view::EmbedAction::Run(key, html) => {
                    self.doc.run_embed(key, &html);
                }
            }
            self.focus = Focus::Main;
            return true;
        }
        if self.doc.embeds.press(x, y) {
            if self.doc.embeds.has_pressed() {
                self.drag = Some(Drag {
                    target: DragTarget::ViewerPan,
                    grab_offset: 0.0,
                });
            }
            self.focus = Focus::Main;
            return true;
        }
        false
    }

    pub(super) fn open_embed_html_editor(&mut self, range: std::ops::Range<usize>) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let Some(original) = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .and_then(|buffer| {
                let len = buffer.text().len();
                let start = range.start.min(len);
                let end = range.end.min(len);
                buffer.text().get(start..end).map(str::to_owned)
            })
        else {
            return;
        };
        let (_, inner_html) = extract_embed_source(&original);
        let mut field = TextField::new("<!doctype html>\n<html>...</html>").code_multiline();
        field.set_text(&inner_html);
        field.buffer.set_cursor(0, false);
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.document_embeds.dialog_title").into(),
            description: mochi_i18n::text("app.document_embeds.dialog_desc").into(),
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
                    action: DialogAction::EmbedHtmlSave {
                        path,
                        range: (range.start, range.end),
                        original,
                    },
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn save_embed_html_dialog(
        &mut self,
        path: &Path,
        range: (usize, usize),
        original: &str,
    ) {
        let Some(edited) = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().to_owned())
        else {
            return;
        };
        if self.active_file_path().as_deref() != Some(path) {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = "当前活动文档已切换，无法保存".into();
            }
            return;
        }
        let (info, _) = extract_embed_source(original);
        let use_crlf = original.contains("\r\n")
            || self
                .shell
                .active()
                .and_then(|tab| tab.buffer())
                .is_some_and(|b| b.text().contains("\r\n"));
        let wrapped = match rewrap_embed_source(&edited, info, use_crlf) {
            Ok(wrapped) => wrapped,
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error;
                }
                return;
            }
        };
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        if buffer.composition().is_some() || buffer.text().get(range.0..range.1) != Some(original) {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = "内嵌块原文已变化，请关闭后重新打开编辑".into();
            }
            return;
        }
        buffer.replace_range(range.0..range.1, &wrapped);
        buffer.set_cursor(range.0 + wrapped.len(), false);
        self.doc.refresh_embed_at(range.0);
        self.close_dialog();
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
    }

    pub(super) fn insert_html_demo(&mut self) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let selected = buffer.selected_text().trim().to_owned();
        let html = if selected.starts_with('<')
            && mochi_core::ai::rich_response::embed_complete(&selected)
        {
            selected
        } else {
            if buffer.has_selection() {
                buffer.set_cursor(buffer.selection().1, false);
            }
            format!(
                "<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=200\"><title>{}</title></head>\n<body><p id=\"value\">0</p><button id=\"step\">+1</button><script>let n=0; document.getElementById('step').onclick=()=>{{document.getElementById('value').textContent=String(++n);}};</script></body></html>",
                mochi_i18n::text("app.document.html_demo")
            )
        };
        let fence = "`".repeat(
            html.split(|ch| ch != '`')
                .map(str::len)
                .max()
                .unwrap_or(0)
                .saturating_add(1)
                .max(4),
        );
        let block = format!("\n\n{fence}mochi-interactive\n{html}\n{fence}\n\n");
        crate::ui::rich::insert(buffer, &block);
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
    }
}

fn extract_embed_source(raw: &str) -> (&str, String) {
    let Some(first_nl) = raw.find('\n') else {
        return ("mochi-interactive", raw.to_owned());
    };
    let open_line = raw[..first_nl].trim();
    let (marker, open_count, info) =
        crate::ui::document::fence_open(open_line).unwrap_or(('`', 3, "mochi-interactive"));
    let info = if info.is_empty() {
        "mochi-interactive"
    } else {
        info
    };
    let rest = &raw[first_nl + 1..];
    let body_slice = match rest.rfind('\n') {
        Some(rel_last) => {
            let tail = rest[rel_last + 1..].trim();
            let close_n = tail.chars().take_while(|&c| c == marker).count();
            if close_n >= open_count && tail[close_n * marker.len_utf8()..].trim().is_empty() {
                rest[..rel_last]
                    .strip_suffix('\r')
                    .unwrap_or(&rest[..rel_last])
            } else {
                let tail_trimmed = rest.trim_end();
                let close_all = tail_trimmed.chars().take_while(|&c| c == marker).count();
                if close_all >= open_count
                    && tail_trimmed[close_all * marker.len_utf8()..]
                        .trim()
                        .is_empty()
                {
                    ""
                } else {
                    rest
                }
            }
        }
        None => {
            let trimmed = rest.trim();
            let close_n = trimmed.chars().take_while(|&c| c == marker).count();
            if close_n >= open_count && trimmed[close_n * marker.len_utf8()..].trim().is_empty() {
                ""
            } else {
                rest
            }
        }
    };
    (info, body_slice.replace("\r\n", "\n"))
}

fn rewrap_embed_source(
    edited: &str,
    original_info: &str,
    use_crlf: bool,
) -> std::result::Result<String, String> {
    let normalized = edited.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim_end_matches('\n');
    if trimmed.trim().is_empty() {
        return Err(mochi_i18n::text("app.document_embeds.empty_error").into());
    }
    let (fence_info, final_body) = if crate::ui::generative_ui::is_generative_fence(
        original_info,
        trimmed,
    ) {
        if !crate::ui::generative_ui::is_spec_ready(trimmed) {
            return Err("互动图表 JSON 配置不完整或语法无效".into());
        }
        (original_info.trim(), trimmed.to_owned())
    } else {
        let html = if mochi_core::ai::rich_response::embed_complete(trimmed) {
            trimmed.to_owned()
        } else {
            format!(
                    "<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=200\"></head>\n<body>\n{}\n</body></html>",
                    trimmed.trim()
                )
        };
        let lang = if original_info.trim().eq_ignore_ascii_case("html")
            && crate::ui::interactive::is_interactive_source(&html)
        {
            "html"
        } else {
            "mochi-interactive"
        };
        (lang, html)
    };
    let max_ticks = final_body
        .split(|ch| ch != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(max_ticks.saturating_add(1).max(4));
    let newline = if use_crlf { "\r\n" } else { "\n" };
    let body_out = if use_crlf {
        final_body.replace('\n', "\r\n")
    } else {
        final_body
    };
    Ok(format!(
        "{fence}{fence_info}{newline}{body_out}{newline}{fence}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embed_source_button_opens_html_dialog_and_saves_without_entering_global_source_mode() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("demo.mc");
            let source = "前文\n\n````mochi-interactive\n<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=200\"></head><body><p id=\"msg\">旧内容</p></body></html>\n````\n\n后文\n";
            std::fs::write(&path, source).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let start = app
                .doc
                .parsed()
                .blocks
                .iter()
                .find(|b| matches!(b.block, crate::ui::document::Block::Interactive(_)))
                .unwrap()
                .start;
            let state = app.doc.embed_state_at(start).unwrap();
            let body = state.last_area().unwrap();
            app.on_click(body.right - 100.0, body.top - 18.0);

            assert_eq!(
                app.content(),
                MainContent::Document,
                "点击内嵌 HTML 源码按钮不应切入全局源码模式"
            );
            assert_eq!(app.focus, Focus::Dialog);
            let dialog = app
                .overlays
                .dialog
                .as_ref()
                .expect("应弹出内嵌 HTML 源码编辑弹窗");
            assert!(dialog.is_multiline_editor());
            assert_eq!(dialog.field.as_ref().unwrap().buffer.selection(), (0, 0));
            assert!(dialog.field.as_ref().unwrap().text().contains("旧内容"));

            let save_action = dialog.buttons.last().unwrap().action.clone();
            app.overlays
                .dialog
                .as_mut()
                .unwrap()
                .field
                .as_mut()
                .unwrap()
                .set_text("<p id=\"msg\">已更新为 ``` 代码演示</p>");
            app.run_dialog_action(save_action);

            assert!(app.overlays.dialog.is_none());
            assert_eq!(app.content(), MainContent::Document);
            assert_eq!(app.focus, Focus::Main);
            app.paint(HWND::default()).unwrap();

            let new_start = app
                .doc
                .parsed()
                .blocks
                .iter()
                .find(|b| matches!(b.block, crate::ui::document::Block::Interactive(_)))
                .expect("编辑并保存片段后仍应保持为互动块")
                .start;
            let updated = app.doc.embed_state_at(new_start).unwrap();
            assert!(updated
                .dom()
                .text_content()
                .contains("已更新为 ``` 代码演示"));

            assert!(app.shell.active_buffer_mut().unwrap().undo());
            app.after_doc_edit(true);
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        }
    }
}
