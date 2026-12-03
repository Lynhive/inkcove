//! 基于持久化元数据索引构建的快速打开候选目录。

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::Value;

use super::MetadataIndexService;

/// An indexed file with its workspace-relative path and frontmatter aliases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickOpenFile {
    /// The file path recorded by the index.
    pub path: PathBuf,
    /// Workspace-relative path with forward slashes.
    pub relative: String,
    /// `alias` and `aliases` frontmatter values, in index order.
    pub aliases: Vec<String>,
}

impl MetadataIndexService {
    /// Loads the quick-open catalog from the persisted index without walking the workspace.
    ///
    /// This method reads files represented in `notes` and aliases represented in
    /// `properties`. Link display aliases are deliberately excluded: they describe individual
    /// links, not names for the indexed file itself.
    pub fn quick_open_files(&self) -> Result<Vec<QuickOpenFile>> {
        let slot = self.lock();
        let conn = slot.as_ref().context("索引未打开：先调用 open()")?;
        let mut stmt = conn.prepare(
            "SELECT n.id, n.path, n.rel_path, p.value
             FROM notes n
             LEFT JOIN properties p
               ON p.note_id = n.id
              AND p.key COLLATE NOCASE IN ('alias', 'aliases')
             ORDER BY n.rel_path COLLATE NOCASE, n.rel_path, n.path, n.id, p.rowid",
        )?;
        let mut rows = stmt.query([])?;

        let mut files = Vec::new();
        let mut current_id = None;
        let mut seen_aliases = HashSet::new();
        while let Some(row) = rows.next()? {
            let note_id = row.get::<_, i64>(0)?;
            if current_id != Some(note_id) {
                current_id = Some(note_id);
                seen_aliases.clear();
                let path = row.get::<_, String>(1)?;
                let relative = row.get::<_, String>(2)?;
                files.push(QuickOpenFile {
                    path: PathBuf::from(path),
                    relative: crate::paths::to_forward_slashes(&relative),
                    aliases: Vec::new(),
                });
            }

            if let Some(value) = row.get::<_, Option<String>>(3)? {
                let aliases = &mut files.last_mut().expect("note row creates a file").aliases;
                append_alias_value(&value, aliases, &mut seen_aliases);
            }
        }

        Ok(files)
    }
}

fn append_alias_value(value: &str, aliases: &mut Vec<String>, seen: &mut HashSet<String>) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }

    match serde_json::from_str::<Value>(value) {
        Ok(Value::Array(values)) => {
            for item in values {
                append_json_alias(&item, aliases, seen);
            }
        }
        Ok(Value::String(alias)) => append_alias(&alias, aliases, seen),
        Ok(Value::Object(_)) => {}
        Ok(Value::Null) => append_alias(value, aliases, seen),
        // Properties produced by the current frontmatter parser are plain strings. Keep scalar
        // values such as `true` or `2024` as aliases instead of treating them as JSON metadata.
        Ok(Value::Bool(_) | Value::Number(_)) | Err(_) => {
            append_alias(value, aliases, seen);
        }
    }
}

fn append_json_alias(value: &Value, aliases: &mut Vec<String>, seen: &mut HashSet<String>) {
    match value {
        Value::Array(values) => {
            for item in values {
                append_json_alias(item, aliases, seen);
            }
        }
        Value::String(alias) => append_alias(alias, aliases, seen),
        Value::Bool(value) => append_alias(&value.to_string(), aliases, seen),
        Value::Number(value) => append_alias(&value.to_string(), aliases, seen),
        Value::Null | Value::Object(_) => {}
    }
}

fn append_alias(value: &str, aliases: &mut Vec<String>, seen: &mut HashSet<String>) {
    let alias = value.trim();
    if alias.is_empty() {
        return;
    }
    let key = alias.to_lowercase();
    if seen.insert(key) {
        aliases.push(alias.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TempWorkspace {
        root: PathBuf,
        _workspace: crate::test_support::TempWorkspace,
    }

    impl TempWorkspace {
        fn new() -> Self {
            let workspace = crate::test_support::TempWorkspace::new("quick-open-");
            let path = workspace.to_path_buf();
            // Match the service's canonical root and stripped UNC prefix so paths still match
            // the persisted absolute key after a test file has been deleted.
            let path = MetadataIndexService::new(&path)
                .workspace_path()
                .to_path_buf();
            Self {
                root: path,
                _workspace: workspace,
            }
        }

        fn write(&self, relative: &str, content: &str) -> PathBuf {
            let path = self.root.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, content).unwrap();
            path
        }

        fn service(&self) -> MetadataIndexService {
            let service = MetadataIndexService::new(&self.root);
            service.open().unwrap();
            service
        }
    }

    #[test]
    fn quick_open_includes_scalar_list_and_json_frontmatter_aliases() {
        let workspace = TempWorkspace::new();
        workspace.write(
            "目录/笔记.md",
            "---\nalias: 旧称\naliases: [中文别名, \"quoted alias\", 旧称]\n---\n正文\n",
        );
        let service = workspace.service();
        service.run_full_index().unwrap();

        {
            let slot = service.lock();
            let conn = slot.as_ref().unwrap();
            let note_id = conn
                .query_row(
                    "SELECT id FROM notes WHERE rel_path = ?1",
                    ["目录/笔记.md"],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap();
            conn.execute(
                "INSERT INTO properties (note_id, key, value, value_type)
                 VALUES (?1, 'aliases', ?2, 'text')",
                rusqlite::params![note_id, r#"["JSON alias", "別名"]"#],
            )
            .unwrap();
        }

        let files = service.quick_open_files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, service.workspace_path().join("目录/笔记.md"));
        assert_eq!(files[0].relative, "目录/笔记.md");
        assert_eq!(
            files[0].aliases,
            ["旧称", "中文别名", "quoted alias", "JSON alias", "別名"]
        );
    }

    #[test]
    fn quick_open_is_sorted_and_tracks_index_updates_and_deletes() {
        let workspace = TempWorkspace::new();
        let zed = workspace.write("z.md", "---\nalias: Zed\n---\n");
        let unicode = workspace.write("目录/笔记.md", "---\nalias: 初始\n---\n");
        let service = workspace.service();
        service.run_full_index().unwrap();

        let files = service.quick_open_files().unwrap();
        assert_eq!(
            files
                .iter()
                .map(|file| file.relative.as_str())
                .collect::<Vec<_>>(),
            ["z.md", "目录/笔记.md"]
        );
        assert_eq!(files[1].path, service.workspace_path().join("目录/笔记.md"));

        fs::write(&unicode, "---\naliases:\n  - 更新後\n  - 新しい別名\n---\n").unwrap();
        assert!(service.index_single_file(&unicode).unwrap());
        assert_eq!(
            service.quick_open_files().unwrap()[1].aliases,
            ["更新後", "新しい別名"]
        );

        fs::remove_file(&unicode).unwrap();
        assert!(service.index_single_file(&unicode).unwrap());
        assert_eq!(
            service
                .quick_open_files()
                .unwrap()
                .iter()
                .map(|file| file.relative.as_str())
                .collect::<Vec<_>>(),
            ["z.md"]
        );
        assert!(zed.exists());
    }
}
