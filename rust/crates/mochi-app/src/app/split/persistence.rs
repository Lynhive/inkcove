//! 按工作区持久化分屏拓扑、标签页引用及各窗格视图状态。
use super::*;
use crate::workspace_layout::{PaneId, WorkspaceLayout};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

const SNAPSHOT_VERSION: u32 = 1;
const MAX_SNAPSHOT_BYTES: u64 = 1024 * 1024;
const INVALID_SNAPSHOT_PREFIX: &str = "\0invalid-layout:";
const LAYOUT_FILE: &str = ".mochi/workspace-layout.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedWorkspaceLayout {
    version: u32,
    layout: WorkspaceLayout,
    tabs: Vec<PersistedTab>,
    panes: Vec<PersistedPaneViews>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedTab {
    id: u64,
    kind: PersistedTabKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum PersistedTabKind {
    WorkspaceFile { path: PersistedPath, pinned: bool },
    Ai,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "location", rename_all = "snake_case", deny_unknown_fields)]
enum PersistedPath {
    Relative { path: PathBuf },
    Absolute { path: PathBuf },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedPaneViews {
    pane: PaneId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outline_visible: Option<bool>,
    views: BTreeMap<u64, ViewState>,
}

impl PersistedPath {
    fn from_path(root: &Path, path: &Path) -> Self {
        let root = mochi_core::paths::normalize_native_path(root);
        let path = mochi_core::paths::normalize_native_path(path);
        if let Ok(relative) = path.strip_prefix(&root) {
            if !relative.as_os_str().is_empty()
                && relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
            {
                return Self::Relative {
                    path: relative.to_path_buf(),
                };
            }
        }
        Self::Absolute { path }
    }

    fn resolve(&self, root: &Path) -> Option<PathBuf> {
        match self {
            Self::Relative { path }
                if !path.as_os_str().is_empty()
                    && !path.is_absolute()
                    && path.components().all(|component| {
                        matches!(component, Component::Normal(_) | Component::CurDir)
                    }) =>
            {
                Some(mochi_core::paths::normalize_native_path(&root.join(path)))
            }
            Self::Absolute { path } if path.is_absolute() => {
                Some(mochi_core::paths::normalize_native_path(path))
            }
            _ => None,
        }
    }
}

fn preserve_invalid_snapshot(path: &Path) -> std::io::Result<PathBuf> {
    use std::time::{SystemTime, UNIX_EPOCH};

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let backup = path.with_file_name(format!(
        "workspace-layout.invalid-{stamp}-{}.json",
        std::process::id()
    ));
    match std::fs::rename(path, &backup) {
        Ok(()) => Ok(backup),
        Err(rename_error) => match std::fs::copy(path, &backup) {
            Ok(_) => Ok(backup),
            Err(copy_error) => Err(std::io::Error::new(
                copy_error.kind(),
                mochi_i18n::message(
                    "app.workspace_layout.preserve_backup_failed",
                    &[
                        ("rename_error", rename_error.to_string()),
                        ("copy_error", copy_error.to_string()),
                    ],
                ),
            )),
        },
    }
}

impl App {
    fn workspace_layout_path(&self) -> Option<PathBuf> {
        self.shell
            .workspace()
            .map(|workspace| workspace.root.join(LAYOUT_FILE))
    }

    fn report_invalid_snapshot(&mut self, file_path: &Path, reason: impl AsRef<str>) {
        match preserve_invalid_snapshot(file_path) {
            Ok(backup) => {
                self.split.last_snapshot.clear();
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.workspace_layout.invalid_backed_up",
                        &[
                            ("reason", reason.as_ref().to_owned()),
                            ("path", backup.display().to_string()),
                        ],
                    ),
                );
            }
            Err(error) => {
                self.split.last_snapshot = format!("{INVALID_SNAPSHOT_PREFIX}unpreserved");
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.workspace_layout.invalid_backup_failed",
                        &[
                            ("reason", reason.as_ref().to_owned()),
                            ("error", error.to_string()),
                        ],
                    ),
                );
            }
        }
    }

    /// Writes only references and view state. The document contents remain in their source files.
    pub(in crate::app) fn persist_workspace_layout(&mut self) {
        if crate::window_launch::current().secondary {
            return;
        }
        let Some(file_path) = self.workspace_layout_path() else {
            return;
        };
        if self
            .split
            .last_snapshot
            .starts_with(INVALID_SNAPSHOT_PREFIX)
        {
            return;
        }

        self.reconcile_split();
        let focused = self.split.layout.focused_pane;
        self.remember_pane_view(focused, true);
        self.split.panes.entry(focused).or_default().outline.visible =
            self.outline.viewport.visible;
        if self.state.view == WorkspaceView::MochiAi {
            let ai_view = self
                .split
                .panes
                .entry(focused)
                .or_default()
                .views
                .entry(AI_TAB)
                .or_default();
            ai_view.scroll = self.ai.panel.scroll;
        }

        let root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
            .expect("workspace path was checked above");
        let mut layout = self.split.layout.clone();
        let referenced_set: BTreeSet<u64> = layout
            .panes()
            .iter()
            .flat_map(|pane| pane.tabs().iter().copied())
            .collect();
        let mut referenced: Vec<u64> = self
            .shell
            .tabs()
            .iter()
            .map(|t| t.id)
            .filter(|id| referenced_set.contains(id))
            .collect();
        if referenced_set.contains(&AI_TAB) {
            referenced.push(AI_TAB);
        }
        let mut tabs = Vec::new();
        for id in referenced {
            if id == AI_TAB {
                tabs.push(PersistedTab {
                    id,
                    kind: PersistedTabKind::Ai,
                });
                continue;
            }
            let Some(index) = self.shell.tab_index_by_id(id) else {
                continue;
            };
            let tab = &self.shell.tabs()[index];
            let Some(path) = tab.path() else {
                continue;
            };
            if !matches!(tab.kind, TabKind::File { .. } | TabKind::Viewer { .. }) {
                continue;
            }
            if tab.is_preview() && !self.shell.is_workspace_path(path) {
                continue;
            }
            tabs.push(PersistedTab {
                id,
                kind: PersistedTabKind::WorkspaceFile {
                    path: PersistedPath::from_path(&root, path),
                    pinned: tab.pinned,
                },
            });
        }
        let valid_ids: Vec<u64> = tabs.iter().map(|tab| tab.id).collect();
        layout.retain_tabs(valid_ids.iter().copied());
        let valid_ids: BTreeSet<u64> = valid_ids.into_iter().collect();
        let panes = layout
            .pane_ids()
            .into_iter()
            .map(|pane| {
                let views = self
                    .split
                    .panes
                    .get(&pane)
                    .map(|state| {
                        state
                            .views
                            .iter()
                            .filter(|(tab, _)| valid_ids.contains(tab))
                            .map(|(&tab, view)| (tab, view.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                PersistedPaneViews {
                    pane,
                    outline_visible: self
                        .split
                        .panes
                        .get(&pane)
                        .and_then(|state| state.outline.visible),
                    views,
                }
            })
            .collect();
        let snapshot = PersistedWorkspaceLayout {
            version: SNAPSHOT_VERSION,
            layout,
            tabs,
            panes,
        };
        let serialized = match serde_json::to_string_pretty(&snapshot) {
            Ok(serialized) => serialized,
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.workspace_layout.serialize_failed",
                        &[("error", error.to_string())],
                    ),
                );
                return;
            }
        };
        if serialized.len() as u64 > MAX_SNAPSHOT_BYTES {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.workspace_layout.too_large"),
            );
            return;
        }
        if serialized == self.split.last_snapshot {
            return;
        }
        if let Err(error) =
            mochi_core::files::FileService::new().write_file_safe(&file_path, &serialized)
        {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.workspace_layout.save_failed",
                    &[("error", error.to_string())],
                ),
            );
            return;
        }
        self.split.last_snapshot = serialized;
    }

    /// Restores pane references with freshly allocated Shell tab IDs. Missing files are skipped.
    pub(in crate::app) fn restore_workspace_layout(&mut self) {
        if crate::window_launch::current().secondary {
            return;
        }
        self.shell.begin_recent_file_restore();
        self.restore_workspace_layout_untracked();
        self.shell.finish_recent_file_restore();
    }

    fn restore_workspace_layout_untracked(&mut self) {
        let Some(file_path) = self.workspace_layout_path() else {
            return;
        };
        let root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
            .expect("workspace path was checked above");
        let metadata = match std::fs::metadata(&file_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.split.last_snapshot.clear();
                return;
            }
            Err(error) => {
                self.split.last_snapshot = format!("{INVALID_SNAPSHOT_PREFIX}io");
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.workspace_layout.read_failed",
                        &[("error", error.to_string())],
                    ),
                );
                return;
            }
        };
        if metadata.len() > MAX_SNAPSHOT_BYTES {
            self.report_invalid_snapshot(
                &file_path,
                mochi_i18n::text("app.workspace_layout.file_too_large"),
            );
            return;
        }
        let raw = match std::fs::read_to_string(&file_path) {
            Ok(raw) => raw,
            Err(error) => {
                self.split.last_snapshot = format!("{INVALID_SNAPSHOT_PREFIX}io");
                self.report_invalid_snapshot(
                    &file_path,
                    mochi_i18n::message(
                        "app.workspace_layout.read_failed",
                        &[("error", error.to_string())],
                    ),
                );
                return;
            }
        };
        let mut snapshot: PersistedWorkspaceLayout =
            match serde_json::from_str::<PersistedWorkspaceLayout>(&raw) {
                Ok(snapshot) if snapshot.version == SNAPSHOT_VERSION => snapshot,
                Ok(_) => {
                    self.report_invalid_snapshot(
                        &file_path,
                        mochi_i18n::text("app.workspace_layout.unsupported_version"),
                    );
                    return;
                }
                Err(error) => {
                    self.report_invalid_snapshot(
                        &file_path,
                        mochi_i18n::message(
                            "app.workspace_layout.invalid_format",
                            &[("error", error.to_string())],
                        ),
                    );
                    return;
                }
            };
        self.split.last_snapshot = raw;

        let mut old_tabs = BTreeMap::new();
        for tab in snapshot.tabs.drain(..) {
            if old_tabs.contains_key(&tab.id) {
                self.show_global_notice(mochi_i18n::text(
                    "app.workspace_layout.duplicate_tab_reference",
                ));
                continue;
            }
            old_tabs.insert(tab.id, tab.kind);
        }
        let mut ordered_old_ids = Vec::with_capacity(old_tabs.len());
        let mut seen_old_ids = BTreeSet::new();
        for pane in snapshot.layout.panes() {
            for &old_id in pane.tabs() {
                if old_tabs.contains_key(&old_id) && seen_old_ids.insert(old_id) {
                    ordered_old_ids.push(old_id);
                }
            }
        }
        for &old_id in old_tabs.keys() {
            if seen_old_ids.insert(old_id) {
                ordered_old_ids.push(old_id);
            }
        }
        ordered_old_ids.sort_by_key(|old_id| {
            !matches!(
                old_tabs.get(old_id),
                Some(PersistedTabKind::WorkspaceFile { pinned: true, .. })
            )
        });

        let mut remap = HashMap::new();
        if self.has_mochi_ai() {
            remap.insert(AI_TAB, AI_TAB);
        }
        let mut skipped = 0usize;
        for old_id in ordered_old_ids {
            let Some(kind) = old_tabs.remove(&old_id) else {
                continue;
            };
            match kind {
                PersistedTabKind::Ai => {
                    if self.has_mochi_ai() && old_id == AI_TAB {
                        remap.insert(old_id, AI_TAB);
                    } else if old_id != AI_TAB {
                        skipped += 1;
                    }
                }
                PersistedTabKind::WorkspaceFile { path, pinned } => {
                    if old_id == AI_TAB {
                        skipped += 1;
                        continue;
                    }
                    let Some(path) = path.resolve(&root) else {
                        skipped += 1;
                        continue;
                    };
                    if !self.shell.open_file_with_mode(&path, true) {
                        skipped += 1;
                        continue;
                    }
                    let Some(new_id) = self.shell.active_tab_id() else {
                        skipped += 1;
                        continue;
                    };
                    if let Some(index) = self.shell.tab_index_by_id(new_id) {
                        self.shell.tabs_mut()[index].pinned = pinned;
                    }
                    remap.insert(old_id, new_id);
                }
            }
        }
        let active_id = self.shell.active_tab_id();
        self.shell.tabs_mut().sort_by_key(|tab| !tab.pinned);
        if let Some(active_id) = active_id {
            let idx = self.shell.tab_index_by_id(active_id);
            self.shell.set_active_tab_for_layout(idx);
        }

        for pane_id in snapshot.layout.pane_ids() {
            let Some(pane) = snapshot.layout.pane_mut(pane_id) else {
                continue;
            };
            let mut new_tabs = Vec::new();
            for old_id in &pane.tabs {
                if let Some(&new_id) = remap.get(old_id) {
                    if !new_tabs.contains(&new_id) {
                        new_tabs.push(new_id);
                    }
                }
            }
            new_tabs.sort_by_key(|&new_id| {
                !self
                    .shell
                    .tab_index_by_id(new_id)
                    .is_some_and(|idx| self.shell.tabs()[idx].pinned)
            });
            let active = pane
                .active_tab
                .and_then(|old_id| remap.get(&old_id).copied())
                .filter(|new_id| new_tabs.contains(new_id));
            pane.tabs = new_tabs;
            pane.active_tab = active.or_else(|| pane.tabs.first().copied());
        }
        snapshot
            .layout
            .retain_tabs(remap.values().copied().collect::<BTreeSet<_>>());

        self.split.layout = snapshot.layout;
        self.split.panes.clear();
        for pane_id in self.split.layout.pane_ids() {
            let mut views = HashMap::new();
            let mut outline_visible = None;
            if let Some(saved) = snapshot.panes.iter().find(|saved| saved.pane == pane_id) {
                outline_visible = saved.outline_visible;
                for (&old_id, view) in &saved.views {
                    if let Some(&new_id) = remap.get(&old_id) {
                        views.entry(new_id).or_insert_with(|| view.clone());
                    }
                }
            }
            let active = self
                .split
                .layout
                .pane(pane_id)
                .and_then(|pane| pane.active_tab());
            let pane = self.split.panes.entry(pane_id).or_default();
            pane.tab = active;
            pane.views = views;
            pane.outline.visible = outline_visible;
            if let Some(view) = active.and_then(|id| pane.views.get(&id)) {
                pane.scroll = view.scroll;
                pane.source_mode = view.source_mode;
            }
        }
        let focus = self.split.layout.focused_pane;
        self.load_pane(focus, true);
        if skipped > 0 {
            self.show_global_notice(mochi_i18n::message(
                "app.workspace_layout.restored_with_skipped_files",
                &[("count", skipped.to_string())],
            ));
        }
    }
}
