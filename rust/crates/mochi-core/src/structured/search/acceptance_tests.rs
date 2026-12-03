//! 结构化搜索语义的端到端验收测试。
//!
//! 每条测试使用独立的临时工作区。

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use super::{SearchOptions, SearchService};
use crate::metadata_index::MetadataIndexService;

struct AcceptanceWorkspace {
    root: PathBuf,
    index: Arc<MetadataIndexService>,
    _workspace: crate::test_support::TempWorkspace,
}

impl AcceptanceWorkspace {
    fn new() -> Self {
        let _workspace = crate::test_support::TempWorkspace::new("structured-search-");
        let root = _workspace.to_path_buf();
        let index = Arc::new(MetadataIndexService::new(&root));
        index.open().expect("open empty metadata index");
        Self {
            root,
            index,
            _workspace,
        }
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().expect("fixture parent"))
            .expect("create fixture directories");
        fs::write(path, contents).expect("write acceptance fixture");
    }

    fn cold_service(&self) -> SearchService {
        SearchService::new(&self.root, Arc::clone(&self.index))
    }

    fn indexed_service(&self) -> SearchService {
        self.index
            .run_full_index()
            .expect("index acceptance workspace");
        self.cold_service()
    }
}

fn options() -> SearchOptions {
    SearchOptions::default()
}

#[test]
fn task_selectors_return_real_open_task_lines_and_nest_in_paragraph_scope() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "tasks.md",
        "- [ ] 复习微积分\n- [x] 复习几何\n- [ ] 买牛奶\n",
    );
    let service = workspace.indexed_service();

    let all_open = service.search("task-todo:", &options());
    assert_eq!(all_open.error, None);
    assert_eq!(all_open.groups.len(), 1);
    assert_eq!(
        all_open.groups[0]
            .matches
            .iter()
            .map(|matched| matched.line)
            .collect::<Vec<_>>(),
        [1, 3],
        "an empty task selector should navigate to actual open task rows"
    );

    let nested = service.search("paragraph:(task-todo:复习)", &options());
    assert_eq!(nested.error, None);
    assert_eq!(nested.groups.len(), 1);
    assert_eq!(nested.groups[0].matches.len(), 1);
    assert_eq!(nested.groups[0].matches[0].line, 1);
    assert_eq!(nested.groups[0].matches[0].match_text, "复习");
}

#[test]
fn line_scope_does_not_highlight_matching_words_from_other_lines() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "scope.md",
        "# Scope\n\nneedle outside\nanchor outside\nneedle anchor\nagain needle\n",
    );
    let result = workspace
        .indexed_service()
        .search("line:(needle AND anchor)", &options());

    assert_eq!(result.error, None);
    assert_eq!(result.groups.len(), 1);
    assert_eq!(
        result.groups[0]
            .matches
            .iter()
            .map(|matched| matched.line)
            .collect::<Vec<_>>(),
        [5],
        "only the line satisfying the scoped expression should be highlighted"
    );
    assert_eq!(result.groups[0].match_count, 2);
}

#[test]
fn task_queries_ignore_fenced_checkboxes_and_unknown_numbers_fail_numeric_comparison() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "fenced.md",
        "```markdown\n- [ ] 复习围栏中的示例\n```\n普通正文\n",
    );
    workspace.write("numeric.md", "---\npriority: 75\n---\n数字属性\n");
    workspace.write("unknown.md", "---\npriority: unknown\n---\n未知数值\n");
    let service = workspace.indexed_service();

    let fenced_task = service.search("task-todo:复习", &options());
    assert_eq!(fenced_task.error, None);
    assert!(
        fenced_task.groups.is_empty(),
        "a checkbox inside a code fence is not a task"
    );

    let numeric = service.search("[priority>=50]", &options());
    assert_eq!(numeric.error, None);
    assert_eq!(numeric.groups.len(), 1);
    assert_eq!(numeric.groups[0].title, "numeric");
}

#[test]
fn nonempty_fts_hints_do_not_hide_boolean_and_substring_matches() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("其他/已完成.md", "---\n状态: 已完成\n---\nneedle\n");
    workspace.write(
        "课程/线性代数.md",
        "---\n状态: 待复习\n---\nprefixneedle suffix\n",
    );
    workspace.write("课程/离散数学.md", "---\n状态: 待复习\n---\nneedle\n");
    let service = workspace.indexed_service();
    let limited = SearchOptions {
        max_results: 1,
        max_per_file: 1,
        ..options()
    };

    let result = service.search("path:课程 [状态:待复习] needle", &limited);
    assert_eq!(result.error, None);
    assert_eq!(result.stats.total_files, 2);
    assert_eq!(result.groups.len(), 1);
    assert!(result.stats.truncated);
    assert!(
        result.groups[0].rel_path.starts_with("课程/"),
        "the excluded exact-token note must not suppress the allowed course matches"
    );
}

#[test]
fn windows_path_separators_normalize_and_empty_index_fallback_finds_subdocuments() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("课程/数学.md", "路径筛选目标\n");
    workspace.write(".parent.md.sub/child.md", "未索引的伴随目录目标\n");

    // The index is open but deliberately empty here; fallback scanning should
    // apply the same subdocument visibility policy as the normal indexer.
    let cold = workspace.cold_service();
    let companion = cold.search("伴随目录目标", &options());
    assert_eq!(companion.error, None);
    assert_eq!(companion.groups.len(), 1);
    assert_eq!(companion.groups[0].rel_path, ".parent.md.sub/child.md");

    let indexed = workspace.indexed_service();
    let path = indexed.search(r"path:课程\数学", &options());
    assert_eq!(path.error, None);
    assert_eq!(path.groups.len(), 1);
    assert_eq!(path.groups[0].rel_path, "课程/数学.md");
}

#[test]
fn paragraph_scope_does_not_cross_base_table_entries() {
    use crate::base::{
        create_base_document, create_base_field, serialize_base_document, BaseRecord, FieldType,
    };
    use serde_json::json;

    let workspace = AcceptanceWorkspace::new();
    let mut document = create_base_document();
    let table = &mut document.tables[0];
    table.name = "水果清单".into();
    table.fields[0].name = "第一种水果".into();
    let first_field_id = table.fields[0].id.clone();
    let second_field = create_base_field(FieldType::Text, "第二种水果");
    let second_field_id = second_field.id.clone();
    table.fields.push(second_field);

    let mut record = BaseRecord {
        id: "record-fruit".into(),
        ..Default::default()
    };
    record.values.insert(first_field_id, json!("苹果"));
    record.values.insert(second_field_id, json!("香蕉"));
    table.records.push(record);
    workspace.write(
        "fruits.mcb",
        &serialize_base_document(&document).expect("serialize base fixture"),
    );
    let service = workspace.indexed_service();

    assert_eq!(service.search("苹果", &options()).groups.len(), 1);
    assert_eq!(service.search("香蕉", &options()).groups.len(), 1);
    let across_cells = service.search("paragraph:(苹果 AND 香蕉)", &options());
    assert_eq!(across_cells.error, None);
    assert!(
        across_cells.groups.is_empty(),
        "distinct BaseSearchEntry values are separate paragraph units"
    );
}
