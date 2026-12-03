//! 独立于已打开文档标签页的工作区目录树展开与滚动状态。
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Default)]
pub(super) struct State {
    pub focus: Option<PathBuf>,
    pub scroll: f32,
    pub selection: Option<PathBuf>,
    pub dirty: bool,
    timer_armed: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedView {
    library_id: Option<String>,
    type_id: Option<String>,
    focus: Option<PathBuf>,
    expanded: Vec<PathBuf>,
    favorites_expanded: Vec<PathBuf>,
    favorites_initialized: bool,
    favorites_selected: bool,
    selection: Option<PathBuf>,
    scroll: f32,
}

fn stored_path(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

fn restored_path(root: &Path, path: PathBuf) -> Option<PathBuf> {
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(if path.is_absolute() {
        path
    } else {
        root.join(path)
    })
}

impl Shell {
    pub fn focused_tree_folder(&self) -> Option<&Path> {
        if self.favorites_selected {
            None
        } else {
            self.tree_view.focus.as_deref()
        }
    }

    pub fn tree_view_scroll(&self) -> f32 {
        self.tree_view.scroll
    }

    /// Enter only an actual folder currently exposed by the tree (including mapped folders).
    pub fn enter_tree_folder(&mut self, path: &Path) -> Result<()> {
        anyhow::ensure!(
            self.rows.iter().any(|row| row.is_dir && row.path == path),
            "文件夹已不在当前目录树中"
        );
        let root = &self.workspace.as_ref().context("未打开工作区")?.root;
        let children = tree_loading::read_children(root, path)?;
        self.favorites_selected = false;
        self.tree_view.focus = Some(path.to_path_buf());
        self.tree_view.scroll = 0.0;
        self.tree_view.selection = None;
        self.tree_view.dirty = true;
        self.tree_loads = Default::default();
        self.workspace.as_mut().unwrap().tree = children;
        self.selected = None;
        self.restore_expanded_tree_nodes();
        self.rebuild_rows();
        Ok(())
    }

    pub fn leave_tree_folder(&mut self) {
        if self.tree_view.focus.take().is_none() {
            return;
        }
        self.tree_view.dirty = true;
        self.tree_view.scroll = 0.0;
        self.tree_view.selection = None;
        self.refresh_tree();
    }

    pub fn tree_view_timer_request(&mut self, scroll: f32) -> bool {
        let scroll = if scroll.is_finite() {
            scroll.max(0.0)
        } else {
            0.0
        };
        if self.tree_view.scroll != scroll {
            self.tree_view.scroll = scroll;
            self.tree_view.dirty = true;
        }
        if self.workspace.is_none() || !self.tree_view.dirty || self.tree_view.timer_armed {
            return false;
        }
        self.tree_view.timer_armed = true;
        true
    }

    pub fn persist_tree_view(&mut self) {
        self.tree_view.timer_armed = false;
        if !self.tree_view.dirty {
            return;
        }
        let Some(ws) = self.workspace.as_ref() else {
            return;
        };
        let paths = |paths: &HashSet<PathBuf>| {
            let mut paths: Vec<_> = paths
                .iter()
                .map(|path| stored_path(&ws.root, path))
                .collect();
            paths.sort();
            paths
        };
        let (library_id, type_id) = match &ws.scope {
            TreeScope::Library(index) => (ws.libraries.get(*index).map(|lib| lib.id.clone()), None),
            TreeScope::Type(kind) => (None, Some(kind.clone())),
        };
        let saved = SavedView {
            library_id,
            type_id,
            focus: self
                .tree_view
                .focus
                .as_deref()
                .map(|path| stored_path(&ws.root, path)),
            expanded: paths(&self.expanded),
            favorites_expanded: paths(&self.favorites_expanded),
            favorites_initialized: self.favorites_expanded_initialized,
            favorites_selected: self.favorites_selected,
            selection: self
                .selected
                .and_then(|index| self.rows.get(index))
                .map(|row| &row.path)
                .or(self.tree_view.selection.as_ref())
                .map(|path| stored_path(&ws.root, path)),
            scroll: self.tree_view.scroll,
        };
        let result = mochi_core::json2::serialize(&saved).and_then(|json| {
            FileService::new().write_file_safe(ws.root.join(".mochi/sidebar-tree.json"), &json)
        });
        self.tree_view.dirty = false;
        if let Err(error) = result {
            self.status = format!("目录树状态保存失败：{error}");
        }
    }

    pub(super) fn restore_tree_view(&mut self) {
        self.tree_view = State::default();
        let Some(ws) = self.workspace.as_mut() else {
            return;
        };
        let saved = match mochi_core::json2::read_from_file::<SavedView>(
            ws.root.join(".mochi/sidebar-tree.json"),
        ) {
            Ok(Some(saved)) => saved,
            Ok(None) => return,
            Err(error) => {
                self.status = format!("目录树状态读取失败：{error}");
                return;
            }
        };
        if let Some(index) = saved
            .library_id
            .as_ref()
            .and_then(|id| ws.libraries.iter().position(|lib| &lib.id == id))
        {
            ws.scope = if self.hidden_libraries.contains(&ws.libraries[index].id) {
                TreeScope::Type(ws.libraries[index].kind.clone())
            } else {
                TreeScope::Library(index)
            };
        } else if let Some(kind) = saved
            .type_id
            .filter(|kind| ws.library_types.iter().any(|item| &item.id == kind))
        {
            ws.scope = TreeScope::Type(kind);
        }
        let resolve = |path| restored_path(&ws.root, path);
        self.expanded = saved.expanded.into_iter().filter_map(resolve).collect();
        self.favorites_expanded = saved
            .favorites_expanded
            .into_iter()
            .filter_map(resolve)
            .collect();
        self.favorites_expanded_initialized = saved.favorites_initialized;
        self.tree_view.focus = saved.focus.and_then(resolve).filter(|path| {
            path.is_dir()
                && !ws.libraries.iter().any(|lib| {
                    self.hidden_libraries.contains(&lib.id) && path.starts_with(&lib.path)
                })
        });
        self.tree_view.selection = saved.selection.and_then(resolve);
        self.tree_view.scroll = if saved.scroll.is_finite() {
            saved.scroll.max(0.0)
        } else {
            0.0
        };
        self.favorites_selected = saved.favorites_selected;
        if self.favorites_selected {
            self.rebuild_favorite_tree();
        } else {
            ws.tree = build_tree(
                &ws.root,
                &ws.libraries,
                &ws.scope,
                &self.hidden_libraries,
                self.tree_view.focus.as_deref(),
            );
            self.restore_expanded_tree_nodes();
            self.rebuild_rows();
        }
        self.restore_tree_selection();
        self.tree_view.dirty = false;
    }

    pub(super) fn restore_tree_selection(&mut self) {
        if let Some(index) = self
            .tree_view
            .selection
            .as_ref()
            .and_then(|path| self.rows.iter().position(|row| &row.path == path))
        {
            self.selected = Some(index);
        }
    }

    pub(super) fn restore_expanded_tree_nodes(&mut self) {
        fn visible_expanded(
            nodes: &[FileNode],
            expanded: &HashSet<PathBuf>,
            out: &mut Vec<PathBuf>,
        ) {
            for node in nodes {
                let path = PathBuf::from(&node.path);
                if !expanded.contains(&path) {
                    continue;
                }
                if node.lazy {
                    out.push(path);
                }
                if let Some(children) = &node.children {
                    visible_expanded(children, expanded, out);
                }
            }
        }
        let mut paths = Vec::new();
        if let Some(ws) = &self.workspace {
            visible_expanded(&ws.tree, self.active_expanded(), &mut paths);
        }
        for path in paths {
            self.request_tree_children(path);
        }
    }

    pub(super) fn remap_tree_view(&mut self, from: &Path, to: &Path) {
        for path in [&mut self.tree_view.focus, &mut self.tree_view.selection] {
            if let Some(next) = path
                .as_ref()
                .and_then(|path| remap_event_path(path, from, to))
            {
                *path = Some(next);
            }
        }
        self.tree_view.dirty = true;
    }

    pub(super) fn remove_tree_view_under(&mut self, parent: &Path) {
        for path in [&mut self.tree_view.focus, &mut self.tree_view.selection] {
            if path
                .as_ref()
                .is_some_and(|path| remap_event_path(path, parent, parent).is_some())
            {
                *path = None;
            }
        }
        self.tree_view.dirty = true;
    }
}
