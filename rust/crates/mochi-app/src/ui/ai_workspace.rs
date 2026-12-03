//! 墨池 AI 独立工作区的会话侧栏。正文复用 assistant 的对话状态和运行时。
use crate::ui::interaction::{HitList, ScrollState};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    text,
    theme::{self, Palette},
    widgets::{FieldLook, TextField},
};
use mochi_core::ai::document_mounts::AiDocumentMountService;
use mochi_core::ai::external_logs::ExternalAgentKind;
use mochi_core::ai::session::{AiProject, AiSessionMeta, AiSessionService};
use mochi_core::metadata_index::MetadataIndexService;
use mochi_core::search::{SearchOptions, SearchService};
mod grouping;
pub use grouping::ViewMode;
#[cfg(test)]
mod grouping_tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentSource {
    #[default]
    Mochi,
    External(ExternalAgentKind),
}

impl AgentSource {
    pub fn is_external(self) -> bool {
        matches!(self, Self::External(_))
    }

    pub fn external_kind(self) -> Option<ExternalAgentKind> {
        match self {
            Self::Mochi => None,
            Self::External(kind) => Some(kind),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mochi => mochi_i18n::text("ui.navigation.item.ai"),
            Self::External(kind) => kind.display_name(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMode {
    #[default]
    All,
    Document,
    Title,
    Session,
}

impl SearchMode {
    pub const ALL: [Self; 4] = [Self::All, Self::Document, Self::Title, Self::Session];

    pub fn label(self) -> &'static str {
        mochi_i18n::text(match self {
            Self::All => "ui.ai_workspace.search.mode.all",
            Self::Document => "ui.ai_workspace.search.mode.document",
            Self::Title => "ui.ai_workspace.search.mode.title",
            Self::Session => "ui.ai_workspace.search.mode.session",
        })
    }

    fn placeholder_key(self) -> &'static str {
        match self {
            Self::All => "ui.ai_workspace.search.placeholder.all",
            Self::Document => "ui.ai_workspace.search.placeholder.document",
            Self::Title => "ui.ai_workspace.search.placeholder.title",
            Self::Session => "ui.ai_workspace.search.placeholder.session",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocSearchHit {
    pub path: PathBuf,
    pub title: String,
    pub rel_path: String,
    pub snippet: Option<String>,
}

pub struct State {
    pub query: TextField,
    pub scroll: f32,
    pub hover: Option<String>,
    pub control_hover: Option<Hit>,
    pub projects: Vec<AiProject>,
    pub view_mode: ViewMode,
    pub search_mode: SearchMode,
    pub agent_source: AgentSource,
    pub external_loading: bool,
    pub external_missing_path: bool,
    pub external_hint: String,
    pub external_matched_ids: HashSet<String>,
    pub collapsed_groups: HashSet<String>,
    pub session_snippets: HashMap<String, String>,
    pub doc_hits: Vec<DocSearchHit>,
    #[allow(clippy::type_complexity)]
    pub cached_search: Option<(
        Option<PathBuf>,
        AgentSource,
        SearchMode,
        String,
        usize,
        usize,
        &'static str,
    )>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            query: TextField::localized(SearchMode::All.placeholder_key()),
            scroll: 0.0,
            hover: None,
            control_hover: None,
            projects: Vec::new(),
            view_mode: ViewMode::Date,
            search_mode: SearchMode::All,
            agent_source: AgentSource::Mochi,
            external_loading: false,
            external_missing_path: false,
            external_hint: String::new(),
            external_matched_ids: HashSet::new(),
            collapsed_groups: Default::default(),
            session_snippets: HashMap::new(),
            doc_hits: Vec::new(),
            cached_search: None,
        }
    }
}

impl State {
    pub fn set_search_mode(&mut self, mode: SearchMode) {
        if self.search_mode != mode {
            self.search_mode = mode;
            self.query.set_localized_placeholder(mode.placeholder_key());
            self.scroll = 0.0;
            self.invalidate_search();
        }
    }

    pub fn invalidate_search(&mut self) {
        self.cached_search = None;
    }

    pub fn sync_search(
        &mut self,
        workspace: Option<(&Path, &Arc<MetadataIndexService>)>,
        sessions: &[AiSessionMeta],
    ) {
        let raw_query = self.query.text().trim().to_owned();
        if raw_query.is_empty()
            || !crate::ui::settings_values::boolean("sidebar.top.aiSearch", true)
        {
            self.cached_search = None;
            self.session_snippets.clear();
            self.doc_hits.clear();
            return;
        }
        let root_buf = workspace.map(|(r, _)| r.to_path_buf());
        let key = (
            root_buf,
            self.agent_source,
            self.search_mode,
            raw_query.clone(),
            sessions.len(),
            self.external_matched_ids.len(),
            mochi_i18n::locale(),
        );
        if self.cached_search.as_ref() == Some(&key) {
            return;
        }
        self.cached_search = Some(key);
        self.session_snippets.clear();
        self.doc_hits.clear();

        if self.agent_source.is_external()
            && matches!(self.search_mode, SearchMode::All | SearchMode::Session)
        {
            for id in &self.external_matched_ids {
                self.session_snippets.insert(
                    id.clone(),
                    mochi_i18n::text("ui.ai_workspace.search.external_match").into(),
                );
            }
        }

        let Some((root, index)) = workspace else {
            return;
        };
        let q_lower = raw_query.to_lowercase();

        if matches!(
            self.search_mode,
            SearchMode::All | SearchMode::Document | SearchMode::Title
        ) {
            let mut seen_paths = HashSet::<String>::new();
            if matches!(self.search_mode, SearchMode::All | SearchMode::Document) {
                let res = SearchService::new(root, Arc::clone(index)).search(
                    &raw_query,
                    &SearchOptions {
                        max_results: 40,
                        max_per_file: 2,
                        ..Default::default()
                    },
                );
                for g in res.groups {
                    if self.search_mode == SearchMode::Document && g.matches.is_empty() {
                        continue;
                    }
                    seen_paths.insert(g.path.clone());
                    let snippet = g
                        .matches
                        .first()
                        .map(|m| m.content.trim().to_owned())
                        .filter(|s| !s.is_empty());
                    self.doc_hits.push(DocSearchHit {
                        path: PathBuf::from(&g.path),
                        title: g.title,
                        rel_path: g.rel_path,
                        snippet,
                    });
                }
            }
            if matches!(self.search_mode, SearchMode::All | SearchMode::Title) {
                let mut candidates = index.list_indexed_files();
                if candidates.is_empty() {
                    candidates = collect_workspace_file_titles(root);
                }
                for cand in candidates {
                    if seen_paths.contains(&cand.path) {
                        continue;
                    }
                    if cand.title.to_lowercase().contains(&q_lower)
                        || Path::new(&cand.rel_path)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .is_some_and(|stem| stem.to_lowercase().contains(&q_lower))
                    {
                        seen_paths.insert(cand.path.clone());
                        self.doc_hits.push(DocSearchHit {
                            path: PathBuf::from(&cand.path),
                            title: cand.title,
                            rel_path: cand.rel_path,
                            snippet: None,
                        });
                        if self.doc_hits.len() >= 40 {
                            break;
                        }
                    }
                }
            }
        }

        if self.agent_source.is_external() {
            return;
        }

        if matches!(self.search_mode, SearchMode::All | SearchMode::Session) {
            let svc = AiSessionService::new(root);
            for meta in sessions {
                let Some(conv) = svc.load_session(&meta.id) else {
                    continue;
                };
                for msg in &conv.messages {
                    if msg.is_hidden() {
                        continue;
                    }
                    if let Some(snippet) = extract_snippet(msg.content(), &q_lower) {
                        self.session_snippets.insert(meta.id.clone(), snippet);
                        break;
                    }
                }
            }
        }

        if matches!(self.search_mode, SearchMode::All | SearchMode::Document)
            && !self.doc_hits.is_empty()
        {
            let mounts = AiDocumentMountService::new(root).load().mounts;
            let matched_rel: HashSet<String> = self
                .doc_hits
                .iter()
                .map(|d| mochi_core::paths::to_forward_slashes(&d.rel_path).to_lowercase())
                .collect();
            for meta in sessions {
                if self.session_snippets.contains_key(&meta.id) {
                    continue;
                }
                for mount in mounts.iter().filter(|m| m.session_id() == meta.id.as_str()) {
                    let norm =
                        mochi_core::paths::to_forward_slashes(mount.document_relative_path())
                            .to_lowercase();
                    let label = Path::new(mount.document_relative_path())
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(mount.document_relative_path());
                    if matched_rel.contains(&norm) || label.to_lowercase().contains(&q_lower) {
                        self.session_snippets.insert(
                            meta.id.clone(),
                            mochi_i18n::message(
                                "ui.ai_workspace.search.linked_document",
                                &[("title", label.to_owned())],
                            ),
                        );
                        break;
                    }
                }
            }
        }
    }
}

fn collect_workspace_file_titles(root: &Path) -> Vec<mochi_core::metadata_index::FtsCandidate> {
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
                ".md" | ".mc" | ".mdx" | ".mcb" | ".txt" | ".exam"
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
            if out.len() >= 500 {
                return out;
            }
        }
    }
    out
}

fn extract_snippet(content: &str, q_lower: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.contains(q_lower) {
            let chars: Vec<char> = trimmed.chars().collect();
            if chars.len() <= 48 {
                return Some(trimmed.to_owned());
            }
            let q_chars: Vec<char> = q_lower.chars().collect();
            let lower_chars: Vec<char> = lower.chars().collect();
            let pos = lower_chars
                .windows(q_chars.len().max(1))
                .position(|w| w == q_chars.as_slice())
                .unwrap_or(0);
            let start = pos.saturating_sub(10);
            let end = (start + 44).min(chars.len());
            let mut s: String = chars[start..end].iter().collect();
            if start > 0 {
                s.insert(0, '…');
            }
            if end < chars.len() {
                s.push('…');
            }
            return Some(s);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    AgentSourceMenu,
    ConfigureExternalPath,
    New,
    Query,
    SearchMode(SearchMode),
    Open(String),
    OpenDocument(PathBuf),
    Delete(String),
    View(ViewMode),
    ToggleGroup(String),
    ProjectMenu(Option<String>),
}
#[derive(Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub list: Rect,
    pub height: f32,
    pub rows: Vec<(Rect, AiSessionMeta)>,
    pub doc_rows: Vec<(Rect, DocSearchHit)>,
    pub groups: Vec<(Rect, grouping::Heading)>,
}
impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(
                    h,
                    Hit::AgentSourceMenu
                        | Hit::New
                        | Hit::Query
                        | Hit::View(_)
                        | Hit::SearchMode(_)
                ) || self.list.contains(x, y))
            })
            .map(|(_, h)| h.clone())
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.height, self.list.height()).max_offset()
    }
    pub fn query(&self) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&Hit::Query)
    }
    pub fn agent_source_menu(&self) -> Option<Rect> {
        self.rect_of(&Hit::AgentSourceMenu)
    }
    pub fn rect_of(&self, target: &Hit) -> Option<Rect> {
        HitList::new(&self.entries).last_rect(target)
    }
}
pub fn layout(s: &State, sessions: &[AiSessionMeta], area: Rect) -> Layout {
    let show_title = crate::ui::settings_values::boolean("sidebar.top.aiTitle", true);
    let show_new = crate::ui::settings_values::boolean("sidebar.top.aiNew", true);
    let show_search = crate::ui::settings_values::boolean("sidebar.top.aiSearch", true);
    let has_heading = show_title || show_new;
    let query_top = area.top + if has_heading { 42.0 } else { 6.0 };
    let mode_top = query_top + 38.0;
    let mut lay = Layout {
        list: Rect::new(
            area.left,
            if show_search {
                mode_top + 30.0
            } else if has_heading {
                area.top + 52.0
            } else {
                area.top + 6.0
            },
            area.right,
            area.bottom,
        ),
        ..Default::default()
    };
    if show_new {
        lay.entries.push((
            Rect::new(
                area.right - 42.0,
                area.top + 6.0,
                area.right - 12.0,
                area.top + 36.0,
            ),
            Hit::New,
        ));
    }
    if has_heading {
        let right = area.right - if show_new { 48.0 } else { 12.0 };
        let view_rect = Rect::from_size(right - 30.0, area.top + 6.0, 30.0, 30.0);
        lay.entries
            .push((view_rect, Hit::View(s.view_mode.toggled())));
        if show_title {
            let max_selector_right = (view_rect.left - 6.0).max(area.left + 64.0);
            let desired_w = text::measure(s.agent_source.label(), TextStyle::Label) + 54.0;
            let selector_right = (area.left + 10.0 + desired_w).min(max_selector_right);
            lay.entries.push((
                Rect::new(
                    area.left + 10.0,
                    area.top + 6.0,
                    selector_right,
                    area.top + 36.0,
                ),
                Hit::AgentSourceMenu,
            ));
        }
    }
    if show_search {
        lay.entries.push((
            Rect::new(
                area.left + 10.0,
                query_top,
                area.right - 10.0,
                query_top + 34.0,
            ),
            Hit::Query,
        ));
        let bar_left = area.left + 10.0;
        let bar_w = (area.width() - 20.0).max(80.0);
        let gap = 4.0;
        let tab_w = ((bar_w - gap * 3.0) / 4.0).floor().max(18.0);
        for (idx, mode) in SearchMode::ALL.into_iter().enumerate() {
            let left = bar_left + idx as f32 * (tab_w + gap);
            let right = if idx == 3 {
                (area.right - 10.0).max(left + tab_w)
            } else {
                left + tab_w
            };
            lay.entries.push((
                Rect::new(left, mode_top, right, mode_top + 24.0),
                Hit::SearchMode(mode),
            ));
        }
    }
    let query = if show_search {
        s.query.text().trim().to_lowercase()
    } else {
        String::new()
    };
    let sessions = if query.is_empty() {
        sessions.to_vec()
    } else {
        sessions
            .iter()
            .filter(|m| {
                let title_match = m.title.to_lowercase().contains(&query)
                    || m.project_id.as_ref().is_some_and(|id| {
                        s.projects
                            .iter()
                            .any(|p| &p.id == id && p.name.to_lowercase().contains(&query))
                    });
                let snippet_match = s.session_snippets.contains_key(&m.id);
                match s.search_mode {
                    SearchMode::All | SearchMode::Session => title_match || snippet_match,
                    SearchMode::Title => title_match,
                    SearchMode::Document => snippet_match,
                }
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let is_external = s.agent_source.is_external();
    let mut y = lay.list.top + 4.0 - s.scroll;
    for (heading, sessions) in grouping::groups(s.view_mode, &s.projects, sessions) {
        let r = Rect::new(area.left + 12.0, y, area.right - 12.0, y + 30.0);
        let collapsed = query.is_empty() && s.collapsed_groups.contains(&heading.id);
        if heading.project && query.is_empty() {
            lay.entries.push((r, Hit::ToggleGroup(heading.id.clone())));
        }
        if heading.project && !is_external {
            lay.entries.push((
                Rect::from_size(r.right - 28.0, r.top + 1.0, 28.0, 28.0),
                Hit::ProjectMenu(heading.id.strip_prefix("project:").map(str::to_owned)),
            ));
        }
        lay.groups.push((
            r,
            grouping::Heading {
                collapsed,
                ..heading
            },
        ));
        y += 30.0;
        if !collapsed {
            for m in sessions {
                let has_snippet = !query.is_empty() && s.session_snippets.contains_key(&m.id);
                let row_h = if has_snippet { 48.0 } else { 34.0 };
                let r = Rect::new(area.left + 8.0, y, area.right - 8.0, y + row_h);
                lay.entries.push((r, Hit::Open(m.id.clone())));
                if !is_external {
                    lay.entries.push((
                        Rect::new(r.right - 32.0, r.top + 3.0, r.right - 4.0, r.top + 31.0),
                        Hit::Delete(m.id.clone()),
                    ));
                }
                lay.rows.push((r, m));
                y += row_h + 2.0;
            }
        }
        y += 8.0;
    }
    if !query.is_empty()
        && matches!(
            s.search_mode,
            SearchMode::All | SearchMode::Document | SearchMode::Title
        )
        && !s.doc_hits.is_empty()
    {
        let r = Rect::new(area.left + 12.0, y, area.right - 12.0, y + 30.0);
        lay.groups.push((
            r,
            grouping::Heading {
                id: "docs".into(),
                title: mochi_i18n::message(
                    "ui.ai_workspace.search.document_matches",
                    &[("count", s.doc_hits.len().to_string())],
                ),
                project: false,
                collapsed: false,
            },
        ));
        y += 30.0;
        for doc in &s.doc_hits {
            let row_h = if doc.snippet.is_some() { 48.0 } else { 34.0 };
            let r = Rect::new(area.left + 8.0, y, area.right - 8.0, y + row_h);
            lay.entries.push((r, Hit::OpenDocument(doc.path.clone())));
            lay.doc_rows.push((r, doc.clone()));
            y += row_h + 2.0;
        }
        y += 8.0;
    }
    if is_external
        && lay.groups.is_empty()
        && lay.doc_rows.is_empty()
        && !s.external_loading
        && query.is_empty()
    {
        let btn = Rect::from_size(
            area.left + 18.0,
            lay.list.top + 78.0,
            (area.width() - 36.0).clamp(96.0, 164.0),
            30.0,
        );
        lay.entries.push((btn, Hit::ConfigureExternalPath));
        y = y.max(btn.bottom + 12.0);
    }
    lay.height = y + s.scroll - lay.list.top + 4.0;
    lay
}
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    s: &mut State,
    lay: &Layout,
    active: Option<&str>,
    focused: bool,
    streaming: bool,
    p: &Palette,
) {
    list.push_clip(area);
    list.rect(area, p.area_sidebar_default);
    let is_external = s.agent_source.is_external();
    for (r, h) in &lay.entries {
        if *h == Hit::AgentSourceMenu {
            let hovered = s.control_hover.as_ref() == Some(h);
            if hovered {
                list.hover_fill(*r, theme::RADIUS_CONTROL, p);
                list.rounded_border(*r, theme::RADIUS_CONTROL, p.border);
            } else if is_external {
                list.rounded_rect(*r, theme::RADIUS_CONTROL, p.surface);
                list.rounded_border(*r, theme::RADIUS_CONTROL, p.border);
            }
            list.icon_centered(
                Rect::new(r.left + 6.0, r.top, r.left + 26.0, r.bottom),
                Icon::BOT,
                16.0,
                if is_external {
                    p.accent_text()
                } else {
                    p.foreground
                },
            );
            let text_right = (r.right - 22.0).max(r.left + 30.0);
            list.text(
                Rect::new(r.left + 30.0, r.top + 6.0, text_right, r.bottom - 4.0),
                text::ellipsize(
                    s.agent_source.label(),
                    TextStyle::Label,
                    (text_right - (r.left + 30.0)).max(0.0),
                ),
                TextStyle::Label,
                p.foreground,
            );
            list.icon_centered(
                Rect::new(r.right - 20.0, r.top, r.right - 4.0, r.bottom),
                Icon::CHEVRON_DOWN,
                12.0,
                p.muted,
            );
        }
        if *h == Hit::New {
            if s.control_hover.as_ref() == Some(h) {
                list.hover_fill(*r, theme::RADIUS_CONTROL, p);
            }
            list.rounded_border(*r, theme::RADIUS_CONTROL, p.border);
            list.icon_centered(
                *r,
                if is_external {
                    Icon::REFRESH_CW
                } else {
                    Icon::PLUS
                },
                15.0,
                if !is_external && streaming {
                    p.border
                } else {
                    p.muted
                },
            );
        }
        if matches!(h, Hit::View(_)) {
            let hovered = s.control_hover.as_ref() == Some(h);
            if hovered {
                list.hover_fill(*r, theme::RADIUS_CONTROL, p);
            } else {
                list.rounded_rect(*r, theme::RADIUS_CONTROL, p.surface);
            }
            list.rounded_border(*r, theme::RADIUS_CONTROL, p.border);
            list.icon_centered(*r, s.view_mode.icon(), 16.0, p.foreground);
        }
        if let Hit::SearchMode(mode) = h {
            let is_active = *mode == s.search_mode;
            let hovered = s.control_hover.as_ref() == Some(h);
            if is_active {
                list.rounded_rect(
                    *r,
                    theme::RADIUS_CONTROL,
                    p.selection_background_on(p.area_sidebar_default),
                );
                list.rounded_border(*r, theme::RADIUS_CONTROL, p.selection_border());
            } else {
                if hovered {
                    list.hover_fill(*r, theme::RADIUS_CONTROL, p);
                }
                list.rounded_border(*r, theme::RADIUS_CONTROL, p.border);
            }
            list.text_aligned(
                *r,
                mode.label(),
                TextStyle::Tiny,
                if is_active {
                    p.accent_text()
                } else if hovered {
                    p.foreground
                } else {
                    p.muted
                },
                Align::Center,
            );
        }
    }
    if let Some(r) = lay.query() {
        s.query.paint(list, r, focused, p, FieldLook::search(p));
    }
    list.push_clip(lay.list);
    if lay.groups.is_empty() && lay.doc_rows.is_empty() {
        let searching = crate::ui::settings_values::boolean("sidebar.top.aiSearch", true)
            && !s.query.is_empty();
        if is_external && s.external_loading {
            list.text(
                Rect::new(
                    area.left + 18.0,
                    lay.list.top + 18.0,
                    area.right - 18.0,
                    lay.list.top + 42.0,
                ),
                mochi_i18n::message(
                    "ui.ai_workspace.search.external_loading",
                    &[("agent", s.agent_source.label().to_owned())],
                ),
                TextStyle::Caption,
                p.muted,
            );
        } else if is_external && !searching {
            list.text(
                Rect::new(
                    area.left + 18.0,
                    lay.list.top + 18.0,
                    area.right - 18.0,
                    lay.list.top + 40.0,
                ),
                mochi_i18n::message(
                    "ui.ai_workspace.search.external_empty",
                    &[("agent", s.agent_source.label().to_owned())],
                ),
                TextStyle::Caption,
                p.foreground,
            );
            let hint = if s.external_hint.trim().is_empty() {
                mochi_i18n::text("ui.ai_workspace.search.external_path_hint").to_owned()
            } else {
                mochi_i18n::message(
                    "ui.ai_workspace.search.external_detected_path",
                    &[("path", s.external_hint.clone())],
                )
            };
            list.text(
                Rect::new(
                    area.left + 18.0,
                    lay.list.top + 44.0,
                    area.right - 18.0,
                    lay.list.top + 68.0,
                ),
                text::ellipsize(&hint, TextStyle::Tiny, (area.width() - 36.0).max(40.0)),
                TextStyle::Tiny,
                p.muted,
            );
            if let Some((btn, _)) = lay
                .entries
                .iter()
                .find(|(_, hit)| *hit == Hit::ConfigureExternalPath)
            {
                let hovered = s.control_hover.as_ref() == Some(&Hit::ConfigureExternalPath);
                list.rounded_rect(
                    *btn,
                    theme::RADIUS_CONTROL,
                    if hovered {
                        p.surface_elevated
                    } else {
                        p.surface
                    },
                );
                list.rounded_border(
                    *btn,
                    theme::RADIUS_CONTROL,
                    if hovered {
                        p.selection_border()
                    } else {
                        p.border
                    },
                );
                list.text_aligned(
                    *btn,
                    mochi_i18n::text("ui.ai_workspace.external.configure_path"),
                    TextStyle::Caption,
                    if hovered {
                        p.accent_text()
                    } else {
                        p.foreground
                    },
                    Align::Center,
                );
            }
        } else {
            list.text(
                Rect::new(
                    area.left + 18.0,
                    lay.list.top + 18.0,
                    area.right - 18.0,
                    lay.list.top + 42.0,
                ),
                if searching {
                    mochi_i18n::text("ui.ai_workspace.empty.search")
                } else {
                    mochi_i18n::text("ui.ai_workspace.empty.sessions")
                },
                TextStyle::Caption,
                p.muted,
            );
        }
    }
    for (r, heading) in &lay.groups {
        if r.bottom < lay.list.top || r.top > lay.list.bottom {
            continue;
        }
        if heading.project {
            list.icon_centered(
                Rect::from_size(r.left + 2.0, r.top + 6.0, 18.0, 18.0),
                if heading.collapsed {
                    Icon::FOLDER
                } else {
                    Icon::FOLDER_OPEN
                },
                16.0,
                p.muted,
            );
        }
        let left = r.left + if heading.project { 28.0 } else { 4.0 };
        let right = r.right
            - if heading.project && !is_external {
                30.0
            } else {
                0.0
            };
        list.text(
            Rect::new(left, r.top + 6.0, right, r.bottom - 4.0),
            text::ellipsize(&heading.title, TextStyle::Caption, right - left),
            TextStyle::Caption,
            p.muted,
        );
        if heading.project && !is_external {
            let menu_rect = Rect::from_size(r.right - 28.0, r.top + 1.0, 28.0, 28.0);
            let hit = Hit::ProjectMenu(heading.id.strip_prefix("project:").map(str::to_owned));
            if s.control_hover.as_ref() == Some(&hit) {
                list.hover_fill(menu_rect, theme::RADIUS_CONTROL, p);
            }
            list.icon_centered(menu_rect, Icon::MORE_HORIZONTAL, 15.0, p.muted);
        }
    }
    for (r, m) in &lay.rows {
        if r.bottom < lay.list.top || r.top > lay.list.bottom {
            continue;
        }
        if active == Some(m.id.as_str()) {
            list.rounded_rect(*r, theme::RADIUS_CONTROL, p.surface);
            list.rounded_border(*r, theme::RADIUS_CONTROL, p.selection_border());
        } else if s.hover.as_deref() == Some(&m.id) {
            list.hover_fill(*r, theme::RADIUS_CONTROL, p);
        }
        let color = m
            .color
            .as_ref()
            .and_then(|color| mochi_core::color::parse_hex_u32(color))
            .unwrap_or(p.foreground);
        let inset = if s.view_mode == ViewMode::Project {
            32.0
        } else {
            12.0
        };
        let trailing_pad = if is_external { 10.0 } else { 34.0 };
        let snippet = if s.query.is_empty() {
            None
        } else {
            s.session_snippets.get(&m.id)
        };
        if let Some(snippet) = snippet {
            list.text(
                Rect::new(
                    r.left + inset,
                    r.top + 5.0,
                    r.right - trailing_pad,
                    r.top + 24.0,
                ),
                text::ellipsize(
                    &m.title,
                    TextStyle::Label,
                    (r.width() - inset - trailing_pad).max(0.0),
                ),
                TextStyle::Label,
                color,
            );
            list.text(
                Rect::new(r.left + inset, r.top + 25.0, r.right - 10.0, r.bottom - 4.0),
                text::ellipsize(
                    snippet,
                    TextStyle::Tiny,
                    (r.width() - inset - 10.0).max(0.0),
                ),
                TextStyle::Tiny,
                p.muted,
            );
        } else {
            list.text(
                Rect::new(
                    r.left + inset,
                    r.top + 7.0,
                    r.right - trailing_pad,
                    r.bottom - 5.0,
                ),
                text::ellipsize(
                    &m.title,
                    TextStyle::Label,
                    (r.width() - inset - trailing_pad).max(0.0),
                ),
                TextStyle::Label,
                color,
            );
        }
        if !is_external && !streaming && s.hover.as_deref() == Some(&m.id) {
            list.icon_centered(
                Rect::new(r.right - 32.0, r.top + 3.0, r.right - 4.0, r.top + 31.0),
                Icon::TRASH2,
                13.0,
                p.muted,
            );
        }
    }
    for (r, doc) in &lay.doc_rows {
        if r.bottom < lay.list.top || r.top > lay.list.bottom {
            continue;
        }
        let hit = Hit::OpenDocument(doc.path.clone());
        if s.control_hover.as_ref() == Some(&hit) {
            list.hover_fill(*r, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(
            Rect::from_size(r.left + 10.0, r.top + 8.0, 16.0, 18.0),
            Icon::FILE_TEXT,
            14.0,
            p.accent,
        );
        if let Some(snippet) = &doc.snippet {
            list.text(
                Rect::new(r.left + 30.0, r.top + 5.0, r.right - 10.0, r.top + 24.0),
                text::ellipsize(&doc.title, TextStyle::Label, (r.width() - 40.0).max(0.0)),
                TextStyle::Label,
                p.foreground,
            );
            list.text(
                Rect::new(r.left + 30.0, r.top + 25.0, r.right - 10.0, r.bottom - 4.0),
                text::ellipsize(snippet, TextStyle::Tiny, (r.width() - 40.0).max(0.0)),
                TextStyle::Tiny,
                p.muted,
            );
        } else {
            list.text(
                Rect::new(r.left + 30.0, r.top + 7.0, r.right - 10.0, r.bottom - 5.0),
                text::ellipsize(&doc.title, TextStyle::Label, (r.width() - 40.0).max(0.0)),
                TextStyle::Label,
                p.foreground,
            );
        }
    }
    list.pop_clip();
    if let Some(Hit::View(mode)) = &s.control_hover {
        if let Some((rect, _)) = lay.entries.iter().find(|(_, hit)| *hit == Hit::View(*mode)) {
            let label = s.view_mode.tooltip();
            let width = text::measure(label, TextStyle::Tiny) + 16.0;
            let left = (rect.right - width).max(area.left + 4.0);
            let tip = Rect::from_size(left, rect.bottom + 4.0, width, 26.0);
            list.rounded_rect(tip, theme::RADIUS_CONTROL, p.surface_elevated);
            list.rounded_border(tip, theme::RADIUS_CONTROL, p.border);
            list.text(
                Rect::new(
                    tip.left + 8.0,
                    tip.top + 5.0,
                    tip.right - 8.0,
                    tip.bottom - 3.0,
                ),
                label,
                TextStyle::Tiny,
                p.foreground,
            );
        }
    }
    list.pop_clip();
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_search_labels_follow_current_locale() {
        use crate::ui::draw::DrawCmd;

        let mut state = State::default();
        state.set_search_mode(SearchMode::Session);
        let area = Rect::new(0.0, 0.0, 320.0, 600.0);
        for (locale, labels) in [
            (
                "zh-CN",
                ["全部", "文档内", "按标题", "按会话", "按会话搜索标题与内容"],
            ),
            ("en", ["All", "In docs", "Titles", "Chats", "Search chats"]),
        ] {
            mochi_i18n::with_locale(locale, || {
                let layout = layout(&state, &[], area);
                let mut list = DrawList::new();
                paint(
                    &mut list,
                    area,
                    &mut state,
                    &layout,
                    None,
                    false,
                    false,
                    theme::tokens().palette(false),
                );
                for label in labels {
                    assert!(
                        list.cmds().iter().any(|cmd| {
                            matches!(cmd, DrawCmd::Text { text, .. } if text == label)
                        }),
                        "Missing {locale} search label: {label}"
                    );
                }
            });
        }
    }

    #[test]
    fn query_filters_and_delete_wins() {
        let mut s = State::default();
        s.query.set_text("墨池");
        let sessions = vec![
            AiSessionMeta {
                id: "a".into(),
                title: "墨池讨论".into(),
                ..Default::default()
            },
            AiSessionMeta {
                id: "b".into(),
                title: "其他".into(),
                ..Default::default()
            },
        ];
        let lay = layout(&s, &sessions, Rect::new(0.0, 0.0, 260.0, 700.0));
        assert_eq!(lay.rows.len(), 1);
        let row = lay.rows[0].0;
        assert_eq!(
            lay.hit(row.right - 16.0, row.top + 16.0),
            Some(Hit::Delete("a".into()))
        );
        let mut list = DrawList::new();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 260.0, 700.0),
            &mut s,
            &lay,
            None,
            false,
            false,
            super::super::theme::tokens().palette(false),
        );
        assert!(list.finish().is_ok());
    }

    #[test]
    fn hidden_ai_sidebar_controls_do_not_leave_hits_or_apply_stale_query() {
        use mochi_core::app_settings::{self, AppSettings, SettingValue};

        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                crate::ui::settings_values::reset();
            }
        }

        let _reset = Reset;
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = AppSettings::new(fixture.service());
        for key in [
            "sidebar.top.aiTitle",
            "sidebar.top.aiNew",
            "sidebar.top.aiSearch",
        ] {
            settings.write(
                app_settings::descriptor(key).unwrap(),
                &SettingValue::Bool(false),
            );
        }
        crate::ui::settings_values::load(&settings);

        let mut state = State::default();
        state.query.set_text("does-not-match");
        let sessions = vec![AiSessionMeta {
            id: "session-1".into(),
            title: "Visible session".into(),
            ..Default::default()
        }];
        let area = Rect::new(0.0, 0.0, 280.0, 600.0);
        let layout = layout(&state, &sessions, area);
        assert_eq!(layout.list.top, area.top + 6.0);
        assert!(layout.query().is_none());
        assert!(layout
            .rows
            .iter()
            .any(|(_, session)| session.id == "session-1"));
        let row = &layout.rows[0];
        assert_eq!(
            layout.hit(
                (row.0.left + row.0.right) / 2.0,
                (row.0.top + row.0.bottom) / 2.0
            ),
            Some(Hit::Open("session-1".into()))
        );
        assert!(!layout.entries.iter().any(|(_, hit)| *hit == Hit::New));
    }

    #[test]
    fn single_grouping_toggle_and_multimode_search_cover_docs_titles_and_sessions() {
        use mochi_core::ai::session::{AiConversation, AiSessionIndex, AiStoredMessage};

        crate::ui::settings_values::reset();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(
            root.join("notes").join("滑动窗口笔记.md"),
            "# 滑动窗口笔记\n\n双指针收缩区间求最短子数组。\n",
        )
        .unwrap();

        let index = Arc::new(MetadataIndexService::new(&root));
        let _ = index.open();
        let _ = index.run_full_index();

        let svc = AiSessionService::new(&root);
        let meta = AiSessionMeta {
            id: "sess-eng".into(),
            title: "日常对话记录".into(),
            updated_at: 1_700_000_000_000,
            message_count: 2,
            ..Default::default()
        };
        svc.save_index(&AiSessionIndex {
            version: 2,
            sessions: vec![meta.clone()],
            projects: Vec::new(),
        })
        .unwrap();
        svc.save_session(&AiConversation {
            id: "sess-eng".into(),
            title: "日常对话记录".into(),
            messages: vec![
                AiStoredMessage::new("user", "帮我准备英语机场值机口语练习"),
                AiStoredMessage::new("assistant", "好的，先从登机牌与行李托运开始。"),
            ],
            ..Default::default()
        })
        .unwrap();

        let mut s = State::default();
        let area = Rect::new(0.0, 0.0, 280.0, 700.0);
        let initial = layout(&s, std::slice::from_ref(&meta), area);
        let view_buttons: Vec<_> = initial
            .entries
            .iter()
            .filter(|(_, h)| matches!(h, Hit::View(_)))
            .collect();
        assert_eq!(view_buttons.len(), 1);
        assert_eq!(view_buttons[0].1, Hit::View(ViewMode::Project));

        // 1. 文档内关键词搜索
        s.set_search_mode(SearchMode::Document);
        s.query.set_text("双指针");
        s.sync_search(Some((&root, &index)), std::slice::from_ref(&meta));
        let doc_lay = layout(&s, std::slice::from_ref(&meta), area);
        assert_eq!(doc_lay.doc_rows.len(), 1);
        assert_eq!(doc_lay.doc_rows[0].1.title, "滑动窗口笔记");

        // 2. 按标题搜索
        s.set_search_mode(SearchMode::Title);
        s.query.set_text("滑动窗口");
        s.sync_search(Some((&root, &index)), std::slice::from_ref(&meta));
        let title_lay = layout(&s, std::slice::from_ref(&meta), area);
        assert_eq!(title_lay.doc_rows.len(), 1);
        assert!(title_lay.rows.is_empty());

        // 3. 按会话内容搜索
        s.set_search_mode(SearchMode::Session);
        s.query.set_text("机场值机");
        s.sync_search(Some((&root, &index)), std::slice::from_ref(&meta));
        let sess_lay = layout(&s, std::slice::from_ref(&meta), area);
        assert_eq!(sess_lay.rows.len(), 1);
        assert!(s
            .session_snippets
            .get("sess-eng")
            .is_some_and(|snip| snip.contains("机场值机")));

        drop(index);
    }
}
