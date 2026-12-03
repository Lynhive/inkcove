//! 分段修改先在独立 DocPane 预览，提交时只形成一个编辑事务。
use super::*;
#[derive(Default)]
pub(in crate::app) struct State {
    pub session: Option<Session>,
}
pub(in crate::app) struct Session {
    pub id: String,
    pub path: PathBuf,
    original: String,
    disk_original: String,
    range: std::ops::Range<usize>,
    replacement: String,
    next: u64,
    started: bool,
    pane: DocPane,
}
impl Session {
    fn apply_chunk(&mut self, action: &str, sequence: u64, chunk: &str) -> CResult<()> {
        ensure!(
            sequence == self.next,
            "分段序号不匹配；请读取当前 nextSequence 后继续"
        );
        let size = if action == "replace" {
            chunk.len()
        } else {
            self.replacement.len() + chunk.len()
        };
        ensure!(size <= 1024 * 1024, "流式修改内容超过 1 MiB");
        if action == "replace" {
            self.replacement.clear();
        }
        self.replacement.push_str(chunk);
        self.started = true;
        self.next += 1;
        self.pane.invalidate();
        Ok(())
    }
    fn preview(&self) -> String {
        if !self.started {
            return self.original.clone();
        }
        format!(
            "{}{}{}",
            &self.original[..self.range.start],
            self.replacement,
            &self.original[self.range.end..]
        )
    }
    fn receipt(&self) -> Value {
        json!({"id":self.id,"path":self.path,"nextSequence":self.next,"generatedBytes":self.replacement.len(),"applied":false,"preview":true})
    }
}
fn checked_range(source: &str, start: usize, end: usize) -> CResult<std::ops::Range<usize>> {
    ensure!(
        start <= end
            && end <= source.len()
            && source.is_char_boundary(start)
            && source.is_char_boundary(end),
        "范围必须是有效 UTF-8 字节边界"
    );
    Ok(start..end)
}
impl App {
    pub(super) fn console_stream_edit(&mut self, action: &str, a: &Value) -> CResult<Value> {
        use mochi_core::ai::permission::AiToolAction;
        ensure!(
            mochi_core::app_settings::descriptor("ai.streamingEdits.enabled").is_some_and(|d| self
                .app_settings
                .read(d)
                .to_storage()
                == "true"),
            "请先在 AI 设置中开启流式文档编辑"
        );
        if matches!(action, "get" | "begin") {
            let path = self.console_target(a, false)?;
            ensure!(
                self.active_file_path()
                    .as_ref()
                    .is_some_and(|p| mochi_core::paths::paths_equal(p, &path)),
                "请先打开并聚焦目标文本标签"
            );
            let buffer = self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .context("目标不是可编辑的文本文档")?;
            let source = buffer.text().to_owned();
            ensure!(
                source.len() <= 4 * 1024 * 1024,
                "流式编辑仅支持 4 MiB 以内文本"
            );
            let current_revision = revision(&json!(source));
            let parsed = crate::ui::document::parse_ranged(&source);
            if action == "get" {
                return Ok(
                    json!({"path":path,"revision":current_revision,"content":source,"blocks":parsed.blocks.iter().enumerate().map(|(index,b)|json!({"blockIndex":index,"start":b.start,"end":b.end,"excerpt":mochi_core::text_util::truncate_chars(&source[b.start..b.end],160)})).collect::<Vec<_>>(),"stream":self.document_stream.session.as_ref().map(Session::receipt)}),
                );
            }
            ensure!(
                self.document_stream.session.is_none(),
                "已有流式修改，请先提交或取消"
            );
            ensure!(
                buffer.composition().is_none(),
                "请先完成输入法，再开始流式预览"
            );
            let disk_original = std::fs::read_to_string(&path)?;
            ensure!(
                buffer.matches_saved(&disk_original),
                "磁盘原文已变化，请先处理文档冲突"
            );
            ensure!(
                a["revision"].as_str() == Some(current_revision.as_str()),
                "文档已变化，请重新读取"
            );
            self.ai
                .permissions
                .as_ref()
                .context("权限服务不可用")?
                .assert_tool_action_allowed(AiToolAction::WriteFile, Some(&path.to_string_lossy()))
                .map_err(|e| anyhow::anyhow!(e.message))?;
            let d = data(a);
            let range = if let Some(index) = d["blockIndex"].as_u64() {
                let block = parsed
                    .blocks
                    .get(index as usize)
                    .context("blockIndex 超出文档范围")?;
                block.start..block.end
            } else {
                checked_range(
                    &source,
                    d["start"].as_u64().context("缺少 start")? as usize,
                    d["end"].as_u64().context("缺少 end")? as usize,
                )?
            };
            self.document_stream.session = Some(Session {
                id: mochi_core::paths::random_base36(16),
                path,
                original: source,
                disk_original,
                range,
                replacement: String::new(),
                next: 0,
                started: false,
                pane: DocPane::default(),
            });
        } else {
            let session = self
                .document_stream
                .session
                .as_ref()
                .context("没有活动的流式修改")?;
            ensure!(
                a["id"].as_str() == Some(session.id.as_str()),
                "流式修改 id 不匹配"
            );
            if action == "cancel" {
                self.document_stream.session = None;
                return Ok(json!({"cancelled":true,"applied":false}));
            }
            ensure!(
                self.active_file_path()
                    .as_ref()
                    .is_some_and(|p| mochi_core::paths::paths_equal(p, &session.path)),
                "请回到开始流式修改的文档"
            );
            let current = self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .context("文档已关闭")?;
            ensure!(
                current.text() == session.original && current.composition().is_none(),
                "原文已有编辑，请取消预览后重新读取"
            );
            if action == "commit" {
                ensure!(session.started, "尚未收到编辑分段");
                let path = session.path.clone();
                let disk = std::fs::read_to_string(&path)?;
                ensure!(
                    current.matches_saved(&disk)
                        && (disk == session.disk_original || disk == session.original),
                    "磁盘原文已变化，未应用流式修改"
                );
                // 先检查路径的写入和审批规则，确认后再触碰真实 TextBuffer。
                self.console_path(&path.to_string_lossy(), false)?;
                self.ai
                    .permissions
                    .as_ref()
                    .context("权限服务不可用")?
                    .assert_tool_action_allowed(
                        AiToolAction::WriteFile,
                        Some(&path.to_string_lossy()),
                    )
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                ensure!(
                    !self
                        .shell
                        .tabs()
                        .iter()
                        .enumerate()
                        .any(|(index, tab)| Some(index) != self.shell.active_tab()
                            && tab
                                .path()
                                .is_some_and(|p| mochi_core::paths::paths_equal(p, &path))
                            && tab.dirty()),
                    "另一标签中的同一文档仍有未保存修改"
                );
                if !self.console_automatic() {
                    return Err(ApprovalRequired.into());
                }
                let session = self.document_stream.session.take().unwrap();
                let buffer = self.shell.active_buffer_mut().context("文档已关闭")?;
                buffer.replace_range(session.range, &session.replacement);
                self.doc.invalidate();
                self.source.invalidate();
                self.after_doc_edit(false);
                return Ok(
                    json!({"applied":true,"path":path,"persisted":false,"note":"已作为一次可撤销的编辑应用；按文档自动保存设置落盘。"}),
                );
            }
            ensure!(matches!(action, "append" | "replace"), "未知流式动作");
            self.document_stream.session.as_mut().unwrap().apply_chunk(
                action,
                data(a)["sequence"].as_u64().context("缺少 sequence")?,
                data(a)["text"].as_str().context("缺少 text")?,
            )?;
        }
        Ok(self.document_stream.session.as_ref().unwrap().receipt())
    }
    pub(in crate::app) fn paint_document_stream(&mut self, p: &Palette) {
        if self.content() != MainContent::Document {
            return;
        }
        let active = self.active_file_path();
        let Some(session) = self
            .document_stream
            .session
            .as_mut()
            .filter(|s| active.as_ref() == Some(&s.path))
        else {
            return;
        };
        let mut area = self.editor_area;
        if area.is_empty() {
            return;
        }
        self.list.rect(area, p.background);
        let banner = Rect::new(area.left, area.top, area.right, area.top + 30.0);
        let dark = crate::ui::theme::is_dark(p);
        self.list.rounded_rect_alpha(
            banner,
            0.0,
            crate::ui::theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                0.12,
            ),
            0.94,
        );
        self.list
            .border_bottom(banner, crate::ui::theme::mix(p.accent, p.border, 0.45));
        self.list.text(
            banner.inset(crate::ui::layout::Edges::xy(6.0, 6.0)),
            mochi_i18n::text("app.ai.stream_preview_banner"),
            TextStyle::Caption,
            p.accent_text(),
        );
        area.top += 30.0;
        let text = session.preview();
        session.pane.set_base_dir(session.path.parent());
        session
            .pane
            .ensure(area, self.shell.active_tab(), Some(&text), None);
        session
            .pane
            .paint(&mut self.list, area, self.shell.active_scroll(), p);
    }
    pub(in crate::app) fn stream_preview_active(&self) -> bool {
        self.document_stream
            .session
            .as_ref()
            .is_some_and(|s| self.active_file_path().as_ref() == Some(&s.path))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_idle_ai_surface_preserves_running_surface_document_preview() {
        use crate::app::ai_surfaces::Surface;
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_activate_surface(Surface::Page);
        let (tx, rx) = channel();
        let _ = tx;
        app.ai.run = Some(RunHandle {
            rx,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        app.document_stream.session = Some(Session {
            id: "page-preview".into(),
            path: "document.md".into(),
            original: "original".into(),
            disk_original: "original".into(),
            range: 0..8,
            replacement: String::new(),
            next: 0,
            started: false,
            pane: DocPane::default(),
        });
        app.ai_activate_surface(Surface::Companion);
        app.ai_cancel();
        assert!(app.document_stream.session.is_some());
        app.ai_activate_surface(Surface::Page);
        assert!(app.ai.run.is_some());
        app.ai_cancel();
        assert!(app.document_stream.session.is_none());
    }
    #[test]
    fn chunks_preserve_original_reject_replay_and_replace_as_single_preview() {
        let original = "前文\n旧内容\n后文".to_string();
        let mut s = Session {
            id: "id".into(),
            path: "doc.md".into(),
            range: 7..17,
            original: original.clone(),
            disk_original: original.clone(),
            replacement: String::new(),
            next: 0,
            started: false,
            pane: DocPane::default(),
        };
        assert_eq!(s.preview(), original);
        s.apply_chunk("append", 0, "新").unwrap();
        s.apply_chunk("append", 1, "内容\n").unwrap();
        assert_eq!(s.preview(), "前文\n新内容\n后文");
        assert_eq!(s.original, original);
        assert!(s.apply_chunk("append", 1, "重复").is_err());
        s.apply_chunk("replace", 2, "").unwrap();
        assert_eq!(s.preview(), "前文\n后文");
        assert!(checked_range("中文", 1, 3).is_err());
        assert!(checked_range("中文", 0, 6).is_ok());
    }
}
