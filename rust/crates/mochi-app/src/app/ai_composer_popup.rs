//! AI 输入框 `@` 引用候选、`/` 命令技能弹层与内联记忆抽屉交互。
use mochi_core::paths::path_key as mention_path_key;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use mochi_core::ai::agent_config::skill_catalog;
use mochi_core::memory::{MemoryKind, MemoryScope, MemoryStore};
use serde_json::json;

use crate::app::state::Focus;
use crate::app::App;
use crate::ui::assistant::{
    self, context, ComposerItemKind, ComposerPopupItem, ComposerPopupMode, MemoryDrawerItem,
};
use crate::ui::widgets::TextField;

fn floor_char_boundary_str(s: &str, index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    let mut i = index;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn mention_anchor_name(kind: &ComposerItemKind) -> Option<String> {
    match kind {
        ComposerItemKind::Selection => {
            Some(mochi_i18n::text("app.ai_composer.anchor.selection").to_owned())
        }
        ComposerItemKind::TodaySchedule => {
            Some(mochi_i18n::text("app.ai_composer.anchor.today_schedule").to_owned())
        }
        ComposerItemKind::Document(path) | ComposerItemKind::BaseTable(path) => {
            let name = path
                .file_stem()
                .or_else(|| path.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            Some(name)
        }
        ComposerItemKind::Folder(path) => {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            Some(name)
        }
        ComposerItemKind::Skill { .. } | ComposerItemKind::Command(_) => None,
    }
}

impl App {
    pub(super) fn update_ai_composer_popup(&mut self) {
        let text = self.ai.panel.input.text().to_owned();
        let cursor = floor_char_boundary_str(&text, self.ai.panel.input.buffer.cursor());
        let before = &text[..cursor];
        let Some((mode, start, query)) = detect_composer_trigger(before) else {
            self.ai.panel.composer_popup.close();
            return;
        };
        let items = match mode {
            ComposerPopupMode::Mention => self.build_mention_items(&query),
            ComposerPopupMode::Slash => build_slash_items(&query),
            ComposerPopupMode::None => Vec::new(),
        };
        let mode_or_query_changed = self.ai.panel.composer_popup.mode != mode
            || self.ai.panel.composer_popup.query != query;
        self.ai.panel.composer_popup.mode = mode;
        self.ai.panel.composer_popup.trigger_start = start;
        self.ai.panel.composer_popup.query = query;
        self.ai.panel.composer_popup.items = items;
        if self.ai.panel.composer_popup.items.is_empty() {
            self.ai.panel.composer_popup.selected = 0;
            self.ai.panel.composer_popup.scroll = 0.0;
        } else {
            if mode_or_query_changed {
                self.ai.panel.composer_popup.selected = 0;
                self.ai.panel.composer_popup.scroll = 0.0;
            } else {
                self.ai.panel.composer_popup.selected = self
                    .ai
                    .panel
                    .composer_popup
                    .selected
                    .min(self.ai.panel.composer_popup.items.len() - 1);
            }
            let view_h = self
                .ai
                .layout
                .composer_popup_viewport
                .map(|r| r.height())
                .unwrap_or(0.0);
            self.ai.panel.composer_popup.ensure_selected_visible(view_h);
        }
    }

    pub(super) fn handle_ai_composer_popup_key(&mut self, key: u16) -> bool {
        if !self.ai.panel.composer_popup.is_open()
            || self.ai.panel.input.buffer.composition().is_some()
        {
            return false;
        }
        let len = self.ai.panel.composer_popup.items.len();
        let view_h = self
            .ai
            .layout
            .composer_popup_viewport
            .map(|r| r.height())
            .unwrap_or(0.0);
        match key {
            0x26 => {
                // Up
                if let Some(assistant::Hit::ComposerPopupItem(idx)) = self.ai.panel.hover_hit.take()
                {
                    if idx < len {
                        self.ai.panel.composer_popup.selected = idx;
                    }
                }
                self.ai.panel.composer_popup.selected =
                    self.ai.panel.composer_popup.selected.saturating_sub(1);
                self.ai.panel.composer_popup.ensure_selected_visible(view_h);
                true
            }
            0x28 => {
                // Down
                if let Some(assistant::Hit::ComposerPopupItem(idx)) = self.ai.panel.hover_hit.take()
                {
                    if idx < len {
                        self.ai.panel.composer_popup.selected = idx;
                    }
                }
                if self.ai.panel.composer_popup.selected + 1 < len {
                    self.ai.panel.composer_popup.selected += 1;
                }
                self.ai.panel.composer_popup.ensure_selected_visible(view_h);
                true
            }
            9 | 13 => {
                // Tab / Enter
                if let Some(assistant::Hit::ComposerPopupItem(idx)) = self.ai.panel.hover_hit {
                    if idx < len {
                        self.ai.panel.composer_popup.selected = idx;
                    }
                }
                let idx = self.ai.panel.composer_popup.selected;
                self.apply_ai_composer_popup_item(idx);
                true
            }
            27 => {
                // Esc
                self.ai.panel.composer_popup.close();
                true
            }
            _ => false,
        }
    }

    pub(super) fn apply_ai_composer_popup_item(&mut self, index: usize) {
        let Some(item) = self.ai.panel.composer_popup.items.get(index).cloned() else {
            return;
        };
        let full = self.ai.panel.input.text().to_owned();
        let cursor = floor_char_boundary_str(&full, self.ai.panel.input.buffer.cursor());
        let start =
            floor_char_boundary_str(&full, self.ai.panel.composer_popup.trigger_start).min(cursor);
        self.ai.panel.composer_popup.close();

        self.ai.panel.input.buffer.cancel_composition();
        // 使用 `buffer.replace_range` 原地替换，既保留撤销栈（Ctrl+Z），又不破坏输入法 buffer.identity 所有权。
        if let Some(anchor_name) = mention_anchor_name(&item.kind) {
            let anchor = format!("[@{anchor_name}]");
            self.ai
                .panel
                .input
                .buffer
                .replace_range(start..cursor, &anchor);
        } else {
            match &item.kind {
                ComposerItemKind::Skill { name, .. } => {
                    let mut stripped = String::with_capacity(full.len());
                    stripped.push_str(&full[..start]);
                    stripped.push_str(&full[cursor..]);
                    let prefix = mochi_i18n::message(
                        "app.ai_composer.skill_prefix",
                        &[("name", name.clone())],
                    );
                    let trimmed = stripped.trim_start();
                    let next = if trimmed.starts_with(&prefix) {
                        trimmed.to_owned()
                    } else {
                        format!("{prefix}{trimmed}")
                    };
                    self.ai
                        .panel
                        .input
                        .buffer
                        .replace_range(0..full.len(), &next);
                }
                ComposerItemKind::Command(_) => {
                    self.ai.panel.input.buffer.replace_range(start..cursor, "");
                }
                _ => {}
            }
        }

        match item.kind {
            ComposerItemKind::Selection => {
                if let Some(sel) = self.ai_current_selection() {
                    context::add_pending_selection(&mut self.ai.panel.pending_selections, sel);
                }
            }
            ComposerItemKind::TodaySchedule => {
                let today_note = self.build_today_schedule_context();
                context::add_pending_selection(
                    &mut self.ai.panel.pending_selections,
                    json!({
                        "path": "inkcove://agenda/today",
                        "title": mochi_i18n::text("app.ai_composer.anchor.today_schedule"),
                        "startLine": 1,
                        "endLine": 1,
                        "text": today_note,
                    }),
                );
            }
            ComposerItemKind::Document(path) | ComposerItemKind::BaseTable(path) => {
                self.add_ai_attachments(vec![path]);
            }
            ComposerItemKind::Folder(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned());
                let path_str = path.to_string_lossy().into_owned();
                context::add_pending_selection(
                    &mut self.ai.panel.pending_selections,
                    json!({
                        "path": path_str,
                        "title": mochi_i18n::message(
                            "app.ai_composer.folder_title",
                            &[("name", name)],
                        ),
                        "startLine": 1,
                        "endLine": 1,
                        "text": mochi_i18n::message(
                            "app.ai_composer.folder_ref_text",
                            &[("path", path.to_string_lossy().into_owned())],
                        ),
                    }),
                );
            }
            ComposerItemKind::Skill { .. } => {}
            ComposerItemKind::Command(cmd) => match cmd {
                "/voice" => self.toggle_voice_input(),
                "/new" => self.ai_new_session(),
                "/clear" => self.ai_ask_clear_session(),
                _ => {}
            },
        }
        self.invalidate_main();
    }

    fn build_today_schedule_context(&self) -> String {
        let Some(root) = self.shell.workspace().map(|w| w.root.as_path()) else {
            return mochi_i18n::text("app.ai_composer.schedule.no_workspace").to_owned();
        };
        let mut lines = Vec::new();
        let store = mochi_core::agenda::AgendaStore::new(root);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if let Ok(state) = store.load() {
            for entry in state
                .entries
                .iter()
                .filter(|e| e.start.starts_with(&today))
                .take(12)
            {
                let time = entry.start.split('T').nth(1).unwrap_or(&entry.start);
                lines.push(format!("- [{time}] {}", entry.title));
            }
            for task in state
                .tasks
                .iter()
                .filter(|t| t.status != mochi_core::agenda::TaskStatus::Done)
                .take(8)
            {
                lines.push(mochi_i18n::message(
                    "app.ai_composer.schedule.todo_item",
                    &[("title", task.title.clone())],
                ));
            }
        }
        if lines.is_empty() {
            mochi_i18n::message("app.ai_composer.schedule.empty_today", &[("today", today)])
        } else {
            mochi_i18n::message(
                "app.ai_composer.schedule.summary_today",
                &[("today", today), ("items", lines.join("\n"))],
            )
        }
    }

    pub(super) fn sync_ai_composer_popup_hover(&mut self) {
        if !self.ai.panel.composer_popup.is_open() {
            return;
        }
        if let Some(assistant::Hit::ComposerPopupItem(idx)) = self.ai.panel.hover_hit {
            if idx < self.ai.panel.composer_popup.items.len() {
                self.ai.panel.composer_popup.selected = idx;
            }
        }
    }

    fn build_mention_items(&self, query: &str) -> Vec<ComposerPopupItem> {
        let q = query.trim().to_lowercase();
        let mut out = Vec::new();

        if let Some(sel) = self.ai_current_selection() {
            let label = mochi_i18n::text("app.ai_composer.mention.selection").to_owned();
            if q.is_empty() || "当前选区 selection".contains(&q) {
                let preview = sel.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let preview = mochi_core::text_util::truncate_chars(preview, 28).to_owned();
                out.push(ComposerPopupItem {
                    kind: ComposerItemKind::Selection,
                    label,
                    detail: preview,
                });
            }
        }

        if q.is_empty() || "今日日程 schedule agenda today".contains(&q) {
            out.push(ComposerPopupItem {
                kind: ComposerItemKind::TodaySchedule,
                label: mochi_i18n::text("app.ai_composer.mention.today_schedule").to_owned(),
                detail: mochi_i18n::text("app.ai_composer.mention.today_schedule_detail")
                    .to_owned(),
            });
        }

        if let Some(ws) = self.shell.workspace() {
            let mut folders = Vec::new();
            let mut tables = Vec::new();
            let mut docs = Vec::new();
            let mut visited = HashSet::new();

            for lib in &ws.libraries {
                let lib_dir = if Path::new(&lib.path).is_absolute() {
                    PathBuf::from(&lib.path)
                } else {
                    ws.root.join(&lib.path)
                };
                collect_workspace_mentions(
                    &lib_dir,
                    &ws.root,
                    &q,
                    0,
                    &mut visited,
                    &mut folders,
                    &mut tables,
                    &mut docs,
                );
            }
            // Always scan root workspace files/folders (deduplicated via `visited`).
            collect_workspace_mentions(
                &ws.root,
                &ws.root,
                &q,
                0,
                &mut visited,
                &mut folders,
                &mut tables,
                &mut docs,
            );
            // Also scan external mapped folders configured in `.mochi/mapped-folders.json`.
            if let Ok(cfg) = mochi_core::mapped_folders::Service::new(&ws.root).load() {
                for mf in cfg.folders {
                    let src = PathBuf::from(&mf.source);
                    if !src.is_dir() {
                        continue;
                    }
                    let key = mention_path_key(&src);
                    if visited.insert(key) {
                        let name = if mf.name.trim().is_empty() {
                            src.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| mf.source.clone())
                        } else {
                            mf.name.clone()
                        };
                        let name_lower = name.to_lowercase();
                        let src_lower = mf.source.to_lowercase();
                        if folders.len() < 96
                            && (q.is_empty()
                                || name_lower.contains(&q)
                                || src_lower.contains(&q)
                                || "文件夹 folder".contains(&q))
                        {
                            folders.push(ComposerPopupItem {
                                kind: ComposerItemKind::Folder(src.clone()),
                                label: mochi_i18n::message(
                                    "app.ai_composer.mention.folder",
                                    &[("name", name)],
                                ),
                                detail: mf.source.clone(),
                            });
                        }
                    }
                    collect_workspace_mentions(
                        &src,
                        &src,
                        &q,
                        1,
                        &mut visited,
                        &mut folders,
                        &mut tables,
                        &mut docs,
                    );
                }
            }

            // Balanced slot allocation so Markdown notes are never starved out when many tables/folders exist.
            let cap = 12usize.saturating_sub(out.len());
            let mut tables_it = tables.into_iter();
            let mut folders_it = folders.into_iter();
            let mut docs_it = docs.into_iter();
            out.extend(tables_it.by_ref().take(3.min(cap)));
            let rem1 = 12usize.saturating_sub(out.len());
            out.extend(folders_it.by_ref().take(2.min(rem1)));
            let rem2 = 12usize.saturating_sub(out.len());
            out.extend(docs_it.by_ref().take(rem2));
            while out.len() < 12 {
                let before = out.len();
                if let Some(item) = docs_it
                    .next()
                    .or_else(|| tables_it.next())
                    .or_else(|| folders_it.next())
                {
                    out.push(item);
                }
                if out.len() == before {
                    break;
                }
            }
        }

        out.truncate(12);
        out
    }

    // ── AI 记忆抽屉 ──
    pub(super) fn toggle_ai_memory_drawer(&mut self) {
        self.ai.panel.show_memory_drawer = !self.ai.panel.show_memory_drawer;
        if self.ai.panel.show_memory_drawer {
            self.ai.panel.show_conversations = false;
            self.ai.panel.show_gear = false;
            self.ai.panel.memory_scroll = 0.0;
            self.refresh_ai_memory_drawer();
        } else {
            self.cancel_ai_memory_edit();
        }
    }

    pub(super) fn set_ai_memory_scope_filter(&mut self, scope: usize) {
        self.ai.panel.memory_scope_filter = scope;
        self.ai.panel.memory_scroll = 0.0;
        self.refresh_ai_memory_drawer();
    }

    pub(super) fn refresh_ai_memory_drawer(&mut self) {
        let Some(ws) = self.shell.workspace() else {
            self.ai.panel.memory_items.clear();
            return;
        };
        let Ok(store) = MemoryStore::open(&ws.root) else {
            self.ai.panel.memory_items.clear();
            return;
        };
        let Ok(records) = store.list(Some(200)) else {
            self.ai.panel.memory_items.clear();
            return;
        };
        let active_doc_rel = self
            .active_file_path()
            .and_then(|p| rel_path_within(&ws.root, &p));
        let active_lib_rel = self.active_file_path().and_then(|p| {
            ws.libraries.iter().find_map(|lib| {
                let lib_abs = if Path::new(&lib.path).is_absolute() {
                    PathBuf::from(&lib.path)
                } else {
                    ws.root.join(&lib.path)
                };
                mochi_core::paths::path_is_within(&lib_abs, &p)
                    .then(|| rel_path_within(&ws.root, &lib_abs))
                    .flatten()
            })
        });

        let filter = self.ai.panel.memory_scope_filter;
        self.ai.panel.memory_items = records
            .into_iter()
            .filter(|rec| match filter {
                1 => rec.scope == MemoryScope::Global,
                2 => {
                    rec.scope == MemoryScope::Library
                        && active_lib_rel.as_deref().is_none_or(|lib| {
                            rec.scope_ref
                                .as_deref()
                                .is_some_and(|sr| scope_refs_equal(sr, lib))
                        })
                }
                3 => {
                    rec.scope == MemoryScope::Document
                        && active_doc_rel.as_deref().is_none_or(|doc| {
                            rec.scope_ref
                                .as_deref()
                                .is_some_and(|sr| scope_refs_equal(sr, doc))
                        })
                }
                _ => true,
            })
            .map(|rec| MemoryDrawerItem {
                id: rec.id,
                pinned: rec.kind == MemoryKind::Pinned,
                scope: match rec.scope {
                    MemoryScope::Global => {
                        mochi_i18n::text("ui.assistant.overlays.scope.global").to_owned()
                    }
                    MemoryScope::Library => {
                        mochi_i18n::text("ui.assistant.overlays.scope.library").to_owned()
                    }
                    MemoryScope::Document => {
                        mochi_i18n::text("ui.assistant.overlays.scope.document").to_owned()
                    }
                },
                scope_ref: rec.scope_ref,
                title: rec.title,
                content: rec.content,
            })
            .collect();
    }

    pub(super) fn toggle_pin_ai_memory(&mut self, idx: usize) {
        let Some(item) = self.ai.panel.memory_items.get(idx).cloned() else {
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
        self.refresh_ai_memory_drawer();
    }

    pub(super) fn start_edit_ai_memory(&mut self, idx: usize) {
        let Some(item) = self.ai.panel.memory_items.get(idx).cloned() else {
            return;
        };
        let field = TextField::new(mochi_i18n::text("app.ai_composer.memory_edit_placeholder"))
            .multiline()
            .with_text(&item.content);
        self.ai.panel.memory_editing = Some((item.id, field));
        self.focus = Focus::AiMemoryEdit;
    }

    pub(super) fn save_edit_ai_memory(&mut self) {
        let Some((id, field)) = self.ai.panel.memory_editing.take() else {
            return;
        };
        let next = field.text().trim().to_owned();
        if !next.is_empty() {
            if let Some(root) = self.shell.workspace().map(|w| w.root.clone()) {
                if let Ok(store) = MemoryStore::open(&root) {
                    let pinned = self
                        .ai
                        .panel
                        .memory_items
                        .iter()
                        .find(|m| m.id == id)
                        .is_some_and(|m| m.pinned);
                    let kind = if pinned {
                        MemoryKind::Pinned
                    } else {
                        MemoryKind::Fact
                    };
                    let _ = store.update_entry(&id, kind, &next);
                }
            }
        }
        if self.focus == Focus::AiMemoryEdit {
            self.focus = Focus::AiInput;
        }
        self.refresh_ai_memory_drawer();
    }

    pub(super) fn cancel_ai_memory_edit(&mut self) {
        self.ai.panel.memory_editing = None;
        if self.focus == Focus::AiMemoryEdit {
            self.focus = Focus::AiInput;
        }
    }

    pub(super) fn delete_ai_memory(&mut self, idx: usize) {
        let Some(item) = self.ai.panel.memory_items.get(idx).cloned() else {
            return;
        };
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return;
        };
        if let Ok(store) = MemoryStore::open(&root) {
            let _ = store.delete(&item.id);
        }
        self.refresh_ai_memory_drawer();
    }
}

pub(super) fn detect_composer_trigger(
    before_cursor: &str,
) -> Option<(ComposerPopupMode, usize, String)> {
    // 仅在当前行内扫描，避免跨段落误匹配
    let line_start = before_cursor
        .char_indices()
        .rev()
        .find(|&(_, c)| c == '\n' || c == '\r')
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let line = &before_cursor[line_start..];

    // 1. 扫描当前行光标前最近的未闭合 `@`（支持中文无空格连写如 `帮我结合@周报`，
    //    排除邮箱 `a@b.com` 及已闭合的 `[@架构设计]` 语义锚点）
    if let Some((at_rel, _)) = line.char_indices().rev().find(|&(_, c)| c == '@') {
        let prev_char = line[..at_rel].chars().next_back();
        let email_or_anchor_prefix = prev_char.is_some_and(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-' | '@' | '[')
        });
        let query = &line[at_rel + '@'.len_utf8()..];
        let closed = query.chars().any(|c| {
            c.is_whitespace()
                || matches!(c, '[' | ']' | '，' | '。' | '；' | '！' | '？' | ',' | ';')
        });
        if !email_or_anchor_prefix && !closed {
            return Some((
                ComposerPopupMode::Mention,
                line_start + at_rel,
                query.to_owned(),
            ));
        }
    }

    // 2. 斜杠命令 `/...`：在行首或任意 Unicode 空白符（含全角空格 `\u{3000}`）后触发，
    //    严格使用 `i + c.len_utf8()` 保证多字节空白符绝不切片越界 Panic
    let token_start = line
        .char_indices()
        .rev()
        .find(|&(_, c)| c.is_whitespace())
        .map(|(i, c)| line_start + i + c.len_utf8())
        .unwrap_or(line_start);
    let token = &before_cursor[token_start..];
    if let Some(q) = token.strip_prefix('/') {
        if !q.contains('/') {
            return Some((ComposerPopupMode::Slash, token_start, q.to_owned()));
        }
    }
    None
}

pub(super) fn build_slash_items(query: &str) -> Vec<ComposerPopupItem> {
    let q = query.trim().to_lowercase();
    let mut items = Vec::new();
    for (cmd, desc) in [
        ("/voice", mochi_i18n::text("app.ai_composer.slash.voice")),
        ("/new", mochi_i18n::text("app.ai_composer.slash.new")),
        ("/clear", mochi_i18n::text("app.ai_composer.slash.clear")),
    ] {
        if q.is_empty() || cmd.contains(&q) || desc.to_lowercase().contains(&q) {
            items.push(ComposerPopupItem {
                kind: ComposerItemKind::Command(cmd),
                label: cmd.to_owned(),
                detail: desc.to_owned(),
            });
        }
    }
    for skill in skill_catalog::bundled_skills() {
        let matches = q.is_empty()
            || skill.name.to_lowercase().contains(&q)
            || skill
                .description
                .as_deref()
                .is_some_and(|d| d.to_lowercase().contains(&q))
            || skill.aliases.iter().any(|a| a.to_lowercase().contains(&q));
        if matches {
            items.push(ComposerPopupItem {
                kind: ComposerItemKind::Skill {
                    name: skill.name.clone(),
                    description: skill.description.clone().unwrap_or_default(),
                },
                label: format!("/{}", skill.name),
                detail: skill.description.unwrap_or_default(),
            });
        }
    }
    items.truncate(12);
    items
}

fn rel_path_within(root: &Path, target: &Path) -> Option<String> {
    if !mochi_core::paths::path_is_within(root, target) {
        return None;
    }
    let nr = mochi_core::paths::normalize_native_path(root);
    let nt = mochi_core::paths::normalize_native_path(target);
    let rc: Vec<_> = nr.components().collect();
    let tc: Vec<_> = nt.components().collect();
    if tc.len() < rc.len() {
        return None;
    }
    let mut rel = PathBuf::new();
    for comp in &tc[rc.len()..] {
        rel.push(comp.as_os_str());
    }
    let slash = mochi_core::paths::to_forward_slashes(&rel.to_string_lossy());
    let clean = slash.trim_start_matches('/');
    (!clean.is_empty()).then(|| clean.to_owned())
}

fn scope_refs_equal(a: &str, b: &str) -> bool {
    let na = mochi_core::paths::to_forward_slashes(a);
    let nb = mochi_core::paths::to_forward_slashes(b);
    let ca = na.trim_matches('/');
    let cb = nb.trim_matches('/');
    if cfg!(windows) {
        ca.eq_ignore_ascii_case(cb)
    } else {
        ca == cb
    }
}

fn collect_workspace_mentions(
    dir: &Path,
    root: &Path,
    query: &str,
    depth: usize,
    visited: &mut HashSet<String>,
    folders: &mut Vec<ComposerPopupItem>,
    tables: &mut Vec<ComposerPopupItem>,
    docs: &mut Vec<ComposerPopupItem>,
) {
    if depth > 5 || (folders.len() >= 96 && tables.len() >= 96 && docs.len() >= 96) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let key = mention_path_key(&path);
        let is_new = visited.insert(key);
        let rel = rel_path_within(root, &path).unwrap_or_else(|| name.clone());
        let name_lower = name.to_lowercase();
        let rel_lower = rel.to_lowercase();
        let base_match =
            query.is_empty() || name_lower.contains(query) || rel_lower.contains(query);
        if path.is_dir() {
            if is_new && folders.len() < 96 && (base_match || "文件夹 folder".contains(query)) {
                folders.push(ComposerPopupItem {
                    kind: ComposerItemKind::Folder(path.clone()),
                    label: mochi_i18n::message(
                        "app.ai_composer.mention.folder",
                        &[("name", name.clone())],
                    ),
                    detail: rel,
                });
            }
            if is_new {
                collect_workspace_mentions(
                    &path,
                    root,
                    query,
                    depth + 1,
                    visited,
                    folders,
                    tables,
                    docs,
                );
            }
        } else if is_new {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                let lower = ext.to_ascii_lowercase();
                let stem = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name.clone());
                if lower == "mcb" || lower == "mbase" || lower == "base" {
                    if tables.len() < 96
                        && (base_match || "多维表 多维表格 表格 base mcb".contains(query))
                    {
                        tables.push(ComposerPopupItem {
                            kind: ComposerItemKind::BaseTable(path),
                            label: mochi_i18n::message(
                                "app.ai_composer.mention.base_table",
                                &[("name", stem)],
                            ),
                            detail: rel,
                        });
                    }
                } else if (lower == "md" || lower == "mc")
                    && docs.len() < 96
                    && (base_match || "文档 笔记 doc".contains(query))
                {
                    docs.push(ComposerPopupItem {
                        kind: ComposerItemKind::Document(path),
                        label: mochi_i18n::message(
                            "app.ai_composer.mention.document",
                            &[("name", stem)],
                        ),
                        detail: rel,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::assistant::{self, ComposerPopupMode};
    use crate::ui::draw::DrawCmd;
    use windows::Win32::Foundation::HWND;

    #[test]
    fn detects_at_and_slash_triggers_with_fullwidth_space_and_natural_chinese() {
        // 常规空格触发
        assert_eq!(
            detect_composer_trigger("请参考 @日"),
            Some((ComposerPopupMode::Mention, 10, "日".into()))
        );
        assert_eq!(
            detect_composer_trigger("/多维"),
            Some((ComposerPopupMode::Slash, 0, "多维".into()))
        );
        // 全角空格 `\u{3000}`（3 字节 UTF-8）绝不越界 Panic
        assert_eq!(detect_composer_trigger("你好　"), None);
        assert_eq!(
            detect_composer_trigger("你好　@周报"),
            Some((ComposerPopupMode::Mention, 9, "周报".into()))
        );
        assert_eq!(
            detect_composer_trigger("你好　/voice"),
            Some((ComposerPopupMode::Slash, 9, "voice".into()))
        );
        // 自然中文不敲空格紧贴 `@` 正常唤起
        assert_eq!(
            detect_composer_trigger("帮我结合@周报"),
            Some((ComposerPopupMode::Mention, 12, "周报".into()))
        );
        assert_eq!(
            detect_composer_trigger("请分析（@架构设计"),
            Some((ComposerPopupMode::Mention, 12, "架构设计".into()))
        );
        // 排除邮箱与已闭合的语义锚点 `[@...]`
        assert_eq!(detect_composer_trigger("联系我 a@b.com"), None);
        assert_eq!(detect_composer_trigger("发给alice_01@example.org"), None);
        assert_eq!(detect_composer_trigger("帮我结合[@周报]提炼重点"), None);
        assert_eq!(detect_composer_trigger("https://example.com/docs"), None);
        assert_eq!(detect_composer_trigger("hello world"), None);
    }

    #[test]
    fn slash_items_expose_bundled_skills() {
        let items = build_slash_items("");
        assert!(items.len() >= 10);
        let base = build_slash_items("多维表格");
        assert!(base.iter().any(|i| i.label.contains("多维表格")));
    }

    #[test]
    fn mcb_discovery_semantic_anchor_popup_scroll_and_memory_drawer_caret_all_work() {
        // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings
            .file_path()
            .parent()
            .unwrap()
            .join("composer-fix-ws");
        let lib_dir = root.join("项目库");
        std::fs::create_dir_all(&lib_dir).unwrap();
        std::fs::write(lib_dir.join("架构设计.md"), "# 架构\n").unwrap();
        std::fs::write(lib_dir.join("演进路线.mc"), "# 演进\n").unwrap();
        std::fs::write(lib_dir.join("迭代排期.mcb"), "{}").unwrap();
        for idx in 0..10 {
            std::fs::write(lib_dir.join(format!("参考文档{idx:02}.md")), "正文").unwrap();
        }

        let mut app = App::with_settings(settings).unwrap();
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        app.state.ai_panel_open = true;
        app.state.right_panel = crate::ui::chrome::RightPanel::Assistant;
        app.focus = Focus::AiInput;
        app.renderer.prepare_snapshot(1280, 820, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        // 1. 全角空格 + 中文无空格 `@` + `.mcb` 多维表搜索
        app.on_ime_commit("请对比　@迭代排期");
        assert!(app.ai.panel.composer_popup.is_open());
        let mcb_idx = app
            .ai
            .panel
            .composer_popup
            .items
            .iter()
            .position(|it| it.label == "@多维表/迭代排期")
            .expect(".mcb table should be discovered");
        app.apply_ai_composer_popup_item(mcb_idx);
        assert_eq!(app.ai.panel.input.text(), "请对比　[@迭代排期]");
        assert_eq!(app.ai.panel.pending_files.len(), 1);

        // 继续无空格连写第二个 `@`：句子主语与宾语均原位保留语义锚点
        app.on_ime_commit("与@架构设计");
        assert!(app.ai.panel.composer_popup.is_open());
        let doc_idx = app
            .ai
            .panel
            .composer_popup
            .items
            .iter()
            .position(|it| it.label == "@文档/架构设计")
            .expect("markdown doc should be discovered");
        app.apply_ai_composer_popup_item(doc_idx);
        app.on_ime_commit("的取舍");
        assert!(!app.ai.panel.composer_popup.is_open());
        assert_eq!(
            app.ai.panel.input.text(),
            "请对比　[@迭代排期]与[@架构设计]的取舍"
        );

        // 2. 候选列表超过 7 项时连按 11 次下方向键：自动滚动视口，第 12 项始终可见且可命中
        app.ai.panel.input.set_text("@");
        app.update_ai_composer_popup();
        assert_eq!(app.ai.panel.composer_popup.items.len(), 12);
        app.paint(HWND::default()).unwrap();
        for _ in 0..11 {
            assert!(app.handle_ai_composer_popup_key(0x28));
        }
        assert_eq!(app.ai.panel.composer_popup.selected, 11);
        assert!(app.ai.panel.composer_popup.scroll > 0.0);
        app.paint(HWND::default()).unwrap();
        assert!(
            app.ai
                .layout
                .rect_of(assistant::Hit::ComposerPopupItem(11))
                .is_some(),
            "12th popup item must remain visible inside scrolled viewport"
        );

        // 3. 记忆抽屉超过 5 条可滚轮滚动，且点击编辑后渲染真实 TextField 光标而非省略号
        {
            let store = MemoryStore::open(&root).unwrap();
            for i in 0..8 {
                store
                    .write(mochi_core::memory::MemoryWriteInput {
                        kind: Some(MemoryKind::Fact),
                        scope: Some(MemoryScope::Global),
                        scope_ref: None,
                        title: format!("记忆标题 {i}"),
                        content: format!(
                            "第 {i} 条较长的长期记忆正文，用于验证编辑框完整换行显示光标而非被截断成省略号。"
                        ),
                        tags: Vec::new(),
                        session_id: None,
                        upsert: Some(false),
                    })
                    .unwrap();
            }
        }
        app.toggle_ai_memory_drawer();
        assert!(app.ai.panel.show_memory_drawer);
        assert_eq!(app.ai.panel.memory_items.len(), 8);
        app.paint(HWND::default()).unwrap();
        assert!(app.ai.layout.memory_drawer_max_scroll > 0.0);

        // 滚轮到底可看到第 8 条记忆（idx = 7）
        let drawer = app.ai.layout.memory_drawer_rect.unwrap();
        app.on_wheel(
            (drawer.left + drawer.right) * 0.5,
            (drawer.top + drawer.bottom) * 0.5,
            -720,
        );
        app.paint(HWND::default()).unwrap();
        assert!(app.ai.panel.memory_scroll > 0.0);
        assert!(app
            .ai
            .layout
            .memory_drawer_rows
            .iter()
            .any(|&(idx, _)| idx == 7));

        // 回到顶部点第 0 条「编辑」：必须绘制真实光标（DrawList::caret_rect 存在）
        app.ai.panel.memory_scroll = 0.0;
        app.start_edit_ai_memory(0);
        app.paint(HWND::default()).unwrap();
        assert!(
            app.list.caret_rect().is_some(),
            "editing memory in drawer must render real TextField caret"
        );
        assert!(
            app.list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::Text { text, .. } if text.contains("而非被截断成省略号")
            )),
            "editing memory must show full wrapped text instead of ellipsizing"
        );

        drop(app);
    }

    #[test]
    fn mentions_never_starve_notes_and_sync_hover_selection_and_clamp_short_popup() {
        // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let lib_dir = root.join("notes_lib");
        std::fs::create_dir_all(&lib_dir).unwrap();
        for i in 0..8 {
            std::fs::write(lib_dir.join(format!("table_{i}.mcb")), "{}").unwrap();
            std::fs::create_dir_all(lib_dir.join(format!("folder_{i}"))).unwrap();
        }
        std::fs::write(lib_dir.join("deep_note.md"), "# Note").unwrap();
        std::fs::write(root.join("root_readme.md"), "# Root Note").unwrap();

        let ext_dir_dir = tempfile::tempdir().unwrap();
        let ext_dir = ext_dir_dir.path().to_path_buf();
        std::fs::write(ext_dir.join("mapped_spec.md"), "# Mapped").unwrap();

        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        app.renderer.prepare_snapshot(1280, 820, 96.0).unwrap();
        let _ = app.open_workspace(HWND::default(), root.clone(), false);
        let _ = mochi_core::mapped_folders::Service::new(&root).add(
            &lib_dir,
            &ext_dir,
            "外部规格",
            Default::default(),
        );

        // Even with 8 tables + 8 folders, empty `@` query must still surface Markdown notes.
        let items = app.build_mention_items("");
        assert!(
            items
                .iter()
                .any(|it| matches!(it.kind, ComposerItemKind::Document(_))),
            "Markdown notes must not be starved out by tables and folders"
        );
        // Root workspace file and mapped folder file must both be discoverable.
        assert!(app
            .build_mention_items("root_readme")
            .iter()
            .any(|it| it.label.contains("root_readme")));
        assert!(app
            .build_mention_items("mapped_spec")
            .iter()
            .any(|it| it.label.contains("mapped_spec")));

        // Hovering item 2 then pressing Enter must select item 2.
        app.state.ai_panel_open = true;
        app.set_right_panel(crate::ui::chrome::RightPanel::Assistant);
        app.focus = Focus::AiInput;
        app.ai.panel.input.set_text("@");
        app.update_ai_composer_popup();
        assert!(app.ai.panel.composer_popup.items.len() >= 3);
        let expected_label = app.ai.panel.composer_popup.items[2].label.clone();
        app.ai.panel.hover_hit = Some(assistant::Hit::ComposerPopupItem(2));
        assert!(app.handle_ai_composer_popup_key(13));
        if expected_label == "@今日日程" {
            assert!(!app.ai.panel.pending_selections.is_empty());
        } else {
            assert!(
                app.ai.panel.input.text().contains("[@")
                    || !app.ai.panel.pending_files.is_empty()
                    || !app.ai.panel.pending_selections.is_empty()
            );
        }

        // Short panel must never push popup bottom below composer top.
        app.ai.panel.input.set_text("@");
        app.update_ai_composer_popup();
        app.ai.float = Some(crate::app::AiFloat {
            x: 100.0,
            y: 100.0,
            w: 360.0,
            h: 220.0,
            drag: None,
        });
        app.state.ai_panel_open = false;
        app.paint(HWND::default()).unwrap();
        if let (Some(pop), Some(comp)) = (
            app.ai.layout.composer_popup_rect,
            app.ai.layout.composer_rect,
        ) {
            assert!(
                pop.bottom <= comp.top,
                "popup bottom ({}) must never overlap composer top ({})",
                pop.bottom,
                comp.top
            );
        }

        drop(app);
    }
}
