use super::*;
use std::fs;

mod concurrency_tests;

struct TempWs(crate::test_support::TempWorkspace);
impl TempWs {
    fn new(tag: &str) -> Self {
        Self(crate::test_support::TempWorkspace::tagged("mochi-idx", tag))
    }
    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.0.join(rel);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(&p, content).unwrap();
        p
    }
    fn svc(&self) -> MetadataIndexService {
        let s = MetadataIndexService::new(&self.0);
        s.open().unwrap();
        s
    }
}

#[test]
fn cancelled_full_index_leaves_committed_notes_and_links_unchanged() {
    let ws = TempWs::new("cancelled-full-index");
    ws.write("target.md", "# Target");
    ws.write("source.md", "originalmarker [[target]]");
    let service = ws.svc();
    service.run_full_index().unwrap();
    ws.write("source.md", "replacementmarker");
    for i in 0..25 {
        ws.write(&format!("added-{i}.md"), "new note [[target]]");
    }

    let error = service
        .run_full_index_with_progress(|progress| {
            if progress.processed == 20 {
                service.cancel_full_index();
            }
        })
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert_eq!(service.list_indexed_files().len(), 2);
    assert_eq!(service.get_outgoing_links("source.md").unwrap().len(), 1);
    assert_eq!(
        service
            .find_fts_candidates(&["originalmarker".into()], 10)
            .unwrap()
            .len(),
        1
    );
    assert!(service
        .find_fts_candidates(&["replacementmarker".into()], 10)
        .unwrap()
        .is_empty());

    service.close();
    service.open().unwrap();
    service.run_full_index().unwrap();
    assert_eq!(service.list_indexed_files().len(), 27);
    assert_eq!(
        service
            .find_fts_candidates(&["replacementmarker".into()], 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn cancellation_before_index_lock_does_not_start_a_transaction() {
    let ws = TempWs::new("cancel-before-index-lock");
    ws.write("note.md", "unchanged");
    let service = ws.svc();
    service.cancel_full_index();
    let _held_connection = service.lock();
    let error = service.run_full_index().unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
}

/// FTS5 必须可用；若 bundled SQLite 未启用该模块，整个搜索功能都会失效。
#[test]
fn fts5_is_available() {
    let ws = TempWs::new("fts5");
    let svc = ws.svc();
    let slot = svc.lock();
    let conn = slot.as_ref().unwrap();
    let n: i64 = conn
        .query_row("SELECT count(*) FROM notes_fts", [], |r| r.get(0))
        .expect("notes_fts 不可查询——FTS5 没编进来");
    assert_eq!(n, 0);
}

/// 三版共用同一套数据结构；改动 DDL 后，另外两个版本就可能无法读取。
#[test]
fn schema_tables_and_tokenizer_match_contract() {
    let ws = TempWs::new("schema");
    let svc = ws.svc();
    let slot = svc.lock();
    let conn = slot.as_ref().unwrap();

    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|t| !t.starts_with("notes_fts_") && !t.starts_with("sqlite_"))
        .collect();
    assert_eq!(
        tables,
        [
            "headings",
            "links",
            "meta",
            "notes",
            "notes_fts",
            "properties",
            "tags"
        ]
    );

    let ddl: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name='notes_fts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        ddl.contains("unicode61 remove_diacritics 2"),
        "分词器配置变了: {ddl}"
    );
}

#[test]
fn full_index_counts_and_skips_unchanged() {
    let ws = TempWs::new("full");
    ws.write("a.md", "# 甲\n内容");
    ws.write("知识库/b.md", "# 乙\n内容");
    ws.write("node_modules/skip.md", "不该被索引");
    ws.write("image.png", "binary");

    let svc = ws.svc();
    assert_eq!(svc.run_full_index().unwrap(), 2, "只应索引两个 .md");
    assert_eq!(svc.run_full_index().unwrap(), 0, "第二次应全部跳过");
    assert_eq!(svc.list_indexed_files().len(), 2);
}

#[test]
fn full_index_reports_progress_from_zero_to_total() {
    let ws = TempWs::new("progress");
    ws.write("a.md", "甲");
    ws.write("nested/b.md", "乙");
    let svc = ws.svc();
    let mut reports = Vec::new();
    assert_eq!(
        svc.run_full_index_with_progress(|progress| reports.push(progress))
            .unwrap(),
        2
    );
    assert_eq!(reports.first().unwrap().processed, 0);
    assert_eq!(reports.first().unwrap().total, 2);
    let last = reports.last().unwrap();
    assert_eq!((last.processed, last.total, last.indexed), (2, 2, 2));
}

#[test]
fn batch_updates_resolve_new_and_deleted_targets_and_deduplicate_paths() {
    let ws = TempWs::new("batch-links");
    let source = ws.write("source.md", "[[target]]");
    let svc = ws.svc();
    svc.index_single_file(&source).unwrap();
    let target = ws.write("target.md", "# target\ncreated");
    assert_eq!(svc.index_files([&source, &target, &source]).unwrap(), 2);
    assert_eq!(svc.get_backlinks(&target).unwrap().len(), 1);
    fs::remove_file(&target).unwrap();
    assert_eq!(svc.index_files([&target]).unwrap(), 1);
    assert_eq!(svc.list_indexed_files().len(), 1);
    let slot = svc.lock();
    let remaining: i64 = slot
        .as_ref()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM links WHERE target_id IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn json_forward_slash_paths_and_relative_paths_share_the_canonical_index_key() {
    let ws = TempWs::new("json-library-path");
    let target = ws.write("库/目标.md", "# 目标");
    let source = ws.write("库/引用.md", "[[目标]]");
    let svc = ws.svc();
    let target_json = crate::paths::forward_slash_path(&target);
    let source_json = crate::paths::forward_slash_path(&source);
    assert_eq!(
        svc.index_files([target_json.as_str(), source_json.as_str(), "库/引用.md"])
            .unwrap(),
        2
    );
    assert_eq!(svc.get_backlinks(&target).unwrap().len(), 1);
    assert_eq!(svc.get_backlinks(Path::new(&target_json)).unwrap().len(), 1);
    assert_eq!(svc.indexed_file_count(), 2);
    fs::remove_file(&source).unwrap();
    assert!(svc.remove_from_index(Path::new(&source_json)).unwrap());
    assert!(svc.get_backlinks(&target).unwrap().is_empty());
}

#[test]
fn oversized_file_clears_stale_index_in_full_and_incremental_passes() {
    for full in [true, false] {
        let ws = TempWs::new(if full {
            "oversized-full"
        } else {
            "oversized-single"
        });
        let file = ws.write("growing.md", "old indexed text");
        let svc = ws.svc();
        svc.run_full_index().unwrap();
        let handle = fs::OpenOptions::new().write(true).open(&file).unwrap();
        handle.set_len(MAX_INDEXABLE_FILE_SIZE + 1).unwrap();
        drop(handle);
        if full {
            svc.run_full_index().unwrap();
        } else {
            assert!(svc.index_single_file(&file).unwrap());
        }
        assert!(svc.list_indexed_files().is_empty());
        assert!(svc
            .find_fts_candidates(&["indexed".into()], 10)
            .unwrap()
            .is_empty());
    }
}

#[test]
fn unchanged_link_resolution_does_not_rewrite_rows() {
    let ws = TempWs::new("stable-link-rows");
    ws.write("source.md", "[[target]]");
    ws.write("target.md", "# target");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    {
        let slot = svc.lock();
        slot.as_ref().unwrap().execute_batch("CREATE TEMP TRIGGER deny_link_update BEFORE UPDATE ON links BEGIN SELECT RAISE(ABORT, 'unexpected rewrite'); END;").unwrap();
    }
    svc.resolve_links().unwrap();
    assert_eq!(svc.run_full_index().unwrap(), 0);
}

#[test]
fn failed_batch_rolls_back_all_notes_and_relations() {
    let ws = TempWs::new("batch-rollback");
    let first = ws.write("first.md", "original");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    {
        let slot = svc.lock();
        slot.as_ref().unwrap().execute_batch("CREATE TEMP TRIGGER fail_new_note BEFORE INSERT ON notes BEGIN SELECT RAISE(ABORT, 'synthetic write failure'); END;").unwrap();
    }
    fs::write(&first, "changed").unwrap();
    let second = ws.write("second.md", "new content");
    assert!(svc.index_files([&first, &second]).is_err());
    assert_eq!(svc.indexed_file_count(), 1);
    assert_eq!(
        svc.find_fts_candidates(&["original".into()], 10)
            .unwrap()
            .len(),
        1
    );
    assert!(svc
        .find_fts_candidates(&["changed".into()], 10)
        .unwrap()
        .is_empty());
}

#[cfg(windows)]
#[test]
fn temporarily_locked_file_keeps_its_previous_index() {
    use std::os::windows::fs::OpenOptionsExt;
    let ws = TempWs::new("locked-index");
    let file = ws.write("locked.md", "preserved text");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    assert!(!svc.index_single_file(&file).unwrap());
    assert_eq!(svc.indexed_file_count(), 1);
    assert_eq!(
        svc.find_fts_candidates(&["preserved".into()], 10)
            .unwrap()
            .len(),
        1
    );
    drop(guard);
}

#[test]
fn full_index_removes_vanished_files() {
    let ws = TempWs::new("vanish");
    let a = ws.write("a.md", "甲");
    ws.write("b.md", "乙");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    assert_eq!(svc.list_indexed_files().len(), 2);

    fs::remove_file(&a).unwrap();
    svc.run_full_index().unwrap();
    let left: Vec<String> = svc
        .list_indexed_files()
        .into_iter()
        .map(|c| c.rel_path)
        .collect();
    assert_eq!(left, ["b.md"]);
}

#[test]
fn cjk_search_finds_notes_by_single_character() {
    let ws = TempWs::new("cjk");
    ws.write("note.md", "# 计算机通识\n这是关于操作系统的笔记");
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let hits = svc
        .find_fts_candidates(&["操作系统".to_string()], 10)
        .expect("FTS 应可用");
    assert_eq!(hits.len(), 1, "CJK 逐字分词没生效");
    assert_eq!(hits[0].title, "note");
}

#[test]
fn markdown_search_hides_generic_comments_but_keeps_literal_code_and_other_files() {
    let ws = TempWs::new("comment-search");
    ws.write(
        "note.md",
        "visibleword\n<!-- concealedword -->\n`<!-- literalword -->`\n",
    );
    ws.write("source.js", "const value = '<!-- sourceword -->';\n");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    assert!(svc
        .find_fts_candidates(&["concealedword".into()], 10)
        .unwrap()
        .is_empty());
    for term in ["visibleword", "literalword", "sourceword"] {
        assert_eq!(
            svc.find_fts_candidates(&[term.into()], 10).unwrap().len(),
            1,
            "missing {term}"
        );
    }
}

#[test]
fn reference_backlinks_use_the_visible_link_line_and_first_definition() {
    let ws = TempWs::new("reference-backlinks");
    let target = ws.write("target.md", "Target\n===\n");
    ws.write("source.md", "[label][REF]\r\n[ref]: ./target.md#heading\r\n[ref]: ignored.md\r\n<!-- [hidden][ref] -->\r\n");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let links = svc.get_backlinks(&target).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].line, 1);
    assert_eq!(links[0].alias.as_deref(), Some("label"));
    assert_eq!(links[0].heading.as_deref(), Some("heading"));
    assert_eq!(links[0].context, "[label][REF]");
}

#[test]
fn multi_term_search_requires_all_terms() {
    let ws = TempWs::new("and");
    ws.write("both.md", "包含 甲 也包含 乙");
    ws.write("one.md", "只有 甲");
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let hits = svc
        .find_fts_candidates(&["甲".to_string(), "乙".to_string()], 10)
        .unwrap();
    let names: Vec<&str> = hits.iter().map(|h| h.title.as_str()).collect();
    assert_eq!(names, ["both"]);
}

#[test]
fn empty_query_returns_none_so_caller_falls_back() {
    let ws = TempWs::new("empty-q");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    assert!(svc.find_fts_candidates(&["   ".to_string()], 10).is_none());
}

#[test]
fn index_single_file_adds_and_reindexes() {
    let ws = TempWs::new("single");
    let svc = ws.svc();
    let p = ws.write("n.md", "初版 内容");
    assert!(svc.index_single_file(&p).unwrap());
    assert_eq!(svc.list_indexed_files().len(), 1);

    fs::write(&p, "改版 内容").unwrap();
    assert!(svc.index_single_file(&p).unwrap());
    assert_eq!(svc.list_indexed_files().len(), 1, "重复索引不该产生第二条");

    let hits = svc.find_fts_candidates(&["改版".to_string()], 10).unwrap();
    assert_eq!(hits.len(), 1, "旧内容没被替换");
}

#[test]
fn index_single_file_of_missing_file_removes_it() {
    let ws = TempWs::new("single-gone");
    let svc = ws.svc();
    let p = ws.write("n.md", "x");
    svc.index_single_file(&p).unwrap();
    fs::remove_file(&p).unwrap();

    assert!(svc.index_single_file(&p).unwrap(), "应转为移除并返回 true");
    assert!(svc.list_indexed_files().is_empty());
}

#[test]
fn non_indexable_extension_is_rejected() {
    let ws = TempWs::new("ext");
    let svc = ws.svc();
    let p = ws.write("a.png", "x");
    assert!(!svc.index_single_file(&p).unwrap());
}

#[test]
fn links_resolve_by_relative_path_basename_and_title() {
    let ws = TempWs::new("links");
    ws.write("知识库/目标.md", "# 目标\n正文");
    ws.write(
        "源.md",
        "[[目标]] 与 [x](./知识库/目标.md) 与 [[知识库/目标]]",
    );
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let slot = svc.lock();
    let conn = slot.as_ref().unwrap();
    let unresolved: i64 = conn
        .query_row(
            "SELECT count(*) FROM links WHERE target_id IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let total: i64 = conn
        .query_row("SELECT count(*) FROM links", [], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 3);
    assert_eq!(unresolved, 0, "三种写法都应解析到同一目标");
}

#[test]
fn standalone_mochi_document_links_resolve_and_include_self_links() {
    let ws = TempWs::new("mochi-links");
    let target = ws.write("知识库/旧.md", "# 旧\n");
    let url = format!(
        "{}&label=%E8%87%AA%E5%B7%B1&view=card",
        crate::mochi_url::build_mochi_resource_url(
            &target,
            crate::mochi_url::ResourceKind::File,
            Some(&ws.0),
        )
    );
    fs::write(&target, format!("# 旧\n{url}\n")).unwrap();
    let source = ws.write("引用.md", &format!("{url}\n"));
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let links = svc.get_links_to(&target).unwrap();
    assert_eq!(links.len(), 2);
    assert!(links.iter().all(|link| link.kind == "object"));
    assert!(links.iter().any(|link| link.source_path == target));
    assert!(links.iter().any(|link| link.source_path == source));
    assert!(links
        .iter()
        .all(|link| link.target_path.as_deref() == Some(target.as_path())));
}

#[test]
fn parser_revision_reindexes_unchanged_notes_once() {
    let ws = TempWs::new("mochi-parser-revision");
    let target = ws.write("目标.md", "# 目标\n");
    let url = crate::mochi_url::build_mochi_resource_url(
        &target,
        crate::mochi_url::ResourceKind::File,
        Some(&ws.0),
    );
    ws.write("引用.md", &format!("{url}\n"));
    let svc = ws.svc();
    assert_eq!(svc.run_full_index().unwrap(), 2);
    {
        let slot = svc.lock();
        let conn = slot.as_ref().unwrap();
        conn.execute("DELETE FROM links", []).unwrap();
        conn.execute(
            "UPDATE meta SET value = '5' WHERE key = 'note_parser_revision'",
            [],
        )
        .unwrap();
    }

    assert_eq!(
        svc.run_full_index().unwrap(),
        2,
        "旧 parser 版本应强制重新解析"
    );
    assert_eq!(svc.get_links_to(&target).unwrap().len(), 1);
    assert_eq!(
        svc.run_full_index().unwrap(),
        0,
        "版本迁移后恢复 mtime 增量语义"
    );
}

#[test]
fn revision_six_rebuilds_stale_headings_and_keeps_them_after_reopening() {
    let ws = TempWs::new("heading-parser-revision");
    ws.write(
        "headings.md",
        concat!(
            "  # Indented\n\n##\tTabbed title\n\n    ### Code title\n\n",
            "####### Legacy\n\n正文\n*\n---\n\nSetext\n===\n",
        ),
    );
    let svc = ws.svc();
    assert_eq!(svc.run_full_index().unwrap(), 1);
    {
        let slot = svc.lock();
        let conn = slot.as_ref().unwrap();
        conn.execute("DELETE FROM headings", []).unwrap();
        conn.execute(
            "INSERT INTO headings (note_id, level, text, line) SELECT id, 2, '*', 10 FROM notes",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE meta SET value = '5' WHERE key = 'note_parser_revision'",
            [],
        )
        .unwrap();
    }
    svc.close();
    svc.open().unwrap();
    assert_eq!(svc.run_full_index().unwrap(), 1);
    assert_eq!(svc.run_full_index().unwrap(), 0);
    svc.close();
    svc.open().unwrap();
    let slot = svc.lock();
    let conn = slot.as_ref().unwrap();
    let mut statement = conn
        .prepare("SELECT level, text, line FROM headings ORDER BY line")
        .unwrap();
    let headings: Vec<(u32, String, u32)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        headings,
        [
            (1, "Indented".into(), 1),
            (2, "Tabbed title".into(), 3),
            (6, "Legacy".into(), 7),
            (1, "Setext".into(), 13),
        ]
    );
}

#[test]
fn backlinks_exclude_self_and_preserve_order_fields_and_disk_context() {
    let ws = TempWs::new("backlinks-query");
    let target = ws.write("目标.md", "[[目标]]");
    ws.write("b.md", "[[目标]]");
    let source = ws.write("a.md", "开头\r\n  [[目标#章节|别名]]  \r\n[[目标#^块]]");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let links = svc.get_backlinks(&target).unwrap();
    assert_eq!(links.len(), 3);
    let links_for_rename = svc.get_links_to(&target).unwrap();
    assert_eq!(links_for_rename.len(), 4);
    assert!(links_for_rename
        .iter()
        .any(|link| link.source_path == target && link.target_raw == "目标"));
    assert_eq!(
        links
            .iter()
            .map(|l| (l.source_title.as_str(), l.line))
            .collect::<Vec<_>>(),
        [("a", 2), ("a", 3), ("b", 1)]
    );
    assert_eq!(links[0].heading.as_deref(), Some("章节"));
    assert_eq!(links[0].alias.as_deref(), Some("别名"));
    assert_eq!(links[1].block_id.as_deref(), Some("块"));
    assert_eq!(links[0].kind, "wiki");
    assert_eq!(links[0].context, "[[目标#章节|别名]]");
    assert_eq!(links[0].target_path.as_deref(), Some(target.as_path()));
    fs::write(&source, "开头\n磁盘新上下文\n").unwrap();
    assert_eq!(
        svc.get_backlinks(&target).unwrap()[0].context,
        "磁盘新上下文"
    );
    fs::remove_file(&source).unwrap();
    assert!(svc.get_backlinks(&target).unwrap()[0].context.is_empty());
}

#[test]
fn outgoing_links_include_uncreated_targets_and_follow_index_updates() {
    let ws = TempWs::new("outgoing-query");
    let source = ws.write("source.md", "[[稍后创建]]\n[链接](目标.md)\n![[目标]]");
    let target = ws.write("目标.md", "正文");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let links = svc.get_outgoing_links(&source).unwrap();
    assert_eq!(links.len(), 3);
    assert_eq!(links[0].target_raw, "稍后创建");
    assert!(links[0].target_path.is_none());
    assert_eq!(links[1].target_path.as_deref(), Some(target.as_path()));
    assert_eq!(links[1].kind, "markdown");
    assert_eq!(links[2].kind, "embed");
    assert!(links.iter().all(|l| l.context.is_empty()));
    let created = ws.write("稍后创建.md", "现在存在");
    svc.index_single_file(&created).unwrap();
    assert_eq!(
        svc.get_outgoing_links(&source).unwrap()[0]
            .target_path
            .as_deref(),
        Some(created.as_path())
    );
    svc.remove_from_index(&target).unwrap();
    assert!(svc.get_outgoing_links(&source).unwrap()[1]
        .target_path
        .is_none());
    assert!(svc
        .get_backlinks(ws.0.join("不存在.md"))
        .unwrap()
        .is_empty());
    assert!(svc
        .get_outgoing_links(ws.0.join("不存在.md"))
        .unwrap()
        .is_empty());
    assert!(svc
        .get_unlinked_mentions(ws.0.join("不存在.md"))
        .unwrap()
        .is_empty());
}

#[test]
fn mentions_exclude_linked_sources_and_link_syntax_and_use_first_plain_line() {
    let ws = TempWs::new("mentions-query");
    let target = ws.write("墨池笔记.md", "墨池笔记自己的提及");
    ws.write("linked.md", "墨池笔记\n[[墨池笔记]]");
    ws.write("plain.md", "  墨池笔记是正文  \r\n再次墨池笔记");
    ws.write("syntax.md", "墨池笔记 [其他](missing.md)\n正文墨池笔记");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let mut mentions = svc.get_unlinked_mentions(&target).unwrap();
    mentions.sort_by(|a, b| a.source_title.cmp(&b.source_title));
    assert_eq!(mentions.len(), 2);
    assert_eq!(
        (
            mentions[0].source_title.as_str(),
            mentions[0].line,
            mentions[0].context.as_str()
        ),
        ("plain", 1, "墨池笔记是正文")
    );
    assert_eq!(
        (mentions[1].source_title.as_str(), mentions[1].line),
        ("syntax", 2)
    );
}

#[test]
fn mentions_are_case_insensitive_and_short_titles_are_skipped() {
    let ws = TempWs::new("mentions-case");
    let target = ws.write("Mochi.md", "内容");
    let short = ws.write("墨.md", "内容");
    ws.write("plain.md", "MOCHI 墨 mochi");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    assert_eq!(svc.get_unlinked_mentions(target).unwrap().len(), 1);
    assert!(svc.get_unlinked_mentions(short).unwrap().is_empty());
}

#[test]
fn context_truncation_is_utf16_bounded_and_unicode_safe() {
    assert_eq!(trim_to_chars(&"中".repeat(300), 240), "中".repeat(240));
    assert_eq!(trim_to_chars(&"😀".repeat(130), 240), "😀".repeat(120));
    assert_eq!(trim_to_chars("中😀文", 2), "中");
}

#[test]
fn dangling_link_stays_null_then_resolves_when_target_appears() {
    let ws = TempWs::new("dangling");
    ws.write("源.md", "[[稍后出现]]");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    {
        let slot = svc.lock();
        let n: i64 = slot
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM links WHERE target_id IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    let target = ws.write("稍后出现.md", "来了");
    svc.index_single_file(&target).unwrap();

    let slot = svc.lock();
    let n: i64 = slot
        .as_ref()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM links WHERE target_id IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "目标出现后悬空链接应被补齐");
}

#[test]
fn removing_a_note_nulls_inbound_links() {
    let ws = TempWs::new("unlink");
    let target = ws.write("目标.md", "内容");
    ws.write("源.md", "[[目标]]");
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    assert!(svc.remove_from_index(&target).unwrap());

    let slot = svc.lock();
    let n: i64 = slot
        .as_ref()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM links WHERE target_id IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0, "指向已删除笔记的链接应回到 NULL");
}

#[test]
fn tags_properties_headings_are_stored() {
    let ws = TempWs::new("relations");
    ws.write(
        "n.md",
        "---\ntitle: 标题\ntags: [甲]\n---\n# 一级\n正文 #乙\n## 二级\n",
    );
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let slot = svc.lock();
    let conn = slot.as_ref().unwrap();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count("SELECT count(*) FROM headings"), 2);
    assert_eq!(
        count("SELECT count(*) FROM tags"),
        2,
        "frontmatter + inline"
    );
    assert!(count("SELECT count(*) FROM properties") >= 2);
}

#[test]
fn duplicate_tags_on_same_line_are_deduped() {
    let ws = TempWs::new("dedupe");
    ws.write("n.md", "#重复 #重复 #重复\n");
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let slot = svc.lock();
    let n: i64 = slot
        .as_ref()
        .unwrap()
        .query_row("SELECT count(*) FROM tags", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1, "同一行同名标签应只存一条");
}

#[test]
fn oversized_files_are_skipped() {
    let ws = TempWs::new("big");
    let big = "x".repeat((MAX_INDEXABLE_FILE_SIZE + 1) as usize);
    ws.write("big.md", &big);
    ws.write("small.md", "ok");
    let svc = ws.svc();
    svc.run_full_index().unwrap();
    let names: Vec<String> = svc
        .list_indexed_files()
        .into_iter()
        .map(|c| c.rel_path)
        .collect();
    assert_eq!(names, ["small.md"]);
}

#[test]
fn remove_extension_only_cuts_after_last_slash() {
    assert_eq!(remove_extension("a/b.md"), "a/b");
    assert_eq!(remove_extension("dir.v2/note"), "dir.v2/note");
    assert_eq!(remove_extension("noext"), "noext");
    assert_eq!(remove_extension(".hidden"), ".hidden");
}

#[test]
fn index_is_rebuildable_after_deleting_db() {
    let ws = TempWs::new("rebuild");
    ws.write("a.md", "内容");
    {
        let svc = ws.svc();
        svc.run_full_index().unwrap();
        svc.close();
    }
    fs::remove_file(ws.0.join(".mochi").join("index.db")).unwrap();

    let svc = ws.svc();
    assert_eq!(svc.run_full_index().unwrap(), 1, "删库后应能重建");
}

#[test]
fn get_links_for_rename_collects_folder_descendants_outgoing_links_and_assets() {
    let ws = TempWs::new("rename-links-query");
    let _root_ref = ws.write(
        "index.md",
        "[带空格](<./旧目录/子笔记 A.md#节>)\n![图](./旧目录/架构图.png)\n",
    );
    let child = ws.write("旧目录/子笔记 A.md", "[回首页](../index.md)\n");
    ws.write("旧目录/架构图.png", "png");
    let svc = ws.svc();
    svc.run_full_index().unwrap();

    let dir_links = svc.get_links_for_rename(ws.0.join("旧目录")).unwrap();
    assert_eq!(
        dir_links.len(),
        3,
        "folder rename should include note link, asset embed, and child outgoing link"
    );

    let file_links = svc.get_links_for_rename(&child).unwrap();
    assert_eq!(
        file_links.len(),
        2,
        "file move should include inbound link and moving note's own outgoing relative link"
    );
}
