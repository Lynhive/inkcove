//! 工作区级已保存搜索查询；查询文本与选项一并持久化，避免重新加载时改变短语、正则或扩展名匹配语义。
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::{query::parse_expression, SearchOptions};

const VERSION: u32 = 1;
const MAX_QUERIES: usize = 200;
const MAX_QUERY_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub query: String,
    #[serde(default)]
    pub options: SearchOptions,
}

#[derive(Serialize, Deserialize)]
struct SavedSearchFile {
    version: u32,
    searches: Vec<SavedSearch>,
}

pub struct SavedSearchStore {
    path: PathBuf,
}

impl SavedSearchStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            path: root.as_ref().join(".mochi/saved-searches.json"),
        }
    }

    pub fn list(&self) -> Result<Vec<SavedSearch>> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("无法读取已保存的查询"),
        };
        let document: SavedSearchFile =
            serde_json::from_slice(&bytes).context("已保存的查询文件无法解析，原文件已保留")?;
        ensure!(
            document.version == VERSION,
            "不支持的已保存查询版本：{}",
            document.version
        );
        ensure!(
            document.searches.len() <= MAX_QUERIES,
            "已保存的查询数量超出限制"
        );
        let mut ids = std::collections::HashSet::new();
        for saved in &document.searches {
            ensure!(
                !saved.id.is_empty() && ids.insert(&saved.id),
                "已保存的查询包含无效或重复 ID"
            );
            ensure!(saved.query.len() <= MAX_QUERY_BYTES, "已保存的查询过长");
        }
        Ok(document.searches)
    }

    pub fn save(&self, name: &str, query: &str, options: &SearchOptions) -> Result<SavedSearch> {
        validate_query(query, options)?;
        let name = name.trim();
        ensure!(!name.is_empty(), "查询名称不能为空");
        ensure!(name.len() <= MAX_QUERY_BYTES, "查询名称过长");
        std::fs::create_dir_all(self.path.parent().expect("saved query parent"))?;
        // Read after acquiring the cross-process lock so two windows cannot
        // overwrite each other's freshly saved queries.
        let _lock = crate::settings::file::Lock::acquire(&self.path)?;
        let mut searches = self.list()?;
        let existing = searches
            .iter()
            .position(|entry| entry.query == query && entry.options == *options);
        let saved = if let Some(index) = existing {
            let mut saved = searches.remove(index);
            saved.name = name.to_owned();
            saved
        } else {
            ensure!(
                searches.len() < MAX_QUERIES,
                "最多保存 {MAX_QUERIES} 个查询，请先移除不需要的查询"
            );
            SavedSearch {
                id: crate::paths::random_base36(20),
                name: name.to_owned(),
                query: query.to_owned(),
                options: options.clone(),
            }
        };
        searches.insert(0, saved.clone());
        self.write(searches)?;
        Ok(saved)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        std::fs::create_dir_all(self.path.parent().expect("saved query parent"))?;
        let _lock = crate::settings::file::Lock::acquire(&self.path)?;
        let mut searches = self.list()?;
        let before = searches.len();
        searches.retain(|search| search.id != id);
        if searches.len() != before {
            self.write(searches)?;
        }
        Ok(())
    }

    fn write(&self, searches: Vec<SavedSearch>) -> Result<()> {
        let json = crate::json2::serialize(&SavedSearchFile {
            version: VERSION,
            searches,
        })?;
        crate::files::FileService::new()
            .write_file_safe(&self.path, &json)
            .context("保存查询失败，原记录已保留")
    }
}

pub fn validate_query(query: &str, options: &SearchOptions) -> Result<()> {
    ensure!(!query.trim().is_empty(), "搜索条件不能为空");
    ensure!(query.len() <= MAX_QUERY_BYTES, "搜索条件不能超过 16 KiB");
    if options.use_regex {
        regex::Regex::new(query.trim()).context("正则表达式语法有误")?;
    } else if !options.match_phrase {
        let expression = parse_expression(query)?;
        super::execution::compile(&expression, options)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> crate::test_support::TempWorkspace {
        crate::test_support::TempWorkspace::new("saved-search-")
    }

    #[test]
    fn saved_query_round_trips_all_options_and_executes_after_reopen() {
        let root = root();
        let options = SearchOptions {
            case_sensitive: true,
            extensions: vec![".md".into()],
            max_results: 40,
            ..Default::default()
        };
        let query = "path:课程 [状态:待复习]";
        let first = SavedSearchStore::new(&root)
            .save("待复习课程", query, &options)
            .unwrap();
        let loaded = SavedSearchStore::new(&root).list().unwrap();
        assert_eq!(loaded, [first]);
        std::fs::create_dir_all(root.join("课程")).unwrap();
        std::fs::write(
            root.join("课程/线性代数.md"),
            "---\n状态: 待复习\n---\n矩阵\n",
        )
        .unwrap();
        std::fs::write(
            root.join("课程/微积分.md"),
            "---\n状态: 已完成\n---\n导数\n",
        )
        .unwrap();
        let index = std::sync::Arc::new(crate::metadata_index::MetadataIndexService::new(&root));
        index.open().unwrap();
        index.run_full_index().unwrap();
        let search = super::super::SearchService::new(&root, index);
        let result = search.search(&loaded[0].query, &loaded[0].options);
        assert_eq!(result.error, None);
        assert_eq!(result.groups.len(), 1);
        assert!(result.groups[0].path.ends_with("线性代数.md"));
    }

    #[test]
    fn separate_stores_merge_deduplicate_and_remove_exact_ids() {
        let root = root();
        let one = SavedSearchStore::new(&root);
        let two = SavedSearchStore::new(&root);
        let first = one
            .save("一", "tag:课程", &SearchOptions::default())
            .unwrap();
        let second = two
            .save("二", "path:研究", &SearchOptions::default())
            .unwrap();
        let same = one
            .save("改名", "tag:课程", &SearchOptions::default())
            .unwrap();
        assert_eq!(first.id, same.id);
        assert_eq!(two.list().unwrap().len(), 2);
        one.remove(&first.id).unwrap();
        assert_eq!(two.list().unwrap(), [second]);
    }

    #[test]
    fn corrupt_or_future_file_is_never_overwritten_and_invalid_queries_are_not_saved() {
        let root = root();
        let store = SavedSearchStore::new(&root);
        assert!(store
            .save("bad", "path:", &SearchOptions::default())
            .is_err());
        assert!(!store.path.exists());
        assert!(store
            .save("too many", &"a ".repeat(1100), &SearchOptions::default())
            .is_err());
        assert!(!store.path.exists());
        assert!(store
            .save(
                "regex",
                "(",
                &SearchOptions {
                    use_regex: true,
                    ..Default::default()
                }
            )
            .is_err());
        std::fs::create_dir_all(store.path.parent().unwrap()).unwrap();
        for data in ["broken json", r#"{"version":99,"searches":[]}"#] {
            std::fs::write(&store.path, data).unwrap();
            assert!(store.list().is_err());
            assert!(store
                .save("valid", "notes", &SearchOptions::default())
                .is_err());
            assert!(store.remove("missing").is_err());
            assert_eq!(std::fs::read_to_string(&store.path).unwrap(), data);
        }
    }
}
