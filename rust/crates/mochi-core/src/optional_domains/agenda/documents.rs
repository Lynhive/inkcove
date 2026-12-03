//! 各类日程条目的工作区内文档关联；标题仅用于界面展示。
use crate::paths::same_path;

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::{
    model::{AgendaData, Kind},
    query,
    store::with_write_lock,
};

#[derive(Debug, Clone, Default, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AncestorOptions {
    pub goals: bool,
    pub wishes: bool,
    pub projects: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMount {
    pub item_id: String,
    pub kind: Kind,
    /// Forward-slash path relative to this service's workspace.
    pub document_path: String,
    #[serde(default)]
    pub manual: bool,
    /// Stable IDs whose explicitly requested ancestor attachment produced this link.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Links {
    #[serde(default)]
    mounts: Vec<DocumentMount>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    policies: Vec<AncestorPolicy>,
}

#[derive(Clone, Serialize, Deserialize)]
struct AncestorPolicy {
    document_path: String,
    source_id: String,
    options: AncestorOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    excluded: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AgendaDocumentService {
    workspace: PathBuf,
}

pub fn folder_for_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Project => "项目",
        Kind::Wish => "愿景",
        Kind::Goal => "目标",
        Kind::Routine => "重复事项",
        Kind::Task => "待办事项",
        Kind::Entry => "日程",
        Kind::Countdown => "倒数日",
    }
}

impl AgendaDocumentService {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
        }
    }

    pub fn stamp(&self) -> super::store::Stamp {
        std::fs::metadata(self.workspace.join(".mochi/agenda-document-links.json"))
            .map(|metadata| super::store::Stamp {
                modified: metadata.modified().ok(),
                len: metadata.len(),
            })
            .unwrap_or_default()
    }

    fn store_path(&self) -> Result<PathBuf> {
        let directory = self.workspace.join(".mochi");
        self.confined(&directory)?;
        Ok(directory.join("agenda-document-links.json"))
    }

    /// Validate existing ancestors as well as the lexical path, rejecting mapped folders
    /// and symlinks that would cross the workspace boundary. Missing documents are valid.
    fn confined(&self, path: &Path) -> Result<()> {
        let root = self
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| self.workspace.clone());
        let mut ancestor = path;
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .context(mochi_i18n::text("agenda_documents.error.invalid_parent"))?;
        }
        let canonical = ancestor.canonicalize()?;
        anyhow::ensure!(
            crate::paths::path_is_within(&root, &canonical),
            "{}",
            mochi_i18n::text("agenda_documents.error.outside_workspace")
        );
        Ok(())
    }

    pub fn relative_document_path(&self, path: &Path) -> Result<String> {
        let relative = self.lexical_document_path(path)?;
        let path = self.workspace.join(&relative);
        self.confined(&path)?;
        Ok(relative)
    }

    fn lexical_document_path(&self, path: &Path) -> Result<String> {
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace.join(path)
        };
        let relative = path
            .strip_prefix(&self.workspace)
            .or_else(|_| {
                let root = self
                    .workspace
                    .canonicalize()
                    .unwrap_or_else(|_| self.workspace.clone());
                path.strip_prefix(root)
            })
            .context(mochi_i18n::text("agenda_documents.error.outside_workspace"))?;
        anyhow::ensure!(
            !relative.as_os_str().is_empty(),
            "{}",
            mochi_i18n::text("agenda_documents.error.workspace_root")
        );
        anyhow::ensure!(
            relative
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "{}",
            mochi_i18n::text("agenda_documents.error.invalid_path")
        );
        anyhow::ensure!(
            !relative.components().next().is_some_and(|c| c
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(".mochi")),
            "{}",
            mochi_i18n::text("agenda_documents.error.internal_file")
        );
        Ok(crate::paths::forward_slash_path(relative))
    }

    pub fn document_absolute_path(&self, mount: &DocumentMount) -> Option<PathBuf> {
        let path = self.workspace.join(&mount.document_path);
        self.relative_document_path(&path).ok().map(|_| path)
    }

    fn load(&self) -> Result<Links> {
        let path = self.store_path()?;
        if !path.exists() {
            return Ok(Links::default());
        }
        self.confined(&path)?;
        serde_json::from_slice(&std::fs::read(&path)?)
            .context(mochi_i18n::text("agenda_documents.error.corrupt_store"))
    }

    fn save(&self, links: &Links) -> Result<()> {
        let path = self.store_path()?;
        self.confined(&path)?;
        let bytes = serde_json::to_vec_pretty(links)?;
        crate::fs_atomic::write_atomic(&path, &bytes)
            .context(mochi_i18n::text("agenda_documents.error.write_failed"))
    }

    fn mutate(&self, f: impl FnOnce(&mut Links) -> Result<()>) -> Result<()> {
        with_write_lock(|| {
            let _file_lock = crate::settings::file::Lock::acquire(&self.store_path()?)
                .context(mochi_i18n::text("agenda_documents.error.write_failed"))?;
            let mut links = self.load()?;
            f(&mut links)?;
            normalize(&mut links.mounts);
            self.save(&links)
        })
    }

    fn mutate_with_data(
        &self,
        data: &AgendaData,
        f: impl FnOnce(&mut Links) -> Result<()>,
    ) -> Result<()> {
        self.mutate(|links| {
            reconcile_policies(links, data);
            f(links)?;
            reconcile_policies(links, data);
            Ok(())
        })
    }

    pub fn docs_for_item(&self, data: &AgendaData, id: &str) -> Result<Vec<DocumentMount>> {
        let mut links = self.load()?;
        reconcile_policies(&mut links, data);
        Ok(links
            .mounts
            .into_iter()
            .filter(|mount| mount.item_id == id)
            .collect())
    }

    pub fn all_mounts(&self) -> Result<Vec<DocumentMount>> {
        self.all_mounts_for_data(&super::store::AgendaStore::new(&self.workspace).load()?)
    }

    /// Snapshot callers reuse their existing agenda snapshot and read the links once.
    pub fn all_mounts_for_data(&self, data: &AgendaData) -> Result<Vec<DocumentMount>> {
        let mut links = self.load()?;
        reconcile_policies(&mut links, data);
        Ok(links.mounts)
    }

    /// Restore a document picker's shared ancestor checkboxes on reopening.
    pub fn ancestor_options_for_document(
        &self,
        data: &AgendaData,
        path: &Path,
    ) -> Result<AncestorOptions> {
        let path = self.relative_document_path(path)?;
        let mut links = self.load()?;
        reconcile_policies(&mut links, data);
        let mut options = AncestorOptions::default();
        for policy in &links.policies {
            if same_path(&policy.document_path, &path) && data.exists(&policy.source_id) {
                options.goals |= policy.options.goals;
                options.wishes |= policy.options.wishes;
                options.projects |= policy.options.projects;
            }
        }
        Ok(options)
    }

    pub fn items_for_document(&self, data: &AgendaData, path: &Path) -> Result<Vec<DocumentMount>> {
        let relative = self.relative_document_path(path)?;
        let mut links = self.load()?;
        reconcile_policies(&mut links, data);
        Ok(links
            .mounts
            .into_iter()
            .filter(|mount| same_path(&mount.document_path, &relative))
            .collect())
    }

    /// Replace this item's explicit links, retaining links contributed by descendants.
    pub fn set_manual_documents(
        &self,
        data: &AgendaData,
        id: &str,
        paths: &[PathBuf],
    ) -> Result<()> {
        let kind = item_kind(data, id)?;
        let paths = paths
            .iter()
            .map(|path| self.relative_document_path(path))
            .collect::<Result<Vec<_>>>()?;
        self.mutate_with_data(data, |links| {
            links.policies.retain(|policy| {
                policy.source_id != id
                    || paths
                        .iter()
                        .any(|path| same_path(path, &policy.document_path))
            });
            for mount in &mut links.mounts {
                if mount.item_id == id {
                    mount.manual = false;
                }
                if !paths
                    .iter()
                    .any(|path| same_path(path, &mount.document_path))
                {
                    mount.sources.retain(|source| source != id);
                }
            }
            for path in &paths {
                upsert(&mut links.mounts, kind, id, path).manual = true;
            }
            Ok(())
        })
    }

    /// Add explicit selections. Recomputing their ancestors never removes manual links.
    pub fn attach_items(
        &self,
        data: &AgendaData,
        path: &Path,
        ids: &[String],
        options: AncestorOptions,
    ) -> Result<()> {
        self.attach_batch(data, &[(path.to_path_buf(), ids.to_vec(), options)])
    }

    /// Picker confirmation explicitly replaces checked manual items for one document.
    /// Ancestor checkbox changes still preserve every item that remains checked.
    pub fn set_document_items(
        &self,
        data: &AgendaData,
        path: &Path,
        ids: &[String],
        options: AncestorOptions,
    ) -> Result<()> {
        let path = self.relative_document_path(path)?;
        let items = ids
            .iter()
            .map(|id| {
                Ok((
                    item_kind(data, id)?,
                    id.clone(),
                    ancestors(data, id, options),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        self.mutate_with_data(data, |links| {
            let previous = links
                .mounts
                .iter()
                .filter(|mount| same_path(&mount.document_path, &path) && mount.manual)
                .map(|mount| mount.item_id.clone())
                .collect::<HashSet<_>>();
            links.policies.retain(|policy| {
                !same_path(&policy.document_path, &path)
                    || (!previous.contains(&policy.source_id) && !ids.contains(&policy.source_id))
            });
            for mount in &mut links.mounts {
                if same_path(&mount.document_path, &path) {
                    mount.manual = false;
                    mount
                        .sources
                        .retain(|source| !previous.contains(source) && !ids.contains(source));
                }
            }
            for (kind, id, ancestors) in items {
                set_policy(links, &path, &id, options);
                upsert(&mut links.mounts, kind, &id, &path).manual = true;
                for (kind, ancestor) in ancestors {
                    upsert(&mut links.mounts, kind, &ancestor, &path)
                        .sources
                        .push(id.clone());
                }
            }
            Ok(())
        })
    }

    /// Entire batch validates before a single write, avoiding partial application.
    pub fn attach_batch(
        &self,
        data: &AgendaData,
        selections: &[(PathBuf, Vec<String>, AncestorOptions)],
    ) -> Result<()> {
        let selections = selections
            .iter()
            .map(|(path, ids, options)| {
                let path = self.relative_document_path(path)?;
                let items = ids
                    .iter()
                    .map(|id| {
                        Ok((
                            item_kind(data, id)?,
                            id.clone(),
                            ancestors(data, id, *options),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok((path, items, *options))
            })
            .collect::<Result<Vec<_>>>()?;
        self.mutate_with_data(data, |links| {
            for (path, items, options) in &selections {
                for (_, id, _) in items {
                    for mount in &mut links.mounts {
                        if same_path(&mount.document_path, path) {
                            mount.sources.retain(|source| source != id);
                        }
                    }
                }
                for (kind, id, ancestors) in items {
                    set_policy(links, path, id, *options);
                    upsert(&mut links.mounts, *kind, id, path).manual = true;
                    for (kind, ancestor) in ancestors {
                        let mount = upsert(&mut links.mounts, *kind, ancestor, path);
                        if !mount.sources.contains(id) {
                            mount.sources.push(id.clone());
                        }
                    }
                }
            }
            Ok(())
        })
    }

    /// Explicit unlink can remove broken links, including links to deleted agenda items.
    pub fn detach(&self, data: &AgendaData, id: &str, path: &Path) -> Result<()> {
        let path = self.lexical_document_path(path)?;
        self.mutate_with_data(data, |links| {
            links.policies.retain(|policy| {
                policy.source_id != id || !same_path(&policy.document_path, &path)
            });
            for policy in &mut links.policies {
                if same_path(&policy.document_path, &path)
                    && !policy.excluded.iter().any(|excluded| excluded == id)
                {
                    policy.excluded.push(id.to_owned());
                }
            }
            links
                .mounts
                .retain(|mount| mount.item_id != id || !same_path(&mount.document_path, &path));
            for mount in &mut links.mounts {
                if same_path(&mount.document_path, &path) {
                    mount.sources.retain(|source| source != id);
                }
            }
            Ok(())
        })
    }

    /// Remap a document or a directory subtree after an accepted rename or move.
    pub fn remap_path(&self, old: &Path, new: &Path) -> Result<()> {
        if !self.store_path()?.is_file() {
            return Ok(());
        }
        let old = self.relative_document_path(old)?;
        let new = self.relative_document_path(new)?;
        self.mutate(|links| {
            for mount in &mut links.mounts {
                if same_path(&mount.document_path, &old) {
                    mount.document_path = new.clone();
                } else if let Some(rest) = mount.document_path.strip_prefix(&format!("{old}/")) {
                    mount.document_path = format!("{new}/{rest}");
                }
            }
            for policy in &mut links.policies {
                if same_path(&policy.document_path, &old) {
                    policy.document_path = new.clone();
                } else if let Some(rest) = policy.document_path.strip_prefix(&format!("{old}/")) {
                    policy.document_path = format!("{new}/{rest}");
                }
            }
            Ok(())
        })
    }

    /// Read-only lookup for reports and UI. Does not initialize a workspace or library.
    pub fn library_path(&self) -> Result<Option<PathBuf>> {
        let registry = crate::paths::libraries_file(&self.workspace);
        self.confined(&registry)?;
        let libraries = crate::json2::read_from_file::<Vec<crate::domain::Library>>(&registry)?
            .unwrap_or_default();
        let path = libraries
            .iter()
            .find(|library| library.kind == "knowledge-base" && library.name == "日程待办")
            .map(|library| PathBuf::from(&library.path))
            .or_else(|| {
                let path = self
                    .workspace
                    .join(crate::paths::KNOWLEDGE_BASE_TYPE_NAME)
                    .join("日程待办");
                path.is_dir().then_some(path)
            });
        let Some(path) = path else { return Ok(None) };
        let path = if path.is_absolute() {
            path
        } else {
            self.workspace.join(path)
        };
        self.confined(&path)?;
        Ok(Some(path))
    }

    /// Existing registration is authoritative; never push another registration in Shell.
    pub fn ensure_library(&self) -> Result<PathBuf> {
        with_write_lock(|| {
            let registry = crate::paths::libraries_file(&self.workspace);
            self.confined(&registry)?;
            let libraries = crate::json2::read_from_file::<Vec<crate::domain::Library>>(&registry)?
                .unwrap_or_default();
            if let Some(library) = libraries
                .iter()
                .find(|library| library.kind == "knowledge-base" && library.name == "日程待办")
            {
                let path = PathBuf::from(&library.path);
                let path = if path.is_absolute() {
                    path
                } else {
                    self.workspace.join(path)
                };
                self.confined(&path)?;
                std::fs::create_dir_all(&path)?;
                return Ok(path);
            }
            let target = self
                .workspace
                .join(crate::paths::KNOWLEDGE_BASE_TYPE_NAME)
                .join("日程待办");
            self.confined(&target)?;
            let library = crate::workspace::WorkspaceService::new(&self.workspace)?
                .create_library(
                    "knowledge-base",
                    crate::paths::KNOWLEDGE_BASE_TYPE_NAME,
                    "日程待办",
                    None,
                )?;
            Ok(PathBuf::from(library.path))
        })
    }

    pub fn create_document(
        &self,
        folder: &str,
        title: &str,
        date: NaiveDate,
        markdown: &str,
    ) -> Result<PathBuf> {
        with_write_lock(|| {
            anyhow::ensure!(
                !folder.is_empty()
                    && Path::new(folder)
                        .components()
                        .all(|c| matches!(c, Component::Normal(_)))
                    && !folder.contains(['/', '\\']),
                "{}",
                mochi_i18n::text("agenda_documents.error.invalid_folder")
            );
            let directory = self.ensure_library()?.join(folder);
            self.confined(&directory)?;
            std::fs::create_dir_all(&directory)?;
            let title = safe_title(title);
            let stem = format!("{title} {date}");
            let mut bytes = markdown.as_bytes().to_vec();
            if !markdown.ends_with('\n') {
                bytes.push(b'\n');
            }
            for index in 0..=10000 {
                let name = if index == 0 {
                    format!("{stem}.mc")
                } else {
                    format!("{stem}（{index}）.mc")
                };
                let path = directory.join(name);
                match crate::fs_atomic::write_new_atomic(&path, &bytes) {
                    Ok(()) => return Ok(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => {
                        return Err(error)
                            .context(mochi_i18n::text("agenda_documents.error.create_failed"))
                    }
                }
            }
            bail!(
                "{}",
                mochi_i18n::text("agenda_documents.error.unique_name_failed")
            )
        })
    }
}

fn item_kind(data: &AgendaData, id: &str) -> Result<Kind> {
    anyhow::ensure!(
        data.exists(id),
        "{}",
        mochi_i18n::text("agenda_documents.error.missing_item")
    );
    Kind::of_id(id).context(mochi_i18n::text("agenda_documents.error.invalid_kind"))
}

fn set_policy(links: &mut Links, path: &str, id: &str, options: AncestorOptions) {
    links
        .policies
        .retain(|policy| policy.source_id != id || !same_path(&policy.document_path, path));
    if options.goals || options.wishes || options.projects {
        links.policies.push(AncestorPolicy {
            document_path: path.to_owned(),
            source_id: id.to_owned(),
            options,
            excluded: vec![],
        });
    }
}

/// Derive ancestors from current relationships on every snapshot read. No disk write
/// is needed to follow a task reparenting, and explicit/manual old links survive.
fn reconcile_policies(links: &mut Links, data: &AgendaData) {
    // Upgrade early link-store snapshots which only recorded contributing source IDs.
    let mut legacy: Vec<AncestorPolicy> = vec![];
    for mount in &links.mounts {
        for source in &mount.sources {
            if links.policies.iter().any(|policy| {
                policy.source_id == *source
                    && same_path(&policy.document_path, &mount.document_path)
            }) {
                continue;
            }
            let index = legacy
                .iter()
                .position(|policy| {
                    policy.source_id == *source
                        && same_path(&policy.document_path, &mount.document_path)
                })
                .unwrap_or_else(|| {
                    legacy.push(AncestorPolicy {
                        document_path: mount.document_path.clone(),
                        source_id: source.clone(),
                        options: AncestorOptions::default(),
                        excluded: vec![],
                    });
                    legacy.len() - 1
                });
            match mount.kind {
                Kind::Goal => legacy[index].options.goals = true,
                Kind::Wish => legacy[index].options.wishes = true,
                Kind::Project => legacy[index].options.projects = true,
                _ => {}
            }
        }
    }
    links.policies.extend(legacy);
    for policy in links.policies.clone() {
        for mount in &mut links.mounts {
            if same_path(&mount.document_path, &policy.document_path) {
                mount.sources.retain(|source| *source != policy.source_id);
            }
        }
        if !data.exists(&policy.source_id) {
            continue;
        }
        for (kind, ancestor) in ancestors(data, &policy.source_id, policy.options) {
            if !policy.excluded.contains(&ancestor) {
                upsert(&mut links.mounts, kind, &ancestor, &policy.document_path)
                    .sources
                    .push(policy.source_id.clone());
            }
        }
    }
    normalize(&mut links.mounts);
}

fn upsert<'a>(
    mounts: &'a mut Vec<DocumentMount>,
    kind: Kind,
    id: &str,
    path: &str,
) -> &'a mut DocumentMount {
    let index = mounts
        .iter()
        .position(|mount| mount.item_id == id && same_path(&mount.document_path, path))
        .unwrap_or_else(|| {
            mounts.push(DocumentMount {
                item_id: id.into(),
                kind,
                document_path: path.into(),
                manual: false,
                sources: vec![],
            });
            mounts.len() - 1
        });
    &mut mounts[index]
}

fn normalize(mounts: &mut Vec<DocumentMount>) {
    let mut unique: Vec<DocumentMount> = vec![];
    for mount in mounts.drain(..) {
        let target = upsert(
            &mut unique,
            mount.kind,
            &mount.item_id,
            &mount.document_path,
        );
        target.manual |= mount.manual;
        target.sources.extend(mount.sources);
        target.sources.sort();
        target.sources.dedup();
    }
    unique.retain(|mount| mount.manual || !mount.sources.is_empty());
    *mounts = unique;
}

fn ancestors(data: &AgendaData, id: &str, options: AncestorOptions) -> Vec<(Kind, String)> {
    let chain = query::why_chain(data, id);
    let mut result = chain
        .iter()
        .filter(|node| {
            (node.kind == Kind::Goal && options.goals)
                || (node.kind == Kind::Wish && options.wishes)
        })
        .map(|node| (node.kind, node.id.clone()))
        .collect::<Vec<_>>();
    if options.projects {
        let mut ids = vec![id];
        ids.extend(chain.iter().map(|node| node.id.as_str()));
        for id in ids {
            let project = match Kind::of_id(id) {
                Some(Kind::Wish) => data.wish(id).and_then(|x| x.project_id.as_ref()),
                Some(Kind::Goal) => data.goal(id).and_then(|x| x.project_id.as_ref()),
                Some(Kind::Task) => data.task(id).and_then(|x| x.project_id.as_ref()),
                Some(Kind::Entry) => data.entry(id).and_then(|x| x.project_id.as_ref()),
                Some(Kind::Routine) => data.routine(id).and_then(|x| x.project_id.as_ref()),
                Some(Kind::Countdown) => data.countdown(id).and_then(|x| x.project_id.as_ref()),
                _ => None,
            };
            if let Some(project) = project.filter(|project| data.exists(project)) {
                result.push((Kind::Project, project.clone()));
            }
        }
    }
    let mut seen = HashSet::new();
    result.retain(|(_, id)| seen.insert(id.clone()));
    result
}

fn safe_title(title: &str) -> String {
    let title = title
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(100)
        .collect::<String>();
    let title = title.trim().trim_end_matches(['.', ' ']);
    if title.is_empty() {
        mochi_i18n::text("agenda_documents.fallback_document").into()
    } else {
        title.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_sources_merge_without_losing_manual_link() {
        let mut mounts = vec![
            DocumentMount {
                item_id: "goal-1".into(),
                kind: Kind::Goal,
                document_path: "a.mc".into(),
                manual: true,
                sources: vec![],
            },
            DocumentMount {
                item_id: "goal-1".into(),
                kind: Kind::Goal,
                document_path: "a.mc".into(),
                manual: false,
                sources: vec!["task-1".into(), "task-1".into()],
            },
        ];
        normalize(&mut mounts);
        assert_eq!(mounts.len(), 1);
        assert!(mounts[0].manual);
        assert_eq!(mounts[0].sources.len(), 1);
        mounts[0].sources.clear();
        normalize(&mut mounts);
        assert_eq!(mounts.len(), 1);
    }
    #[test]
    fn ancestors_follow_identity_and_include_parent_projects() {
        use super::super::model::{Goal, Project, Task, Wish};
        let data = AgendaData {
            wishes: vec![Wish {
                id: "wish-1".into(),
                project_id: Some("proj-1".into()),
                ..Wish::default()
            }],
            goals: vec![Goal {
                id: "goal-1".into(),
                wish_id: Some("wish-1".into()),
                ..Goal::default()
            }],
            tasks: vec![Task {
                id: "task-1".into(),
                goal_id: Some("goal-1".into()),
                project_id: Some("proj-1".into()),
                ..Task::default()
            }],
            projects: vec![Project {
                id: "proj-1".into(),
                ..Project::default()
            }],
            ..AgendaData::default()
        };
        let ids = ancestors(
            &data,
            "task-1",
            AncestorOptions {
                goals: true,
                wishes: true,
                projects: true,
            },
        );
        assert_eq!(ids.len(), 3);
        assert!(ids.contains(&(Kind::Project, "proj-1".into())));
        assert!(ancestors(&data, "task-1", AncestorOptions::default()).is_empty());
    }
    struct TempWorkspace(crate::test_support::TempWorkspace);

    impl std::ops::Deref for TempWorkspace {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl AsRef<Path> for TempWorkspace {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    fn fixture() -> (TempWorkspace, AgendaData) {
        use super::super::model::{Goal, Project, Task, Wish};

        let root = crate::test_support::TempWorkspace::new("mochi-agenda-documents-tests-");
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        let data = AgendaData {
            wishes: vec![Wish {
                id: "wish-1".into(),
                ..Wish::default()
            }],
            goals: vec![Goal {
                id: "goal-1".into(),
                wish_id: Some("wish-1".into()),
                ..Goal::default()
            }],
            tasks: vec![Task {
                id: "task-1".into(),
                goal_id: Some("goal-1".into()),
                project_id: Some("proj-1".into()),
                ..Task::default()
            }],
            projects: vec![Project {
                id: "proj-1".into(),
                ..Project::default()
            }],
            ..AgendaData::default()
        };
        (TempWorkspace(root), data)
    }

    #[test]
    fn library_is_registered_once_and_generated_documents_never_overwrite() {
        let (root, _) = fixture();
        let service = AgendaDocumentService::new(&root);
        assert!(service.library_path().unwrap().is_none());
        let first = service.ensure_library().unwrap();
        assert_eq!(first, service.ensure_library().unwrap());
        let libraries: Vec<crate::domain::Library> =
            crate::json2::read_from_file(crate::paths::libraries_file(&root))
                .unwrap()
                .unwrap();
        assert_eq!(libraries.len(), 1);
        let date = NaiveDate::from_ymd_opt(2026, 10, 8).unwrap();
        let a = service
            .create_document("待办事项", "测试", date, "# first")
            .unwrap();
        let b = service
            .create_document("待办事项", "测试", date, "# second")
            .unwrap();
        assert_eq!(a.file_name().unwrap(), "测试 2026-10-08.mc");
        assert_eq!(b.file_name().unwrap(), "测试 2026-10-08（1）.mc");
        assert_eq!(std::fs::read_to_string(a).unwrap(), "# first\n");
        assert_eq!(std::fs::read_to_string(b).unwrap(), "# second\n");
    }

    #[test]
    fn workspace_boundary_and_configuration_paths_are_rejected_before_batch_writes() {
        let (root, data) = fixture();
        let service = AgendaDocumentService::new(&root);
        let inside = root.join("note.mc");
        std::fs::write(&inside, "# note").unwrap();
        assert!(service
            .relative_document_path(&root.join("../escape.mc"))
            .is_err());
        assert!(service
            .relative_document_path(&root.join(".mochi/config.json"))
            .is_err());
        assert!(service
            .relative_document_path(root.parent().unwrap())
            .is_err());
        assert!(service
            .attach_batch(
                &data,
                &[
                    (
                        inside.clone(),
                        vec!["task-1".into()],
                        AncestorOptions::default()
                    ),
                    (
                        root.join("../escape.mc"),
                        vec!["task-1".into()],
                        AncestorOptions::default()
                    ),
                ]
            )
            .is_err());
        assert!(service
            .items_for_document(&data, &inside)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn ancestor_sources_are_deduplicated_and_unlink_preserves_manual_ancestors() {
        let (root, data) = fixture();
        let service = AgendaDocumentService::new(&root);
        let document = root.join("note.mc");
        std::fs::write(&document, "# note").unwrap();
        let options = AncestorOptions {
            goals: true,
            wishes: true,
            projects: true,
        };
        for _ in 0..2 {
            service
                .attach_items(&data, &document, &["task-1".into()], options)
                .unwrap();
        }
        assert_eq!(
            service.items_for_document(&data, &document).unwrap().len(),
            4
        );
        service
            .attach_items(
                &data,
                &document,
                &["goal-1".into()],
                AncestorOptions::default(),
            )
            .unwrap();
        service.detach(&data, "task-1", &document).unwrap();
        let mounts = service.items_for_document(&data, &document).unwrap();
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].item_id, "goal-1");
        assert!(mounts[0].manual);
        // A missing document remains visible and removable, including from another workspace.
        std::fs::rename(&document, root.join("untracked-move.mc")).unwrap();
        assert_eq!(service.docs_for_item(&data, "goal-1").unwrap().len(), 1);
        let (other, _) = fixture();
        assert!(AgendaDocumentService::new(&other)
            .docs_for_item(&data, "goal-1")
            .unwrap()
            .is_empty());
        service.detach(&data, "goal-1", &document).unwrap();
        assert!(service.docs_for_item(&data, "goal-1").unwrap().is_empty());
    }

    #[test]
    fn file_and_subtree_moves_keep_forward_and_reverse_links_consistent() {
        let (root, data) = fixture();
        let service = AgendaDocumentService::new(&root);
        let before = root.join("before");
        let after = root.join("after");
        std::fs::create_dir(&before).unwrap();
        let old = before.join("note.mc");
        std::fs::write(&old, "# note").unwrap();
        service
            .attach_items(
                &data,
                &old,
                &["task-1".into()],
                AncestorOptions {
                    goals: true,
                    wishes: true,
                    projects: true,
                },
            )
            .unwrap();
        std::fs::rename(&before, &after).unwrap();
        service.remap_path(&before, &after).unwrap();
        let moved = after.join("note.mc");
        assert!(service.items_for_document(&data, &old).unwrap().is_empty());
        assert_eq!(service.items_for_document(&data, &moved).unwrap().len(), 4);
        let renamed = after.join("renamed.mc");
        std::fs::rename(&moved, &renamed).unwrap();
        service.remap_path(&moved, &renamed).unwrap();
        let links = service.docs_for_item(&data, "task-1").unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].document_path, "after/renamed.mc");
        assert_eq!(service.document_absolute_path(&links[0]).unwrap(), renamed);
        assert_eq!(
            service.docs_for_item(&data, "goal-1").unwrap()[0].document_path,
            "after/renamed.mc"
        );
        assert!(
            service
                .ancestor_options_for_document(&data, &renamed)
                .unwrap()
                .goals
        );
    }

    #[test]
    fn automatic_ancestors_follow_reparenting_without_losing_manual_links_or_explicit_unlinks() {
        use super::super::model::{Goal, Project, Wish};
        let (root, mut data) = fixture();
        data.tasks[0].project_id = None;
        data.wishes[0].project_id = Some("proj-1".into());
        data.projects.push(Project {
            id: "proj-2".into(),
            ..Project::default()
        });
        data.wishes.push(Wish {
            id: "wish-2".into(),
            project_id: Some("proj-2".into()),
            ..Wish::default()
        });
        data.goals.push(Goal {
            id: "goal-2".into(),
            wish_id: Some("wish-2".into()),
            ..Goal::default()
        });
        let service = AgendaDocumentService::new(&root);
        let document = root.join("note.mc");
        std::fs::write(&document, "# note").unwrap();
        service
            .attach_items(
                &data,
                &document,
                &["task-1".into()],
                AncestorOptions {
                    goals: true,
                    wishes: true,
                    projects: true,
                },
            )
            .unwrap();
        service
            .attach_items(
                &data,
                &document,
                &["goal-1".into()],
                AncestorOptions::default(),
            )
            .unwrap();
        let unchanged_store = std::fs::read(service.store_path().unwrap()).unwrap();
        data.tasks[0].goal_id = Some("goal-2".into());
        let mounts = service.all_mounts_for_data(&data).unwrap();
        let old_goal = mounts
            .iter()
            .find(|mount| mount.item_id == "goal-1")
            .unwrap();
        assert!(old_goal.manual);
        assert!(old_goal.sources.is_empty());
        assert!(mounts
            .iter()
            .any(|mount| mount.item_id == "goal-2" && mount.sources == ["task-1"]));
        assert!(mounts.iter().any(|mount| mount.item_id == "wish-2"));
        assert!(mounts.iter().any(|mount| mount.item_id == "proj-2"));
        assert!(!mounts
            .iter()
            .any(|mount| mount.item_id == "wish-1" || mount.item_id == "proj-1"));
        // Reads follow current relationships without silently rewriting the sidecar.
        assert_eq!(
            unchanged_store,
            std::fs::read(service.store_path().unwrap()).unwrap()
        );
        service.detach(&data, "goal-2", &document).unwrap();
        assert!(service.docs_for_item(&data, "goal-2").unwrap().is_empty());
        data.tasks[0].goal_id = Some("goal-1".into());
        assert_eq!(
            service.docs_for_item(&data, "goal-1").unwrap()[0].sources,
            ["task-1"]
        );
        data.tasks[0].goal_id = Some("goal-2".into());
        // Reopening the service and changing away/back does not resurrect a chip X-unlink.
        let service = AgendaDocumentService::new(&root);
        assert!(service.docs_for_item(&data, "goal-2").unwrap().is_empty());
        assert!(service.docs_for_item(&data, "goal-1").unwrap()[0].manual);
        service.detach(&data, "task-1", &document).unwrap();
        let remaining = service.items_for_document(&data, &document).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].item_id, "goal-1");
    }

    #[test]
    fn legacy_contributing_sources_upgrade_to_dynamic_policies() {
        use super::super::model::{Goal, Task};
        let mut data = AgendaData {
            tasks: vec![Task {
                id: "task-1".into(),
                goal_id: Some("goal-1".into()),
                ..Task::default()
            }],
            goals: vec![Goal {
                id: "goal-1".into(),
                ..Goal::default()
            }],
            ..AgendaData::default()
        };
        let mut links = Links {
            mounts: vec![DocumentMount {
                item_id: "goal-1".into(),
                kind: Kind::Goal,
                document_path: "note.mc".into(),
                manual: false,
                sources: vec!["task-1".into()],
            }],
            policies: vec![],
        };
        reconcile_policies(&mut links, &data);
        assert_eq!(links.policies.len(), 1);
        data.tasks[0].goal_id = None;
        reconcile_policies(&mut links, &data);
        assert!(links.mounts.is_empty());
    }
    #[test]
    fn title_is_safe_and_empty_names_have_a_fallback() {
        assert_eq!(safe_title(" /:*? "), "____");
        assert_eq!(
            safe_title("..."),
            mochi_i18n::text("agenda_documents.fallback_document")
        );
        assert_eq!(safe_title("日报"), "日报");
    }
}
