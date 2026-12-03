//! 切换侧边栏当前显示的资料库、类型、收藏和文件标签。
use super::*;

impl Shell {
    pub fn select_library(&mut self, index: usize) {
        let Some((kind, hidden)) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.libraries.get(index))
            .map(|library| {
                (
                    library.kind.clone(),
                    self.hidden_libraries.contains(&library.id),
                )
            })
        else {
            return;
        };
        if hidden {
            self.select_type(&kind);
            return;
        }
        self.leave_favorites();
        self.set_scope(TreeScope::Library(index));
    }

    /// 按类型显示：该类型下的每个库各是一个顶层文件夹。
    pub fn select_type(&mut self, type_id: &str) {
        self.leave_favorites();
        self.set_scope(TreeScope::Type(type_id.to_owned()));
    }

    /// 切换到跨库的收藏文件树。收藏树只包含收藏文件及其必要的父目录，
    /// `WorkspaceState::scope` 继续保存上一次的知识库范围，便于稍后恢复。
    pub fn select_favorites(&mut self) {
        if self.workspace.is_none() {
            return;
        }

        self.favorites_selected = true;
        self.tree_view.dirty = true;
        self.reload_favorites();

        if !self.favorites_expanded_initialized {
            let root = self.workspace.as_ref().map(|ws| ws.root.clone());
            let paths = self.favorite_paths();
            self.favorites_expanded = root
                .as_deref()
                .map(|root| favorite_ancestor_dirs(root, &paths))
                .unwrap_or_default();
            self.favorites_expanded_initialized = true;
            self.rebuild_favorite_tree();
        }

        // 收藏入口可以从设置等特殊标签触发；收藏视图右侧应显示文件标签或空态。
        self.show_file_tab();
    }

    /// 文件范围入口只激活文件标签；没有文件时显示空态，保留特殊标签供显式切回。
    pub fn show_file_tab(&mut self) {
        if self.active().is_none_or(|tab| tab.path().is_none()) {
            self.active_tab = self.tabs.iter().rposition(|tab| tab.path().is_some());
        }
    }

    /// 离开收藏树，恢复进入收藏前的知识库范围与树展开状态。
    pub fn leave_favorites(&mut self) {
        if !self.favorites_selected {
            return;
        }
        self.favorites_selected = false;
        self.tree_view.dirty = true;
        let Some((root, libraries, scope)) = self
            .workspace
            .as_ref()
            .map(|ws| (ws.root.clone(), ws.libraries.clone(), ws.scope.clone()))
        else {
            self.selected = None;
            self.rows.clear();
            return;
        };
        let tree = build_tree(
            &root,
            &libraries,
            &scope,
            &self.hidden_libraries,
            self.tree_view.focus.as_deref(),
        );
        self.manual_sort_orders = read_manual_sort_orders(&root);
        if let Some(ws) = self.workspace.as_mut() {
            ws.tree = tree;
        }
        self.restore_expanded_tree_nodes();
        let selected_path = self
            .selected
            .and_then(|index| self.rows.get(index))
            .map(|row| row.path.clone());
        self.rebuild_rows();
        self.selected =
            selected_path.and_then(|path| self.rows.iter().position(|row| row.path == path));
    }

    /// 当前是否正在显示收藏文件树。
    pub fn favorites_selected(&self) -> bool {
        self.favorites_selected
    }

    /// 当前收藏侧栏是否显示收藏文件的父级目录树。
    pub fn show_favorite_parents(&self) -> bool {
        self.show_favorite_parents
    }

    /// 切换收藏侧栏的父级目录显示方式。
    ///
    /// 收藏树和普通文件树分别持有展开集合，因此刷新不会改变普通树的展开状态；
    /// `rebuild_favorite_tree` 也只重算行列表，不触碰打开的标签页。
    pub fn set_favorite_show_parents(&mut self, enabled: bool) {
        if self.show_favorite_parents == enabled {
            return;
        }
        self.show_favorite_parents = enabled;
        if self.favorites_selected {
            self.rebuild_favorite_tree();
        }
    }

    pub(super) fn set_scope(&mut self, scope: TreeScope) {
        // 重复选择当前范围无需丢弃已加载的子树，否则异步恢复展开节点
        // 会让深层目录短暂消失。仍需允许从聚焦的子目录返回范围根目录。
        if self.tree_view.focus.is_none()
            && self.workspace.as_ref().is_some_and(|ws| ws.scope == scope)
        {
            self.show_file_tab();
            return;
        }
        let hidden_libraries = self.hidden_libraries.clone();
        let Some(ws) = self.workspace.as_mut() else {
            return;
        };
        self.tree_loads = Default::default();
        self.tree_view.focus = None;
        self.tree_view.selection = None;
        self.tree_view.scroll = 0.0;
        self.tree_view.dirty = true;
        ws.scope = scope;
        ws.tree = build_tree(&ws.root, &ws.libraries, &ws.scope, &hidden_libraries, None);
        self.selected = None;
        self.restore_expanded_tree_nodes();
        self.rebuild_rows();
        self.show_file_tab();
    }

    /// 应用层保存隐藏状态；树和导航共用 stable library IDs。
    pub fn set_hidden_libraries(&mut self, hidden: HashSet<String>) {
        if self.hidden_libraries == hidden {
            return;
        }
        self.hidden_libraries = hidden;
        let hidden_libraries = self.hidden_libraries.clone();
        let Some((root, libraries, mut scope)) = self
            .workspace
            .as_ref()
            .map(|ws| (ws.root.clone(), ws.libraries.clone(), ws.scope.clone()))
        else {
            return;
        };
        let hidden_scope_type = match &scope {
            TreeScope::Library(index) => libraries
                .get(*index)
                .filter(|library| hidden_libraries.contains(&library.id))
                .map(|library| library.kind.clone()),
            TreeScope::Type(_) => None,
        };
        if let Some(kind) = hidden_scope_type {
            scope = TreeScope::Type(kind);
            self.tree_view.focus = None;
        }
        if self.tree_view.focus.as_ref().is_some_and(|path| {
            libraries
                .iter()
                .any(|lib| hidden_libraries.contains(&lib.id) && path.starts_with(&lib.path))
        }) {
            self.tree_view.focus = None;
        }
        self.tree_view.dirty = true;
        if let Some(ws) = self.workspace.as_mut() {
            ws.scope = scope.clone();
            if !self.favorites_selected {
                ws.tree = build_tree(
                    &root,
                    &libraries,
                    &scope,
                    &hidden_libraries,
                    self.tree_view.focus.as_deref(),
                );
            }
        }
        if self.favorites_selected {
            return;
        }
        let selected_path = self
            .selected
            .and_then(|index| self.rows.get(index))
            .map(|row| row.path.clone());
        self.tree_loads = Default::default();
        let mut expanded_paths = self.active_expanded().iter().cloned().collect::<Vec<_>>();
        expanded_paths.sort_by_key(|path| path.components().count());
        for path in expanded_paths {
            self.load_lazy_children(&path);
        }
        self.rebuild_rows();
        self.selected =
            selected_path.and_then(|path| self.rows.iter().position(|row| row.path == path));
    }

    /// 当前选中的库（按类型显示时为 `None`）。
    pub fn selected_library(&self) -> Option<usize> {
        if self.favorites_selected {
            return None;
        }
        match &self.workspace.as_ref()?.scope {
            TreeScope::Library(i) => Some(*i),
            TreeScope::Type(_) => None,
        }
    }

    /// 当前范围对应的类型 id：选中库时是库的类型，按类型显示时就是那个类型。
    pub fn scope_type_id(&self) -> Option<&str> {
        if self.favorites_selected {
            return None;
        }
        let ws = self.workspace.as_ref()?;
        match &ws.scope {
            TreeScope::Library(i) => ws.libraries.get(*i).map(|l| l.kind.as_str()),
            TreeScope::Type(t) => Some(t.as_str()),
        }
    }

    /// 新建库：建目录 + 登记 `libraries.json` + 选中它。返回新库的下标。
    pub fn create_library(&mut self, type_id: &str, name: &str) -> Result<usize> {
        let ws = self
            .workspace
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("未打开工作区"))?;
        let type_name = ws
            .library_types
            .iter()
            .find(|t| t.id == type_id)
            .map(|t| t.name.clone())
            .ok_or_else(|| anyhow::anyhow!("未知的库类型 {type_id}"))?;
        let service = WorkspaceService::new(&ws.root)?;
        let lib = service.create_library(type_id, &type_name, name, None)?;
        ws.libraries.push(lib);
        let index = ws.libraries.len() - 1;
        // 空工作区的默认范围可能已是 Library(0)，但首个新库仍需首次建树。
        if ws.scope == TreeScope::Library(index) {
            self.refresh_tree();
        }
        self.select_library(index);
        Ok(index)
    }

    /// 为伙伴角色在当前工作区「知识库」分组下创建（或复用）一座平行的独立知识库，不切换当前聚焦视图。
    pub fn ensure_peer_parallel_library(
        &mut self,
        name: &str,
        icon: Option<String>,
    ) -> Result<PathBuf> {
        let ws = self
            .workspace
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("未打开工作区"))?;
        if let Some(existing) = ws
            .libraries
            .iter()
            .find(|l| l.kind == "knowledge-base" && l.name == name)
        {
            return Ok(PathBuf::from(&existing.path));
        }
        let type_name = ws
            .library_types
            .iter()
            .find(|t| t.id == "knowledge-base")
            .map(|t| t.name.clone())
            .unwrap_or_else(|| mochi_core::paths::KNOWLEDGE_BASE_TYPE_NAME.into());
        let service = WorkspaceService::new(&ws.root)?;
        let lib = service.create_library("knowledge-base", &type_name, name, icon)?;
        let lib_path = PathBuf::from(&lib.path);
        ws.libraries.push(lib);
        self.refresh_tree();
        Ok(lib_path)
    }
}
