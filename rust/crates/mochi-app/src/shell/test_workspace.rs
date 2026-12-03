//! 供编辑器测试使用的轻量工作区构造器，不生成内置指南且不启动文件监视。
use super::*;

impl Shell {
    #[cfg(test)]
    pub(crate) fn attach_test_workspace(&mut self, root: &Path) -> Result<()> {
        let index = Arc::new(MetadataIndexService::new(root));
        index.open()?;
        self.workspace = Some(WorkspaceState {
            root: root.to_path_buf(),
            name: "Native editor fixture".into(),
            library_types: Vec::new(),
            libraries: Vec::new(),
            scope: TreeScope::Library(0),
            tree: Vec::new(),
            index,
            git: Arc::new(GitService::new(root)),
            recovery: None,
            recovery_error: String::new(),
            indexed_files: 0,
            file_events: Default::default(),
            file_event_dispatcher: file_events::Dispatcher::disconnected(),
            _watcher: None,
        });
        Ok(())
    }
}
