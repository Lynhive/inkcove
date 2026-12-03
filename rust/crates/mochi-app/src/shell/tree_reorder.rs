//! 处理文件树中的重命名、移动和手动排序保存。
use super::*;

impl Shell {
    /// 重命名。打开着的标签跟着改路径与标题，否则保存会写回旧路径。
    pub fn rename(&mut self, from: &Path, new_name: &str) -> Result<PathBuf> {
        let Some(dir) = from.parent() else {
            anyhow::bail!(mochi_i18n::text("runtime.shell.rename_root"))
        };
        let to = dir.join(new_name);
        self.move_path(from, &to)
    }

    /// 处理文件树中的一次拖放。移动目录时复用 `move_path`，因此打开的标签、
    /// 收藏、子文档和引用都会随路径一起更新；纯重排只写入手动排序配置。
    pub fn move_for_tree_drop(
        &mut self,
        source: &Path,
        target: &Path,
        position: TreeDropPosition,
    ) -> Result<PathBuf> {
        let root = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
            .context(mochi_i18n::text("runtime.shell.no_workspace"))?;
        if self.is_mapped_folder_root(source) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.virtual_folder_move"));
        }
        if self.is_mapped_folder_root(target) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.drop_mapped_folder"));
        }
        if self.favorites_selected {
            anyhow::bail!(mochi_i18n::text("runtime.shell.favorites_structure"));
        }
        if !source.starts_with(&root) || !target.starts_with(&root) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.move_workspace_only"));
        }
        if source == target {
            anyhow::bail!(mochi_i18n::text("runtime.shell.drop_self"));
        }
        if source.is_dir() && target.starts_with(source) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.move_into_self"));
        }
        if matches!(position, TreeDropPosition::Before | TreeDropPosition::After)
            && self.sort_mode != "manual"
        {
            anyhow::bail!(mochi_i18n::text("runtime.shell.manual_sort_required"));
        }

        let target_parent = match position {
            TreeDropPosition::Into => {
                if !target.is_dir() {
                    anyhow::bail!(mochi_i18n::text("runtime.shell.drop_folder_only"));
                }
                target.to_path_buf()
            }
            TreeDropPosition::Before | TreeDropPosition::After => target
                .parent()
                .map(Path::to_path_buf)
                .context(mochi_i18n::text("runtime.shell.move_root"))?,
        };
        if !target_parent.starts_with(&root) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.move_outside"));
        }
        // 拖放只能从可见行开始，源目录的父级必然是展开的。move_path 会刷新整棵
        // 树，因此明确保留这些展开状态，避免一次文件移动把用户正在浏览的目录收起。
        let source_parent = source.parent().map(Path::to_path_buf);
        let keep_source_parent_open = source_parent
            .as_ref()
            .is_some_and(|parent| self.active_expanded().contains(parent));
        let keep_target_parent_open = self.active_expanded().contains(&target_parent);
        let file_name = source
            .file_name()
            .context(mochi_i18n::text("runtime.shell.move_root"))?;
        let destination = target_parent.join(file_name);
        if destination != source
            && self.workspace.as_ref().is_some_and(|ws| {
                ws.libraries
                    .iter()
                    .any(|library| same_native_path(Path::new(&library.path), source))
            })
        {
            anyhow::bail!(mochi_i18n::text("runtime.shell.library_root_move"));
        }
        if destination != source {
            if destination.exists() {
                anyhow::bail!(mochi_i18n::text("runtime.shell.target_exists"));
            }
            self.move_path(source, &destination)?;
        }

        if self.sort_mode == "manual" {
            let old_parent = source.parent().map(Path::to_path_buf);
            if old_parent.as_deref() != Some(target_parent.as_path()) {
                if let Some(parent) = old_parent {
                    self.remove_from_manual_order(&parent, source);
                }
            }
            let mut order = self.manual_order_with_children(&target_parent)?;
            order.retain(|path| path != &path_key(&destination));
            match position {
                TreeDropPosition::Before | TreeDropPosition::After => {
                    let target_key = path_key(target);
                    let index = order
                        .iter()
                        .position(|path| path == &target_key)
                        .context(mochi_i18n::text("runtime.shell.drop_target_missing"))?;
                    let insert_at = if position == TreeDropPosition::After {
                        index + 1
                    } else {
                        index
                    };
                    order.insert(insert_at, path_key(&destination));
                }
                TreeDropPosition::Into => order.push(path_key(&destination)),
            }
            self.manual_sort_orders
                .insert(path_key(&target_parent), order);
            self.write_manual_sort_orders()?;
        }
        if keep_source_parent_open {
            if let Some(parent) = source_parent {
                self.active_expanded_mut().insert(parent);
            }
        }
        if keep_target_parent_open {
            self.active_expanded_mut().insert(target_parent);
        }
        self.refresh_tree();
        Ok(destination)
    }

    /// Reposition a mapped directory entry by updating its mount location. The source folder is
    /// external and must never be physically moved as a side effect of a tree gesture.
    pub fn move_mapped_folder_for_tree_drop(
        &mut self,
        source: &Path,
        target: &Path,
        position: TreeDropPosition,
    ) -> Result<PathBuf> {
        if self.favorites_selected {
            anyhow::bail!(mochi_i18n::text("runtime.shell.favorites_structure"));
        }
        let (root, libraries) = self
            .workspace
            .as_ref()
            .map(|workspace| (workspace.root.clone(), workspace.libraries.clone()))
            .context(mochi_i18n::text("runtime.shell.no_workspace"))?;
        let service = mochi_core::mapped_folders::Service::new(&root);
        let config = service.load()?;
        let Some(mount) = config
            .folders
            .iter()
            .find(|folder| same_native_path(Path::new(&folder.source), source))
        else {
            anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_missing"));
        };
        let mount = mount.clone();
        let library = PathBuf::from(&mount.library_path);
        if !libraries
            .iter()
            .any(|entry| same_native_path(Path::new(&entry.path), &library))
        {
            anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_library_missing"));
        }
        if same_native_path(source, target) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_drop_self"));
        }

        let target_mount = config.folders.iter().find(|folder| {
            same_native_path(Path::new(&folder.library_path), &library)
                && same_native_path(Path::new(&folder.source), target)
        });
        let target_parent = match position {
            TreeDropPosition::Into => {
                if target_mount.is_some() {
                    anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_nested"));
                }
                if !target.is_dir() {
                    anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_real_folder"));
                }
                target.to_path_buf()
            }
            TreeDropPosition::Before | TreeDropPosition::After => {
                if let Some(target) = target_mount {
                    target.parent().to_path_buf()
                } else {
                    target
                        .parent()
                        .map(Path::to_path_buf)
                        .context(mochi_i18n::text("runtime.shell.mapped_library_order"))?
                }
            }
        };
        let library_root = library.canonicalize()?;
        let target_parent_canonical = target_parent.canonicalize()?;
        if !target_parent_canonical.is_dir()
            || !mochi_core::paths::path_is_within(&library_root, &target_parent_canonical)
        {
            anyhow::bail!(mochi_i18n::text("runtime.shell.mapped_same_library"));
        }
        if matches!(position, TreeDropPosition::Before | TreeDropPosition::After)
            && !self.manual_sort_enabled()
        {
            anyhow::bail!(mochi_i18n::text("runtime.shell.manual_sort_required"));
        }
        let source_parent = mount.parent().to_path_buf();
        if same_native_path(&source_parent, &target_parent_canonical)
            && position == TreeDropPosition::Into
        {
            return Ok(source.to_path_buf());
        }

        let mut next_orders = self.manual_sort_orders.clone();
        if self.sort_mode == "manual" {
            if !same_native_path(&source_parent, &target_parent_canonical) {
                if let Some(order) = next_orders.get_mut(&path_key(&source_parent)) {
                    order.retain(|path| path != &path_key(source));
                }
            }
            let mut order = self.manual_order_with_children(&target_parent_canonical)?;
            order.retain(|path| path != &path_key(source));
            match position {
                TreeDropPosition::Before | TreeDropPosition::After => {
                    let target_key = path_key(target);
                    let index = order
                        .iter()
                        .position(|path| path == &target_key)
                        .context(mochi_i18n::text("runtime.shell.drop_target_missing"))?;
                    let insert_at = if position == TreeDropPosition::After {
                        index + 1
                    } else {
                        index
                    };
                    order.insert(insert_at, path_key(source));
                }
                TreeDropPosition::Into => order.push(path_key(source)),
            }
            next_orders.insert(path_key(&target_parent_canonical), order);
        }

        service.move_mount(&mount.id, &library, &target_parent_canonical)?;
        if self.sort_mode == "manual" {
            if let Err(error) = self.write_manual_sort_orders_snapshot(&next_orders) {
                if let Err(rollback) = service.move_mount(&mount.id, &library, &source_parent) {
                    anyhow::bail!(mochi_i18n::message(
                        "runtime.shell.sort_rollback_failed",
                        &[
                            ("error", (error).to_string()),
                            ("rollback", (rollback).to_string())
                        ]
                    ));
                }
                return Err(error).context(mochi_i18n::text("runtime.shell.sort_rolled_back"));
            }
            self.manual_sort_orders = next_orders;
        }
        self.refresh_tree();
        Ok(source.to_path_buf())
    }

    pub(crate) fn is_mapped_folder_root(&self, path: &Path) -> bool {
        self.workspace.as_ref().is_some_and(|workspace| {
            mochi_core::mapped_folders::Service::new(&workspace.root)
                .load()
                .map(|config| {
                    config.folders.into_iter().any(|folder| {
                        // `canonicalize` 在 Windows 可能给映射源附加 `\\?\` 前缀；
                        // 用 Shell 的规范化比较，不能让这个表示差异绕过根目录保护。
                        same_native_path(Path::new(&folder.source), path)
                    })
                })
                .unwrap_or(false)
        })
    }

    /// 自定义排序下把新建文档放到所在文件夹的顶部或底部（`sidebar.newFilePosition`，默认底部）。
    /// 其他排序方式由名称决定位置，不写排序配置。
    pub fn place_new_document(&mut self, path: &Path) {
        if self.sort_mode != "manual" {
            return;
        }
        let Some(parent) = path.parent() else {
            return;
        };
        let Ok(mut order) = self.manual_order_with_children(parent) else {
            return;
        };
        let key = path_key(path);
        order.retain(|entry| entry != &key);
        if crate::ui::settings_values::text("sidebar.newFilePosition", "bottom") == "top" {
            order.insert(0, key);
        } else {
            order.push(key);
        }
        self.manual_sort_orders.insert(path_key(parent), order);
        if let Err(error) = self.write_manual_sort_orders() {
            self.status = mochi_i18n::message(
                "runtime.files.new_file_sort",
                &[("error", error.to_string())],
            );
        }
    }

    pub(super) fn remove_from_manual_order(&mut self, parent: &Path, child: &Path) {
        if let Some(order) = self.manual_sort_orders.get_mut(&path_key(parent)) {
            order.retain(|path| path != &path_key(child));
        }
    }

    pub(super) fn manual_order_with_children(&self, parent: &Path) -> Result<Vec<String>> {
        let mut order = self
            .manual_sort_orders
            .get(&path_key(parent))
            .cloned()
            .unwrap_or_else(|| {
                self.rows
                    .iter()
                    .filter(|row| {
                        row.path
                            .parent()
                            .is_some_and(|path| same_native_path(path, parent))
                    })
                    .map(|row| path_key(&row.path))
                    .collect()
            });
        // 缺失或未展开的子项与所显示的树用同一套确定性默认排序（目录在前），
        // 绝不依赖文件系统的枚举顺序。
        let children = FileService::new().build_file_tree_shallow(parent)?;
        for child in children {
            let key = path_key(Path::new(&child.path));
            if !order.contains(&key) {
                order.push(key);
            }
        }
        if let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        {
            for folder in mochi_core::mapped_folders::Service::new(root).for_parent(parent)? {
                let key = path_key(Path::new(&folder.source));
                if !order.contains(&key) {
                    order.push(key);
                }
            }
        }
        Ok(order)
    }

    pub(super) fn write_manual_sort_orders(&self) -> Result<()> {
        self.write_manual_sort_orders_snapshot(&self.manual_sort_orders)
    }

    pub(super) fn write_manual_sort_orders_snapshot(
        &self,
        orders: &HashMap<String, Vec<String>>,
    ) -> Result<()> {
        let root = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
            .context(mochi_i18n::text("runtime.shell.no_workspace"))?;
        let directory = root.join(".mochi");
        std::fs::create_dir_all(&directory).with_context(|| {
            mochi_i18n::message(
                "runtime.shell.sort_directory",
                &[("arg1", (directory.display()).to_string())],
            )
        })?;
        let json = serde_json::to_string_pretty(orders)?;
        FileService::new()
            .write_file_safe(directory.join("drag-sort.json"), &json)
            .context(mochi_i18n::text("runtime.shell.sort_save"))?;
        Ok(())
    }
}
