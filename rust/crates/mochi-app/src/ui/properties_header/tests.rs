use super::*;

#[test]
fn parses_mutates_and_generates_structured_search_queries() {
    let src = "---\ntags: [rust, 编辑器]\naliases:\n  - 墨池\n状态: 待复习\n日期: 2026-11-15\n---\n# 标题\n正文";
    let body_start = src.find("# 标题").unwrap();
    let props = parse_frontmatter(src, body_start);
    assert_eq!(props.len(), 4);
    assert_eq!(props[0].kind, PropKind::Tags);
    assert_eq!(props[0].values, vec!["rust", "编辑器"]);
    assert_eq!(props[1].kind, PropKind::Aliases);
    assert_eq!(props[1].values, vec!["墨池"]);
    assert_eq!(
        structured_query_for(PropKind::Status, "状态", "待复习"),
        "[状态:待复习]"
    );
    assert_eq!(
        structured_query_for(PropKind::Tags, "tags", "rust"),
        "#rust"
    );

    let updated = add_list_item(src, body_start, "tags", "#新标签");
    let new_body = updated.find("# 标题").unwrap();
    let reparsed = parse_frontmatter(&updated, new_body);
    assert_eq!(reparsed[0].values, vec!["rust", "编辑器", "新标签"]);

    let plain = "# 无属性文档\n内容";
    assert_eq!(
        extra_body_offset(
            Rect::from_size(0.0, 0.0, 800.0, 600.0),
            plain,
            0,
            false,
            false,
            None
        ),
        0.0
    );
}

#[test]
fn preserves_custom_lists_multiline_lists_nested_maps_comments_and_crlf() {
    let src = "---\r\n# 顶部注释\r\ntags: [rust]\r\nreviewers: [Alice, Bob, Carol]\r\ntopics:\r\n  - 分布式\r\n  - 存储引擎\r\nauthor:\r\n  name: Alice\r\n  role: Lead\r\n状态: 草稿\r\n---\r\n# 正文\r\n内容\r\n";
    let body_start = src.find("# 正文").unwrap();
    let props = parse_frontmatter(src, body_start);
    assert!(props.iter().all(|p| p.key != "name" && p.key != "role"));
    let rev = props.iter().find(|p| p.key == "reviewers").unwrap();
    assert_eq!(rev.values, vec!["Alice", "Bob", "Carol"]);
    let topics = props.iter().find(|p| p.key == "topics").unwrap();
    assert_eq!(topics.values, vec!["分布式", "存储引擎"]);

    let next = set_scalar(src, body_start, "状态", "已完成");
    assert!(next.contains("\r\n") && !next.contains("状态: 已完成\n"));
    assert!(next.contains("# 顶部注释\r\n"));
    assert!(next.contains("reviewers: [Alice, Bob, Carol]\r\n"));
    assert!(next.contains("topics:\r\n  - 分布式\r\n  - 存储引擎\r\n"));
    assert!(next.contains("author:\r\n  name: Alice\r\n  role: Lead\r\n"));
    assert!(next.contains("状态: 已完成\r\n"));
}
