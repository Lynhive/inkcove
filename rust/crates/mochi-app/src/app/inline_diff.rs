use std::ops::Range;
use std::path::Path;

use mochi_core::ai::agent_inbox::{AgentInboxService, InboxEntry};
use mochi_core::document_range::PendingDocumentEdit;
use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND};

use crate::app::{App, MainContent};
use crate::ui::inline_diff::{self, Action as DiffAction, Hunk, Session, Source};
use crate::ui::layout::Rect;
use crate::ui::theme::Palette;

impl App {
    pub(super) fn open_inline_diff_from_selection_ai(
        &mut self,
        path: std::path::PathBuf,
        range: Range<usize>,
        old_text: String,
        new_text: String,
        prompt: String,
        append: bool,
    ) {
        let hunk = Hunk {
            id: format!("sel-{}", self.editor_ai.generation),
            range,
            old_text,
            new_text,
            prompt: Some(prompt),
            entry_ids: Vec::new(),
            source: Source::SelectionAi { append },
            scroll: 0.0,
        };
        let snapshot = self
            .shell
            .tabs()
            .iter()
            .find(|t| {
                t.path()
                    .is_some_and(|p| mochi_core::paths::paths_equal(p, &path))
            })
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
            .unwrap_or_default();
        self.inline_diff = Some(Session {
            path,
            snapshot,
            hunks: vec![hunk],
            active: 0,
            hover: None,
            hits: Vec::new(),
            card_rects: Vec::new(),
            card_slots: Vec::new(),
        });
        self.state.status_text = "AI 改写建议就绪：Tab 应用 / Esc 放弃".into();
        self.invalidate_main();
    }

    pub(super) fn open_inline_diff_for_range_proposals(
        &mut self,
        path: &Path,
        entries: &[InboxEntry],
        source: &str,
    ) -> bool {
        let mut hunks = Vec::new();
        for entry in entries {
            let raw = entry.to_value();
            let Some(edit_val) = raw.get("operation").and_then(|op| op.get("documentEdit")) else {
                continue;
            };
            let Ok(edit) = serde_json::from_value::<PendingDocumentEdit>(edit_val.clone()) else {
                continue;
            };
            let Some(range) = line_range_to_byte_range(source, edit.start_line, edit.end_line)
            else {
                continue;
            };
            let old_text = if !edit.old_text.is_empty() {
                edit.old_text
            } else {
                source.get(range.clone()).unwrap_or("").to_owned()
            };
            hunks.push(Hunk {
                id: entry.id().to_owned(),
                range,
                old_text,
                new_text: edit.new_text,
                prompt: None,
                entry_ids: vec![entry.id().to_owned()],
                source: Source::RangeProposal,
                scroll: 0.0,
            });
        }
        if hunks.is_empty() {
            return false;
        }
        hunks.sort_by_key(|h| h.range.start);
        self.open_file_from_ui(path);
        self.state.view = crate::ui::chrome::WorkspaceView::Editor;
        self.focus = crate::app::state::Focus::Main;
        self.editor_engaged = true;
        let snapshot = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
            .unwrap_or_else(|| source.to_owned());
        self.inline_diff = Some(Session {
            path: path.to_path_buf(),
            snapshot,
            hunks,
            active: 0,
            hover: None,
            hits: Vec::new(),
            card_rects: Vec::new(),
            card_slots: Vec::new(),
        });
        self.state.status_text = "文档修改建议待审阅：Tab 应用 / Esc 放弃".into();
        self.invalidate_main();
        true
    }

    pub(super) fn sync_inline_diff_with_active_buffer(&mut self) {
        let Some(active_path) = self.active_file_path() else {
            return;
        };
        let Some(current) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
        else {
            return;
        };
        if let Some(session) = self.inline_diff.as_mut() {
            if mochi_core::paths::paths_equal(&session.path, &active_path) {
                session.sync_with_source(&current);
            }
        }
    }

    /// 在 `DocPane` 排版前同步当前活跃文档的原位建议预留高度（View Zones），
    /// 将后续段落真实向下推开而非悬浮遮死下文。
    pub(super) fn sync_document_inline_zones(&mut self, area: Rect) {
        self.sync_inline_diff_with_active_buffer();
        let active_path = self.active_file_path();
        let zones = match self.inline_diff.as_ref() {
            Some(session)
                if active_path.as_ref() == Some(&session.path) && !session.hunks.is_empty() =>
            {
                session
                    .hunks
                    .iter()
                    .map(|hunk| {
                        let metrics = inline_diff::measure_hunk_card(area, hunk);
                        (hunk.range.clone(), metrics.zone_gap())
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        self.doc.set_inline_zones(zones);
    }

    pub(super) fn handle_inline_diff_wheel(&mut self, x: f32, y: f32, delta_px: f32) -> bool {
        if self.content() != MainContent::Document {
            return false;
        }
        let active_path = self.active_file_path();
        let Some(session) = self.inline_diff.as_mut() else {
            return false;
        };
        if active_path.as_ref() != Some(&session.path) || session.hunks.is_empty() {
            return false;
        }
        if session.scroll_at(x, y, delta_px) {
            self.invalidate_main();
            return true;
        }
        false
    }

    /// 优先处理原位审阅卡片点击：点按钮执行动作；点卡片内部空白吞掉点击防穿透；
    /// 若纯选区 AI 改写建议激活时点击卡片外部编辑器空白处，自动收起预览而不阻挡正常编辑。
    pub(super) fn handle_inline_diff_click(&mut self, x: f32, y: f32) -> bool {
        let Some(session) = self.inline_diff.as_ref() else {
            return false;
        };
        if self.active_file_path().as_ref() != Some(&session.path) || session.hunks.is_empty() {
            return false;
        }
        if let Some(action) = session.hit_test(x, y) {
            self.focus = crate::app::state::Focus::Main;
            self.editor_engaged = true;
            self.apply_inline_diff_action(action);
            return true;
        }
        if session.contains_card(x, y) {
            self.focus = crate::app::state::Focus::Main;
            self.editor_engaged = true;
            return true;
        }
        if self.editor_area.contains(x, y)
            && session
                .hunks
                .iter()
                .all(|h| matches!(h.source, Source::SelectionAi { .. }))
        {
            self.inline_diff = None;
            self.state.status_text.clear();
            self.invalidate_main();
        }
        false
    }

    pub(super) fn update_inline_diff_hover(&mut self, x: f32, y: f32) -> bool {
        let is_doc = self.content() == MainContent::Document;
        let active_path = self.active_file_path();
        let Some(session) = self.inline_diff.as_mut() else {
            return false;
        };
        let next =
            if is_doc && active_path.as_ref() == Some(&session.path) && !session.hunks.is_empty() {
                session.hit_test(x, y)
            } else {
                None
            };
        let changed = session.hover != next;
        session.hover = next;
        changed
    }

    pub(super) fn inline_diff_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        if self.content() != MainContent::Document || self.overlays.menu.is_some() {
            return None;
        }
        let session = self.inline_diff.as_ref()?;
        if self.active_file_path().as_ref() != Some(&session.path) || session.hunks.is_empty() {
            return None;
        }
        if session.hit_test(x, y).is_some() {
            return Some(IDC_HAND);
        }
        if session.contains_card(x, y) {
            return Some(IDC_ARROW);
        }
        None
    }

    pub(super) fn handle_inline_diff_key(&mut self, key: u32) -> bool {
        let Some(session) = self.inline_diff.as_ref() else {
            return false;
        };
        if self.active_file_path().as_ref() != Some(&session.path) || session.hunks.is_empty() {
            return false;
        }
        let idx = session.active.min(session.hunks.len().saturating_sub(1));
        match key {
            9 => {
                self.apply_inline_diff_action(DiffAction::Accept(idx));
                true
            }
            27 => {
                self.apply_inline_diff_action(DiffAction::Reject(idx));
                true
            }
            _ => false,
        }
    }

    fn backup_before_inline_diff_apply(&mut self, doc_path: &Path) -> Result<(), String> {
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return Ok(());
        };
        let in_workspace = doc_path.starts_with(&root)
            || doc_path
                .parent()
                .and_then(|p| p.canonicalize().ok())
                .zip(root.canonicalize().ok())
                .is_some_and(|(parent, ws)| parent.starts_with(&ws));
        if !in_workspace {
            return Ok(());
        }
        let dirty = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .is_some_and(|b| b.dirty());
        if (dirty || !doc_path.exists()) && !self.shell.save_active() {
            return Err(self.shell.status().to_owned());
        }
        if !doc_path.exists() {
            return Ok(());
        }
        let disk_bytes = std::fs::read(doc_path).map_err(|err| {
            format!(
                "{}: {err}",
                mochi_i18n::text("runtime.recovery.backup_failed")
            )
        })?;
        let disk_source = String::from_utf8(disk_bytes).map_err(|_| {
            format!(
                "{}: 文档原文不是有效的 UTF-8，无法建立安全备份",
                mochi_i18n::text("runtime.recovery.backup_failed")
            )
        })?;
        mochi_core::document_backup::DocumentBackupService::new(&root)
            .and_then(|service| service.backup(doc_path, &disk_source))
            .map(|_| ())
            .map_err(|err| {
                format!(
                    "{}: {err}",
                    mochi_i18n::text("runtime.recovery.backup_failed")
                )
            })
    }

    pub(super) fn apply_inline_diff_action(&mut self, action: DiffAction) {
        let Some(mut session) = self.inline_diff.take() else {
            return;
        };
        if self.active_file_path().as_ref() != Some(&session.path) {
            self.inline_diff = Some(session);
            return;
        };
        let idx = match action {
            DiffAction::Accept(i)
            | DiffAction::Reject(i)
            | DiffAction::InsertBelow(i)
            | DiffAction::Retry(i) => i,
        };
        if idx >= session.hunks.len() {
            if !session.hunks.is_empty() {
                self.inline_diff = Some(session);
            }
            return;
        }

        let doc_path = session.path.clone();
        if let Some(current) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
        {
            session.sync_with_source(&current);
        }
        match action {
            DiffAction::Accept(i) => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let len = buffer.text().len();
                    let clamped =
                        session.hunks[i].range.start.min(len)..session.hunks[i].range.end.min(len);
                    if !session.hunks[i].old_text.is_empty()
                        && buffer.text().get(clamped) != Some(session.hunks[i].old_text.as_str())
                    {
                        self.inline_diff = Some(session);
                        self.show_global_error_in(
                            crate::ui::notifications::Category::Assistant,
                            "目标段落已被手动修改，无法安全应用该改写建议；请拒绝或重试",
                        );
                        return;
                    }
                }
                if let Err(err) = self.backup_before_inline_diff_apply(&doc_path) {
                    self.inline_diff = Some(session);
                    self.show_global_error_in(crate::ui::notifications::Category::Assistant, err);
                    return;
                }
                let hunk = session.hunks.remove(i);
                let mut edited = false;
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let len = buffer.text().len();
                    let clamped = hunk.range.start.min(len)..hunk.range.end.min(len);
                    buffer.replace_range(clamped.clone(), &hunk.new_text);
                    session.rebase_after_edit(clamped, hunk.new_text.len());
                    session.snapshot = buffer.text().to_owned();
                    edited = true;
                }
                if !session.hunks.is_empty() {
                    session.active = session.active.min(session.hunks.len() - 1);
                    self.inline_diff = Some(session);
                } else {
                    self.state.status_text.clear();
                }
                self.sync_document_inline_zones(self.editor_area);
                if edited {
                    self.focus = crate::app::state::Focus::Main;
                    self.editor_engaged = true;
                    self.after_doc_edit(false);
                    if !hunk.entry_ids.is_empty() {
                        let _ = self.shell.save_active();
                    }
                }
                self.resolve_inline_diff_entries(&doc_path, &hunk.entry_ids, true);
                if self.state.right_panel == crate::ui::chrome::RightPanel::VersionHistory {
                    self.refresh_right_panel();
                }
                self.invalidate_main();
                return;
            }
            DiffAction::Reject(i) => {
                let hunk = session.hunks.remove(i);
                if !session.hunks.is_empty() {
                    session.active = session.active.min(session.hunks.len() - 1);
                    self.inline_diff = Some(session);
                } else {
                    self.state.status_text.clear();
                }
                self.sync_document_inline_zones(self.editor_area);
                self.focus = crate::app::state::Focus::Main;
                self.editor_engaged = true;
                self.resolve_inline_diff_entries(&doc_path, &hunk.entry_ids, false);
                self.invalidate_main();
                return;
            }
            DiffAction::InsertBelow(i) => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let len = buffer.text().len();
                    let clamped =
                        session.hunks[i].range.start.min(len)..session.hunks[i].range.end.min(len);
                    if !session.hunks[i].old_text.is_empty()
                        && buffer.text().get(clamped) != Some(session.hunks[i].old_text.as_str())
                    {
                        self.inline_diff = Some(session);
                        self.show_global_error_in(
                            crate::ui::notifications::Category::Assistant,
                            "目标段落已被手动修改，无法安全插入该改写建议；请拒绝或重试",
                        );
                        return;
                    }
                }
                if let Err(err) = self.backup_before_inline_diff_apply(&doc_path) {
                    self.inline_diff = Some(session);
                    self.show_global_error_in(crate::ui::notifications::Category::Assistant, err);
                    return;
                }
                let hunk = session.hunks.remove(i);
                let mut edited = false;
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let pos = hunk.range.end.min(buffer.text().len());
                    let inserted = format!("\n{}", hunk.new_text);
                    buffer.replace_range(pos..pos, &inserted);
                    session.rebase_after_edit(pos..pos, inserted.len());
                    session.snapshot = buffer.text().to_owned();
                    edited = true;
                }
                if !session.hunks.is_empty() {
                    session.active = session.active.min(session.hunks.len() - 1);
                    self.inline_diff = Some(session);
                } else {
                    self.state.status_text.clear();
                }
                self.sync_document_inline_zones(self.editor_area);
                if edited {
                    self.focus = crate::app::state::Focus::Main;
                    self.editor_engaged = true;
                    self.after_doc_edit(false);
                    if !hunk.entry_ids.is_empty() {
                        let _ = self.shell.save_active();
                    }
                }
                self.resolve_inline_diff_entries(&doc_path, &hunk.entry_ids, true);
                if self.state.right_panel == crate::ui::chrome::RightPanel::VersionHistory {
                    self.refresh_right_panel();
                }
                self.invalidate_main();
                return;
            }
            DiffAction::Retry(i) => {
                let hunk = session.hunks[i].clone();
                if let Some(prompt) = hunk.prompt {
                    if let Some(buffer) = self.shell.active_buffer_mut() {
                        let len = buffer.text().len();
                        buffer.set_cursor(hunk.range.start.min(len), false);
                        buffer.set_cursor(hunk.range.end.min(len), true);
                    }
                    self.sync_document_inline_zones(self.editor_area);
                    self.focus = crate::app::state::Focus::Main;
                    self.editor_engaged = true;
                    let append = matches!(hunk.source, Source::SelectionAi { append: true });
                    self.start_selection_ai(prompt, append);
                    return;
                }
            }
        }

        if !session.hunks.is_empty() {
            session.active = session.active.min(session.hunks.len() - 1);
            self.inline_diff = Some(session);
        } else {
            self.state.status_text.clear();
        }
        self.sync_document_inline_zones(self.editor_area);
        self.invalidate_main();
    }

    fn resolve_inline_diff_entries(
        &mut self,
        doc_path: &Path,
        entry_ids: &[String],
        approved: bool,
    ) {
        if entry_ids.is_empty() {
            return;
        }
        let status = if approved { "applied" } else { "rejected" };
        if let Some(root) = self.shell.workspace().map(|w| w.root.clone()) {
            let service = AgentInboxService::new(&root);
            for id in entry_ids {
                let _ = service.resolve(id, status, None);
            }
        }
        let before = self
            .ai
            .panel
            .active
            .as_ref()
            .map(|c| {
                c.messages
                    .iter()
                    .map(|m| format!("{m:?}"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for id in entry_ids {
            self.ai_set_pending_edit_status(id, status, None);
        }
        if approved {
            let source = self.ai.panel.active.as_ref().and_then(|c| {
                c.messages
                    .iter()
                    .zip(&before)
                    .find(|(message, old)| format!("{message:?}") != **old)
                    .and_then(|(message, _)| message.id().map(str::to_owned))
            });
            if source.is_some() {
                self.ai_auto_attach_modified(source, doc_path);
            }
        }
        self.invalidate_agent_inbox_probe();
        self.sync_state();
        self.refresh_right_panel();
        self.invalidate_main();
    }

    pub(super) fn paint_document_inline_overlays(
        &mut self,
        content: MainContent,
        area: Rect,
        scroll: f32,
        p: &Palette,
    ) {
        if content != MainContent::Document {
            return;
        }
        let active_path = self.active_file_path();
        let zone_anchors = self.doc.inline_zone_anchors().to_vec();
        let Some(session) = self.inline_diff.as_mut() else {
            return;
        };
        if active_path.as_ref() != Some(&session.path) || session.hunks.is_empty() {
            return;
        }
        session.hits.clear();
        session.card_rects.clear();
        session.card_slots.clear();
        let active_idx = session.active;
        let hover = session.hover;
        let mut hits = Vec::new();
        let mut card_rects = Vec::new();
        let mut card_slots = Vec::new();
        for (idx, hunk) in session.hunks.iter().enumerate() {
            let old_rects = if !hunk.range.is_empty() {
                self.doc.mark_rects(area, hunk.range.clone(), scroll, p)
            } else {
                Vec::new()
            };
            let zone_anchor_y = zone_anchors.get(idx).copied();
            let fallback = if zone_anchor_y.is_none() && old_rects.is_empty() {
                self.shell
                    .active()
                    .and_then(|t| t.buffer())
                    .and_then(|b| self.doc.caret_rect(area, b, scroll))
            } else {
                None
            };
            inline_diff::paint_hunk_card(
                &mut self.list,
                area,
                &old_rects,
                zone_anchor_y,
                fallback,
                scroll,
                hunk,
                idx,
                idx == active_idx,
                hover,
                p,
                &mut hits,
                &mut card_rects,
                &mut card_slots,
            );
        }
        session.hits = hits;
        session.card_rects = card_rects;
        session.card_slots = card_slots;
    }
}

fn line_range_to_byte_range(
    source: &str,
    start_line: usize,
    end_line: usize,
) -> Option<Range<usize>> {
    if start_line == 0 || end_line < start_line {
        return None;
    }
    let mut start_byte = None;
    let mut end_byte = source.len();
    let mut offset = 0usize;
    for (line, chunk) in (1usize..).zip(source.split_inclusive('\n')) {
        if line == start_line {
            start_byte = Some(offset);
        }
        offset += chunk.len();
        if line == end_line {
            let ending_len = if chunk.ends_with("\r\n") {
                2
            } else if chunk.ends_with('\n') {
                1
            } else {
                0
            };
            end_byte = offset.saturating_sub(ending_len);
            break;
        }
    }
    start_byte.map(|s| s..end_byte.max(s))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mochi_core::settings::SettingsService;
    use windows::Win32::Foundation::HWND;

    use super::*;
    use crate::app::state::{Focus, MenuAction};
    use crate::ui::chrome::WorkspaceView;

    fn with_editor(source: &str, test: impl FnOnce(&mut App)) {
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("note.md");
            std::fs::write(&path, source).unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.focus = Focus::Main;
            app.editor_engaged = true;
            app.sync_state();
            test(&mut app);
        }
    }

    #[test]
    fn selection_and_right_click_menu_preserve_editor_focus_and_selection_without_popup() {
        with_editor("123\n\n你好世界\n", |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            // Simulate user previously having focus in AI assistant input, then selecting text and right-clicking
            app.focus = Focus::AiInput;
            app.sync_input_scopes();

            let start = "123\n\n".len();
            let end = start + "你好".len();
            {
                let buffer = app.shell.active_buffer_mut().unwrap();
                buffer.set_cursor(start, false);
                buffer.set_cursor(end, true);
            }

            let center_x = (app.editor_area.left + app.editor_area.right) * 0.5;
            let center_y = app.editor_area.top + 120.0;
            app.on_right_click(center_x, center_y);
            app.paint(HWND::default()).unwrap();

            assert_eq!(app.focus, Focus::Main);
            assert!(app.editor_engaged);
            assert_eq!(
                app.shell
                    .active()
                    .unwrap()
                    .buffer()
                    .unwrap()
                    .selected_text(),
                "你好"
            );

            let menu = app
                .overlays
                .menu
                .as_ref()
                .expect("right-clicking selection opens menu");
            assert!(menu
                .items
                .iter()
                .any(|item| item.action == MenuAction::BlockFormatMenu));
            assert!(menu
                .items
                .iter()
                .any(|item| item.action == MenuAction::BlockParagraphMenu));
            assert!(menu
                .items
                .iter()
                .any(|item| item.action == MenuAction::BlockAiMenu));
            assert!(menu
                .items
                .iter()
                .any(|item| item.action == MenuAction::QuoteSelectionToCanvas));
            assert!(!menu
                .items
                .iter()
                .any(|item| matches!(item.action, MenuAction::SelectionAi(..))));

            // Open AI submenu and verify rewrite presets exist
            let ai_idx = menu
                .items
                .iter()
                .position(|item| item.action == MenuAction::BlockAiMenu)
                .unwrap();
            app.activate_menu_item(0, ai_idx);
            let submenu = app
                .overlays
                .menu
                .as_ref()
                .and_then(|m| m.submenu.as_ref())
                .expect("BlockAiMenu opens submenu");
            assert!(submenu.items.len() >= 8);

            // Closing the context menu must NOT revert focus back to Focus::AiInput or clear selection
            app.overlays.menu = None;
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.focus, Focus::Main);
            assert_eq!(
                app.shell
                    .active()
                    .unwrap()
                    .buffer()
                    .unwrap()
                    .selected_text(),
                "你好"
            );
        });
    }

    #[test]
    fn inline_diff_card_intercepts_button_clicks_before_editor_chrome_and_retains_focus() {
        with_editor("123\n\n你好\n", |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let path = app.active_file_path().unwrap();
            let start = "123\n\n".len();
            let end = start + "你好".len();
            app.open_inline_diff_from_selection_ai(
                path,
                start..end,
                "你好".into(),
                "Hello".into(),
                "翻译".into(),
                false,
            );
            app.paint(HWND::default()).unwrap();

            let accept_rect = app
                .inline_diff
                .as_ref()
                .unwrap()
                .hits
                .iter()
                .find(|h| matches!(h.action, DiffAction::Accept(0)))
                .expect("Accept button painted")
                .rect;
            app.on_click(
                (accept_rect.left + accept_rect.right) * 0.5,
                (accept_rect.top + accept_rect.bottom) * 0.5,
            );
            app.end_drag_at(
                (accept_rect.left + accept_rect.right) * 0.5,
                (accept_rect.top + accept_rect.bottom) * 0.5,
            );
            app.paint(HWND::default()).unwrap();

            assert!(app.inline_diff.is_none());
            assert_eq!(app.focus, Focus::Main);
            assert!(app.title_editing.is_none());
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().text(),
                "123\n\nHello\n"
            );
        });
    }

    #[test]
    fn inline_diff_view_zone_pushes_next_paragraph_down_without_overlap_and_preserves_hit_testing()
    {
        let source = "第一段原文，需要润色。\n\n第二段紧接下文，绝不能被卡片遮住。\n";
        with_editor(source, |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let lines_before = app.doc.layout_lines();
            assert!(lines_before.len() >= 2);
            let para2_y_before = lines_before.last().unwrap().y;

            let path = app.active_file_path().unwrap();
            let para1_end = "第一段原文，需要润色。".len();
            let root = app.shell.workspace().unwrap().root.clone();
            let inbox = AgentInboxService::new(&root);
            let entry = inbox
                .add(
                    serde_json::json!({
                        "id": "range-op-1",
                        "kind": "block-edit",
                        "path": path.to_string_lossy(),
                        "title": "修改第一段",
                        "summary": "润色首段语气",
                        "status": "pending",
                        "documentEdit": {
                            "id": "doc-edit-1",
                            "path": "note.md",
                            "startLine": 1,
                            "endLine": 1,
                            "originalHash": "h1",
                            "oldText": "第一段原文，需要润色。",
                            "newText": "第一段润色后版本 A\n第一段润色后版本 B\n第一段润色后版本 C",
                            "summary": "润色",
                            "status": "pending"
                        }
                    }),
                    None,
                    Some("AI 助手"),
                )
                .unwrap();
            assert!(app.open_inline_diff_for_range_proposals(
                &path,
                std::slice::from_ref(&entry),
                source,
            ));
            assert_eq!(
                app.inline_diff.as_ref().unwrap().hunks[0].range,
                0..para1_end
            );
            app.paint(HWND::default()).unwrap();

            let card_rect = app.inline_diff.as_ref().unwrap().card_rects[0];
            let lines_after = app.doc.layout_lines();
            let para2_line = lines_after.last().unwrap();
            let para2_screen_top = app.editor_area.top + para2_line.y - app.shell.active_scroll();
            assert!(
                para2_line.y > para2_y_before + 80.0,
                "second paragraph must be pushed down by view zone"
            );
            assert!(
                para2_screen_top >= card_rect.bottom + 4.0,
                "second paragraph top ({para2_screen_top}) must sit strictly below card bottom ({})",
                card_rect.bottom
            );

            // Clicking the pushed-down second paragraph must place the caret inside paragraph 2
            let click_x = card_rect.left + 24.0;
            let click_y = para2_screen_top + para2_line.height * 0.5;
            app.on_click(click_x, click_y);
            app.end_drag_at(click_x, click_y);
            let cursor = app.shell.active().unwrap().buffer().unwrap().cursor();
            assert!(
                cursor > para1_end,
                "clicking pushed-down second paragraph placed cursor at {cursor}, expected > {para1_end}"
            );
        });
    }

    #[test]
    fn inline_diff_wheel_scrolls_20_plus_line_suggestion_without_scrolling_outer_document() {
        let mut long_doc = String::from("首段待改写文字。\n\n");
        for i in 1..=60 {
            long_doc.push_str(&format!("下文第 {i} 段背景材料。\n\n"));
        }
        with_editor(&long_doc, |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let path = app.active_file_path().unwrap();
            let end = "首段待改写文字。".len();
            let long_rewrite = (1..=25)
                .map(|i| format!("AI 深度扩写第 {i} 行内容"))
                .collect::<Vec<_>>()
                .join("\n");
            app.open_inline_diff_from_selection_ai(
                path,
                0..end,
                "首段待改写文字。".into(),
                long_rewrite,
                "扩写".into(),
                false,
            );
            app.paint(HWND::default()).unwrap();

            let slot = app.inline_diff.as_ref().unwrap().card_slots[0];
            assert!(slot.max_scroll > 200.0);
            assert_eq!(app.shell.active_scroll(), 0.0);

            let cx = (slot.card_rect.left + slot.card_rect.right) * 0.5;
            let cy = (slot.card_rect.top + slot.card_rect.bottom) * 0.5;
            app.on_wheel(cx, cy, -120 * 4);
            app.paint(HWND::default()).unwrap();

            let card_scroll = app.inline_diff.as_ref().unwrap().hunks[0].scroll;
            assert!(
                card_scroll > 0.0,
                "wheel over >12-line inline diff card must scroll card body"
            );
            assert_eq!(
                app.shell.active_scroll(),
                0.0,
                "wheel inside scrollable inline diff card must not jump outer document"
            );
        });
    }

    #[test]
    fn inline_diff_accept_creates_mandatory_document_backup_and_syncs_chat_card_and_inbox() {
        let original = "第一行旧标题\n\n正文保持不变。\n";
        with_editor(original, |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let root = app.shell.workspace().unwrap().root.clone();
            let path = app.active_file_path().unwrap();
            let inbox = AgentInboxService::new(&root);
            let operation = serde_json::json!({
                "id": "range-op-sync",
                "kind": "block-edit",
                "path": path.to_string_lossy(),
                "title": "润色首行",
                "summary": "更新首行标题",
                "status": "pending",
                "documentEdit": {
                    "id": "doc-edit-sync",
                    "path": "note.md",
                    "startLine": 1,
                    "endLine": 1,
                    "originalHash": "h-orig",
                    "oldText": "第一行旧标题",
                    "newText": "第一行新标题（已审阅通过）",
                    "summary": "更新首行标题",
                    "status": "pending"
                }
            });
            let entry = inbox.add(operation, None, Some("AI 助手")).unwrap();
            let entry_id = entry.id().to_owned();

            app.ai_new_session();
            let mut card = entry.to_value()["operation"].clone();
            card["inboxId"] = serde_json::json!(&entry_id);
            let transcript = vec![mochi_core::ai::AiMessage::tool_result(
                "call-inline-sync",
                "document_propose_range_edit",
                &serde_json::json!({
                    "ok": true,
                    "data": {
                        "status": "pending",
                        "count": 1,
                        "pendingFileOperations": [card]
                    }
                })
                .to_string(),
            )];
            assert_eq!(app.ai_append_pending_cards(&transcript), 1);

            assert!(app.open_inline_diff_for_range_proposals(
                &path,
                std::slice::from_ref(&entry),
                original,
            ));
            app.paint(HWND::default()).unwrap();

            // Press Tab (key = 9) or click Accept(0)
            assert!(app.handle_inline_diff_key(9));
            app.paint(HWND::default()).unwrap();

            // 1. Pre-edit snapshot must exist in .mochi/document-backups
            let backup_svc =
                mochi_core::document_backup::DocumentBackupService::new(&root).unwrap();
            let backups = backup_svc.list(&path).unwrap();
            assert_eq!(
                backups.len(),
                1,
                "mandatory pre-edit backup must be created"
            );
            assert_eq!(
                backup_svc.read_text(&path, &backups[0].id).unwrap(),
                original
            );

            // 2. Buffer and disk must both reflect the accepted change
            let expected_after = "第一行新标题（已审阅通过）\n\n正文保持不变。\n";
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().text(),
                expected_after
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected_after);

            // 3. Both AgentInboxService and AI chat pending card must be synced to "applied"
            assert!(inbox.list_pending().is_empty());
            let chat_status = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .find_map(|m| m.get("pendingFileOperation"))
                .and_then(|op| op.get("status"))
                .and_then(|s| s.as_str());
            assert_eq!(chat_status, Some("applied"));
        });
    }

    #[test]
    fn editing_above_inline_diff_rebases_range_while_editing_inside_target_refuses_corrupt_accept()
    {
        let original = "前置段落。\n\n待润色原句。\n\n尾部段落。\n";
        with_editor(original, |app| {
            let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let root = app.shell.workspace().unwrap().root.clone();
            let path = app.active_file_path().unwrap();
            let inbox = AgentInboxService::new(&root);
            let make_entry = |id: &str| {
                let operation = serde_json::json!({
                    "id": id,
                    "kind": "block-edit",
                    "path": path.to_string_lossy(),
                    "title": "润色中间句",
                    "summary": "更新中间句",
                    "status": "pending",
                    "documentEdit": {
                        "id": format!("doc-{id}"),
                        "path": "note.md",
                        "startLine": 3,
                        "endLine": 3,
                        "originalHash": "h-orig",
                        "oldText": "待润色原句。",
                        "newText": "已润色新句。",
                        "summary": "更新中间句",
                        "status": "pending"
                    }
                });
                inbox.add(operation, None, Some("AI 助手")).unwrap()
            };

            let entry = make_entry("rebase-ok");
            assert!(app.open_inline_diff_for_range_proposals(
                &path,
                std::slice::from_ref(&entry),
                original,
            ));
            let initial_range = app.inline_diff.as_ref().unwrap().hunks[0].range.clone();

            // 1. User types extra lines ABOVE the pending hunk -> live rebase shifts range cleanly.
            let prefix_insert = "新插入第一行\n新插入第二行\n";
            {
                let buffer = app.shell.active_mut().unwrap().buffer_mut().unwrap();
                buffer.set_cursor(0, false);
                buffer.insert(prefix_insert);
            }
            app.after_edit(true);
            let rebased_range = app.inline_diff.as_ref().unwrap().hunks[0].range.clone();
            assert_eq!(
                rebased_range,
                initial_range.start + prefix_insert.len()..initial_range.end + prefix_insert.len()
            );

            // Accepting via Tab replaces the exact rebased target without corrupting surrounding text.
            assert!(app.handle_inline_diff_key(9));
            let after_rebased_accept = app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .to_owned();
            assert_eq!(
                after_rebased_accept,
                "新插入第一行\n新插入第二行\n前置段落。\n\n已润色新句。\n\n尾部段落。\n"
            );

            // 2. Re-open a proposal on the new sentence, then mutate INSIDE the target range ->
            // Accept must refuse to splice corrupt bytes and leave buffer untouched.
            let op2 = serde_json::json!({
                "id": "rebase-conflict",
                "kind": "block-edit",
                "path": path.to_string_lossy(),
                "title": "二次润色",
                "summary": "二次更新",
                "status": "pending",
                "documentEdit": {
                    "id": "doc-rebase-conflict",
                    "path": "note.md",
                    "startLine": 5,
                    "endLine": 5,
                    "originalHash": "h-orig-2",
                    "oldText": "已润色新句。",
                    "newText": "第三次改写。",
                    "summary": "二次更新",
                    "status": "pending"
                }
            });
            let entry2 = inbox.add(op2, None, Some("AI 助手")).unwrap();
            assert!(app.open_inline_diff_for_range_proposals(
                &path,
                std::slice::from_ref(&entry2),
                &after_rebased_accept,
            ));
            let target_pos = after_rebased_accept.find("已润色新句。").unwrap();
            {
                let buffer = app.shell.active_mut().unwrap().buffer_mut().unwrap();
                buffer.replace_range(
                    target_pos..target_pos + "已润色新句。".len(),
                    "用户手动改成了别的句子。",
                );
            }
            app.after_edit(true);
            let manual_text = app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .to_owned();
            assert!(app.handle_inline_diff_key(9));
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().text(),
                manual_text,
                "conflicting inline diff accept must never overwrite modified target bytes"
            );
            assert!(
                app.inline_diff.is_some(),
                "unapplied conflicting hunk stays open for user inspection or rejection"
            );
        });
    }
}
