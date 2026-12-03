//! 启动和收取文件相关的后台任务，包括导出和链接缓存更新。
use super::*;

fn import_notice(
    report: &mochi_core::external_import::Report,
    show_script_warning: bool,
) -> String {
    let mut message = mochi_i18n::message(
        if report.imported.len() == 1 {
            "app.file_jobs.imported_one"
        } else {
            "app.file_jobs.imported"
        },
        &[("items", report.imported.len().to_string())],
    );
    if report.resources > 0 {
        message.push_str(&mochi_i18n::message(
            if report.resources == 1 {
                "app.file_jobs.import_resources_one"
            } else {
                "app.file_jobs.import_resources"
            },
            &[("resources", report.resources.to_string())],
        ));
    }
    if !report.warnings.is_empty() {
        message = mochi_i18n::message(
            if report.warnings.len() == 1 {
                "app.file_jobs.import_partial_one"
            } else {
                "app.file_jobs.import_partial"
            },
            &[
                ("summary", message),
                ("count", report.warnings.len().to_string()),
                (
                    "warnings",
                    report
                        .warnings
                        .join(mochi_i18n::text("app.file_jobs.list_separator")),
                ),
            ],
        );
    }
    if show_script_warning && !report.script_documents.is_empty() {
        message.push_str(&mochi_i18n::message(
            if report.script_documents.len() == 1 {
                "app.file_jobs.scripts_warning_one"
            } else {
                "app.file_jobs.scripts_warning"
            },
            &[("count", report.script_documents.len().to_string())],
        ));
    }
    message
}

impl App {
    pub(super) fn start_link_cache(&mut self) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some((path, viewer::Content::Link(s))) = self.viewer_tab() else {
            return;
        };
        if s.busy {
            return;
        }
        let path = path.to_path_buf();
        if let Some(viewer::Content::Link(s)) = self.viewer_content_mut() {
            s.busy = true;
        }
        self.file_jobs.submit(path.clone(), self.hwnd_raw, move || {
            mochi_core::link_files::cache(&root, &path).map(crate::file_runtime::Payload::LinkCache)
        });
    }

    pub fn take_file_jobs(&mut self) {
        for event in self.file_jobs.take() {
            match event.result {
                Ok(crate::file_runtime::Payload::Marketplace(event)) => {
                    self.finish_marketplace(event)
                }
                Ok(crate::file_runtime::Payload::Imported {
                    root,
                    target,
                    report,
                }) => {
                    if self.shell.workspace().is_some_and(|ws| ws.root == root) {
                        self.shell.expand(&target);
                        self.shell.refresh_tree();
                        if !cfg!(test) && report.resources > 0 {
                            self.enqueue_ocr_workspace_sweep();
                        }
                        self.sync_state();
                        self.show_global_notice(import_notice(
                            &report,
                            crate::ui::settings_values::boolean(
                                mochi_core::script_security::MARKERS_KEY,
                                true,
                            ),
                        ));
                        self.invalidate_main();
                    }
                }
                Ok(crate::file_runtime::Payload::CommandFinished {
                    root,
                    request,
                    queue,
                    error,
                }) => self.finish_command(root, request, queue, error),
                Ok(crate::file_runtime::Payload::Image {
                    url,
                    generation,
                    result,
                }) => self.finish_remote_image(url, generation, result),
                Ok(crate::file_runtime::Payload::Exported(path)) => {
                    self.show_export_completed_toast(&path)
                }
                Ok(crate::file_runtime::Payload::Office(pdf)) => {
                    if let Some(viewer::Content::Pdf(s)) = self.viewer_content_for(&event.path) {
                        s.document_path = Some(pdf);
                        s.converting = false;
                        s.error = None;
                    }
                }
                Ok(crate::file_runtime::Payload::Sheet(data)) => {
                    if let Some(viewer::Content::Spreadsheet(s)) =
                        self.viewer_content_for(&event.path)
                    {
                        s.data = Some(data);
                        s.loading = false;
                        s.error.clear();
                        s.scroll_x = 0.0;
                        s.scroll_y = 0.0;
                    }
                }
                Ok(crate::file_runtime::Payload::LinkCache(cache)) => {
                    if let Some(viewer::Content::Link(s)) = self.viewer_content_for(&event.path) {
                        s.title = cache.title;
                        s.description = cache.description;
                        s.cached = true;
                        s.cached_at = Some(cache.cached_at);
                        s.content = cache.content;
                        s.busy = false;
                    }
                }
                Ok(crate::file_runtime::Payload::Created(path)) => {
                    if self
                        .shell
                        .workspace()
                        .is_some_and(|ws| path.starts_with(&ws.root))
                    {
                        self.shell.refresh_tree();
                        if self.open_file_from_ui(&path) {
                            self.state.view = WorkspaceView::Editor;
                            self.invalidate_main();
                            self.sync_state();
                        }
                    }
                }
                Err(e) => {
                    match self.viewer_content_for(&event.path) {
                        Some(viewer::Content::Link(s)) => s.busy = false,
                        Some(viewer::Content::Pdf(s)) => {
                            s.error = Some(e.clone());
                            s.loading = false;
                        }
                        Some(viewer::Content::Spreadsheet(s)) => {
                            s.error = e.clone();
                            s.loading = false;
                        }
                        _ => {}
                    }
                    self.show_global_error_in(crate::ui::notifications::Category::Document, e);
                }
            }
        }
        if self.state.right_panel == RightPanel::AgentInbox {
            self.refresh_right_panel();
        }
    }

    pub(super) fn approve_document_export(&mut self, id: &str) -> bool {
        let Some(queue) = self.ai.export_requests.clone() else {
            return false;
        };
        let request = match queue.claim(id) {
            Ok(r) => r,
            Err(e) => {
                let error = e.to_string();
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    error.clone(),
                );
                if let Some(review) = self.commands.review.as_mut() {
                    review.error = error;
                }
                return false;
            }
        };
        let validate = (|| -> std::result::Result<(), String> {
            let host = self.ai.host.as_ref().ok_or_else(|| {
                mochi_i18n::text("app.file_jobs.export_host_unavailable").to_owned()
            })?;
            mochi_core::ai::tools::host::resolve_workspace_path(
                host.as_ref(),
                Some(&request.source),
                Default::default(),
            )?;
            let ws = self.shell.workspace().ok_or_else(|| {
                mochi_i18n::text("app.file_jobs.workspace_unavailable").to_owned()
            })?;
            let expected = mochi_core::exports::output_path(
                &ws.root,
                Path::new(&request.source),
                &request.format,
            )
            .map_err(|e| e.to_string())?;
            if !mochi_core::paths::forward_slash_path(&expected)
                .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(&request.output))
            {
                return Err(mochi_i18n::text("app.file_jobs.export_target_mismatch").to_owned());
            }
            let p = self.ai.permissions.as_ref().ok_or_else(|| {
                mochi_i18n::text("app.file_jobs.permission_unavailable").to_owned()
            })?;
            p.assert_tool_action_allowed(
                mochi_core::ai::permission::AiToolAction::ReadFile,
                Some(&request.source),
            )
            .map_err(|e| e.to_string())?;
            p.assert_tool_action_allowed(
                mochi_core::ai::permission::AiToolAction::WriteFile,
                Some(&request.output),
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(error) = validate {
            queue.release(id);
            self.show_global_error_in(crate::ui::notifications::Category::Document, error.clone());
            if let Some(review) = self.commands.review.as_mut() {
                review.error = error;
            }
            return false;
        }
        let typography = crate::ui::editor_preferences::current();
        let settings_snapshot = crate::ui::settings_values::snapshot();
        let html_doc_font = crate::gfx::fonts::active_document_font_family();
        let html_code_font = crate::gfx::fonts::active_code_font_family();
        self.state.status_text = mochi_i18n::text("app.file_jobs.export_approved").into();
        self.file_jobs
            .submit(PathBuf::from(&request.source), self.hwnd_raw, move || {
                let result = (|| -> anyhow::Result<crate::file_runtime::Payload> {
                    crate::ui::editor_preferences::set(typography);
                    crate::ui::settings_values::restore(settings_snapshot);
                    let content = match &request.content {
                        Some(c) => c.clone(),
                        None => std::fs::read_to_string(&request.source)?,
                    };
                    let output = PathBuf::from(&request.output);
                    let content = mochi_core::exports::enrichment::prepare(
                        &content,
                        &mochi_core::exports::enrichment::Options {
                            format: request.format.clone(),
                            ..Default::default()
                        },
                        &[],
                        |_| None,
                    )?;
                    match request.format.as_str() {
                        "pdf" => crate::gfx::export_pdf(
                            &content,
                            &output,
                            Path::new(&request.source).parent(),
                        )?,
                        "html" => mochi_core::files::FileService::new().write_file_safe(
                            &output,
                            &mochi_core::exports::html_with_fonts(
                                &content,
                                &request.source,
                                &html_doc_font,
                                &html_code_font,
                            ),
                        )?,
                        "markdown" => mochi_core::files::FileService::new()
                            .write_file_safe(&output, &content)?,
                        _ => anyhow::bail!(
                            "{}",
                            mochi_i18n::text("app.file_jobs.unsupported_format")
                        ),
                    }
                    queue.remove(&request.id)?;
                    Ok(crate::file_runtime::Payload::Exported(output))
                })();
                if result.is_err() {
                    queue.release(&request.id);
                }
                result
            });
        true
    }

    pub(super) fn start_sheet_job(&mut self, path: &Path, sheet: Option<String>) {
        if let Some(viewer::Content::Spreadsheet(s)) = self.viewer_content_for(path) {
            if s.loading && s.requested {
                return;
            }
            s.loading = true;
            s.requested = true;
            s.error.clear();
        }
        let path = path.to_path_buf();
        self.file_jobs.submit(path.clone(), self.hwnd_raw, move || {
            mochi_core::office::load_sheet(&path, sheet.as_deref())
                .map(crate::file_runtime::Payload::Sheet)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::external_import::Report;

    #[test]
    fn import_notice_counts_warnings_separately_from_imported_items() {
        let report = Report {
            imported: vec![PathBuf::from("note.md")],
            warnings: vec![
                "missing a.png".into(),
                "missing b.png".into(),
                "missing c.png".into(),
            ],
            ..Default::default()
        };
        for (locale, expected) in [
            (
                "zh-CN",
                "已导入 1 项，有 3 条警告：missing a.png；missing b.png；missing c.png",
            ),
            (
                "en",
                "Imported 1 item; 3 warnings: missing a.png; missing b.png; missing c.png",
            ),
        ] {
            mochi_i18n::with_locale(locale, || {
                assert_eq!(import_notice(&report, true), expected);
            });
        }
    }

    #[test]
    fn import_notice_omits_zero_resources_and_pluralizes_each_count() {
        mochi_i18n::with_locale("en", || {
            assert_eq!(import_notice(&Report::default(), true), "Imported 0 items");
            let mut report = Report {
                imported: vec![PathBuf::from("one.md")],
                resources: 1,
                warnings: vec!["missing.png".into()],
                script_documents: vec![PathBuf::from("one.md")],
            };
            assert_eq!(
                import_notice(&report, false),
                "Imported 1 item; saved 1 linked resource; 1 warning: missing.png"
            );
            let singular = import_notice(&report, true);
            assert!(singular.contains("1 document contains scripts."));
            assert!(!singular.contains("1 documents"));
            report.imported.push(PathBuf::from("two.md"));
            report.resources = 2;
            report.warnings.push("missing-other.png".into());
            report.script_documents.push(PathBuf::from("two.md"));
            assert_eq!(
                import_notice(&report, false),
                "Imported 2 items; saved 2 linked resources; 2 warnings: missing.png; missing-other.png"
            );
            assert!(import_notice(&report, true).contains("2 documents contain scripts."));
        });
    }
}
