//! AI 记忆库整页视图的数据加载、筛选、新建/编辑与交互分派。
use super::*;
use crate::ui::ai_memory::{self, MemoryEditor, MemoryPageItem};
use mochi_core::memory::{MemoryKind, MemoryScope, MemoryStore, MemoryWriteInput};

fn format_updated_at(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

impl App {
    pub(super) fn ai_memory_active(&self) -> bool {
        self.state.view == WorkspaceView::AiMemory
    }

    pub(super) fn open_ai_memory_page(&mut self) {
        if self.state.view != WorkspaceView::AiMemory {
            self.memory_page.return_view = self.state.view;
        }
        self.ai.panel.show_memory_drawer = false;
        self.ai.panel.show_conversations = false;
        self.ai.panel.show_gear = false;
        self.state.view = WorkspaceView::AiMemory;
        self.focus = Focus::Main;
        self.refresh_ai_memory_page();
        self.invalidate_main();
    }

    pub(super) fn ensure_ai_memory_loaded(&mut self) {
        if !self.memory_page.loaded {
            self.refresh_ai_memory_page();
        }
    }

    fn active_memory_scope_refs(&self) -> (Option<String>, Option<String>) {
        let Some(ws) = self.shell.workspace() else {
            return (None, None);
        };
        let active_doc_rel = self.active_file_path().and_then(|p| {
            p.strip_prefix(&ws.root)
                .ok()
                .map(mochi_core::paths::forward_slash_path)
        });
        let active_lib_rel = self.active_file_path().and_then(|p| {
            ws.libraries
                .iter()
                .find(|lib| p.starts_with(&lib.path))
                .and_then(|lib| Path::new(&lib.path).strip_prefix(&ws.root).ok())
                .map(mochi_core::paths::forward_slash_path)
        });
        (active_lib_rel, active_doc_rel)
    }

    pub(super) fn refresh_ai_memory_page(&mut self) {
        self.memory_page.loaded = true;
        let Some(ws) = self.shell.workspace() else {
            self.memory_page.items.clear();
            self.memory_page.counts = [0; 4];
            self.memory_page.active_context_hint.clear();
            return;
        };
        let root = ws.root.clone();
        let (active_lib_rel, active_doc_rel) = self.active_memory_scope_refs();
        self.memory_page.active_context_hint = match self.memory_page.scope {
            2 => active_lib_rel
                .as_deref()
                .map(|r| {
                    mochi_i18n::message(
                        "ui.ai_memory.context.active_library",
                        &[("path", r.to_owned())],
                    )
                })
                .unwrap_or_else(|| {
                    mochi_i18n::text("ui.ai_memory.context.all_libraries").to_owned()
                }),
            3 => active_doc_rel
                .as_deref()
                .map(|r| {
                    mochi_i18n::message(
                        "ui.ai_memory.context.active_document",
                        &[("path", r.to_owned())],
                    )
                })
                .unwrap_or_else(|| {
                    mochi_i18n::text("ui.ai_memory.context.all_documents").to_owned()
                }),
            _ => String::new(),
        };

        let Ok(store) = MemoryStore::open(&root) else {
            self.memory_page.items.clear();
            self.memory_page.counts = [0; 4];
            return;
        };
        let Ok(records) = store.list(Some(500)) else {
            self.memory_page.items.clear();
            self.memory_page.counts = [0; 4];
            return;
        };

        let mut counts = [0usize; 4];
        counts[0] = records.len();
        for rec in &records {
            match rec.scope {
                MemoryScope::Global => counts[1] += 1,
                MemoryScope::Library => {
                    if active_lib_rel
                        .as_deref()
                        .is_none_or(|lib| rec.scope_ref.as_deref() == Some(lib))
                    {
                        counts[2] += 1;
                    }
                }
                MemoryScope::Document => {
                    if active_doc_rel
                        .as_deref()
                        .is_none_or(|doc| rec.scope_ref.as_deref() == Some(doc))
                    {
                        counts[3] += 1;
                    }
                }
            }
        }
        self.memory_page.counts = counts;

        let needle = self.memory_page.query.text().trim().to_lowercase();
        let scope_filter = self.memory_page.scope;
        self.memory_page.items = records
            .into_iter()
            .filter(|rec| match scope_filter {
                1 => rec.scope == MemoryScope::Global,
                2 => {
                    rec.scope == MemoryScope::Library
                        && active_lib_rel
                            .as_deref()
                            .is_none_or(|lib| rec.scope_ref.as_deref() == Some(lib))
                }
                3 => {
                    rec.scope == MemoryScope::Document
                        && active_doc_rel
                            .as_deref()
                            .is_none_or(|doc| rec.scope_ref.as_deref() == Some(doc))
                }
                _ => true,
            })
            .filter(|rec| {
                if needle.is_empty() {
                    return true;
                }
                rec.title.to_lowercase().contains(&needle)
                    || rec.content.to_lowercase().contains(&needle)
                    || rec
                        .scope_ref
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(&needle))
                    || rec.tags.iter().any(|t| t.to_lowercase().contains(&needle))
            })
            .map(|rec| MemoryPageItem {
                id: rec.id,
                pinned: rec.kind == MemoryKind::Pinned,
                scope_label: match rec.scope {
                    MemoryScope::Global => {
                        mochi_i18n::text("ui.ai_memory.scope.short.global").to_owned()
                    }
                    MemoryScope::Library => {
                        mochi_i18n::text("ui.ai_memory.scope.short.library").to_owned()
                    }
                    MemoryScope::Document => {
                        mochi_i18n::text("ui.ai_memory.scope.short.document").to_owned()
                    }
                },
                scope: rec.scope,
                scope_ref: rec.scope_ref,
                title: rec.title,
                content: rec.content,
                updated_label: format_updated_at(rec.updated_at),
                hits: rec.hits,
            })
            .collect();
    }

    pub(super) fn set_ai_memory_page_scope(&mut self, scope: usize) {
        self.memory_page.scope = scope.min(ai_memory::SCOPE_COUNT.saturating_sub(1));
        self.memory_page.scroll = 0.0;
        self.refresh_ai_memory_page();
        self.invalidate_main();
    }

    pub(super) fn start_new_ai_memory_entry(&mut self) {
        let default_scope = match self.memory_page.scope {
            2 => MemoryScope::Library,
            3 => MemoryScope::Document,
            _ => MemoryScope::Global,
        };
        self.memory_page.editor = Some(MemoryEditor::new_entry(default_scope));
        self.memory_page.scroll = 0.0;
        self.focus = Focus::AiMemoryTitle;
        self.invalidate_main();
    }

    pub(super) fn start_edit_ai_memory_page(&mut self, idx: usize) {
        let Some(item) = self.memory_page.items.get(idx).cloned() else {
            return;
        };
        self.memory_page.editor = Some(MemoryEditor::from_item(&item));
        self.memory_page.scroll = 0.0;
        self.focus = Focus::AiMemoryEdit;
        self.invalidate_main();
    }

    pub(super) fn save_ai_memory_page_editor(&mut self) {
        let Some(editor) = self.memory_page.editor.take() else {
            return;
        };
        let content = editor.content.text().trim().to_owned();
        if content.is_empty() {
            if matches!(self.focus, Focus::AiMemoryEdit | Focus::AiMemoryTitle) {
                self.focus = Focus::Main;
            }
            return;
        }
        let mut title = editor.title.text().trim().to_owned();
        if title.is_empty() {
            title = mochi_core::text_util::truncate_chars(
                content
                    .lines()
                    .next()
                    .unwrap_or_else(|| mochi_i18n::text("ui.ai_memory.untitled")),
                28,
            )
            .to_owned();
        }
        let (active_lib_rel, active_doc_rel) = self.active_memory_scope_refs();
        let scope_ref = match editor.scope {
            MemoryScope::Global => None,
            MemoryScope::Library => active_lib_rel,
            MemoryScope::Document => active_doc_rel,
        };
        let kind = if editor.pinned {
            MemoryKind::Pinned
        } else {
            MemoryKind::Fact
        };

        if let Some(root) = self.shell.workspace().map(|w| w.root.clone()) {
            if let Ok(store) = MemoryStore::open(&root) {
                if let Some(id) = editor.id {
                    let prev_ref = self
                        .memory_page
                        .items
                        .iter()
                        .find(|m| m.id == id && m.scope == editor.scope)
                        .and_then(|m| m.scope_ref.clone());
                    let final_ref = scope_ref.or(prev_ref);
                    let _ = store.update_record(
                        &id,
                        kind,
                        editor.scope,
                        final_ref.as_deref(),
                        &title,
                        &content,
                    );
                } else {
                    let _ = store.write(MemoryWriteInput {
                        kind: Some(kind),
                        scope: Some(editor.scope),
                        scope_ref,
                        title,
                        content,
                        tags: Vec::new(),
                        session_id: self.ai.panel.active.as_ref().map(|s| s.id.clone()),
                        upsert: Some(false),
                    });
                }
            }
        }
        if matches!(self.focus, Focus::AiMemoryEdit | Focus::AiMemoryTitle) {
            self.focus = Focus::Main;
        }
        self.refresh_ai_memory_page();
        self.invalidate_main();
    }

    pub(super) fn cancel_ai_memory_page_editor(&mut self) {
        self.memory_page.editor = None;
        if matches!(self.focus, Focus::AiMemoryEdit | Focus::AiMemoryTitle) {
            self.focus = Focus::Main;
        }
        self.invalidate_main();
    }

    pub(super) fn toggle_pin_ai_memory_page(&mut self, idx: usize) {
        let Some(item) = self.memory_page.items.get(idx).cloned() else {
            return;
        };
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return;
        };
        if let Ok(store) = MemoryStore::open(&root) {
            let next_kind = if item.pinned {
                MemoryKind::Fact
            } else {
                MemoryKind::Pinned
            };
            let _ = store.update_entry(&item.id, next_kind, &item.content);
        }
        self.refresh_ai_memory_page();
        self.invalidate_main();
    }

    pub(super) fn delete_ai_memory_page(&mut self, idx: usize) {
        let Some(item) = self.memory_page.items.get(idx).cloned() else {
            return;
        };
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return;
        };
        if let Ok(store) = MemoryStore::open(&root) {
            let _ = store.delete(&item.id);
        }
        self.refresh_ai_memory_page();
        self.invalidate_main();
    }

    pub(super) fn on_ai_memory_click(&mut self, x: f32, y: f32) {
        if let Some(hit) = self.memory_page.nav_layout.hit(x, y) {
            match hit {
                ai_memory::NavHit::Back => {
                    let target = if self.memory_page.return_view == WorkspaceView::AiMemory {
                        WorkspaceView::MochiAi
                    } else {
                        self.memory_page.return_view
                    };
                    self.state.view = target;
                    self.focus = Focus::Main;
                    self.invalidate_main();
                }
                ai_memory::NavHit::Scope(s) => self.set_ai_memory_page_scope(s),
            }
            return;
        }

        match self.memory_page.layout.hit(x, y) {
            Some(ai_memory::Hit::Refresh) => {
                self.refresh_ai_memory_page();
                self.invalidate_main();
            }
            Some(ai_memory::Hit::New) => self.start_new_ai_memory_entry(),
            Some(ai_memory::Hit::Query) => {
                self.focus = Focus::AiMemoryQuery;
                if let Some(r) = self.memory_page.layout.query_rect {
                    self.memory_page
                        .query
                        .click(x - r.left - 32.0, shift_down());
                }
            }
            Some(ai_memory::Hit::QueryClear) => {
                self.memory_page.query.clear();
                self.memory_page.scroll = 0.0;
                self.refresh_ai_memory_page();
                self.invalidate_main();
            }
            Some(ai_memory::Hit::ScopeCard(s)) => self.set_ai_memory_page_scope(s),
            Some(ai_memory::Hit::EditScope(idx)) => {
                if let Some(ed) = self.memory_page.editor.as_mut() {
                    ed.scope = match idx {
                        1 => MemoryScope::Library,
                        2 => MemoryScope::Document,
                        _ => MemoryScope::Global,
                    };
                }
                self.invalidate_main();
            }
            Some(ai_memory::Hit::EditPin) => {
                if let Some(ed) = self.memory_page.editor.as_mut() {
                    ed.pinned = !ed.pinned;
                }
                self.invalidate_main();
            }
            Some(ai_memory::Hit::EditTitle) => {
                self.focus = Focus::AiMemoryTitle;
                if let (Some(ed), Some(r)) = (
                    self.memory_page.editor.as_mut(),
                    self.memory_page.layout.editor_title_rect,
                ) {
                    ed.title.click(x - r.left - 12.0, shift_down());
                }
            }
            Some(ai_memory::Hit::EditContent) => {
                self.focus = Focus::AiMemoryEdit;
                if let (Some(ed), Some(r)) = (
                    self.memory_page.editor.as_mut(),
                    self.memory_page.layout.editor_content_rect,
                ) {
                    ed.content.multiline_click(r, x, y);
                }
            }
            Some(ai_memory::Hit::EditSave) => self.save_ai_memory_page_editor(),
            Some(ai_memory::Hit::EditCancel) => self.cancel_ai_memory_page_editor(),
            Some(ai_memory::Hit::Pin(idx)) => self.toggle_pin_ai_memory_page(idx),
            Some(ai_memory::Hit::Edit(idx)) => self.start_edit_ai_memory_page(idx),
            Some(ai_memory::Hit::Delete(idx)) => self.delete_ai_memory_page(idx),
            Some(ai_memory::Hit::Blank) | None => {
                if matches!(
                    self.focus,
                    Focus::AiMemoryQuery | Focus::AiMemoryTitle | Focus::AiMemoryEdit
                ) {
                    self.focus = Focus::Main;
                }
            }
        }
    }

    pub(super) fn paint_ai_memory(&mut self, area: Rect, p: &Palette) {
        self.ensure_ai_memory_loaded();
        let has_query = !self.memory_page.query.text().is_empty();
        let mut lay = ai_memory::layout(
            area,
            &self.memory_page.items,
            has_query,
            self.memory_page.editor.as_ref(),
            self.memory_page.scroll,
        );
        let max = lay.max_scroll();
        if self.memory_page.scroll > max {
            self.memory_page.scroll = max;
            lay = ai_memory::layout(
                area,
                &self.memory_page.items,
                has_query,
                self.memory_page.editor.as_ref(),
                max,
            );
        }
        let model = ai_memory::Model {
            scope: self.memory_page.scope,
            counts: &self.memory_page.counts,
            items: &self.memory_page.items,
            active_context_hint: &self.memory_page.active_context_hint,
            hover: self.memory_page.hover,
            query_focused: self.focus == Focus::AiMemoryQuery,
            title_focused: self.focus == Focus::AiMemoryTitle,
            content_focused: self.focus == Focus::AiMemoryEdit,
        };
        ai_memory::paint(
            &mut self.list,
            area,
            &lay,
            &mut self.memory_page.query,
            self.memory_page.editor.as_mut(),
            &model,
            self.memory_page.scroll,
            p,
        );
        self.memory_page.layout = lay;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_toggle_opens_full_page_view_and_supports_crud_and_back() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().join("mem-page-ws");
        std::fs::create_dir_all(&root).unwrap();

        let mut app = App::with_settings(settings).unwrap();
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        app.state.view = WorkspaceView::MochiAi;

        app.open_ai_memory_page();
        assert_eq!(app.state.view, WorkspaceView::AiMemory);
        assert!(!app.ai.panel.show_memory_drawer);

        app.start_new_ai_memory_entry();
        {
            let ed = app.memory_page.editor.as_mut().unwrap();
            ed.title.set_text("偏好紧凑排版");
            ed.content.set_text("标题与列表之间不留多余空行。");
            ed.pinned = true;
        }
        app.save_ai_memory_page_editor();
        assert!(app.memory_page.editor.is_none());
        assert_eq!(app.memory_page.counts[0], 1);
        assert_eq!(app.memory_page.items.len(), 1);
        assert_eq!(app.memory_page.items[0].title, "偏好紧凑排版");
        assert!(app.memory_page.items[0].pinned);

        app.start_edit_ai_memory_page(0);
        {
            let ed = app.memory_page.editor.as_mut().unwrap();
            ed.content.set_text("更新后的记忆正文。");
        }
        app.save_ai_memory_page_editor();
        assert_eq!(app.memory_page.items[0].content, "更新后的记忆正文。");

        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        let back_rect = app
            .memory_page
            .nav_layout
            .entries
            .iter()
            .find(|(_, hit)| *hit == ai_memory::NavHit::Back)
            .unwrap()
            .0;
        app.on_ai_memory_click(back_rect.left + 8.0, back_rect.top + 8.0);
        assert_eq!(app.state.view, WorkspaceView::MochiAi);

        app.open_ai_memory_page();
        app.delete_ai_memory_page(0);
        assert_eq!(app.memory_page.counts[0], 0);

        drop(app);
    }
}
