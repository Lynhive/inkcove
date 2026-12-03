//! 打开文档中的链接，并处理链接导航。
use super::*;

impl App {
    /// 链接去向分流：Mochi 链接在应用内开标签/定位目录，
    /// file URL 在应用内打开，http/https/mailto/tel 交给系统，维基链接按文件名在工作区里找。
    pub(crate) fn open_link(&mut self, target: &str) {
        if self.open_block_object_url(target) {
            return;
        }
        let url = target.trim();
        // 回复内部的控件链接由 AI 面板处理，绝不当作外部地址。
        if url.starts_with(crate::ui::ai_markdown::UI_PREFIX) {
            return;
        }
        if let Some(destination) = mochi_url::parse_app_destination(url) {
            self.open_app_destination(destination);
            return;
        }
        if let Some(reference) = mochi_core::object_reference::ObjectReference::parse(url) {
            if reference.kind == mochi_core::object_reference::ObjectKind::AiSession {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                if let Some(id) = reference.session_id {
                    self.ai_open_session(&id);
                    self.state.ai_panel_open = true;
                    self.set_right_panel(RightPanel::Assistant);
                    self.invalidate_main();
                }
                return;
            }
        }
        if mochi_core::ai::locator::Locator::parse(url).is_some() {
            if !self.has_mochi_ai() {
                self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                return;
            }
            self.ai_locate(url);
            return;
        }
        if url.is_empty() {
            return;
        }
        if let Some(r) = mochi_url::parse_mochi_resource_url(url) {
            let root = self
                .shell
                .workspace()
                .map(|ws| ws.root.to_string_lossy().into_owned());
            let Some(abs) = mochi_url::resolve_workspace_path(&r.path, root.as_deref()) else {
                return;
            };
            let path = PathBuf::from(abs);
            if matches!(
                r.kind,
                ResourceKind::Task | ResourceKind::Event | ResourceKind::Project
            ) {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                if let Some(id) = r.item_id.as_deref() {
                    self.open_base_schedule_reference(r.kind, id, &path);
                }
                return;
            }
            if !path.exists() {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message("app.link.resource_missing", &[("path", r.path)]),
                );
                return;
            }
            if r.kind == mochi_url::ResourceKind::Directory {
                self.shell.expand(&path);
            } else {
                if !self.open_link_file_from_ui(&path) {
                    return;
                }
                self.state.view = WorkspaceView::Editor;
                if let Some(line) = extract_mochi_line_param(url) {
                    self.jump_to_line_in_active_buffer(line);
                }
                if let Some(table_id) = r.table_id {
                    self.reveal_base(mochi_core::base::BaseLocation {
                        table_id,
                        record_id: r.record_id,
                        field_id: r.field_id,
                    });
                }
                self.invalidate_main();
            }
            self.sync_state();
            return;
        }
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("inkcove://") {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.link.target_missing", &[("target", url.to_owned())]),
            );
            return;
        }
        if lower.starts_with("file:") {
            let path = match mochi_core::document_insert::local_file_path(url) {
                Ok(path) if path.is_file() => path,
                _ => {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.link.target_missing",
                            &[("target", url.to_owned())],
                        ),
                    );
                    return;
                }
            };
            if self.open_link_file_from_ui(&path) {
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
                self.sync_state();
            }
            return;
        }
        if ["http:", "https:", "mailto:", "tel:"]
            .iter()
            .any(|s| lower.starts_with(s))
        {
            if !platform::open_external(url) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.link.open_external_failed",
                        &[("url", url.to_owned())],
                    ),
                );
            }
            return;
        }
        // 维基链接 / 相对路径：先按当前文件所在目录解析，再按文件名在文件树里找
        let current_dir = self
            .shell
            .active()
            .and_then(|t| t.path())
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let mut candidates = Vec::new();
        if let Some(dir) = &current_dir {
            for name in [url.to_owned(), format!("{url}.md"), format!("{url}.mc")] {
                candidates.push(dir.join(name));
            }
        }
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            if !self.open_link_file_from_ui(&found) {
                return;
            }
            self.invalidate_main();
            self.sync_state();
            return;
        }
        let stem = url.rsplit('/').next().unwrap_or(url);
        let by_name = self
            .shell
            .rows()
            .iter()
            .find(|r| {
                !r.is_dir
                    && r.path
                        .file_stem()
                        .map(|s| s.to_string_lossy() == stem)
                        .unwrap_or(false)
            })
            .map(|r| r.path.clone());
        match by_name {
            Some(p) => {
                if !self.open_link_file_from_ui(&p) {
                    return;
                }
                self.invalidate_main();
                self.sync_state();
            }
            None => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.link.target_missing", &[("target", url.to_owned())]),
            ),
        }
    }

    fn jump_to_line_in_active_buffer(&mut self, line: usize) {
        if line <= 1 {
            return;
        }
        if let Some(buffer) = self.shell.active_buffer_mut() {
            let mut offset = 0usize;
            for (idx, chunk) in buffer.text().split_inclusive('\n').enumerate() {
                if idx + 1 >= line {
                    break;
                }
                offset += chunk.len();
            }
            let clamped = offset.min(buffer.text().len());
            buffer.set_cursor(clamped, false);
        }
        self.focus = crate::app::state::Focus::Main;
        self.editor_engaged = true;
    }
}

fn extract_mochi_line_param(url: &str) -> Option<usize> {
    let query = url.split('?').nth(1)?;
    for part in query.split('&') {
        if let Some(val) = part.strip_prefix("line=") {
            if let Ok(n) = val.parse::<usize>() {
                return Some(n);
            }
        }
    }
    None
}
