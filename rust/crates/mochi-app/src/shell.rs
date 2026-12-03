//! 文件树用 arena 下标关联父子，不持有渲染资源。

mod external_changes;
mod favorite_tree;
mod file_event_paths;
mod file_events;
mod file_operations;
mod library_order;
mod mindmap;
mod outline_colors;
mod recent_files;
mod recovery;
mod saving;
mod tab_access;
#[cfg(test)]
mod test_workspace;
mod tree_interactions;
mod tree_jobs;
mod tree_loading;
mod tree_reorder;
mod tree_scope;
mod tree_view;
mod workspace_loading;

use favorite_tree::{build_favorites_tree, favorite_ancestor_dirs};
pub(crate) use file_event_paths::remap_event_path;
pub use file_events::FileEventOutcome;
use file_operations::companion_target_conflict;
use tree_loading::{
    build_tree, library_root, path_key, read_manual_sort_orders, remap_expanded_paths,
    remove_expanded_under,
};
use workspace_loading::{configure_git, flatten};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use mochi_core::domain::{FileNode, Library, LibraryType};
use mochi_core::files::FileService;
use mochi_core::git::GitService;
use mochi_core::metadata_index::MetadataIndexService;
use mochi_core::watcher::{WatchChangeType, WatchEvent, WatcherService};
use mochi_core::workspace::WorkspaceService;

mod base_references;
mod favorites;
mod navigation;
pub use navigation::Direction as NavigationDirection;

fn native_path_identity(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let stripped = mochi_core::paths::strip_verbatim_prefix(&resolved);
    let text = mochi_core::paths::forward_slash_path(&stripped);
    PathBuf::from(if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    })
}

fn next_open_tab_id() -> u64 {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 && id != u64::MAX {
            return id;
        }
    }
}

fn same_native_path(left: &Path, right: &Path) -> bool {
    native_path_identity(left) == native_path_identity(right)
}

fn native_path_is_same_or_under(path: &Path, parent: &Path) -> bool {
    let path = native_path_identity(path);
    let parent = native_path_identity(parent);
    path == parent || path.starts_with(parent)
}

/// 扁平化后的一行。渲染层只认这个，不认树。
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub path: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    /// 映射文件夹是挂载在知识库目录中的虚拟入口，不能参与物理文件移动。
    pub is_mapped_folder: bool,
    /// 目录或挂载了子文档的文档是否已展开。
    pub expanded: bool,
    /// 目录或文档是否包含子项，用于决定是否绘制折叠三角。
    pub has_children: bool,
}

pub struct Shell {
    favorites: Option<mochi_core::favorites::Favorites>,
    favorites_error: String,
    /// 收藏树是当前文件树的一个独立视图，知识库范围仍保存在 `WorkspaceState::scope`。
    favorites_selected: bool,
    /// 收藏侧栏是否保留收藏文件的父级目录。默认关闭时直接平铺收藏文件。
    show_favorite_parents: bool,
    sort_mode: String,
    manual_sort_orders: HashMap<String, Vec<String>>,
    /// Stable library IDs omitted from type-wide trees by the application.
    hidden_libraries: HashSet<String>,
    workspace: Option<WorkspaceState>,
    /// 展开的目录集合。以绝对路径为键，确保刷新文件树后展开状态不发生错位。
    expanded: HashSet<PathBuf>,
    /// 收藏树自己的展开状态，切回知识库时不丢失用户的折叠选择。
    favorites_expanded: HashSet<PathBuf>,
    favorites_expanded_initialized: bool,
    rows: Vec<Row>,
    tree_loads: tree_jobs::TreeLoads,
    tree_revision: u64,
    tree_view: tree_view::State,
    selected: Option<usize>,
    status: String,
    /// 打开的标签页。顺序即标签栏顺序。
    tabs: Vec<OpenTab>,
    active_tab: Option<usize>,
    /// 当前工作区持久化的最近访问文件，最新的在前。
    recent_files: Vec<PathBuf>,
    /// 工作区布局恢复会按序重开标签；这些恢复操作不代表新的文件访问。
    recent_file_restore_depth: usize,
    /// 即使当前窗格显示的是同一个标签页，仍可能有另一个可见编辑器正在使用此文档。
    /// 替换文档时不能丢弃另一个编辑器中的缓冲区。
    protected_view_paths: Vec<PathBuf>,
    /// 格式迁移或已确认的外部移动产生的路径变更，交给 App 同步 UI 引用。
    document_format_changes: Vec<(PathBuf, PathBuf)>,
    /// 应用内重命名、移动与已确认的外部移动；App 用它迁移以路径为键的界面偏好（如文件树颜色）。
    path_remaps: Vec<(PathBuf, PathBuf)>,
    /// 文本文档写盘前的内容变换（插件 `document.willSave` 拦截器）。返回 `None` 表示不修改。
    save_filter: Option<SaveFilter>,
    /// 成功写盘的文档路径，App 取走后广播 `document.saved`。
    saved_paths: Vec<PathBuf>,
}

pub type SaveFilter = std::sync::Arc<dyn Fn(&Path, &str) -> Option<String> + Send + Sync>;

/// 一个打开的标签。
///
/// 文件标签打开后由编辑器在内存中持有其内容，切回标签时直接复用且不重复读取磁盘。
pub struct OpenTab {
    /// Stable process-local identity used by pane layouts across tab reordering.
    pub id: u64,
    pub kind: TabKind,
    pub title: String,
    pub pinned: bool,
    /// 类 VS Code 的临时预览标签：未修改、未固定时会被下一个临时预览文件原地复用；
    /// 一旦编辑、保存、固定或双击标签，自动转为持久标签。
    pub preview: bool,
    /// 该标签自己的滚动位置（像素）。切走再切回来要停在原处。
    pub scroll: f32,
    history: navigation::History,
    navigation_chunk: Option<usize>,
}

/// 标签栏里能出现的标签种类。
#[allow(clippy::large_enum_variant)]
pub enum TabKind {
    /// 资料库首页标签页没有选中的文件。
    Library { path: PathBuf },
    File {
        path: PathBuf,
        /// 可编辑的内容。每个标签独占一份缓冲区，以隔离各自的光标位置与撤销历史。
        buffer: crate::ui::editor::TextBuffer,
        /// 源码编辑模式（Ctrl+Shift+E 切换）。默认是渲染视图。
        source_mode: bool,
    },
    /// 设置页。`tab` 是分页（general / shortcuts / version-history / customization / ai / plugins），
    /// `section` 是自定义设置下的分区（appearance / sidebar / …）。
    Settings { tab: String, section: String },
    /// Agent 配置（`ai-prompts://workspace`）。`section` 是 agents / skills / tools / mcps / quick-actions。
    AgentConfig { section: String },
    /// 非 Markdown 文件的查看器（图片 / 代码 / 链接文件 / 不支持的类型）。
    Viewer {
        path: PathBuf,
        content: crate::ui::viewer::Content,
    },
}

impl OpenTab {
    /// 标签对应的文件路径（含查看器标签），用于侧栏高亮、标签去重与快速打开的最近记录。
    pub fn path(&self) -> Option<&Path> {
        match &self.kind {
            TabKind::File { path, .. } | TabKind::Viewer { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn buffer(&self) -> Option<&crate::ui::editor::TextBuffer> {
        match &self.kind {
            TabKind::File { buffer, .. } => Some(buffer),
            _ => None,
        }
    }

    pub fn buffer_mut(&mut self) -> Option<&mut crate::ui::editor::TextBuffer> {
        match &mut self.kind {
            TabKind::File { buffer, .. } => Some(buffer),
            _ => None,
        }
    }

    pub fn source_mode(&self) -> bool {
        matches!(
            &self.kind,
            TabKind::File {
                source_mode: true,
                ..
            }
        )
    }

    pub fn dirty(&self) -> bool {
        if let TabKind::Viewer {
            content: crate::ui::viewer::Content::MindMap(state),
            ..
        } = &self.kind
        {
            return state.has_unsaved_changes();
        }
        if let TabKind::Viewer {
            content: crate::ui::viewer::Content::Base(state),
            ..
        } = &self.kind
        {
            return state.has_unsaved_changes();
        }
        self.buffer().map(|b| b.dirty()).unwrap_or(false)
    }

    pub fn is_pdf(&self) -> bool {
        self.path()
            .and_then(|p| p.extension())
            .map(|e| e.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false)
    }

    pub fn is_preview(&self) -> bool {
        self.preview && !self.pinned && !self.dirty()
    }
}

/// 侧栏文件树的范围：某一个库，或某个类型下的全部库（各自作为顶层文件夹）。
/// 未选中具体库时按类型显示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeScope {
    Library(usize),
    Type(String),
}

/// 文件树拖放的落点。`Before` / `After` 调整同级顺序，`Into` 把项目移入目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeDropPosition {
    Before,
    After,
    Into,
}

pub struct WorkspaceState {
    pub root: PathBuf,
    pub name: String,
    /// 库类型定义表。`Library::kind` 仅保存类型 ID，导航轨按此表分组并映射中文名称。
    pub library_types: Vec<LibraryType>,
    pub libraries: Vec<Library>,
    pub scope: TreeScope,
    pub tree: Vec<FileNode>,
    pub index: Arc<MetadataIndexService>,
    /// 版本历史。保存时登记变更，面板里手动/自动提交。
    pub git: Arc<GitService>,
    pub recovery: Option<Arc<mochi_core::recovery::RecoveryService>>,
    pub recovery_error: String,
    pub indexed_files: usize,
    file_events: file_events::Queue,
    file_event_dispatcher: file_events::Dispatcher,
    /// 持有着即保持监听；随 WorkspaceState 一起 drop 时自动停。
    _watcher: Option<WatcherService>,
}

impl Drop for WorkspaceState {
    fn drop(&mut self) {
        // Full scans share the database mutex with the event dispatcher. Cancel
        // them before joining producers so shutdown waits only for the current item.
        self.index.cancel_full_index();
        // Stop producers before draining their ordered index/UI dispatcher.
        // Joining here releases SQLite handles before the workspace owner drops.
        drop(self._watcher.take());
        self.file_event_dispatcher.stop();
        self.git.stop_auto_commit();
        // Stale background tasks may still own Arc clones after the workspace
        // closes. Wait for any current transaction, then release its database.
        self.index.close();
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

impl Shell {
    pub fn new() -> Self {
        Self {
            favorites: None,
            favorites_error: String::new(),
            favorites_selected: false,
            show_favorite_parents: false,
            sort_mode: "manual".into(),
            manual_sort_orders: HashMap::new(),
            hidden_libraries: HashSet::new(),
            workspace: None,
            expanded: HashSet::new(),
            favorites_expanded: HashSet::new(),
            favorites_expanded_initialized: false,
            rows: Vec::new(),
            tree_loads: Default::default(),
            tree_revision: 0,
            tree_view: Default::default(),
            selected: None,
            status: mochi_i18n::text("app.workspace.not_open").into(),
            tabs: Vec::new(),
            active_tab: None,
            recent_files: Vec::new(),
            recent_file_restore_depth: 0,
            protected_view_paths: Vec::new(),
            document_format_changes: Vec::new(),
            path_remaps: Vec::new(),
            save_filter: None,
            saved_paths: Vec::new(),
        }
    }

    pub fn workspace(&self) -> Option<&WorkspaceState> {
        self.workspace.as_ref()
    }

    pub fn tree_revision(&self) -> u64 {
        self.tree_revision
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn has_workspace(&self) -> bool {
        self.workspace.is_some()
    }

    /// 取出格式迁移和外部文件事件产生的已确认路径变更。
    ///
    /// App 在下一次同步时消费它，用于重映射分屏、图标、引用和编辑器附件等
    /// 仍然以旧路径标识的状态。取出后队列即清空，避免重复应用同一变更。
    pub fn take_document_format_changes(&mut self) -> Vec<(PathBuf, PathBuf)> {
        std::mem::take(&mut self.document_format_changes)
    }

    /// 取出所有已完成的路径移动（含应用内重命名）。取出后队列清空。
    pub fn take_path_remaps(&mut self) -> Vec<(PathBuf, PathBuf)> {
        std::mem::take(&mut self.path_remaps)
    }

    /// 外部变更到达后重算状态栏里的索引计数。
    pub fn refresh_status(&mut self) {
        let Some(ws) = self.workspace.as_mut() else {
            return;
        };
        ws.indexed_files = ws.index.indexed_file_count();
        self.status = mochi_i18n::message(
            "app.workspace.status_summary",
            &[
                ("name", ws.name.clone()),
                ("library_count", ws.libraries.len().to_string()),
                ("indexed_file_count", ws.indexed_files.to_string()),
            ],
        );
    }

    // ---------- 文件操作 ----------

    // ---------- 标签页 ----------
}

#[cfg(test)]
mod tests;

/// 桌面卡片也使用相同的浅层读取、子文档挂接和排序逻辑。
pub(crate) fn desktop_tree_children(
    root: &Path,
    path: &Path,
    sort_mode: &str,
) -> Result<Vec<FileNode>> {
    let mut nodes = tree_loading::read_children(root, path)?;
    tree_interactions::sort_tree(&mut nodes, path, sort_mode, &read_manual_sort_orders(root));
    Ok(nodes)
}

/// Count the exact direct entries used by the file tree, including mounted folders and subdocs.
pub(crate) fn count_tree_children(root: &Path, path: &Path) -> Result<usize> {
    Ok(tree_loading::read_children(root, path)?.len())
}

pub(crate) fn desktop_tree_rows(nodes: &[FileNode], expanded: &HashSet<PathBuf>) -> Vec<Row> {
    let mut rows = vec![];
    flatten(nodes, 0, expanded, &mut rows);
    rows
}
