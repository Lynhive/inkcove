//! 带缓存的异步快速打开文件清单，文件系统扫描与 SQLite 查询均在后台线程完成。
use super::*;

mod actions;
pub(super) use actions::OpenMode;
#[cfg(test)]
mod tests;

struct CatalogResult {
    files: Vec<command::FlatFile>,
    recent: Vec<PathBuf>,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Catalog {
    root: Option<PathBuf>,
    files: Vec<command::FlatFile>,
    ready: bool,
    dirty: bool,
    rx: Option<Receiver<CatalogResult>>,
    error: Option<String>,
    recent_at_start: Vec<PathBuf>,
}

impl App {
    pub(super) fn prepare_quick_open(&mut self, state: &mut command::State) {
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            state.error = Some("请先打开工作区".into());
            return;
        };
        if self.quick_open.root.as_ref() != Some(&root) {
            self.quick_open = Catalog {
                root: Some(root.clone()),
                ..Default::default()
            };
        }
        self.take_quick_open_catalog();
        self.start_quick_open_catalog(true);
        state.files = self.quick_open_inventory(&root);
        state.recent = self.shell.recent_files().to_vec();
        state.creation_root = self.shell.tree_root().or(Some(root));
        state.creation_extension = sidebar::default_document_extension().into();
        state.loading = self.quick_open.rx.is_some();
        state.error = self.quick_open.error.clone();
    }

    fn start_quick_open_catalog(&mut self, refresh_recent: bool) {
        if self.quick_open.rx.is_some()
            || (self.quick_open.ready && !self.quick_open.dirty && !refresh_recent)
        {
            return;
        }
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let root = ws.root.clone();
        let index = Arc::clone(&ws.index);
        let hwnd = self.hwnd_raw;
        let cached = (self.quick_open.ready && !self.quick_open.dirty)
            .then(|| self.quick_open.files.clone());
        let open_paths: Vec<_> = self
            .shell
            .tabs()
            .iter()
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect();
        let prior_recent = self.shell.recent_files().to_vec();
        self.quick_open.recent_at_start = prior_recent.clone();
        let (tx, rx) = channel();
        self.quick_open.dirty = false;
        self.quick_open.rx = Some(rx);
        if let Some(state) = self
            .overlays
            .command
            .as_mut()
            .filter(|c| c.mode == command::Mode::Files)
        {
            state.loading = true;
        }
        let result = mochi_core::foundation::work_pool::interactive().spawn(move || {
            let mut files = cached.unwrap_or_else(|| command::collect_files(&root));
            let (recent, recent_error) = match Shell::read_recent_files(&root) {
                Ok(recent) => (recent, None),
                Err(error) => (prior_recent, Some(format!("最近访问列表暂不可用：{error}"))),
            };
            let mut seen: std::collections::HashSet<_> =
                files.iter().map(|file| native_key(&file.path)).collect();
            for path in open_paths.iter().chain(&recent) {
                if seen.insert(native_key(path)) && path.is_file() {
                    files.push(flat_file(path, &root));
                }
            }
            let error = match index.quick_open_files() {
                Ok(indexed) => {
                    let aliases: std::collections::HashMap<_, _> = indexed
                        .into_iter()
                        .map(|file| (native_key(&file.path), file.aliases))
                        .collect();
                    for file in &mut files {
                        file.aliases = aliases
                            .get(&native_key(&file.path))
                            .cloned()
                            .unwrap_or_default();
                    }
                    recent_error
                }
                Err(error) => Some(format!("别名索引暂不可用：{error}")),
            };
            if tx
                .send(CatalogResult {
                    files,
                    recent,
                    error,
                })
                .is_ok()
                && hwnd != 0
            {
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        platform::WM_APP_QUICK_OPEN_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        if let Err(error) = result {
            self.quick_open.rx = None;
            self.quick_open.dirty = true;
            self.quick_open.error = Some(format!("无法加载文件列表：{error}"));
            if let Some(state) = self
                .overlays
                .command
                .as_mut()
                .filter(|c| c.mode == command::Mode::Files)
            {
                state.loading = false;
                state.error = self.quick_open.error.clone();
            }
        }
    }

    pub(super) fn invalidate_quick_open_catalog(&mut self) {
        self.quick_open.dirty = true;
        if self
            .overlays
            .command
            .as_ref()
            .is_some_and(|c| c.mode == command::Mode::Files)
        {
            self.start_quick_open_catalog(false);
        }
    }

    pub fn take_quick_open_catalog(&mut self) {
        let result = match self.quick_open.rx.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(result)) => result,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.quick_open.rx = None;
                self.quick_open.dirty = true;
                self.quick_open.error = Some("文件列表加载中断，请重新打开快速打开".into());
                if let Some(state) = self
                    .overlays
                    .command
                    .as_mut()
                    .filter(|c| c.mode == command::Mode::Files)
                {
                    state.loading = false;
                    state.error = self.quick_open.error.clone();
                }
                return;
            }
            _ => return,
        };
        self.quick_open.rx = None;
        self.quick_open.files = result.files;
        self.quick_open.error = result.error;
        self.quick_open.ready = true;
        if self.shell.recent_files() == self.quick_open.recent_at_start {
            self.shell.adopt_recent_files(result.recent);
        }
        if let Some(state) = self
            .overlays
            .command
            .as_mut()
            .filter(|c| c.mode == command::Mode::Files)
        {
            let selected = state.file_results().get(state.selected).cloned();
            state.files = self.quick_open.files.clone();
            state.recent = self.shell.recent_files().to_vec();
            state.loading = false;
            state.error = self.quick_open.error.clone();
            let results = state.file_results();
            let preserved = selected.and_then(|old| results.iter().position(|new| new == &old));
            state.selected = preserved.unwrap_or(0);
            if preserved.is_none() {
                state.scroll = 0.0;
            }
            self.overlays.command_layout = command::layout(self.renderer.viewport(), state);
            state.scroll = state.scroll.min(self.overlays.command_layout.max_scroll());
        }
        self.scroll_command_selection_into_view();
        if self.quick_open.dirty
            && self
                .overlays
                .command
                .as_ref()
                .is_some_and(|c| c.mode == command::Mode::Files)
        {
            self.start_quick_open_catalog(false);
        }
    }

    pub(super) fn quick_open_inventory(&self, root: &Path) -> Vec<command::FlatFile> {
        let mut files = self.quick_open.files.clone();
        let mut seen: std::collections::HashSet<_> =
            files.iter().map(|file| native_key(&file.path)).collect();
        // Trust already loaded tabs until the worker validates their paths. Opening the
        // panel must never stat a disconnected network drive on the UI thread.
        for path in self.shell.tabs().iter().filter_map(|tab| tab.path()).chain(
            self.shell
                .recent_files()
                .iter()
                .filter(|_| !self.quick_open.ready)
                .map(PathBuf::as_path),
        ) {
            if seen.insert(native_key(path)) {
                files.push(flat_file(path, root));
            }
        }
        files
    }
}

fn native_key(path: &Path) -> String {
    let key = mochi_core::paths::forward_slash_path(path).to_lowercase();
    if let Some(unc) = key.strip_prefix("//?/unc/") {
        format!("//{unc}")
    } else {
        key.strip_prefix("//?/").unwrap_or(&key).to_owned()
    }
}

fn flat_file(path: &Path, root: &Path) -> command::FlatFile {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    command::FlatFile {
        path: path.to_path_buf(),
        relative: mochi_core::paths::forward_slash_path(path.strip_prefix(root).unwrap_or(path)),
        is_link: path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("mclink") || ext.eq_ignore_ascii_case("url")
        }),
        name,
        aliases: Vec::new(),
    }
}
