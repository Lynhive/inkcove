//! 用户所选本地文件夹的只读快照。

use crate::paths::is_link_or_junction;
use crate::paths::path_is_within;
use crate::paths::same_path;

use super::{Action, Page, PageSnapshot, Row, RowMeta};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub const MAX_FOLDER_ENTRIES: usize = 4096;
pub const MAX_FOLDER_ROWS: usize = 500;
pub const MAX_FILTER_CHARS: usize = 120;
pub const MAX_FOLDER_PATH_CHARS: usize = super::MAX_SOURCE_CHARS;
pub const MAX_FOLDER_DIRECTORY_VIEWS: usize = 64;
pub const MAX_FOLDER_STACKS: usize = 64;
pub const MAX_FOLDER_NAME_CHARS: usize = 255;
pub const MAX_FOLDER_STACK_NAME_CHARS: usize = 80;
const MAX_FOLDER_VIEW_STATE_CHARS: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderSort {
    Name,
    Modified,
    Type,
    Manual,
}

impl Default for FolderSort {
    fn default() -> Self {
        Self::Name
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderConfig {
    /// The explicitly selected local absolute folder. An empty path means no selection yet.
    pub path: String,
    /// A slash-separated path from `path` to the directory currently displayed.
    pub subfolder: String,
    /// Case-insensitive substring matched against each direct entry's name.
    pub filter: String,
    pub sort: FolderSort,
    pub show_hidden: bool,
    pub auto_organize: bool,
    /// Whether non-manually-stacked entries should be grouped by folder / file extension.
    pub group_by_type: bool,
    /// Names in the current directory, used when `sort` is `Manual`.
    pub manual_order: Vec<String>,
    /// User-created display groups for entries in the current directory.
    pub stacks: Vec<FolderStack>,
    /// Per-directory ordering and stack state, keyed by root-relative subfolder.
    pub directory_views: BTreeMap<String, FolderViewState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderStack {
    pub name: String,
    /// Direct entry names; these are display-only and never interpreted as filesystem paths.
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderViewState {
    pub manual_order: Vec<String>,
    pub stacks: Vec<FolderStack>,
}

impl Default for FolderConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            subfolder: String::new(),
            filter: String::new(),
            sort: FolderSort::Name,
            show_hidden: false,
            auto_organize: false,
            group_by_type: false,
            manual_order: Vec::new(),
            stacks: Vec::new(),
            directory_views: BTreeMap::new(),
        }
    }
}

impl FolderConfig {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Validate the persisted folder settings without requiring that the folder exists.
pub fn validate(config: &FolderConfig) -> Result<()> {
    if !config.path.is_empty() {
        validate_local_absolute(&config.path, mochi_i18n::text("desktop.folder.mapped"))?;
    } else if !config.subfolder.is_empty() {
        bail!(mochi_i18n::text("desktop.folder.no_root_for_subfolder"));
    }
    validate_subfolder(&config.subfolder)?;
    if config.filter.chars().count() > MAX_FILTER_CHARS {
        bail!(mochi_i18n::message(
            "desktop.folder.filter_limit",
            &[("MAX_FILTER_CHARS", (MAX_FILTER_CHARS).to_string())]
        ));
    }
    if config.filter.chars().any(char::is_control) {
        bail!(mochi_i18n::text("desktop.folder.filter_controls"));
    }
    validate_view_state(&config.manual_order, &config.stacks)?;
    if config.directory_views.len() > MAX_FOLDER_DIRECTORY_VIEWS {
        bail!(mochi_i18n::message(
            "desktop.folder.view_limit",
            &[(
                "MAX_FOLDER_DIRECTORY_VIEWS",
                (MAX_FOLDER_DIRECTORY_VIEWS).to_string()
            )]
        ));
    }
    let mut total_chars = config.path.chars().count()
        + config.subfolder.chars().count()
        + config.filter.chars().count();
    total_chars =
        total_chars.saturating_add(view_state_chars(&config.manual_order, &config.stacks));
    for (key, state) in &config.directory_views {
        validate_subfolder(key)?;
        if normalized_subfolder(key) != *key {
            bail!(mochi_i18n::text("desktop.folder.cache_slashes"));
        }
        validate_view_state(&state.manual_order, &state.stacks)?;
        total_chars = total_chars.saturating_add(key.chars().count());
        total_chars =
            total_chars.saturating_add(view_state_chars(&state.manual_order, &state.stacks));
    }
    if total_chars > MAX_FOLDER_VIEW_STATE_CHARS {
        bail!(mochi_i18n::text("desktop.folder.too_many_preferences"));
    }
    Ok(())
}

fn validate_view_state(manual_order: &[String], stacks: &[FolderStack]) -> Result<()> {
    if manual_order.len() > MAX_FOLDER_ENTRIES {
        bail!(mochi_i18n::message(
            "desktop.folder.order_limit",
            &[("MAX_FOLDER_ENTRIES", (MAX_FOLDER_ENTRIES).to_string())]
        ));
    }
    let mut ordered = std::collections::HashSet::new();
    for name in manual_order {
        validate_entry_name(name, mochi_i18n::text("desktop.folder.order_item"))?;
        if !ordered.insert(name.as_str()) {
            bail!(mochi_i18n::message(
                "desktop.folder.order_duplicate",
                &[("name", (name).to_string())]
            ));
        }
    }
    if stacks.len() > MAX_FOLDER_STACKS {
        bail!(mochi_i18n::message(
            "desktop.folder.stack_limit",
            &[("MAX_FOLDER_STACKS", (MAX_FOLDER_STACKS).to_string())]
        ));
    }
    let mut stack_names = std::collections::HashSet::new();
    let mut stacked_items = std::collections::HashSet::new();
    let mut item_count = 0usize;
    for stack in stacks {
        let name = stack.name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_FOLDER_STACK_NAME_CHARS
            || name.chars().any(char::is_control)
        {
            bail!(mochi_i18n::message(
                "desktop.folder.stack_invalid_name",
                &[(
                    "MAX_FOLDER_STACK_NAME_CHARS",
                    (MAX_FOLDER_STACK_NAME_CHARS).to_string()
                )]
            ));
        }
        if !stack_names.insert(name) {
            bail!(mochi_i18n::message(
                "desktop.folder.stack_duplicate",
                &[("name", (name).to_string())]
            ));
        }
        item_count = item_count.saturating_add(stack.items.len());
        for item in &stack.items {
            validate_entry_name(item, mochi_i18n::text("desktop.folder.stack_item"))?;
            if !stacked_items.insert(item.as_str()) {
                bail!(mochi_i18n::message(
                    "desktop.folder.stack_item_duplicate",
                    &[("item", (item).to_string())]
                ));
            }
        }
    }
    if item_count > MAX_FOLDER_ENTRIES {
        bail!(mochi_i18n::message(
            "desktop.folder.stack_entries_limit",
            &[("MAX_FOLDER_ENTRIES", (MAX_FOLDER_ENTRIES).to_string())]
        ));
    }
    Ok(())
}

fn validate_entry_name(name: &str, label: &str) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.chars().count() > MAX_FOLDER_NAME_CHARS
        || name.chars().any(char::is_control)
        || name
            .chars()
            .any(|character| matches!(character, '/' | '\\'))
    {
        bail!(mochi_i18n::message(
            "desktop.folder.invalid_name",
            &[("label", (label).to_string())]
        ));
    }
    Ok(())
}

fn view_state_chars(manual_order: &[String], stacks: &[FolderStack]) -> usize {
    manual_order
        .iter()
        .map(|name| name.chars().count())
        .sum::<usize>()
        .saturating_add(
            stacks
                .iter()
                .map(|stack| {
                    stack.name.chars().count()
                        + stack
                            .items
                            .iter()
                            .map(|name| name.chars().count())
                            .sum::<usize>()
                })
                .sum::<usize>(),
        )
}

fn validate_subfolder(value: &str) -> Result<()> {
    if value.is_empty() {
        return Ok(());
    }
    if value.chars().count() > MAX_FOLDER_PATH_CHARS
        || value.chars().any(char::is_control)
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || value.contains(':')
    {
        bail!(mochi_i18n::text("desktop.folder.subfolder_relative"));
    }
    for component in value.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            bail!(mochi_i18n::text("desktop.folder.subfolder_segments"));
        }
        if is_sensitive_name(component) {
            bail!(mochi_i18n::text("desktop.folder.subfolder_reserved"));
        }
    }
    Ok(())
}

fn normalized_subfolder(value: &str) -> String {
    crate::paths::to_forward_slashes(value)
}

/// Return a temporary config whose `path` is the canonical directory currently being shown.
/// The persisted config is left untouched and retains its mapping root and view cache.
pub fn current_config(config: &FolderConfig) -> Result<FolderConfig> {
    validate(config)?;
    if config.path.is_empty() {
        bail!(mochi_i18n::text("desktop.folder.no_folder"));
    }
    let root = canonical_directory(Path::new(&config.path)).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.unavailable",
            &[("arg1", (config.path).to_string())],
        )
    })?;
    let current = if config.subfolder.is_empty() {
        root.clone()
    } else {
        canonical_directory(&root.join(&config.subfolder)).with_context(|| {
            mochi_i18n::message(
                "desktop.folder.subfolder_unavailable",
                &[("arg1", (config.subfolder).to_string())],
            )
        })?
    };
    if !path_is_within(&root, &current) {
        bail!(mochi_i18n::text("desktop.folder.subfolder_outside"));
    }
    validate_local_absolute(
        &current.to_string_lossy(),
        mochi_i18n::text("desktop.folder.current"),
    )?;

    let mut current_config = config.clone();
    current_config.path = current.to_string_lossy().into_owned();
    current_config.subfolder.clear();
    Ok(current_config)
}

/// Enter one direct child directory and restore its bounded per-directory view state.
pub fn navigate(config: &FolderConfig, target: &str) -> Result<FolderConfig> {
    validate(config)?;
    let current = current_config(config)?;
    let target = resolve_entry(config, target)?;
    if same_path(Path::new(&current.path), &target) {
        bail!(mochi_i18n::text("desktop.folder.already_current"));
    }
    let metadata = fs::symlink_metadata(&target).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.target_read",
            &[("arg1", (target.display()).to_string())],
        )
    })?;
    if is_link_or_junction(&metadata) || !metadata.is_dir() {
        bail!(mochi_i18n::text("desktop.folder.direct_children_only"));
    }

    let root = canonical_directory(Path::new(&config.path))?;
    let relative = relative_subfolder(&root, &target)?;
    let mut next = transition_view(config, &relative);
    next.subfolder = relative;
    validate(&next)?;
    Ok(next)
}

/// Move up one lexical directory without ever crossing the selected mapping root.
pub fn parent(config: &FolderConfig) -> Result<FolderConfig> {
    validate(config)?;
    if config.subfolder.is_empty() {
        return Ok(config.clone());
    }
    let target = config
        .subfolder
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or_default();
    let mut next = transition_view(config, target);
    next.subfolder = target.to_owned();
    validate(&next)?;
    Ok(next)
}

/// Return to the selected mapping root, preserving the current and root view states.
pub fn root(config: &FolderConfig) -> Result<FolderConfig> {
    validate(config)?;
    if config.subfolder.is_empty() {
        return Ok(config.clone());
    }
    let mut next = transition_view(config, "");
    next.subfolder.clear();
    validate(&next)?;
    Ok(next)
}

fn transition_view(config: &FolderConfig, target_subfolder: &str) -> FolderConfig {
    let current_key = normalized_subfolder(&config.subfolder);
    let target_key = normalized_subfolder(target_subfolder);
    let mut next = config.clone();
    if current_key == target_key {
        return next;
    }

    let current_view = FolderViewState {
        manual_order: config.manual_order.clone(),
        stacks: config.stacks.clone(),
    };
    if !next.directory_views.contains_key(&current_key)
        && next.directory_views.len() >= MAX_FOLDER_DIRECTORY_VIEWS
    {
        if let Some(evict) = next
            .directory_views
            .keys()
            .find(|key| key.as_str() != current_key.as_str() && key.as_str() != target_key.as_str())
            .cloned()
        {
            next.directory_views.remove(&evict);
        }
    }
    if next.directory_views.contains_key(&current_key)
        || next.directory_views.len() < MAX_FOLDER_DIRECTORY_VIEWS
    {
        next.directory_views.insert(current_key, current_view);
    }

    if let Some(view) = next.directory_views.get(&target_key).cloned() {
        next.manual_order = view.manual_order;
        next.stacks = view.stacks;
    } else {
        next.manual_order.clear();
        next.stacks.clear();
    }
    next
}

fn relative_subfolder(root: &Path, path: &Path) -> Result<String> {
    if !path_is_within(root, path) {
        bail!(mochi_i18n::text("desktop.folder.target_outside"));
    }
    let root_depth = root.components().count();
    Ok(path
        .components()
        .skip(root_depth)
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/"))
}

/// Create a fresh, bounded snapshot of one directory level.
///
/// Files are inspected through filesystem metadata only. Their contents are never opened.
/// Missing and unreadable folders remain visible as explicit read errors in the snapshot.
pub fn snapshot(page: &Page, max_entries: usize, max_rows: usize) -> Result<PageSnapshot> {
    Ok(snapshot_with_scan(page, max_entries, max_rows)?.snapshot)
}

pub(crate) struct ScanSnapshot {
    pub snapshot: PageSnapshot,
    /// Raw directory entries inspected, including hidden, ignored, and link entries.
    pub entries_scanned: usize,
}

pub(crate) fn snapshot_with_scan(
    page: &Page,
    max_entries: usize,
    max_rows: usize,
) -> Result<ScanSnapshot> {
    validate(&page.folder)?;
    let mut snapshot = PageSnapshot::empty(page);
    snapshot.subtitle = folder_subtitle(page);

    if page.folder.path.is_empty() {
        snapshot.empty_message = mochi_i18n::text("desktop.folder.no_folder").into();
        return Ok(ScanSnapshot {
            snapshot,
            entries_scanned: 0,
        });
    }
    let show_files = page.selected("files");
    let show_folders = page.selected("folders");
    if !show_files && !show_folders {
        snapshot.empty_message = mochi_i18n::text("desktop.provider.none_selected").into();
        return Ok(ScanSnapshot {
            snapshot,
            entries_scanned: 0,
        });
    }

    let entry_limit = max_entries.min(MAX_FOLDER_ENTRIES);
    let row_limit = page_row_limit(page, max_rows);
    if entry_limit == 0 {
        push_subtitle_note(
            &mut snapshot,
            mochi_i18n::text("desktop.folder.scan_budget_note"),
        );
        snapshot.empty_message = mochi_i18n::text("desktop.folder.scan_budget_failed").into();
        return Ok(ScanSnapshot {
            snapshot,
            entries_scanned: 0,
        });
    }

    let mut scanned = 0usize;
    let mut visible = Vec::new();
    let mut truncated = false;
    let mut skipped_links = 0;
    let mut read_error = None;
    let filter = page.folder.filter.to_lowercase();
    let stack_groups = stack_group_map(&page.folder);
    let manual_order = manual_order_map(&page.folder.manual_order);

    let result = (|| -> Result<()> {
        let current = current_config(&page.folder).with_context(|| {
            mochi_i18n::message(
                "desktop.folder.read_failed",
                &[("arg1", (page.folder.path).to_string())],
            )
        })?;
        let canonical_root = Path::new(&current.path);
        let mut entries = fs::read_dir(canonical_root).with_context(|| {
            mochi_i18n::message(
                "desktop.folder.read_failed",
                &[("arg1", (page.folder.path).to_string())],
            )
        })?;

        while scanned < entry_limit {
            let Some(entry) = entries.next() else {
                break;
            };
            scanned = scanned.saturating_add(1);
            let entry = entry.with_context(|| {
                mochi_i18n::message(
                    "desktop.folder.entry_failed",
                    &[("arg1", (page.folder.path).to_string())],
                )
            })?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let entry_path = entry.path();
            let metadata = fs::symlink_metadata(&entry_path).with_context(|| {
                mochi_i18n::message(
                    "desktop.folder.metadata_failed",
                    &[("arg1", (entry_path.display()).to_string())],
                )
            })?;

            // Sensitive directories are always hidden. Reparse points and symlinks are
            // never followed, even if the user asks to show hidden entries.
            if is_link_or_junction(&metadata) {
                skipped_links += 1;
                continue;
            }
            if is_sensitive_directory(&name, &metadata) {
                continue;
            }
            if !page.folder.show_hidden && is_hidden(&name, &metadata) {
                continue;
            }

            let file_type = metadata.file_type();
            let is_directory = file_type.is_dir();
            if (is_directory && !show_folders) || (!is_directory && !show_files) {
                continue;
            }
            if !is_directory && !file_type.is_file() {
                continue;
            }
            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                continue;
            }
            let group = entry_group(&page.folder, &name, is_directory, &stack_groups);
            let manual_rank = manual_order.get(&name).copied();
            visible.push(folder_entry(
                page,
                entry_path,
                name,
                metadata,
                is_directory,
                group,
                manual_rank,
            ));
        }

        if scanned == entry_limit {
            match entries.next() {
                Some(Ok(_)) => truncated = true,
                Some(Err(error)) => {
                    return Err(error)
                        .context(mochi_i18n::text("desktop.folder.more_entries_failed"))
                }
                None => {}
            }
        }
        Ok(())
    })();

    if let Err(error) = result {
        read_error = Some(error.to_string());
    }

    visible.sort_by(|left, right| compare_entries(&page.folder.sort, left, right));
    let rows_found = visible.len();
    let rows_truncated = rows_found > row_limit;
    visible.truncate(row_limit);
    snapshot.rows = visible.into_iter().map(|entry| entry.row).collect();

    if skipped_links > 0 {
        push_subtitle_note(
            &mut snapshot,
            &mochi_i18n::message(
                "desktop.folder.links_skipped",
                &[("skipped_links", (skipped_links).to_string())],
            ),
        );
    }
    if truncated {
        push_subtitle_note(
            &mut snapshot,
            &mochi_i18n::message(
                "desktop.folder.scan_truncated",
                &[("entry_limit", (entry_limit).to_string())],
            ),
        );
    }
    if rows_truncated {
        push_subtitle_note(
            &mut snapshot,
            &mochi_i18n::message(
                "desktop.folder.rows_truncated",
                &[("row_limit", (row_limit).to_string())],
            ),
        );
    }
    if let Some(error) = read_error {
        push_subtitle_note(
            &mut snapshot,
            &mochi_i18n::message(
                "desktop.provider.read_failed",
                &[("error", (error).to_string())],
            ),
        );
        if snapshot.rows.is_empty() {
            snapshot.empty_message = mochi_i18n::message(
                "desktop.provider.read_failed",
                &[("error", (error).to_string())],
            );
        }
    } else if snapshot.rows.is_empty() {
        snapshot.empty_message = if truncated {
            mochi_i18n::text("desktop.folder.scan_no_matches").into()
        } else {
            mochi_i18n::message(
                "desktop.folder.empty",
                &[("arg1", (page.title).to_string())],
            )
        };
    } else if rows_truncated {
        snapshot.empty_message = mochi_i18n::message(
            "desktop.folder.first_rows",
            &[("row_limit", (row_limit).to_string())],
        );
    }

    Ok(ScanSnapshot {
        snapshot,
        entries_scanned: scanned,
    })
}

/// Revalidate a generated folder action at click time. Only the mapping root or one of its
/// direct, non-link children can be returned.
pub fn resolve_entry(config: &FolderConfig, target: &str) -> Result<PathBuf> {
    let current = current_config(config)?;
    validate_local_absolute(target, mochi_i18n::text("desktop.folder.entry"))?;

    let root = Path::new(&current.path);
    let canonical_root = canonical_directory(root).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.unavailable",
            &[("arg1", (current.path).to_string())],
        )
    })?;
    let candidate = Path::new(target);
    ensure_no_link_ancestors(candidate)?;
    let metadata = fs::symlink_metadata(candidate).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.entry_unavailable",
            &[("target", (target).to_string())],
        )
    })?;
    if is_link_or_junction(&metadata) {
        bail!(mochi_i18n::message(
            "desktop.folder.entry_reparse",
            &[("target", (target).to_string())]
        ));
    }
    if !metadata.is_dir() && !metadata.is_file() {
        bail!(mochi_i18n::message(
            "desktop.folder.entry_not_regular",
            &[("target", (target).to_string())]
        ));
    }

    let canonical_candidate =
        canonicalize_without_extended_prefix(candidate).with_context(|| {
            mochi_i18n::message(
                "desktop.folder.entry_unavailable",
                &[("target", (target).to_string())],
            )
        })?;
    if same_path(&canonical_candidate, &canonical_root) {
        return Ok(canonical_root);
    }
    if !config.show_hidden
        && is_hidden(
            candidate
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default(),
            &metadata,
        )
    {
        bail!(mochi_i18n::message(
            "desktop.folder.entry_hidden",
            &[("target", (target).to_string())]
        ));
    }
    if metadata.is_dir()
        && candidate
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(is_sensitive_name)
    {
        bail!(mochi_i18n::message(
            "desktop.folder.sensitive_directory",
            &[("target", (target).to_string())]
        ));
    }
    let parent = canonical_candidate.parent().ok_or_else(|| {
        anyhow::anyhow!(mochi_i18n::message(
            "desktop.folder.entry_no_parent",
            &[("target", (target).to_string())]
        ))
    })?;
    if !same_path(parent, &canonical_root) {
        bail!(mochi_i18n::message(
            "desktop.folder.entry_outside",
            &[("target", (target).to_string())]
        ));
    }
    Ok(canonical_candidate)
}

fn page_row_limit(page: &Page, max_rows: usize) -> usize {
    let requested = if page.limit == 0 {
        max_rows
    } else {
        page.limit.min(max_rows)
    };
    requested.min(MAX_FOLDER_ROWS)
}

struct FolderEntry {
    row: Row,
    name_lower: String,
    name_raw: String,
    extension_lower: String,
    is_directory: bool,
    modified: Option<SystemTime>,
    group_kind: u8,
    group_order: usize,
    group_key: String,
    manual_rank: Option<usize>,
}

struct EntryGroup {
    label: String,
    kind: u8,
    order: usize,
    key: String,
}

fn folder_entry(
    page: &Page,
    path: PathBuf,
    raw_name: String,
    metadata: fs::Metadata,
    is_directory: bool,
    group: EntryGroup,
    manual_rank: Option<usize>,
) -> FolderEntry {
    let shown_name = if is_directory || page.presentation.show_extensions {
        raw_name.clone()
    } else {
        Path::new(&raw_name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or(&raw_name)
            .to_string()
    };
    let extension = if is_directory {
        String::new()
    } else {
        Path::new(&raw_name)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_string()
    };
    let modified = metadata.modified().ok();
    let mut details = Vec::new();
    if is_directory {
        details.push(mochi_i18n::text("desktop.folder.label").to_string());
    } else {
        details.push(format_file_size(metadata.len()));
        if !page.presentation.show_extensions && !extension.is_empty() {
            details.push(extension.clone());
        }
    }
    if page.presentation.show_modified {
        if let Some(time) = modified {
            let local: chrono::DateTime<chrono::Local> = time.into();
            details.push(local.format("%Y-%m-%d %H:%M").to_string());
        }
    }
    let absolute = path.to_string_lossy().into_owned();
    FolderEntry {
        row: Row {
            id: format!("folder-entry:{absolute}"),
            title: shown_name,
            detail: details.join(" · "),
            action: Some(Action::OpenFolderEntry(absolute.clone())),
            checked: None,
            meta: RowMeta {
                icon: if is_directory {
                    "folder".into()
                } else {
                    "file".into()
                },
                path: absolute,
                group: group.label,
                directory: is_directory,
                always_detail: page.presentation.show_modified,
                ..Default::default()
            },
        },
        name_lower: raw_name.to_lowercase(),
        name_raw: raw_name,
        extension_lower: extension.to_lowercase(),
        is_directory,
        modified,
        group_kind: group.kind,
        group_order: group.order,
        group_key: group.key,
        manual_rank,
    }
}

fn compare_entries(sort: &FolderSort, left: &FolderEntry, right: &FolderEntry) -> Ordering {
    left.group_kind
        .cmp(&right.group_kind)
        .then_with(|| match left.group_kind.cmp(&right.group_kind) {
            Ordering::Equal if left.group_kind < 2 => left.group_order.cmp(&right.group_order),
            Ordering::Equal => Ordering::Equal,
            ordering => ordering,
        })
        .then_with(|| {
            if left.group_kind == 1 {
                left.group_key.cmp(&right.group_key)
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| {
            if *sort == FolderSort::Manual {
                compare_manual_rank(left.manual_rank, right.manual_rank)
            } else {
                Ordering::Equal
            }
        })
        .then_with(|| right.is_directory.cmp(&left.is_directory))
        .then_with(|| match sort {
            FolderSort::Name | FolderSort::Manual => Ordering::Equal,
            FolderSort::Modified => right.modified.cmp(&left.modified),
            FolderSort::Type => left.extension_lower.cmp(&right.extension_lower),
        })
        .then_with(|| left.name_lower.cmp(&right.name_lower))
        .then_with(|| left.name_raw.cmp(&right.name_raw))
        .then_with(|| left.row.meta.path.cmp(&right.row.meta.path))
}

fn compare_manual_rank(left: Option<usize>, right: Option<usize>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn stack_group_map(config: &FolderConfig) -> std::collections::HashMap<String, (String, usize)> {
    let mut groups = std::collections::HashMap::new();
    for (stack_index, stack) in config.stacks.iter().enumerate() {
        let label = mochi_i18n::message(
            "desktop.folder.stack_label",
            &[("arg1", (stack.name).to_string())],
        );
        for item in &stack.items {
            groups.insert(item.clone(), (label.clone(), stack_index));
        }
    }
    groups
}

fn manual_order_map(order: &[String]) -> std::collections::HashMap<String, usize> {
    order
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), index))
        .collect()
}

fn entry_group(
    config: &FolderConfig,
    name: &str,
    is_directory: bool,
    stacks: &std::collections::HashMap<String, (String, usize)>,
) -> EntryGroup {
    if let Some((label, order)) = stacks.get(name) {
        return EntryGroup {
            label: label.clone(),
            kind: 0,
            order: *order,
            key: String::new(),
        };
    }
    if config.group_by_type {
        let (key, order) = if is_directory {
            (mochi_i18n::text("desktop.folder.label").to_owned(), 0)
        } else {
            let extension = Path::new(name)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
                .to_lowercase();
            if extension.is_empty() {
                (
                    mochi_i18n::text("desktop.folder.no_extension").to_owned(),
                    1,
                )
            } else {
                (format!(".{extension}"), 1)
            }
        };
        return EntryGroup {
            label: mochi_i18n::message("desktop.folder.type_label", &[("key", (key).to_string())]),
            kind: 1,
            order,
            key,
        };
    }
    EntryGroup {
        label: String::new(),
        kind: 2,
        order: 0,
        key: String::new(),
    }
}

fn format_file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn folder_subtitle(page: &Page) -> String {
    if page.folder.path.is_empty() {
        mochi_i18n::text("desktop.provider.no_folder").into()
    } else if page.folder.subfolder.is_empty() {
        mochi_i18n::message(
            "desktop.provider.folder",
            &[("arg1", (page.folder.path).to_string())],
        )
    } else {
        mochi_i18n::message(
            "desktop.provider.folder",
            &[(
                "arg1",
                (Path::new(&page.folder.path)
                    .join(&page.folder.subfolder)
                    .display())
                .to_string(),
            )],
        )
    }
}

fn push_subtitle_note(snapshot: &mut PageSnapshot, note: &str) {
    if snapshot.subtitle.is_empty() {
        snapshot.subtitle = note.into();
    } else {
        snapshot.subtitle = format!("{note} · {}", snapshot.subtitle);
    }
}

fn is_sensitive_directory(name: &str, metadata: &fs::Metadata) -> bool {
    metadata.is_dir() && is_sensitive_name(name)
}

fn is_sensitive_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(".mochi") || name.eq_ignore_ascii_case(".git")
}

fn is_hidden(name: &str, metadata: &fs::Metadata) -> bool {
    name.starts_with('.') || has_hidden_attribute(metadata)
}

#[cfg(windows)]
fn has_hidden_attribute(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn has_hidden_attribute(_metadata: &fs::Metadata) -> bool {
    false
}

fn canonical_directory(path: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let drive = path.components().take(2).collect::<PathBuf>();
        let wide: Vec<u16> = mochi_platform::utf16::os_wide_null(drive);
        // DRIVE_REMOTE = 4，同时拒绝映射网络驱动器（如 Z:\）。
        // SAFETY: `wide` 为以 NUL 结尾的有效 UTF-16 路径缓冲区，在调用期间保持有效。
        let drive_type =
            unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(wide.as_ptr()) };
        if drive_type == 4 {
            bail!(mochi_i18n::message(
                "desktop.folder.network_drive",
                &[("arg1", (path.display()).to_string())]
            ));
        }
    }
    ensure_no_link_ancestors(path)?;
    let metadata = fs::symlink_metadata(path).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.missing",
            &[("arg1", (path.display()).to_string())],
        )
    })?;
    if is_link_or_junction(&metadata) {
        bail!(mochi_i18n::message(
            "desktop.folder.directory_reparse",
            &[("arg1", (path.display()).to_string())]
        ));
    }
    if !metadata.is_dir() {
        bail!(mochi_i18n::message(
            "desktop.folder.not_directory",
            &[("arg1", (path.display()).to_string())]
        ));
    }
    canonicalize_without_extended_prefix(path).with_context(|| {
        mochi_i18n::message(
            "desktop.folder.resolve_failed",
            &[("arg1", (path.display()).to_string())],
        )
    })
}

fn ensure_no_link_ancestors(path: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    let mut rooted = false;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => {
                current.push(component.as_os_str());
                rooted = true;
            }
            Component::CurDir => {}
            Component::ParentDir => bail!(mochi_i18n::message(
                "desktop.folder.parent_path",
                &[("arg1", (path.display()).to_string())]
            )),
            Component::Normal(part) => {
                current.push(part);
                if !rooted {
                    continue;
                }
            }
        }
        if !rooted {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_link_or_junction(&metadata) => {
                bail!(mochi_i18n::message(
                    "desktop.folder.path_reparse",
                    &[("arg1", (current.display()).to_string())]
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => {
                return Err(error).with_context(|| {
                    mochi_i18n::message(
                        "desktop.folder.path_component",
                        &[("arg1", (current.display()).to_string())],
                    )
                })
            }
        }
    }
    Ok(())
}

fn canonicalize_without_extended_prefix(path: &Path) -> Result<PathBuf> {
    let canonical = crate::paths::canonicalize_without_extended_prefix(path)?;
    #[cfg(windows)]
    if matches!(canonical.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::UNC(_, _)))
    {
        bail!(mochi_i18n::text("desktop.folder.network_unsupported"));
    }
    Ok(canonical)
}

fn validate_local_absolute(value: &str, label: &str) -> Result<()> {
    if value.chars().count() > MAX_FOLDER_PATH_CHARS {
        bail!(mochi_i18n::message(
            "desktop.folder.path_too_long",
            &[("label", (label).to_string())]
        ));
    }
    if value.chars().any(char::is_control) {
        bail!(mochi_i18n::message(
            "desktop.folder.path_controls",
            &[("label", (label).to_string())]
        ));
    }
    if value.starts_with(r"\\") || value.starts_with("//") {
        bail!(mochi_i18n::message(
            "desktop.folder.path_network",
            &[("label", (label).to_string())]
        ));
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        bail!(mochi_i18n::message(
            "desktop.folder.path_absolute",
            &[("label", (label).to_string())]
        ));
    }
    #[cfg(windows)]
    {
        let mut components = path.components();
        match components.next() {
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_)) => {}
            _ => bail!(mochi_i18n::message(
                "desktop.folder.path_device",
                &[("label", (label).to_string())]
            )),
        }
        if !matches!(components.next(), Some(Component::RootDir)) {
            bail!(mochi_i18n::message(
                "desktop.folder.path_root",
                &[("label", (label).to_string())]
            ));
        }
    }
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            bail!(mochi_i18n::message(
                "desktop.folder.path_parent",
                &[("label", (label).to_string())]
            ));
        }
    }
    Ok(())
}
