use super::*;
use crate::metadata_index::MetadataIndexService;
use std::fs;
use std::sync::Arc;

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
        index.open().unwrap();
        Self {
            root,
            index,
            _workspace,
        }
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn index(&self) -> super::super::SearchService {
        self.index.run_full_index().unwrap();
        super::super::SearchService::new(&self.root, Arc::clone(&self.index))
    }
}

fn options() -> SearchOptions {
    SearchOptions::default()
}

fn parse(raw: &str) -> QueryExpr {
    super::super::query::parse_expression(raw).unwrap()
}

#[test]
fn course_path_and_property_filters_return_navigation_without_highlights() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "课程/微积分.md",
        "---\n状态: 待复习\ntags: [学习/数学]\n---\n\n这是第一段复习内容。\n",
    );
    workspace.write(
        "其他/微积分.md",
        "---\n状态: 已完成\n---\n\n正文不包含筛选词。\n",
    );
    let service = workspace.index();
    let result = service.search_expression(&parse("path:课程 [状态:待复习] tag:学习"), &options());
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].rel_path, "课程/微积分.md");
    assert_eq!(result.groups[0].matches[0].line, 6);
    assert!(result.groups[0].matches[0].spans.is_empty());
    assert_eq!(result.groups[0].matches[0].content, "这是第一段复习内容。");
    assert_eq!(result.groups[0].match_count, 0);
}

#[test]
fn or_and_not_filter_documents_without_highlighting_negative_terms() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("a.md", "苹果和橘子\n禁止词\n");
    workspace.write("b.md", "梨子与葡萄\n");
    workspace.write("c.md", "橘子\n禁止词\n");
    let service = workspace.index();
    let result = service.search_expression(&parse("(苹果 OR 梨子) AND NOT 禁止词"), &options());
    let names = result
        .groups
        .iter()
        .map(|group| group.title.as_str())
        .collect::<HashSet<_>>();
    assert_eq!(names, HashSet::from(["b"]));
    assert_eq!(result.groups[0].matches[0].match_text, "梨子");
    assert!(result.groups[0].matches[0].spans.len() == 1);
}

#[test]
fn mixed_property_and_text_uses_boolean_document_semantics() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "hit.md",
        "---\npriority: 4\nactive: true\n---\n\n找到目标。\n",
    );
    workspace.write(
        "property-only.md",
        "---\npriority: 5\nactive: true\n---\n\n没有该词。\n",
    );
    workspace.write(
        "text-number.md",
        "---\npriority: unknown\nactive: true\n---\n\n找到目标。\n",
    );
    let service = workspace.index();
    let result = service.search_expression(
        &parse("[priority>=4] AND [active=true] AND 目标"),
        &options(),
    );
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].title, "hit");
    assert_eq!(result.groups[0].matches[0].match_text, "目标");
}

#[test]
fn task_and_paragraph_scopes_keep_terms_in_one_unit() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "tasks.md",
        "```md\n- [ ] 代码示例中的假任务\n```\n\n- [ ] 复习微积分\n- [x] 完成几何\n\n甲内容在这里\n乙内容也在这里\n\n甲在另一段\n\n- [ ] 复习几何\n",
    );
    let service = workspace.index();
    let task = service.search_expression(&parse("task-todo:(复习 AND 几何)"), &options());
    assert_eq!(task.groups.len(), 1);
    assert_eq!(task.groups[0].matches[0].match_text, "复习");

    let same_paragraph = service.search_expression(&parse("paragraph:(甲 AND 乙)"), &options());
    assert_eq!(same_paragraph.groups.len(), 1);
    assert_eq!(same_paragraph.groups[0].matches.len(), 2);
    let separate_paragraphs =
        service.search_expression(&parse("paragraph:(甲 AND 复习微积分)"), &options());
    assert!(separate_paragraphs.groups.is_empty());

    let open_tasks = service.search_expression(&parse("task-todo:"), &options());
    assert_eq!(open_tasks.groups[0].matches.len(), 2);
    assert!(open_tasks.groups[0]
        .matches
        .iter()
        .all(|line| !line.content.contains("假任务")));
    assert!(open_tasks.groups[0]
        .matches
        .iter()
        .all(|line| line.spans.is_empty()));
}

#[test]
fn metadata_only_empty_note_has_a_navigable_synthetic_line() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("empty.md", "---\nstate: ready\n---\n");
    let service = workspace.index();
    let result = service.search_expression(&parse("[state]"), &options());
    assert_eq!(result.groups.len(), 1);
    assert_eq!(result.groups[0].matches.len(), 1);
    assert_eq!(result.groups[0].matches[0].content, "empty");
    assert!(result.groups[0].matches[0].spans.is_empty());
}

#[test]
fn substring_and_stale_fts_are_rescued_by_full_indexed_scan() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("substring.md", "prefixneedle suffix\n");
    workspace.write("stale.md", "old token\n");
    workspace.write("课程/数学/路径.md", "路径命中。\n");
    let service = workspace.index();
    workspace.write("stale.md", "newtarget appears after indexing\n");

    assert_eq!(
        service
            .search_expression(&parse("needle"), &options())
            .groups
            .len(),
        1
    );
    let slash_normalized = service.search_expression(&parse(r"path:课程\数学"), &options());
    assert_eq!(slash_normalized.groups.len(), 1);
    assert_eq!(slash_normalized.groups[0].rel_path, "课程/数学/路径.md");
    let stale = service.search_expression(&parse("newtarget"), &options());
    assert_eq!(stale.groups.len(), 1);
    assert_eq!(stale.groups[0].title, "stale");
}

#[test]
fn missing_property_not_equal_is_false_but_negated_equality_can_match() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write("missing.md", "正文\n");
    workspace.write("present.md", "---\nstate: open\n---\n内容\n");
    let service = workspace.index();
    assert!(service
        .search_expression(&parse("[state!=open]"), &options())
        .groups
        .is_empty());
    assert_eq!(
        service
            .search_expression(&parse("NOT [state=open]"), &options())
            .groups
            .len(),
        1
    );
}

#[test]
fn ast_compile_rejects_oversized_fields_and_deep_nesting() {
    let too_long = QueryExpr::Text("x".repeat(MAX_AST_STRING_BYTES + 1));
    assert!(compile(&too_long, &options()).is_err());
    assert!(compile(&QueryExpr::Path(String::new()), &options()).is_err());
    assert!(compile(
        &QueryExpr::Property(PropertyCondition {
            key: "  ".into(),
            op: PropertyOp::Exists,
            value: None,
        }),
        &options()
    )
    .is_err());
    let mut nested = QueryExpr::All;
    for _ in 0..=MAX_AST_DEPTH {
        nested = QueryExpr::Not(Box::new(nested));
    }
    assert!(compile(&nested, &options()).is_err());
}

#[test]
fn frontmatter_properties_tags_and_synonyms_search_closed_loop() {
    let workspace = AcceptanceWorkspace::new();
    workspace.write(
        "review.md",
        "---\ntags:\n  - 重点\naliases:\n  - 滑动窗口笔记\nstatus: 待复习\ndate: 2026-11-15\n---\n正文内容\n",
    );
    workspace.write(
        "done.md",
        "---\n状态: 已掌握\n日期: 2026-10-01\n---\n其他笔记\n",
    );
    let service = workspace.index();
    assert_eq!(
        service
            .search_expression(&parse("[状态:待复习]"), &options())
            .groups
            .len(),
        1
    );
    assert_eq!(
        service
            .search_expression(&parse("[status:已掌握]"), &options())
            .groups
            .len(),
        1
    );
    assert_eq!(
        service
            .search_expression(
                &parse("#重点 [别名~=滑动窗口] [日期>=2026-11-01]"),
                &options()
            )
            .groups
            .len(),
        1
    );
}
