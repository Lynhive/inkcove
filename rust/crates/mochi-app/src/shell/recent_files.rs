//! 供快速打开使用的工作区内有界最近访问文件（MRU）历史。
use mochi_core::paths::paths_equal as lexical_path_equal;
use mochi_core::paths::strip_path_prefix as strip_lexical_prefix;

use super::*;

const RECENT_FILES_LIMIT: usize = 100;
const RECENT_FILES_STORE: &str = "recent-files.json";

impl Shell {
    /// Recently accessed workspace files, newest first.
    pub fn recent_files(&self) -> &[PathBuf] {
        &self.recent_files
    }

    /// Refresh the MRU before opening quick open so another window's visits
    /// become visible in this workspace window too.
    pub fn refresh_recent_files(&mut self) {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            self.recent_files.clear();
            return;
        };
        match Self::load_recent_files(&root) {
            Ok((recent, _)) => {
                self.recent_files = merge_recent_paths(recent, &self.recent_files);
            }
            Err(error) => {
                self.append_recent_files_warning(format!("最近访问列表读取失败：{error}"))
            }
        }
    }

    /// Read a workspace's persisted MRU list. Call from background quick-open
    /// preparation so disk and path checks do not block UI handling.
    pub fn read_recent_files(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
        Self::load_recent_files(root).map(|(recent, _)| recent)
    }

    /// Adopt a background read when the caller confirms this shell's MRU did
    /// not change while the read was running. This only changes memory.
    pub fn adopt_recent_files(&mut self, recent: Vec<PathBuf>) {
        self.recent_files = dedupe_recent_paths(recent);
    }

    /// Call when a pane selection is a real user activation. Layout painting uses
    /// `set_active_tab_for_layout` and deliberately does not update this history.
    pub fn record_active_file_visit(&mut self) {
        if self.recent_file_restore_depth > 0 {
            return;
        }
        let Some(path) = self.active().and_then(OpenTab::path).map(Path::to_path_buf) else {
            return;
        };
        self.record_file_visit(&path);
    }

    /// Suppress MRU updates while a persisted pane layout reopens its tabs.
    pub fn begin_recent_file_restore(&mut self) {
        self.recent_file_restore_depth = self.recent_file_restore_depth.saturating_add(1);
    }

    /// End one persisted pane-layout restore without promoting the last restored tab.
    pub fn finish_recent_file_restore(&mut self) {
        self.recent_file_restore_depth = self.recent_file_restore_depth.saturating_sub(1);
    }

    fn record_file_visit(&mut self, path: &Path) {
        if self.recent_file_restore_depth > 0 || self.workspace.is_none() || !path.is_file() {
            return;
        }

        // Persist an absolute, resolved path so the list is independent of the
        // process working directory and duplicate path spellings collapse.
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        match update_recent_file_store(&root, &self.recent_files, |recent| {
            recent.retain(|existing| !lexical_path_equal(existing, &path));
            recent.insert(0, path.clone());
        }) {
            Ok(recent) => self.recent_files = recent,
            Err(error) => {
                let mut recent = merge_recent_paths(Vec::new(), &self.recent_files);
                recent.retain(|existing| !lexical_path_equal(existing, &path));
                recent.insert(0, path);
                self.recent_files = dedupe_recent_paths(recent);
                self.append_recent_files_warning(format!("最近访问列表保存失败：{error}"));
            }
        }
    }

    pub(super) fn remap_recent_files(&mut self, from: &Path, to: &Path) {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let update = |recent: &mut Vec<PathBuf>| {
            *recent = remap_recent_paths(recent, from, to);
        };
        match update_recent_file_store(&root, &self.recent_files, update) {
            Ok(recent) => self.recent_files = recent,
            Err(error) => {
                self.recent_files = remap_recent_paths(&self.recent_files, from, to);
                self.append_recent_files_warning(format!("最近访问列表更新失败：{error}"));
            }
        }
    }

    pub(super) fn remove_recent_files_under(&mut self, path: &Path) {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let update = |recent: &mut Vec<PathBuf>| {
            recent.retain(|recent| !mochi_core::paths::path_is_within(path, recent));
        };
        match update_recent_file_store(&root, &self.recent_files, update) {
            Ok(recent) => self.recent_files = recent,
            Err(error) => {
                self.recent_files
                    .retain(|recent| !mochi_core::paths::path_is_within(path, recent));
                self.append_recent_files_warning(format!("最近访问列表更新失败：{error}"));
            }
        }
    }

    pub(super) fn load_recent_files(root: &Path) -> anyhow::Result<(Vec<PathBuf>, bool)> {
        let store = root.join(".mochi").join(RECENT_FILES_STORE);
        let raw = match std::fs::read_to_string(&store) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), false));
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("无法读取最近访问列表：{}", store.display()));
            }
        };
        let stored: Vec<String> = serde_json::from_str(&raw)
            .with_context(|| format!("最近访问列表格式无效：{}", store.display()))?;
        let stored_paths = stored.into_iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut recent: Vec<PathBuf> =
            Vec::with_capacity(stored_paths.len().min(RECENT_FILES_LIMIT));
        for path in &stored_paths {
            let path = if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            };
            if !path.is_file() {
                continue;
            }
            let path = path.canonicalize().unwrap_or(path);
            if !recent
                .iter()
                .any(|existing| same_native_path(existing, &path))
            {
                recent.push(path);
                if recent.len() == RECENT_FILES_LIMIT {
                    break;
                }
            }
        }
        let changed = recent != stored_paths;
        Ok((recent, changed))
    }

    pub(super) fn append_recent_files_warning(&mut self, warning: String) {
        if self.status.contains(&warning) {
            return;
        }
        if !self.status.is_empty() {
            self.status.push('；');
        }
        self.status.push_str(&warning);
    }
}

fn merge_recent_paths(disk: Vec<PathBuf>, memory: &[PathBuf]) -> Vec<PathBuf> {
    dedupe_recent_paths(disk.into_iter().chain(memory.iter().cloned()).collect())
}

/// Deduplicate worker-validated paths without filesystem calls. This is used
/// by async quick-open completion on the UI thread.
fn dedupe_recent_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut recent = Vec::with_capacity(paths.len().min(RECENT_FILES_LIMIT));
    for path in paths {
        let mut identity = mochi_core::paths::forward_slash_path(&path);
        if cfg!(windows) {
            identity = identity.to_lowercase();
        }
        if seen.insert(identity) {
            recent.push(path);
            if recent.len() == RECENT_FILES_LIMIT {
                break;
            }
        }
    }
    recent
}

fn remap_recent_paths(paths: &[PathBuf], from: &Path, to: &Path) -> Vec<PathBuf> {
    dedupe_recent_paths(
        paths
            .iter()
            .map(|path| remap_path_lexically(path, from, to).unwrap_or_else(|| path.clone()))
            .collect(),
    )
}

fn update_recent_file_store(
    root: &Path,
    memory: &[PathBuf],
    update: impl FnOnce(&mut Vec<PathBuf>),
) -> anyhow::Result<Vec<PathBuf>> {
    let store = root.join(".mochi").join(RECENT_FILES_STORE);
    std::fs::create_dir_all(store.parent().expect("recent-files store has a parent"))?;
    // The store-specific OS lock protects both threads and processes. A global
    // process gate would discard visits in unrelated workspaces under load.
    let _file_guard = mochi_core::base_automation::FileLock::acquire(&store)?;
    let (disk, needs_cleanup) = read_recent_paths_for_update(root)?;
    let mut recent = merge_recent_paths(disk.clone(), memory);
    update(&mut recent);
    recent = dedupe_recent_paths(recent);
    if needs_cleanup || recent != disk {
        write_recent_files(root, &recent)?;
    }
    Ok(recent)
}

/// Mutations run on the UI thread, so read only the small JSON path list here.
/// The catalog worker performs existence checks and canonicalization.
fn read_recent_paths_for_update(root: &Path) -> anyhow::Result<(Vec<PathBuf>, bool)> {
    let store = root.join(".mochi").join(RECENT_FILES_STORE);
    let raw = match std::fs::read_to_string(&store) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Vec::new(), false));
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("无法读取最近访问列表：{}", store.display()));
        }
    };
    let stored: Vec<String> = match serde_json::from_str(&raw) {
        Ok(stored) => stored,
        // This file is derived app state. The next successful visit can rebuild
        // it, while the background reader still reports the malformed data.
        Err(_) => return Ok((Vec::new(), true)),
    };
    let stored_paths = stored
        .into_iter()
        .map(PathBuf::from)
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        })
        .collect::<Vec<_>>();
    let recent = dedupe_recent_paths(stored_paths.clone());
    let changed = recent != stored_paths;
    Ok((recent, changed))
}

fn write_recent_files(root: &Path, recent: &[PathBuf]) -> anyhow::Result<()> {
    let paths = recent
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let json = serde_json::to_string_pretty(&paths)?;
    let store = root.join(".mochi").join(RECENT_FILES_STORE);
    FileService::new()
        .write_file_safe(&store, &json)
        .with_context(|| format!("无法保存最近访问列表：{}", store.display()))
}

pub(super) fn remap_path_lexically(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    if lexical_path_equal(path, from) {
        return Some(to.to_path_buf());
    }
    let remainder = strip_lexical_prefix(path, from)?;
    Some(to.join(remainder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture {
        root: PathBuf,
        _directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            crate::ui::settings_values::reset();
            let root_dir = tempfile::tempdir().unwrap();
            let root = root_dir.path().to_path_buf();
            fs::create_dir_all(root.join(".mochi")).unwrap();
            let root = fs::canonicalize(root).unwrap();
            fs::write(root.join(".mochi/libraries.json"), "[]").unwrap();
            for name in ["a.md", "b.md", "c.md"] {
                fs::write(root.join(name), format!("# {name}\n")).unwrap();
            }
            Self {
                root,
                _directory: root_dir,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }

        fn open(&self) -> Shell {
            let mut shell = Shell::new();
            shell.open_workspace(&self.root, || {}).unwrap();
            shell
        }
    }

    #[test]
    fn successful_opens_selections_and_workspace_reopen_preserve_mru_order() {
        let fixture = Fixture::new();
        let a = fixture.path("a.md");
        let b = fixture.path("b.md");
        let mut shell = fixture.open();

        assert!(shell.open_file(&a));
        assert!(shell.open_file(&b));
        shell.select_tab(0);
        assert_eq!(shell.recent_files(), &[a.clone(), b.clone()]);

        let reopened = fixture.open();
        assert_eq!(reopened.recent_files(), &[a.clone(), b.clone()]);

        let persisted: Vec<String> = serde_json::from_str(
            &fs::read_to_string(fixture.root.join(".mochi/recent-files.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            persisted,
            vec![
                a.to_string_lossy().into_owned(),
                b.to_string_lossy().into_owned()
            ]
        );
    }

    #[test]
    fn failed_opens_layout_activation_and_restore_do_not_pollute_history() {
        let fixture = Fixture::new();
        let a = fixture.path("a.md");
        let b = fixture.path("b.md");
        let mut shell = fixture.open();
        assert!(shell.open_file(&a));
        assert!(shell.open_file(&b));
        assert_eq!(shell.recent_files(), &[b.clone(), a.clone()]);

        shell.set_active_tab_for_layout(Some(0));
        assert!(!shell.open_file(&fixture.path("missing.md")));
        assert_eq!(shell.recent_files(), &[b.clone(), a.clone()]);

        shell.begin_recent_file_restore();
        shell.select_tab(1);
        shell.finish_recent_file_restore();
        assert_eq!(shell.recent_files(), &[b.clone(), a.clone()]);

        shell.select_tab(0);
        assert_eq!(shell.recent_files(), &[a.clone(), fixture.path("b.md")]);
    }

    #[test]
    fn separate_shells_merge_workspace_visits_and_refresh_before_quick_open() {
        let fixture = Fixture::new();
        let a = fixture.path("a.md");
        let b = fixture.path("b.md");
        let c = fixture.path("c.md");
        let mut first = fixture.open();
        let mut second = fixture.open();

        assert!(first.open_file(&a));
        assert!(second.open_file(&b));
        assert!(first.open_file(&c));

        assert_eq!(first.recent_files(), &[c.clone(), b.clone(), a.clone()]);
        second.refresh_recent_files();
        assert_eq!(second.recent_files(), &[c, b, a]);
    }

    #[test]
    fn independent_workspaces_can_persist_while_the_same_store_remains_locked() {
        let first = Fixture::new();
        let second = Fixture::new();
        let a = first.path("a.md");
        let b = second.path("b.md");
        update_recent_file_store(&first.root, &[], |recent| {
            let independent = update_recent_file_store(&second.root, &[], |other| {
                other.push(b.clone());
            })
            .unwrap();
            assert_eq!(independent, vec![b.clone()]);
            assert!(update_recent_file_store(&first.root, &[], |_| {}).is_err());
            recent.push(a.clone());
        })
        .unwrap();
        assert_eq!(Shell::read_recent_files(&first.root).unwrap(), vec![a]);
        assert_eq!(Shell::read_recent_files(&second.root).unwrap(), vec![b]);
    }

    #[test]
    fn navigation_rename_delete_and_active_close_update_recent_paths() {
        let fixture = Fixture::new();
        let a = fixture.path("a.md");
        let b = fixture.path("b.md");
        let c = fixture.path("c.md");
        let mut shell = fixture.open();
        assert!(shell.open_file(&a));
        assert!(shell.open_file(&b));
        assert!(shell.navigate_file(&c));
        assert_eq!(shell.recent_files(), &[c.clone(), b.clone(), a.clone()]);

        let renamed = shell.rename(&c, "renamed.md").unwrap();
        assert_eq!(
            shell.recent_files(),
            &[renamed.clone(), b.clone(), a.clone()]
        );

        // Closing the active tab leaves its left neighbor selected and promotes it.
        shell.select_tab(1);
        shell.close_tab(1);
        assert_eq!(shell.recent_files()[0], a);

        shell.delete(&renamed).unwrap();
        assert_eq!(shell.recent_files(), &[a, b]);
    }

    #[test]
    fn recent_file_history_is_bounded_and_deduplicated_by_native_path() {
        let fixture = Fixture::new();
        let mut shell = fixture.open();
        let mut expected = Vec::new();
        for index in 0..(RECENT_FILES_LIMIT + 8) {
            let path = fixture.path(&format!("generated-{index}.md"));
            fs::write(&path, format!("# file {index}\n")).unwrap();
            expected.insert(0, fs::canonicalize(path).unwrap());
        }
        shell.recent_files = expected.clone();
        shell.record_file_visit(&expected[0]);
        assert_eq!(shell.recent_files().len(), RECENT_FILES_LIMIT);
        assert_eq!(shell.recent_files(), &expected[..RECENT_FILES_LIMIT]);

        let newest = expected[0].clone();
        let alias = newest
            .parent()
            .unwrap()
            .join(".")
            .join(newest.file_name().unwrap());
        shell.record_file_visit(&alias);
        assert_eq!(shell.recent_files().len(), RECENT_FILES_LIMIT);
        assert_eq!(shell.recent_files()[0], newest);
    }

    #[test]
    fn renaming_a_parent_preserves_closed_child_document_recency() {
        let fixture = Fixture::new();
        let parent = fixture.path("a.md");
        let sidecar = PathBuf::from(mochi_core::sub_documents::sidecar_path(
            &parent.to_string_lossy(),
        ));
        fs::create_dir_all(&sidecar).unwrap();
        let child = sidecar.join("child.md");
        fs::write(&child, "# Child\n").unwrap();
        let mut shell = fixture.open();
        assert!(shell.open_file(&child));
        shell.close_tab(0);
        let renamed = shell.rename(&parent, "renamed.md").unwrap();
        let new_child = PathBuf::from(mochi_core::sub_documents::sidecar_path(
            &renamed.to_string_lossy(),
        ))
        .join("child.md");
        assert!(new_child.is_file());
        assert!(same_native_path(&shell.recent_files()[0], &new_child));
    }
}
