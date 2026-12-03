//! 处理文档导出选项，并使用当前编辑内容生成导出结果。
use super::*;
use crate::ui::export_dialog::Action;
use mochi_core::exports::enrichment;

impl App {
    pub(super) fn export_form_action(&mut self, action: Option<Action>) {
        let Some(action) = action else { return };
        let Some(form) = self.overlays.export_form.take() else {
            return;
        };
        self.focus = Focus::Main;
        if action == Action::Cancel {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let source = form.source.clone();
        let options = form.options.clone();
        let card_theme = form.card_theme;
        let custom_output = form.custom_output.clone();
        let default_output = if options.format == "share-card" {
            mochi_core::exports::output_path(&root, &source, "pdf").map(|p| p.with_extension("png"))
        } else {
            mochi_core::exports::output_path(&root, &source, &options.format)
        };
        let default_output = match default_output {
            Ok(p) => p,
            Err(e) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    e.to_string(),
                );
                return;
            }
        };
        let output = if let Some(custom) = custom_output {
            custom
        } else if self.hwnd_raw != 0 && std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_none() {
            let (filter_label, filter_spec, ext) = match options.format.as_str() {
                "pdf" => (mochi_i18n::text("app.export.filter.pdf"), "*.pdf", "pdf"),
                "html" => (mochi_i18n::text("app.export.filter.html"), "*.html", "html"),
                "share-card" => (
                    mochi_i18n::text("app.export.filter.share_card"),
                    "*.png",
                    "png",
                ),
                _ => (mochi_i18n::text("app.export.filter.markdown"), "*.md", "md"),
            };
            let default_name = default_output
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("export.{ext}"));
            let Some(chosen) = platform::save_file_with_filter(
                HWND(self.hwnd_raw as *mut _),
                &default_name,
                default_output.parent(),
                filter_label,
                filter_spec,
                ext,
            ) else {
                self.overlays.export_form = Some(form);
                self.focus = Focus::Dialog;
                self.invalidate_main();
                return;
            };
            chosen
        } else {
            default_output
        };
        let content = self
            .shell
            .tabs()
            .iter()
            .find(|t| t.path() == Some(source.as_path()))
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned());
        let active = if options.conversation != enrichment::ConversationMode::None {
            self.ai.panel.active.clone()
        } else {
            None
        };
        let typography = crate::ui::editor_preferences::current();
        let settings_snapshot = crate::ui::settings_values::snapshot();
        let html_doc_font = crate::gfx::fonts::active_document_font_family();
        let html_code_font = crate::gfx::fonts::active_code_font_family();
        self.state.status_text = mochi_i18n::text("app.exporting.started").into();
        let hwnd_raw = self.hwnd_raw;
        self.file_jobs
            .submit(source.clone(), self.hwnd_raw, move || {
                crate::ui::editor_preferences::set(typography);
                crate::ui::settings_values::restore(settings_snapshot);
                let content = content
                    .map(Ok)
                    .unwrap_or_else(|| std::fs::read_to_string(&source))?;
                let comments = if options.comments && options.format != "markdown" {
                    sidecars::load_comments(&source.to_string_lossy()).comments
                } else {
                    Vec::new()
                };
                let enriched = enrichment::prepare(&content, &options, &comments, |id| {
                    active
                        .as_ref()
                        .filter(|c| c.id == id)
                        .cloned()
                        .or_else(|| enrichment::load_session(&root, id))
                })?;
                match options.format.as_str() {
                    "pdf" => crate::gfx::export_pdf(&enriched, &output, source.parent())?,
                    "html" => mochi_core::files::FileService::new().write_file_safe(
                        &output,
                        &mochi_core::exports::html_with_fonts(
                            &enriched,
                            &source.file_stem().unwrap_or_default().to_string_lossy(),
                            &html_doc_font,
                            &html_code_font,
                        ),
                    )?,
                    "share-card" => {
                        let title = source
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        let deep_link = mochi_core::mochi_url::build_mochi_resource_url(
                            &source,
                            mochi_core::mochi_url::ResourceKind::File,
                            Some(&root),
                        );
                        let png_bytes = crate::app::share_card::render_share_card_png(
                            &title,
                            &enriched,
                            crate::app::share_card::ShareCardTheme::from_index(card_theme),
                            &deep_link,
                            &output,
                        )?;
                        let _ = crate::platform::copy_image(
                            windows::Win32::Foundation::HWND(hwnd_raw as _),
                            &png_bytes,
                        );
                    }
                    _ => {
                        mochi_core::files::FileService::new().write_file_safe(&output, &enriched)?
                    }
                }
                Ok(crate::file_runtime::Payload::Exported(output))
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exported_extras_use_live_content_without_saving_the_note() {
        let parent_dir = tempfile::tempdir().unwrap();
        let parent = parent_dir.path().to_path_buf();
        let root = parent.join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                parent.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let source = root.join("原文.md");
            let original = "# 原文\r\n";
            std::fs::write(&source, original).unwrap();
            app.shell.open_file(&source);
            let content = "# 未保存标题\r\n\r\ninkcove://ai-locate?session=live&message=answer\r\n";
            let buffer = app.shell.active_buffer_mut().unwrap();
            buffer.select_all();
            buffer.insert(content);
            let mut answer = AiStoredMessage::new("assistant", "内存中的答案");
            answer.set("id", serde_json::json!("answer"));
            app.ai.panel.active = Some(AiConversation {
                id: "live".into(),
                messages: vec![AiStoredMessage::new("user", "内存中的问题"), answer],
                ..Default::default()
            });
            let comments = vec![sidecars::DocumentComment {
                resolved: false,
                id: "comment".into(),
                parent_id: None,
                target_type: "document".into(),
                author: "作者".into(),
                content: "已发表的评论".into(),
                created_at: "2026-09-05T00:00:00Z".into(),
                updated_at: None,
                anchor: None,
                attachments: vec![],
            }];
            sidecars::save_comments(&source.to_string_lossy(), comments).unwrap();
            app.run_menu_action(MenuAction::ExportDocument(source.clone(), "html".into()));
            assert!(app.overlays.export_form.is_some());
            let before = app.shell.active_buffer_mut().unwrap().text().to_owned();
            assert!(app.on_shortcut(HWND::default(), 0x41, false, true));
            assert_eq!(app.shell.active_buffer_mut().unwrap().text(), before);
            app.overlays.export_form.as_mut().unwrap().activate(3);
            app.overlays.export_form.as_mut().unwrap().activate(6);
            app.export_form_action(Some(Action::Submit));
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let output = loop {
                if let Some(event) = app.file_jobs.take().into_iter().next() {
                    match event.result.unwrap() {
                        crate::file_runtime::Payload::Exported(path) => break path,
                        _ => panic!("wrong job"),
                    }
                }
                assert!(std::time::Instant::now() < deadline, "export timed out");
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            let html = std::fs::read_to_string(output).unwrap();
            for value in ["未保存标题", "内存中的问题", "内存中的答案", "已发表的评论"]
            {
                assert!(html.contains(value));
            }
            assert_eq!(std::fs::read_to_string(&source).unwrap(), original);
            assert_eq!(app.shell.active_buffer_mut().unwrap().text(), content);
            assert!(!root.join(".mochi/ai-sessions/sessions/live.json").exists());
            app.run_menu_action(MenuAction::ExportDocument(source, "markdown".into()));
            app.on_accelerator(HWND::default(), 0x73, false, false, true);
            assert!(app.overlays.export_form.is_none());
        }
    }

    #[test]
    fn share_card_deep_link_encodes_spaces_and_special_query_characters_round_trip() {
        let root = Path::new("D:/My Workspace");
        let source = Path::new("d:\\my workspace\\R&D Notes\\Q1 #1 + 100%.md");
        let url = mochi_core::mochi_url::build_mochi_resource_url(
            source,
            mochi_core::mochi_url::ResourceKind::File,
            Some(root),
        );
        let parsed = mochi_core::mochi_url::parse_mochi_resource_url(&url).unwrap();
        assert_eq!(parsed.path, "R&D Notes/Q1 #1 + 100%.md");
    }
}
