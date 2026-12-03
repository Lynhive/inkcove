//! 管理工作区搜索请求、结果更新和结果打开。
use super::*;

impl App {
    pub fn open_search(&mut self) {
        self.sync_input_scopes();
        self.search_job.invalidate();
        let s = SearchState {
            history: self.search_history.clone(),
            ..Default::default()
        };
        self.overlays.search = Some(s);
        self.overlays.menu = None;
        self.focus = Focus::Search;
        self.load_saved_searches();
    }

    pub(super) fn close_search(&mut self) {
        self.sync_input_scopes();
        if let Some(s) = self.overlays.search.take() {
            self.search_history = s.history;
            self.settings.set(
                "search.history",
                &serde_json::to_string(&self.search_history).unwrap_or_default(),
            );
        }
        self.search_job.invalidate();
        self.search_job.timer_pending = false;
        if self.focus == Focus::Search {
            self.focus = Focus::Main;
        }
        self.sync_input_scopes();
    }

    /// 查询词或选项变了：清空旧结果、重置展开/选中，并请求去抖计时器。
    pub(super) fn search_changed(&mut self) {
        // 立即作废旧结果，不要等到防抖计时结束：否则旧的
        // 响应可能会在新查询的计时器尚未触发时覆盖界面。
        self.search_job.invalidate();
        let Some(s) = self.overlays.search.as_mut() else {
            return;
        };
        s.on_query_changed();
        if s.trimmed_query().is_empty() {
            s.clear_results();
            self.search_job.timer_pending = false;
            return;
        }
        s.searching = true;
        self.search_job.timer_pending = true;
    }

    pub(super) fn load_saved_searches(&mut self) {
        let root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone());
        let Some(root) = root else {
            return;
        };
        let result = mochi_core::search::saved::SavedSearchStore::new(root).list();
        if let Some(search) = self.overlays.search.as_mut() {
            match result {
                Ok(saved) => search.saved_queries = saved,
                Err(error) => {
                    search.storage_message = Some((error.to_string(), true));
                }
            }
            search.empty_selected = search
                .empty_selected
                .min(search.empty_item_count().saturating_sub(1));
        }
    }

    pub(super) fn save_current_search(&mut self) {
        let Some((root, query, options)) = self.overlays.search.as_ref().and_then(|search| {
            self.shell.workspace().map(|workspace| {
                (
                    workspace.root.clone(),
                    search.trimmed_query(),
                    search.options.clone(),
                )
            })
        }) else {
            if let Some(search) = self.overlays.search.as_mut() {
                search.storage_message = Some((
                    mochi_i18n::text("app.search.save_workspace_required").into(),
                    true,
                ));
            }
            return;
        };
        if query.is_empty() {
            return;
        }
        if let Err(error) = mochi_core::search::saved::validate_query(&query, &options) {
            if let Some(search) = self.overlays.search.as_mut() {
                search.storage_message = Some((error.to_string(), true));
            }
            return;
        }

        let store = mochi_core::search::saved::SavedSearchStore::new(root);
        match store.save(&query, &query, &options) {
            Ok(_) => match store.list() {
                Ok(saved) => {
                    if let Some(search) = self.overlays.search.as_mut() {
                        search.saved_queries = saved;
                        search.empty_selected = 0;
                        search.storage_message =
                            Some((mochi_i18n::text("app.search.saved").into(), false));
                    }
                }
                Err(error) => {
                    if let Some(search) = self.overlays.search.as_mut() {
                        search.storage_message = Some((error.to_string(), true));
                    }
                }
            },
            Err(error) => {
                if let Some(search) = self.overlays.search.as_mut() {
                    search.storage_message = Some((error.to_string(), true));
                }
            }
        }
    }

    pub(super) fn remove_saved_search(&mut self, index: usize) {
        let Some((root, id)) = self.overlays.search.as_ref().and_then(|search| {
            let id = search.saved_queries.get(index)?.id.clone();
            let root = self.shell.workspace()?.root.clone();
            Some((root, id))
        }) else {
            return;
        };
        let store = mochi_core::search::saved::SavedSearchStore::new(root);
        match store.remove(&id).and_then(|()| store.list()) {
            Ok(saved) => {
                if let Some(search) = self.overlays.search.as_mut() {
                    search.saved_queries = saved;
                    search.empty_selected = search
                        .empty_selected
                        .min(search.empty_item_count().saturating_sub(1));
                    search.storage_message =
                        Some((mochi_i18n::text("app.search.saved_removed").into(), false));
                }
            }
            Err(error) => {
                if let Some(search) = self.overlays.search.as_mut() {
                    search.storage_message = Some((error.to_string(), true));
                }
            }
        }
    }

    pub(super) fn activate_empty_search_item(&mut self, item: search::EmptySearchItem) {
        let Some(search) = self.overlays.search.as_mut() else {
            return;
        };
        let (query, options) = match item {
            search::EmptySearchItem::Saved(index) => {
                let Some(saved) = search.saved_queries.get(index) else {
                    return;
                };
                (saved.query.clone(), Some(saved.options.clone()))
            }
            search::EmptySearchItem::History(index) => {
                let Some(query) = search.history.get(index) else {
                    return;
                };
                (query.clone(), None)
            }
        };
        if let Some(options) = options {
            search.options = options;
        }
        search.query.set_text(&query);
        search.add_to_history(&query);
        self.search_changed();
    }

    /// 后台搜完了。代号对不上的是过期结果，丢掉。
    pub fn take_search_result(&mut self) {
        let Some(rx) = &self.search_job.rx else {
            return;
        };
        let Ok((generation, result)) = rx.try_recv() else {
            return;
        };
        if generation != self.search_job.generation {
            return;
        }
        if let Some(s) = self.overlays.search.as_mut() {
            // 期间用户又改了词（计时器还没到点）就别把旧词的结果贴上去
            if s.searching || s.result.is_none() {
                s.apply_result(result);
            }
        }
    }

    pub(super) fn on_search_click(&mut self, x: f32, y: f32) {
        let hit = self.overlays.search_layout.hit(x, y);
        let Some(s) = self.overlays.search.as_mut() else {
            return;
        };
        match hit {
            SearchHit::Backdrop | SearchHit::Close => self.close_search(),
            SearchHit::Input => {
                if let Some(r) = self.overlays.search_layout.rect_of(SearchHit::Input) {
                    s.query.click(x - r.left, false);
                }
            }
            SearchHit::Scope(scope) => {
                if s.scope != scope {
                    s.scope = scope;
                    self.search_changed();
                }
            }
            SearchHit::CaseSensitive => {
                s.options.case_sensitive = !s.options.case_sensitive;
                self.search_changed();
            }
            SearchHit::WholeWord => {
                s.options.whole_word = !s.options.whole_word;
                self.search_changed();
            }
            SearchHit::Regex => {
                s.options.use_regex = !s.options.use_regex;
                self.search_changed();
            }
            SearchHit::Phrase => {
                s.options.match_phrase = !s.options.match_phrase;
                self.search_changed();
            }
            SearchHit::Filters => s.filters_open = !s.filters_open,
            SearchHit::Preset(None) => {
                s.options.extensions.clear();
                self.search_changed();
            }
            SearchHit::Preset(Some(i)) => {
                s.toggle_preset(search::FILE_TYPE_PRESETS[i].2);
                self.search_changed();
            }
            SearchHit::Collapse(i) => {
                if let Some(RowKind::File(g)) = s.rows().get(i).copied() {
                    if let Some(path) = s
                        .result
                        .as_ref()
                        .and_then(|r| r.groups.get(g))
                        .map(|g| g.path.clone())
                    {
                        if !s.collapsed.remove(&path) {
                            s.collapsed.insert(path);
                        }
                    }
                }
            }
            SearchHit::Row(i) => {
                s.selected = i;
                self.open_selected_search_row();
            }
            SearchHit::History(i) => {
                self.activate_empty_search_item(search::EmptySearchItem::History(i));
            }
            SearchHit::Saved(i) => {
                self.activate_empty_search_item(search::EmptySearchItem::Saved(i));
            }
            SearchHit::RemoveSaved(i) => self.remove_saved_search(i),
            SearchHit::SaveQuery => self.save_current_search(),
            SearchHit::SyntaxHelp => s.syntax_help_open = !s.syntax_help_open,
            SearchHit::ClearHistory => {
                s.history.clear();
                s.empty_selected = 0;
            }
            SearchHit::Inside => {}
        }
    }

    pub(super) fn open_selected_search_row(&mut self) {
        let Some(s) = self.overlays.search.as_mut() else {
            return;
        };
        let rows = s.rows();
        let Some(row) = rows.get(s.selected).copied() else {
            return;
        };
        let Some(target) = s.target_path(row).map(str::to_owned) else {
            return;
        };
        let has_body_matches = s.group_has_matches(row);
        let base_location = s
            .result_at(row)
            .and_then(|result| result.base_location.clone());
        let image_ocr_location = s
            .result_at(row)
            .and_then(|result| result.image_ocr_location.clone());
        let text_hit = s
            .result_at(row)
            .filter(|r| r.base_location.is_none() && r.image_ocr_location.is_none() && r.line > 0)
            .cloned();
        let case_sensitive = s.options.case_sensitive;
        let q = s.trimmed_query();
        s.add_to_history(&q);
        self.close_search();
        if let Some(session_id) = target.strip_prefix(search::AI_SESSION_PATH_PREFIX) {
            self.state.view = WorkspaceView::MochiAi;
            self.ai_open_session_on_surface(ai_surfaces::Surface::Page, session_id);
            if has_body_matches && !q.is_empty() {
                self.ai.panel.search_open = true;
                self.ai.panel.search_query.set_text(&q);
                self.ai_search_changed();
            }
            self.invalidate_main();
            self.sync_state();
            return;
        }
        let path = PathBuf::from(&target);
        if self.open_file_from_ui(&path) {
            self.state.view = WorkspaceView::Editor;
            if let Some(location) = base_location {
                self.reveal_base(location);
            }
            if let Some(ocr_loc) = image_ocr_location {
                self.reveal_image_ocr_match(q, ocr_loc);
            } else {
                self.clear_image_ocr_highlight();
            }
            self.invalidate_main();
            self.sync_state();
            if let Some(hit_line) = text_hit {
                self.jump_to_search_text_hit(&path, &hit_line, case_sensitive);
            }
        }
    }

    fn jump_to_search_text_hit(
        &mut self,
        path: &Path,
        result: &mochi_core::search::SearchResultLine,
        case_sensitive: bool,
    ) {
        let area = if !self.editor_area.is_empty() {
            self.editor_area
        } else {
            let chrome = self.build_chrome();
            let r = chrome.tree.rect(chrome.editor);
            if r.is_empty() {
                Rect::new(0.0, 0.0, 960.0, 720.0)
            } else {
                r
            }
        };

        if let Some(viewer::Content::Code(code)) = self.viewer_content_mut() {
            let line_h = TextStyle::Mono.line_height().max(20.0);
            let target_y = (result.line.saturating_sub(1) as f32) * line_h;
            let total_h = (code.lines.len() as f32) * line_h + 32.0;
            let max_scroll = (total_h - area.height()).max(0.0);
            code.scroll = (target_y - (area.height() - line_h) * 0.5).clamp(0.0, max_scroll);
            return;
        }

        let Some((sel_start, sel_end)) = self.shell.active_buffer_mut().map(|buffer| {
            let (s0, s1) = resolve_search_line_byte_span(buffer.text(), result, case_sensitive);
            buffer.set_cursor(s0, false);
            if s1 > s0 {
                buffer.set_cursor(s1, true);
            }
            (s0, s1)
        }) else {
            return;
        };
        let _ = sel_end;

        self.focus = Focus::Main;
        self.editor_engaged = true;
        let active_path = self
            .active_file_path()
            .unwrap_or_else(|| path.to_path_buf());
        self.unfold_headings_for_offset(&active_path, sel_start);

        match self.content() {
            MainContent::Source => {
                let tab = self.shell.active_tab().unwrap_or(0);
                if let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) {
                    self.source.ensure(area, tab, buffer);
                    let caret = self.source.caret_rect(area, buffer, 0.0);
                    let max_scroll = self.source.max_scroll(area);
                    let centered = ((caret.top - area.top)
                        - (area.height() - caret.height()) * 0.5)
                        .clamp(0.0, max_scroll);
                    self.shell.set_active_scroll(centered);
                }
            }
            MainContent::Document => {
                let base_dir = active_path.parent().map(Path::to_path_buf);
                self.doc.set_base_dir(base_dir.as_deref());
                self.doc.set_code_document(&active_path);
                let prev_prog = self.hwnd_raw != 0;
                self.doc.set_progressive(false);
                let tab = self.shell.active_tab();
                if let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) {
                    self.doc.ensure_buffer(area, tab, buffer, Some(sel_start));
                    if let Some(caret) = self.doc.caret_rect(area, buffer, 0.0) {
                        let max_scroll = self.doc.max_scroll(area);
                        let centered = ((caret.top - area.top)
                            - (area.height() - caret.height()) * 0.5)
                            .clamp(0.0, max_scroll);
                        self.shell.set_active_scroll(centered);
                    }
                }
                if prev_prog {
                    self.doc.set_progressive(true);
                }
            }
            _ => {}
        }
    }
}

fn utf16_offset_to_byte(s: &str, u16_target: usize) -> Option<usize> {
    if u16_target == 0 {
        return Some(0);
    }
    let mut u16_acc = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if u16_acc == u16_target {
            return Some(byte_idx);
        }
        u16_acc += ch.len_utf16();
        if u16_acc > u16_target {
            return None;
        }
    }
    (u16_acc == u16_target).then_some(s.len())
}

fn resolve_search_line_byte_span(
    text: &str,
    result: &mochi_core::search::SearchResultLine,
    case_sensitive: bool,
) -> (usize, usize) {
    if text.is_empty() || result.line == 0 {
        return (0, 0);
    }
    let target_idx = (result.line as usize).saturating_sub(1);
    let mut line_start = 0usize;
    let mut line_end = text.len();
    for (idx, chunk) in text.split_inclusive('\n').enumerate() {
        let content_len = chunk
            .strip_suffix('\n')
            .unwrap_or(chunk)
            .strip_suffix('\r')
            .unwrap_or_else(|| chunk.strip_suffix('\n').unwrap_or(chunk))
            .len();
        line_end = line_start + content_len;
        if idx == target_idx {
            break;
        }
        line_start += chunk.len();
        line_end = text.len();
    }
    line_start = line_start.min(text.len());
    line_end = line_end.clamp(line_start, text.len());
    let raw_line = &text[line_start..line_end];

    let ms = result.match_start as usize;
    let me = result.match_end as usize;

    // 1. Exact un-truncated preview line: `match_start..match_end` are UTF-16 offsets (or UTF-8 in synthetic tests).
    if result.content == raw_line && me > ms {
        if let (Some(b0), Some(b1)) = (
            utf16_offset_to_byte(raw_line, ms),
            utf16_offset_to_byte(raw_line, me),
        ) {
            if b0 < b1
                && (result.match_text.is_empty()
                    || raw_line[b0..b1] == result.match_text
                    || (!case_sensitive
                        && raw_line[b0..b1].to_lowercase() == result.match_text.to_lowercase()))
            {
                return (line_start + b0, line_start + b1);
            }
        }
        if me <= raw_line.len()
            && raw_line.is_char_boundary(ms)
            && raw_line.is_char_boundary(me)
            && (result.match_text.is_empty() || raw_line[ms..me] == result.match_text)
        {
            return (line_start + ms, line_start + me);
        }
    }

    // 2. Truncated/trimmed preview: check `id` (`path:line:u16_start`) or locate `match_text` on `raw_line`.
    if !result.match_text.is_empty() {
        if let Some(u16_start) = result
            .id
            .rsplit_once(':')
            .and_then(|(_, s)| s.parse::<usize>().ok())
            .and_then(|u| utf16_offset_to_byte(raw_line, u))
        {
            let cand_end = u16_start.saturating_add(result.match_text.len());
            if cand_end <= raw_line.len()
                && raw_line.is_char_boundary(cand_end)
                && raw_line[u16_start..cand_end] == result.match_text
            {
                return (line_start + u16_start, line_start + cand_end);
            }
        }
        if let Some(pos) = raw_line.find(&result.match_text) {
            return (line_start + pos, line_start + pos + result.match_text.len());
        }
        if !case_sensitive {
            let needle = result.match_text.to_lowercase();
            for (b0, _) in raw_line.char_indices() {
                for (rel_end, ch) in raw_line[b0..].char_indices() {
                    let b1 = b0 + rel_end + ch.len_utf8();
                    if raw_line[b0..b1].to_lowercase() == needle {
                        return (line_start + b0, line_start + b1);
                    }
                    if b1 - b0 > needle.len() + 8 {
                        break;
                    }
                }
            }
        }
    }

    // 3. Fallback when `match_text` is empty: clamp valid UTF-16 or UTF-8 span on `raw_line`.
    if me > ms {
        if let (Some(b0), Some(b1)) = (
            utf16_offset_to_byte(raw_line, ms),
            utf16_offset_to_byte(raw_line, me),
        ) {
            if b0 < b1 {
                return (line_start + b0, line_start + b1);
            }
        }
        if me <= raw_line.len() && raw_line.is_char_boundary(ms) && raw_line.is_char_boundary(me) {
            return (line_start + ms, line_start + me);
        }
    }

    (line_start, line_start)
}

pub(super) fn run_scoped_workspace_search(
    root: &Path,
    index: Arc<mochi_core::metadata_index::MetadataIndexService>,
    plugins: Option<&mochi_plugin_host::PluginHost>,
    query: &str,
    options: &mochi_core::search::SearchOptions,
    scope: search::SearchScope,
    cancel: &std::sync::atomic::AtomicBool,
) -> mochi_core::search::SearchQueryResult {
    use mochi_core::ai::session::AiSessionService;
    use mochi_core::search::{SearchFileGroup, SearchQueryResult, SearchStats};
    use std::time::Instant;

    let started = Instant::now();
    let trimmed = query.trim();

    match scope {
        search::SearchScope::DocumentContent => {
            let mut result =
                SearchService::new(root, index).search_cancellable(trimmed, options, cancel);
            if let Some(plugins) = plugins {
                let extra =
                    super::plugin_extensions::plugin_search_groups(plugins, root, trimmed, cancel);
                result.groups.extend(extra);
            }
            result.groups.retain(|g| !g.matches.is_empty());
            result.stats.total_files = result.groups.len();
            result.stats.total_matches = result.groups.iter().map(|g| g.match_count).sum();
            result.stats.duration_ms = started.elapsed().as_millis() as i64;
            result
        }
        search::SearchScope::Title => {
            let mut groups = search_title_only_documents(root, &index, trimmed, options, cancel);
            let session_groups =
                search_ai_sessions(root, trimmed, options.case_sensitive, true, cancel);
            groups.extend(session_groups);
            let total_matches: u32 = groups.iter().map(|g| g.match_count).sum();
            let total_files = groups.len();
            SearchQueryResult {
                groups,
                stats: SearchStats {
                    total_matches,
                    total_files,
                    truncated: false,
                    duration_ms: started.elapsed().as_millis() as i64,
                },
                error: None,
            }
        }
        search::SearchScope::Session => {
            let groups = search_ai_sessions(root, trimmed, options.case_sensitive, false, cancel);
            let total_matches: u32 = groups.iter().map(|g| g.match_count).sum();
            let total_files = groups.len();
            let _ = AiSessionService::new(root);
            SearchQueryResult {
                groups,
                stats: SearchStats {
                    total_matches,
                    total_files,
                    truncated: false,
                    duration_ms: started.elapsed().as_millis() as i64,
                },
                error: None,
            }
        }
        search::SearchScope::All => {
            let mut result = SearchService::new(root, Arc::clone(&index))
                .search_cancellable(trimmed, options, cancel);
            if let Some(plugins) = plugins {
                let extra =
                    super::plugin_extensions::plugin_search_groups(plugins, root, trimmed, cancel);
                if !extra.is_empty() {
                    result.groups.extend(extra);
                }
            }
            let seen_paths: std::collections::HashSet<String> =
                result.groups.iter().map(|g| g.path.clone()).collect();
            for doc_group in search_title_only_documents(root, &index, trimmed, options, cancel) {
                if !seen_paths.contains(&doc_group.path) {
                    result.groups.push(doc_group);
                }
            }
            let session_groups: Vec<SearchFileGroup> =
                search_ai_sessions(root, trimmed, options.case_sensitive, false, cancel);
            result.groups.extend(session_groups);
            result.stats.total_files = result.groups.len();
            result.stats.total_matches = result.groups.iter().map(|g| g.match_count).sum();
            result.stats.duration_ms = started.elapsed().as_millis() as i64;
            result
        }
    }
}

fn search_title_only_documents(
    root: &Path,
    index: &mochi_core::metadata_index::MetadataIndexService,
    query: &str,
    options: &mochi_core::search::SearchOptions,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<mochi_core::search::SearchFileGroup> {
    use mochi_core::search::SearchFileGroup;

    if query.is_empty() {
        return Vec::new();
    }
    let mut candidates = index.list_indexed_files();
    if candidates.is_empty() {
        candidates = collect_title_candidates_on_disk(root);
    }
    let q_cmp = if options.case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    let mut out = Vec::new();
    for cand in candidates {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if !options.extensions.is_empty() {
            let ext = Path::new(&cand.path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            if !options
                .extensions
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(&ext))
            {
                continue;
            }
        }
        let title_cmp = if options.case_sensitive {
            cand.title.clone()
        } else {
            cand.title.to_lowercase()
        };
        let stem_cmp = Path::new(&cand.rel_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| {
                if options.case_sensitive {
                    s.to_owned()
                } else {
                    s.to_lowercase()
                }
            })
            .unwrap_or_default();
        if title_cmp.contains(&q_cmp) || stem_cmp.contains(&q_cmp) {
            let exact = title_cmp == q_cmp;
            out.push(SearchFileGroup {
                path: cand.path,
                title: cand.title,
                rel_path: cand.rel_path,
                score: if exact { 20.0 } else { 10.0 },
                match_count: 0,
                title_matched: true,
                mtime_ms: cand.mtime_ms,
                matches: Vec::new(),
            });
            if out.len() >= options.max_results.max(40) {
                break;
            }
        }
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.mtime_ms.cmp(&a.mtime_ms))
            .then_with(|| a.title.cmp(&b.title))
    });
    out
}

fn collect_title_candidates_on_disk(root: &Path) -> Vec<mochi_core::metadata_index::FtsCandidate> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_dir() {
                if !mochi_core::metadata_index::is_ignored_dir_name(name) && !name.starts_with('.')
                {
                    stack.push(path);
                }
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            if !matches!(
                ext.as_str(),
                ".md" | ".mc" | ".mdx" | ".mcb" | ".txt" | ".exam" | ".json"
            ) {
                continue;
            }
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(name)
                .to_owned();
            let rel_path =
                mochi_core::paths::forward_slash_path(path.strip_prefix(root).unwrap_or(&path));
            out.push(mochi_core::metadata_index::FtsCandidate {
                path: path.to_string_lossy().into_owned(),
                title,
                rel_path,
                mtime_ms: 0,
                rank: 0.0,
            });
            if out.len() >= 600 {
                return out;
            }
        }
    }
    out
}

fn search_ai_sessions(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    title_only: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Vec<mochi_core::search::SearchFileGroup> {
    use mochi_core::ai::session::AiSessionService;
    use mochi_core::search::{SearchFileGroup, SearchMatchSpan, SearchResultLine};

    if query.is_empty() {
        return Vec::new();
    }
    let svc = AiSessionService::new(root);
    let idx = svc.load_index();
    let q_cmp = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };

    let mut groups = Vec::new();
    for meta in &idx.sessions {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let title_cmp = if case_sensitive {
            meta.title.clone()
        } else {
            meta.title.to_lowercase()
        };
        let title_matched = title_cmp.contains(&q_cmp);
        let session_path = format!("{}{}", search::AI_SESSION_PATH_PREFIX, meta.id);

        if title_only {
            if title_matched {
                groups.push(SearchFileGroup {
                    path: session_path,
                    title: meta.title.clone(),
                    rel_path: "墨池 AI 会话/标题匹配".into(),
                    score: 12.0,
                    match_count: 0,
                    title_matched: true,
                    mtime_ms: meta.updated_at,
                    matches: Vec::new(),
                });
            }
            continue;
        }

        let mut matches = Vec::new();
        let mut total_matches = 0u32;
        if let Some(conv) = svc.load_session(&meta.id) {
            for (mi, msg) in conv.messages.iter().enumerate() {
                if msg.is_hidden() {
                    continue;
                }
                for raw_line in msg.content().lines() {
                    let line_text = raw_line.trim();
                    if line_text.is_empty() {
                        continue;
                    }
                    let byte_spans = find_substring_byte_spans(line_text, query, case_sensitive);
                    if byte_spans.is_empty() {
                        continue;
                    }
                    total_matches += byte_spans.len() as u32;
                    if matches.len() < 5 {
                        let spans: Vec<SearchMatchSpan> = byte_spans
                            .iter()
                            .map(|&(s, e)| SearchMatchSpan {
                                start: line_text[..s].encode_utf16().count() as u32,
                                end: line_text[..e].encode_utf16().count() as u32,
                            })
                            .collect();
                        let (first_s, first_e) =
                            spans.first().map(|sp| (sp.start, sp.end)).unwrap_or((0, 0));
                        matches.push(SearchResultLine {
                            id: format!("{}:{}:{}", meta.id, mi, matches.len()),
                            path: session_path.clone(),
                            line: (mi + 1) as u32,
                            content: line_text.to_owned(),
                            score: 1.0,
                            match_start: first_s,
                            match_end: first_e,
                            spans,
                            match_text: line_text[byte_spans[0].0..byte_spans[0].1].to_owned(),
                            occurrence: total_matches,
                            base_location: None,
                            image_ocr_location: None,
                        });
                    }
                }
            }
        }

        if title_matched || !matches.is_empty() {
            groups.push(SearchFileGroup {
                path: session_path,
                title: meta.title.clone(),
                rel_path: "墨池 AI 会话/对话记录".into(),
                score: if title_matched { 15.0 } else { 8.0 } + total_matches as f64,
                match_count: total_matches,
                title_matched,
                mtime_ms: meta.updated_at,
                matches,
            });
        }
    }
    groups.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.mtime_ms.cmp(&a.mtime_ms))
    });
    groups
}

fn find_substring_byte_spans(
    haystack: &str,
    needle: &str,
    case_sensitive: bool,
) -> Vec<(usize, usize)> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return haystack
            .match_indices(needle)
            .map(|(idx, s)| (idx, idx + s.len()))
            .collect();
    }
    let q_chars: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if q_chars.is_empty() {
        return Vec::new();
    }
    let mut folded = Vec::with_capacity(haystack.len());
    let mut starts = Vec::with_capacity(haystack.len());
    let mut ends = Vec::with_capacity(haystack.len());
    for (byte_idx, ch) in haystack.char_indices() {
        let byte_end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            folded.push(lc);
            starts.push(byte_idx);
            ends.push(byte_end);
        }
    }
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i + q_chars.len() <= folded.len() {
        if folded[i..i + q_chars.len()] == q_chars[..] {
            let s = starts[i];
            let e = ends[i + q_chars.len() - 1];
            if e > s {
                spans.push((s, e));
            }
            i += q_chars.len();
        } else {
            i += 1;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::ai::session::{
        AiConversation, AiSessionIndex, AiSessionMeta, AiSessionService, AiStoredMessage,
    };

    #[test]
    fn scoped_workspace_search_covers_doc_content_titles_and_opens_ai_sessions() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings
            .file_path()
            .parent()
            .unwrap()
            .join("scoped-search-ws");
        std::fs::create_dir_all(root.join("知识库")).unwrap();
        std::fs::write(
            root.join("知识库").join("矩阵特征值.md"),
            "这里只写线性变换与对角化推导。\n",
        )
        .unwrap();
        std::fs::write(
            root.join("知识库").join("学习随笔.md"),
            "今天重点复习逆向工程动态调试技巧。\n",
        )
        .unwrap();

        let svc = AiSessionService::new(&root);
        let meta = AiSessionMeta {
            id: "conv-english".into(),
            title: "口语计划讨论".into(),
            updated_at: 1_700_000_123_000,
            message_count: 2,
            ..Default::default()
        };
        svc.save_index(&AiSessionIndex {
            version: 2,
            sessions: vec![meta],
            projects: Vec::new(),
        })
        .unwrap();
        svc.save_session(&AiConversation {
            id: "conv-english".into(),
            title: "口语计划讨论".into(),
            messages: vec![
                AiStoredMessage::new("user", "请给我制定酒店入住英语对话"),
                AiStoredMessage::new("assistant", "先练习前台办理入住与押金确认。"),
            ],
            ..Default::default()
        })
        .unwrap();

        let mut app = App::with_settings(settings).unwrap();
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        let index = Arc::clone(&app.shell.workspace().unwrap().index);
        let _ = index.run_full_index();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let opts = mochi_core::search::SearchOptions::default();

        // 1. 文档内关键词：匹配正文包含“动态调试”的文档
        let doc_res = run_scoped_workspace_search(
            &root,
            Arc::clone(&index),
            None,
            "动态调试",
            &opts,
            search::SearchScope::DocumentContent,
            &cancel,
        );
        assert_eq!(doc_res.groups.len(), 1);
        assert_eq!(doc_res.groups[0].title, "学习随笔");

        // 2. 按标题：即使正文不含“矩阵特征值”，也能按标题搜到文档及会话标题
        let title_res = run_scoped_workspace_search(
            &root,
            Arc::clone(&index),
            None,
            "矩阵特征值",
            &opts,
            search::SearchScope::Title,
            &cancel,
        );
        assert_eq!(title_res.groups.len(), 1);
        assert_eq!(title_res.groups[0].title, "矩阵特征值");

        // 3. 按会话：匹配会话消息内容并点击跳转墨池 AI 高亮该词
        let sess_res = run_scoped_workspace_search(
            &root,
            Arc::clone(&index),
            None,
            "酒店入住",
            &opts,
            search::SearchScope::Session,
            &cancel,
        );
        assert_eq!(sess_res.groups.len(), 1);
        assert_eq!(
            sess_res.groups[0].path,
            format!("{}conv-english", search::AI_SESSION_PATH_PREFIX)
        );
        assert!(!sess_res.groups[0].matches.is_empty());

        app.open_search();
        if let Some(s) = app.overlays.search.as_mut() {
            s.scope = search::SearchScope::Session;
            s.query.set_text("酒店入住");
            s.apply_result(sess_res);
            s.selected = 0;
        }
        app.open_selected_search_row();
        assert!(app.overlays.search.is_none());
        assert_eq!(app.state.view, WorkspaceView::MochiAi);
        assert_eq!(
            app.ai.panel.active.as_ref().map(|c| c.id.as_str()),
            Some("conv-english")
        );
        assert!(app.ai.panel.search_open);
        assert_eq!(app.ai.panel.search_query.text(), "酒店入住");

        drop(index);
        drop(app);
    }

    #[test]
    fn opening_document_search_hit_selects_span_unfolds_heading_and_scrolls_to_center() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let mut doc_text = String::new();
        for i in 1..=60 {
            doc_text.push_str(&format!("Paragraph filler line {i}\n\n"));
        }
        let fold_heading_offset = doc_text.len();
        doc_text.push_str("## 折叠章节\n\n前缀 😀 关键命中词 后缀\n\n");
        for i in 61..=120 {
            doc_text.push_str(&format!("Trailing filler line {i}\n\n"));
        }
        let note = root.join("long_note.md");
        std::fs::write(&note, &doc_text).unwrap();

        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), root.clone(), false);
        app.editor_area = Rect::from_size(0.0, 0.0, 900.0, 480.0);

        assert!(app.shell.open_file(&note));
        assert!(app.doc.toggle_heading_fold(&note, fold_heading_offset));
        assert!(app
            .doc
            .folded_headings_for(&note)
            .contains(&fold_heading_offset));

        let index = Arc::clone(&app.shell.workspace().unwrap().index);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let opts = mochi_core::search::SearchOptions::default();
        let res = run_scoped_workspace_search(
            &root,
            Arc::clone(&index),
            None,
            "关键命中词",
            &opts,
            search::SearchScope::DocumentContent,
            &cancel,
        );
        assert_eq!(res.groups.len(), 1);

        app.open_search();
        if let Some(s) = app.overlays.search.as_mut() {
            s.query.set_text("关键命中词");
            s.apply_result(res);
            // Row 0 is FileHeader, Row 1 is ResultLine
            s.selected = 1;
        }
        app.open_selected_search_row();

        assert!(app.editor_engaged);
        assert!(!app
            .doc
            .folded_headings_for(&note)
            .contains(&fold_heading_offset));
        let buf = app.shell.active_buffer_mut().unwrap();
        let (sel_a, sel_b) = buf.selection();
        let (lo, hi) = (sel_a.min(sel_b), sel_a.max(sel_b));
        assert_eq!(&buf.text()[lo..hi], "关键命中词");
        assert!(app.shell.active_scroll() > 100.0);

        drop(index);
        drop(app);
    }
}
