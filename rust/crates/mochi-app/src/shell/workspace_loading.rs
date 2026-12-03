//! 打开工作区、配置 Git，并启动文件变更监视。
use super::*;

impl Shell {
    /// 打开工作区：种子/迁移/库配置/Git → 打开既有索引 → 建文件树 → 起文件监听。
    ///
    /// 全量索引由 App 在工作区可用后投到后台；这里绝不能扫描整个工作区，
    /// 否则首次打开大型知识库会卡住主窗口。
    ///
    /// `on_change` 在事件分发线程上被调用（不是 UI 线程），实现方只应做一件事：
    /// 把消息投递给 UI 线程。索引先在串行事件线程更新，再向 UI 提供同一批事件。
    pub fn open_workspace(
        &mut self,
        root: impl AsRef<Path>,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Result<()> {
        self.save_dirty_tabs().context("切换工作区前保存失败")?;
        self.persist_tree_view();
        let previous_git_warning = self.flush_git_history();
        // 路径变更属于旧工作区；切换成功后不得把它交给新工作区的 App 状态。
        self.document_format_changes.clear();
        self.path_remaps.clear();
        let service = WorkspaceService::new(root)?;
        let info = service.open()?;
        let recent_file_state = Self::load_recent_files(&info.root_path);

        let index = Arc::new(MetadataIndexService::new(&info.root_path));
        index.open()?;
        let indexed_files = index.indexed_file_count();

        let scope = info
            .libraries
            .first()
            .filter(|library| self.hidden_libraries.contains(&library.id))
            .map(|library| TreeScope::Type(library.kind.clone()))
            .unwrap_or(TreeScope::Library(0));
        let tree = build_tree(
            &info.root_path,
            &info.libraries,
            &scope,
            &self.hidden_libraries,
            None,
        );
        self.manual_sort_orders = read_manual_sort_orders(&info.root_path);

        // 仓库由 WorkspaceService::open 初始化（gitdir = .mochi/git）；这里只是拿个句柄。
        // 自动提交按设置里的间隔在后台运行
        let git = Arc::new(GitService::new(&info.root_path));
        configure_git(&git);
        let _ = git.ensure_repository();
        if !crate::window_launch::current().secondary {
            git.start_auto_commit();
        }

        let file_events = file_events::Queue::default();
        let file_event_notify: Arc<dyn Fn() + Send + Sync> = Arc::new(on_change);
        let file_event_dispatcher = file_events::start_dispatcher(
            Arc::clone(&index),
            file_events.clone(),
            file_event_notify,
        )
        .context("无法启动文件更新任务")?;
        let watcher = start_watcher(&info.root_path, file_event_dispatcher.sender());
        let (recovery, recovery_error) =
            match mochi_core::recovery::RecoveryService::new(&info.root_path) {
                Ok(service) => match service.set_settings(super::recovery::configured_settings()) {
                    Ok(()) => (Some(Arc::new(service)), String::new()),
                    Err(error) => (
                        Some(Arc::new(service)),
                        format!("恢复快照设置失败：{error}"),
                    ),
                },
                Err(error) => (None, format!("恢复快照无法打开：{error}")),
            };

        self.status = format!(
            "{} · {} 个库 · 已有索引 {} 个文件",
            info.name,
            info.libraries.len(),
            indexed_files
        );
        if let Some(warning) = previous_git_warning {
            self.status.push_str(&format!("；上个工作区：{warning}"));
        }
        self.tree_loads = Default::default();
        self.workspace = Some(WorkspaceState {
            root: info.root_path,
            name: info.name,
            library_types: info.library_types,
            libraries: info.libraries,
            scope,
            tree,
            index,
            git,
            recovery,
            recovery_error,
            indexed_files,
            file_events,
            file_event_dispatcher,
            _watcher: watcher,
        });
        self.recent_files.clear();
        let recent_files_warning = match recent_file_state {
            Ok((recent_files, _needs_cleanup)) => {
                self.recent_files = recent_files;
                None
            }
            Err(error) => Some(format!("最近访问列表读取失败：{error}")),
        };
        self.favorites_selected = false;
        self.favorites_expanded.clear();
        self.favorites_expanded_initialized = false;
        self.expanded.clear();
        self.selected = None;
        // 换工作区就清空标签：留着上一个工作区的文件会让「当前文档」指向别处
        self.tabs.clear();
        self.active_tab = None;
        self.protected_view_paths.clear();
        self.reload_favorites();
        self.rebuild_rows();
        self.restore_tree_view();
        if let Some(warning) = recent_files_warning {
            self.append_recent_files_warning(warning);
        }
        Ok(())
    }
}

pub(super) fn configure_git(git: &GitService) {
    use crate::ui::settings_values::{boolean, number, text};
    git.set_settings(mochi_core::git::GitSettings {
        version_history_enabled: boolean("git.versionHistoryEnabled", true),
        auto_commit_enabled: boolean("git.autoCommitEnabled", true)
            && !crate::window_launch::current().secondary,
        auto_commit_interval_minutes: number("git.autoCommitInterval", 10.0).max(1.0) as u64,
        max_file_size_bytes: super::recovery::megabytes("git.maxFileSizeMB", 10.0),
    });
    git.set_author(&text("git.authorName", ""), &text("git.authorEmail", ""));
}

pub(super) fn flatten(
    nodes: &[FileNode],
    depth: usize,
    expanded: &HashSet<PathBuf>,
    out: &mut Vec<Row>,
) {
    for node in nodes {
        let path = PathBuf::from(&node.path);
        let is_dir = node.is_directory();
        let children = node.children.as_deref().unwrap_or_default();
        let is_expandable = !children.is_empty() || node.lazy;
        let is_expanded = is_expandable && expanded.contains(&path);

        out.push(Row {
            name: node.name.clone(),
            path,
            depth,
            is_dir,
            is_mapped_folder: node.kind == "mapped-directory",
            expanded: is_expanded,
            has_children: is_expandable,
        });

        if is_expanded {
            flatten(children, depth + 1, expanded, out);
        }
    }
}

/// 起文件监听。每批对账事件交给串行分发器，先更新索引，再通知 UI。
///
/// 监听启动失败不影响工作区正常使用，仅外部文件改动需由用户手动刷新同步。
fn start_watcher(root: &Path, sender: file_events::Sender) -> Option<WatcherService> {
    let watcher = WatcherService::new(root);
    watcher.on_events(move |events| {
        // Indexing and UI delivery share one serial dispatcher, including when
        // the native watcher later becomes unavailable.
        let _ = sender.send(events);
    });
    watcher.start().ok().map(|()| watcher)
}
