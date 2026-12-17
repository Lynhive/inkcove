//! C-007 macOS 宿主：三态 chrome 的模型供给、侧栏树、欢迎 / Home 数据、最近工作区持久化。
//!
//! 这里只做 `ui::chrome` / `welcome` / `home` / `sidebar` / `navigation` / `tab_bar` /
//! `outline` / `status_bar` 的「model → layout → paint / hit」接线；不复制 UI 产品逻辑。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use crate::platform_macos::tabs::MainView;
use crate::platform_macos::with_runtime;
use crate::platform_macos::Runtime;
use crate::ui::chrome::{Chrome, ChromeState, RightPanel, WorkspaceView};
use crate::ui::draw::DrawList;
use crate::ui::layout::Rect;
use crate::ui::navigation::{self, NavHit, NavItem, NavLayout, NavModel};
use crate::ui::theme;
use crate::ui::tree_row::Row;
use crate::ui::widgets::TextField;

impl Runtime {
    // ---------------------------------------------------------------
    // chrome state / layout
    // ---------------------------------------------------------------

    pub fn chrome_state(&self) -> ChromeState {
        let mut state = ChromeState::default();
        state.dark = self.dark;
        state.view = match self.main_view {
            MainView::Editor => WorkspaceView::Editor,
            MainView::Page(page) => page.workspace_view(),
            _ => WorkspaceView::Home,
        };
        state.workspace_name = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        state.sidebar_visible = !matches!(self.main_view, MainView::Page(_));
        state.navigation_collapsed = self.nav_collapsed_effective();
        state.navigation_width = self.navigation_width;
        state.sidebar_width = self.sidebar_width;
        state.ai_panel_width = self.ai_panel_width;
        state.right_toolbar_hover = self.right_toolbar_hover;
        state.disabled_right_panels =
            crate::platform_macos::actions::DISABLED_RIGHT_PANELS.to_vec();
        state.outline_in_ai_sidebar = self.main_view == MainView::Editor && self.outline_visible;
        state.right_panel = RightPanel::Outline;
        state.main_file_open = self.main_view == MainView::Editor && self.active.is_some();
        state.status_text = match self.active_tab() {
            Some(tab) if self.main_view == MainView::Editor => {
                let state = if tab.conflict {
                    "与磁盘冲突"
                } else if tab.buffer.dirty() {
                    "有改动"
                } else {
                    "已保存"
                };
                let (words, chars) = crate::platform_macos::host::status_counts(tab.buffer.text());
                format!("{state} · {words} 字 / {chars} 字符")
            }
            _ => String::new(),
        };
        state
    }

    /// 取「无自绘 title_bar」的 chrome：把 viewport 上移一个 title_bar 高度，
    /// 让 `Chrome::build` 的 32pt title_bar 行落到可见区之外（原生 NSWindow 标题栏才是唯一的）。
    pub fn build_chrome(&self, width: f32, height: f32) -> Chrome {
        let state = self.chrome_state();
        let title_h = crate::ui::chrome::configured_layout().title_bar_height;
        Chrome::build(
            &state,
            Rect::new(0.0, -title_h, width.max(1.0), height.max(1.0)),
        )
    }

    /// 当前 chrome 的编辑器主区（Home 时是仪表盘区域）。
    pub fn editor_area(&self, width: f32, height: f32) -> Rect {
        let chrome = self.build_chrome(width, height);
        chrome.tree.rect(chrome.editor)
    }

    // ---------------------------------------------------------------
    // Welcome
    // ---------------------------------------------------------------

    pub fn recent_items(&self) -> Vec<crate::ui::welcome::RecentWorkspaceItem> {
        self.recent
            .iter()
            .map(|path| crate::ui::welcome::RecentWorkspaceItem {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned()),
                path_display: path.to_string_lossy().into_owned(),
            })
            .collect()
    }

    /// 欢迎页命中（重新布局算一次，和 paint 共用 `ui::welcome::paint`）。
    pub fn welcome_hit_at(&self, width: f32, height: f32, x: f32, y: f32) -> Option<crate::ui::welcome::WelcomeHit> {
        let palette = theme::configured_palette(self.dark);
        let area = Rect::from_size(0.0, 0.0, width, height);
        let recent = self.recent_items();
        let model = crate::ui::welcome::WelcomeModel {
            recent: &recent,
            agents: &self.welcome_agents,
            dark: self.dark,
            hover: self.welcome_hover,
        };
        let mut list = DrawList::new();
        let layout = crate::ui::welcome::paint(&mut list, area, &model, &palette);
        layout.hit(x, y)
    }

    // ---------------------------------------------------------------
    // Sidebar file tree
    // ---------------------------------------------------------------

    /// 由 `Runtime.files`（扁平、已排序）生成目录层级，再按展开状态压平成 `Vec<Row>`。
    pub fn sidebar_rows(&self) -> Vec<Row> {
        let Some(root) = &self.workspace else {
            return Vec::new();
        };
        let mut children: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        let mut add = |parent: &Path, child: &Path| {
            let entry = children.entry(parent.to_path_buf()).or_default();
            if !entry.iter().any(|existing| existing == child) {
                entry.push(child.to_path_buf());
            }
        };
        for file in &self.files {
            let mut ancestors: Vec<PathBuf> = Vec::new();
            let mut current = file.parent();
            while let Some(dir) = current {
                if dir == root.as_path() || !dir.starts_with(root) {
                    break;
                }
                ancestors.push(dir.to_path_buf());
                current = dir.parent();
            }
            if ancestors.is_empty() {
                add(root, file);
            } else {
                add(root, &ancestors[0]);
                for pair in ancestors.windows(2) {
                    add(&pair[0], &pair[1]);
                }
                for dir in &ancestors {
                    dirs.insert(dir.clone());
                }
                dirs.insert(root.clone());
                let nearest = ancestors.last().unwrap();
                add(nearest, file);
            }
        }
        // dirs first, then files; within group by lowercase name.
        for list in children.values_mut() {
            list.sort_by(|a, b| {
                let ad = dirs.contains(a);
                let bd = dirs.contains(b);
                bd.cmp(&ad).then_with(|| {
                    a.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                        .cmp(&b.file_name().unwrap_or_default().to_string_lossy().to_lowercase())
                })
            });
        }
        fn emit_dir(
            dir: &Path,
            depth: usize,
            children: &BTreeMap<PathBuf, Vec<PathBuf>>,
            dirs: &HashSet<PathBuf>,
            expanded_set: &HashSet<PathBuf>,
            rows: &mut Vec<Row>,
        ) {
            if let Some(list) = children.get(dir) {
                for child in list {
                    let is_dir = dirs.contains(child);
                    let has_children =
                        is_dir && children.get(child).is_some_and(|c| !c.is_empty());
                    let expanded = is_dir && expanded_set.contains(child);
                    rows.push(Row {
                        name: child
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        path: child.clone(),
                        depth,
                        is_dir,
                        is_mapped_folder: false,
                        expanded,
                        has_children,
                    });
                    if expanded {
                        emit_dir(child, depth + 1, children, dirs, expanded_set, rows);
                    }
                }
            }
        }
        let mut rows = Vec::new();
        emit_dir(
            root,
            0,
            &children,
            &dirs,
            &self.sidebar_expanded,
            &mut rows,
        );
        rows
    }

    // ---------------------------------------------------------------
    // Navigation rail (minimal fill)
    // ---------------------------------------------------------------

    pub fn nav_parts(&self) -> NavParts {
        let workspace_name = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut expanded_types = HashSet::new();
        if self.nav_type_expanded {
            expanded_types.insert("knowledge-base".to_owned());
        }
        NavParts {
            types: vec![("knowledge-base".to_owned(), "知识库".to_owned())],
            libraries: vec![("knowledge-base".to_owned(), workspace_name)],
            library_ids: vec![self
                .workspace
                .as_ref()
                .map(|ws| ws.to_string_lossy().into_owned())
                .unwrap_or_default()],
            expanded_types,
            plugin_entries: Vec::new(),
        }
    }

    pub fn nav_model<'a>(&'a self, parts: &'a NavParts) -> NavModel<'a> {
        NavModel {
            types: &parts.types,
            libraries: &parts.libraries,
            library_ids: &parts.library_ids,
            expanded_types: &parts.expanded_types,
            creating: None,
            inbox_count: 0,
            peers_unread: 0,
            collapsed: self.nav_collapsed_effective(),
            active_item: match self.main_view {
                MainView::Home => Some(NavItem::Home),
                MainView::Page(page) => page_nav_item(page),
                _ => None,
            },
            plugin_entries: &parts.plugin_entries,
            active_plugin: None,
            selected_library: None,
            hidden_libraries: HashSet::new(),
            hover: self.nav_hover,
            disabled: crate::platform_macos::actions::DISABLED_NAV_ITEMS,
        }
    }

    /// 导航轨当前是否折叠（显式开关优先，否则沿用三态的默认）。
    pub fn nav_collapsed_effective(&self) -> bool {
        self.nav_collapsed
            .unwrap_or(self.main_view == MainView::Editor)
    }

    /// 侧栏模型（paint 与 hit 共用一个构造，字段别两处各写一遍）。
    pub fn sidebar_model<'a>(
        &'a self,
        title: &'a str,
        rows: &'a [Row],
        search: &'a crate::ui::widgets::TextField,
    ) -> crate::ui::sidebar::SidebarModel<'a> {
        let active_path = self.active_tab().map(|tab| tab.path.as_path());
        crate::ui::sidebar::SidebarModel {
            icons: None,
            title,
            rows,
            child_counts: None,
            pending_child_counts: None,
            loading_paths: Vec::new(),
            active_path,
            selected_row: None,
            hover_row: self.sidebar_hover_row,
            action_hover: self.sidebar_hover,
            search,
            search_focused: self.sidebar_search_focused,
            all_expanded: self.sidebar_all_expanded,
            editing: self.sidebar_edit.as_ref(),
            drop_indicator: None,
        }
    }

    pub fn nav_layout(&self, area: Rect) -> (NavParts, NavLayout) {
        let parts = self.nav_parts();
        let model = self.nav_model(&parts);
        let layout = navigation::layout(&model, area, self.nav_scroll);
        (parts, layout)
    }

    // ---------------------------------------------------------------
    // Home snapshot
    // ---------------------------------------------------------------

    pub fn rebuild_home_snapshot(&mut self) {
        let Some(workspace) = self.workspace.clone() else {
            self.home_snapshot = None;
            return;
        };
        let analytics = mochi_core::analytics::build(&workspace, None, chrono::Local::now());
        let mut docs: Vec<(std::time::SystemTime, PathBuf)> = self
            .files
            .iter()
            .map(|path| {
                let modified = std::fs::metadata(path)
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .unwrap_or(UNIX_EPOCH);
                (modified, path.clone())
            })
            .collect();
        docs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        docs.truncate(8);
        let recent_documents = docs
            .into_iter()
            .map(|(modified, path)| {
                let mtime_ms = modified
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                let title = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned());
                let subtitle = path
                    .parent()
                    .and_then(|parent| parent.strip_prefix(&workspace).ok())
                    .map(|rel| rel.to_string_lossy().into_owned())
                    .unwrap_or_default();
                crate::ui::home::DashboardDocument {
                    path,
                    title,
                    subtitle,
                    mtime_ms,
                    favorite: false,
                }
            })
            .collect();
        let dashboard = crate::ui::home::Dashboard {
            recent_documents,
            ..Default::default()
        };
        self.home_snapshot = Some(crate::platform_macos::HomeSnapshot {
            dashboard,
            analytics,
        });
    }
}

pub struct NavParts {
    pub types: Vec<(String, String)>,
    pub libraries: Vec<(String, String)>,
    pub library_ids: Vec<String>,
    pub expanded_types: HashSet<String>,
    pub plugin_entries: Vec<(String, String)>,
}

// ---------------------------------------------------------------
// Recent workspace state: ~/Library/Application Support/Inkcove/state.json
// (env `INKCOVE_MACOS_STATE` overrides the path; tests use a temp file).
// ---------------------------------------------------------------

pub fn state_path() -> PathBuf {
    if let Some(override_path) = std::env::var_os("INKCOVE_MACOS_STATE") {
        return PathBuf::from(override_path);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Library")
        .join("Application Support")
        .join("Inkcove")
        .join("state.json")
}

/// 读 `recent_workspaces`（最多 6，只留还存在的工作区目录）。
pub fn load_recent_workspaces() -> Vec<PathBuf> {
    let path = state_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = value
        .get("recent_workspaces")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str())
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    out.truncate(6);
    out
}

pub fn save_recent_workspaces(recent: &[PathBuf]) -> std::io::Result<()> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let items: Vec<String> = recent
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let value = serde_json::json!({ "recent_workspaces": items });
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_owned());
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

impl Runtime {
    pub fn remember_recent_workspace(&mut self, dir: &Path) {
        let dir = dir.to_path_buf();
        self.recent.retain(|existing| existing != &dir && existing.is_dir());
        self.recent.insert(0, dir);
        self.recent.truncate(6);
    }

    pub fn load_recent_state(&mut self) {
        self.recent = load_recent_workspaces();
    }

    pub fn save_recent_state(&self) {
        if let Err(error) = save_recent_workspaces(&self.recent) {
            eprintln!("[inkcove] save recent workspaces failed: {error}");
        }
    }
}

// Helper used by the frame code and tests.
pub fn status_counts(text: &str) -> (usize, usize) {
    (mochi_core::word_count::count_words(text), text.encode_utf16().count())
}

pub fn viewport(w: f32, h: f32) -> Rect {
    Rect::from_size(0.0, 0.0, w, h)
}

// Silence unused-import warning when built without certain cfg paths.
#[allow(dead_code)]
fn _keep(_: Option<Instant>) {}


/// C-008：当前页在 nav 上的高亮项（没有对应项就 None）。
pub fn page_nav_item(page: crate::platform_macos::tabs::PageKind) -> Option<NavItem> {
    use crate::platform_macos::tabs::PageKind as P;
    match page {
        P::Inbox => Some(NavItem::Inbox),
        P::Favorites => Some(NavItem::Favorites),
        P::Schedule => Some(NavItem::Schedule),
        P::Recent => Some(NavItem::Recent),
        P::Templates => Some(NavItem::Templates),
        P::Graph => Some(NavItem::Graph),
        P::Settings => None,
    }
}
