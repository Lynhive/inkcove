use super::*;
use std::fs;

struct TempWs {
    root: PathBuf,
    index: Arc<MetadataIndexService>,
    _workspace: crate::test_support::TempWorkspace,
}
impl TempWs {
    fn new(tag: &str) -> Self {
        let workspace = crate::test_support::TempWorkspace::new(tag);
        let p = workspace.to_path_buf();
        let idx = Arc::new(MetadataIndexService::new(&p));
        idx.open().unwrap();
        Self {
            root: p,
            index: idx,
            _workspace: workspace,
        }
    }
    fn write(&self, rel: &str, content: &str) {
        let p = self.root.join(rel);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(&p, content).unwrap();
    }
    fn svc(&self) -> SearchService {
        self.index.run_full_index().unwrap();
        SearchService::new(self.index.workspace_path(), Arc::clone(&self.index))
    }
}
fn opts() -> SearchOptions {
    SearchOptions::default()
}
#[test]
fn base_matches_display_labels_and_returns_stable_locations_without_json_noise() {
    use crate::base::*;
    use serde_json::json;
    let ws = TempWs::new("base-display");
    let mut document = create_base_document();
    let table = &mut document.tables[0];
    table.name = "成长计划".into();
    table.fields[0].name = "学习主题".into();
    let mut select = create_base_field(FieldType::SingleSelect, "进展");
    select.options.push(BaseOption {
        id: "secret_option_id".into(),
        label: "已掌握".into(),
        color: OptionColor::Green,
        ..Default::default()
    });
    let reference = create_base_field(FieldType::Reference, "材料");
    table.fields.push(select);
    table.fields.push(reference);
    let mut record = BaseRecord {
        id: "row_stable".into(),
        ..Default::default()
    };
    record
        .values
        .insert(table.fields[0].id.clone(), json!("中文学习\n深入复习"));
    record
        .values
        .insert(table.fields[1].id.clone(), json!("secret_option_id"));
    record.values.insert(
        table.fields[2].id.clone(),
        json!(["inkcove://open?path=source.md&label=%E5%BC%95%E7%94%A8%E6%95%99%E6%9D%90"]),
    );
    table.records.push(record);
    let table_id = table.id.clone();
    let field_id = table.fields[1].id.clone();
    ws.write("工作台.mcb", &serialize_base_document(&document).unwrap());
    let result = ws.svc().search("已掌握", &opts());
    let hit = &result.groups[0].matches[0];
    assert_eq!(hit.content, "已掌握");
    assert_eq!(
        hit.base_location,
        Some(BaseLocation {
            table_id,
            record_id: Some("row_stable".into()),
            field_id: Some(field_id)
        })
    );
    assert_eq!(ws.svc().search("引用教材", &opts()).stats.total_files, 1);
    assert_eq!(
        ws.svc().search("深入复习", &opts()).groups[0].matches[0]
            .base_location
            .as_ref()
            .unwrap()
            .record_id
            .as_deref(),
        Some("row_stable")
    );
    for noise in ["secret_option_id", "mochi-base", "row_stable", "source.md"] {
        assert_eq!(
            ws.svc().search(noise, &opts()).stats.total_files,
            0,
            "{noise}"
        );
    }
    assert_eq!(ws.svc().search("工作台", &opts()).stats.total_files, 1);
    assert!(ws.svc().search("学习主题", &opts()).groups[0].matches[0]
        .base_location
        .as_ref()
        .unwrap()
        .record_id
        .is_none());
}

#[test]
fn cancelled_search_returns_no_partial_results_and_next_search_still_works() {
    let ws = TempWs::new("cancel");
    ws.write("note.md", "中文目标");
    let svc = ws.svc();
    let result = svc.search_cancellable("中文", &opts(), &AtomicBool::new(true));
    assert_eq!(result.error.as_deref(), Some("搜索已取消"));
    assert!(result.groups.is_empty());
    assert_eq!(svc.search("中文", &opts()).stats.total_files, 1);
}

#[test]
fn tokenize_respects_quotes() {
    assert_eq!(tokenize_query("a b"), ["a", "b"]);
    assert_eq!(tokenize_query("\"hello world\" x"), ["hello world", "x"]);
    assert_eq!(tokenize_query("   "), Vec::<String>::new());
}

#[test]
fn regex_mode_keeps_query_whole_and_skips_fts() {
    let p = parse_query(
        "a.*b",
        &SearchOptions {
            use_regex: true,
            ..opts()
        },
    );
    assert_eq!(p.terms, ["a.*b"]);
    assert!(p.fts_terms.is_empty(), "正则不能转 FTS，必须回退全量扫描");
}

#[test]
fn phrase_mode_keeps_query_whole() {
    let p = parse_query(
        "hello world",
        &SearchOptions {
            match_phrase: true,
            ..opts()
        },
    );
    assert_eq!(p.terms, ["hello world"]);
    assert_eq!(p.fts_terms, ["hello world"]);
}

/// span 必须是 UTF-16 偏移，否则中文行的高亮会错位。
#[test]
fn spans_are_utf16_offsets_not_bytes() {
    let re = Regex::new("世界").unwrap();
    let spans = collect_line_spans("你好世界", &re, 64);
    assert_eq!(
        spans,
        [SearchMatchSpan { start: 2, end: 4 }],
        "看起来是字节偏移"
    );
}

#[test]
fn preview_keeps_short_lines_intact() {
    let spans = [SearchMatchSpan { start: 0, end: 2 }];
    let (content, out) = build_preview("短行", &spans);
    assert_eq!(content, "短行");
    assert_eq!(out, spans);
}

/// 预览窗口按 UTF-16 码元计算（按字节计数时中文只能显示约三分之一）。
#[test]
fn preview_window_is_measured_in_utf16_units() {
    let line = "中".repeat(400);
    // 命中在行首附近：窗口两端都要有省略号
    let spans = [SearchMatchSpan {
        start: 100,
        end: 101,
    }];
    let (content, out) = build_preview(&line, &spans);

    let visible = content.chars().filter(|c| *c == '中').count();
    assert_eq!(visible, PREVIEW_LENGTH, "预览长度不是 260 个字符");
    assert!(
        content.starts_with('…') && content.ends_with('…'),
        "{content:.20}"
    );
    assert!(!out.is_empty(), "高亮区间被裁没了");
    let content_len = content.encode_utf16().count();
    assert!((out[0].end as usize) <= content_len, "平移后的区间越界");
}

/// 命中靠近行尾时窗口回退到"显示末尾 260 字"，此时不该再有尾部省略号。
#[test]
fn preview_near_end_slides_window_back_without_trailing_ellipsis() {
    let line = "中".repeat(400);
    let spans = [SearchMatchSpan {
        start: 300,
        end: 301,
    }];
    let (content, out) = build_preview(&line, &spans);

    assert!(content.starts_with('…'));
    assert!(!content.ends_with('…'), "窗口已到行尾，不该有尾部省略号");
    assert_eq!(
        content.chars().filter(|c| *c == '中').count(),
        PREVIEW_LENGTH
    );
    assert!(!out.is_empty());
}

#[test]
fn whole_word_is_skipped_for_cjk() {
    // 含中文的整词查询跳过 ASCII 词边界。
    let o = SearchOptions {
        whole_word: true,
        ..opts()
    };
    let p = parse_query("笔记", &o);
    let m = create_matcher(&p, &o).unwrap();
    assert!(m.combined.is_match("我的笔记本"), "中文全字匹配不该加 \\b");
}

#[test]
fn whole_word_applies_to_ascii() {
    let o = SearchOptions {
        whole_word: true,
        ..opts()
    };
    let p = parse_query("cat", &o);
    let m = create_matcher(&p, &o).unwrap();
    assert!(m.combined.is_match("a cat here"));
    assert!(!m.combined.is_match("concatenate"), "\\b 没生效");
}

#[test]
fn invalid_regex_reports_error_instead_of_panicking() {
    let ws = TempWs::new("badre");
    let svc = ws.svc();
    let r = svc.search(
        "(unclosed",
        &SearchOptions {
            use_regex: true,
            ..opts()
        },
    );
    assert_eq!(r.error.as_deref(), Some("正则表达式语法有误"));
    assert!(r.groups.is_empty());
}

#[test]
fn empty_query_returns_nothing() {
    let ws = TempWs::new("emptyq");
    assert!(ws.svc().search("   ", &opts()).groups.is_empty());
}

#[test]
fn finds_matches_and_reports_line_numbers() {
    let ws = TempWs::new("basic");
    ws.write("n.md", "第一行\n包含关键词的一行\n第三行\n");
    let r = ws.svc().search("关键词", &opts());

    assert_eq!(r.groups.len(), 1);
    assert_eq!(r.groups[0].matches[0].line, 2);
    assert_eq!(r.groups[0].match_count, 1);
    assert!(r.error.is_none());
}

/// 核心排序诉求：搜「快捷键」时文件名叫《快捷键》的必须排第一。
#[test]
fn filename_match_ranks_first() {
    let ws = TempWs::new("rank");
    ws.write("快捷键.md", "正文提到一次快捷键");
    ws.write("其他.md", "快捷键 快捷键 快捷键 快捷键");
    let r = ws.svc().search("快捷键", &opts());

    assert_eq!(r.groups.len(), 2);
    assert_eq!(r.groups[0].title, "快捷键", "文件名命中没有排到第一");
    assert!(r.groups[0].title_matched);
}

#[test]
fn heading_lines_outrank_body_lines() {
    let ws = TempWs::new("heading");
    ws.write("n.md", "正文里的目标\n\n# 目标\n");
    let r = ws.svc().search("目标", &opts());
    assert_eq!(r.groups[0].matches[0].line, 3, "标题行应排在正文行前");
}

#[test]
fn multi_term_requires_all_terms_in_one_file() {
    let ws = TempWs::new("andfile");
    ws.write("both.md", "甲在这里\n乙在那里\n");
    ws.write("one.md", "只有甲\n");
    let r = ws.svc().search("甲 乙", &opts());

    let titles: Vec<&str> = r.groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["both"], "缺一个词的文件不该入选");
}

#[test]
fn case_sensitivity_is_honored() {
    let ws = TempWs::new("case");
    ws.write("n.md", "Hello hello\n");

    let insensitive = ws.svc().search("hello", &opts());
    assert_eq!(insensitive.groups[0].match_count, 2);

    let sensitive = ws.svc().search(
        "Hello",
        &SearchOptions {
            case_sensitive: true,
            ..opts()
        },
    );
    assert_eq!(sensitive.groups[0].match_count, 1);
}

#[test]
fn regex_mode_matches() {
    let ws = TempWs::new("regex");
    ws.write("n.md", "abc123\nxyz\n");
    let r = ws.svc().search(
        r"[a-c]+\d+",
        &SearchOptions {
            use_regex: true,
            ..opts()
        },
    );
    assert_eq!(r.groups[0].matches[0].line, 1);
}

#[test]
fn extension_filter_limits_candidates() {
    let ws = TempWs::new("extfilter");
    ws.write("a.md", "目标");
    ws.write("b.txt", "目标");
    let r = ws.svc().search(
        "目标",
        &SearchOptions {
            extensions: vec![".md".into()],
            ..opts()
        },
    );
    let titles: Vec<&str> = r.groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["a"]);
}

#[test]
fn max_per_file_caps_lines_but_not_match_count() {
    let ws = TempWs::new("perfile");
    let body = (0..20)
        .map(|i| format!("第{i}行 目标"))
        .collect::<Vec<_>>()
        .join("\n");
    ws.write("n.md", &body);

    let r = ws.svc().search(
        "目标",
        &SearchOptions {
            max_per_file: 3,
            ..opts()
        },
    );
    assert_eq!(r.groups[0].matches.len(), 3, "行数应被截断");
    assert_eq!(r.groups[0].match_count, 20, "统计仍应是全量");
}

#[test]
fn occurrence_counts_prior_hits_of_same_text() {
    let ws = TempWs::new("occ");
    ws.write("n.md", "目标\n目标\n目标\n");
    let r = ws.svc().search(
        "目标",
        &SearchOptions {
            max_per_file: 8,
            ..opts()
        },
    );

    let mut occ: Vec<u32> = r.groups[0].matches.iter().map(|m| m.occurrence).collect();
    occ.sort_unstable();
    assert_eq!(occ, [0, 1, 2], "同一文本的第 n 次出现应递增编号");
}

#[test]
fn stats_report_duration_and_totals() {
    let ws = TempWs::new("stats");
    ws.write("a.md", "目标");
    ws.write("b.md", "目标 目标");
    let r = ws.svc().search("目标", &opts());
    assert_eq!(r.stats.total_files, 2);
    assert_eq!(r.stats.total_matches, 3);
    assert!(!r.stats.truncated);
    assert!(r.stats.duration_ms >= 0);
}

#[test]
fn falls_back_to_disk_scan_when_index_is_empty() {
    // 不执行 run_full_index 时索引为空，正则模式同样无法从 FTS 获取候选
    let root = crate::test_support::TempWorkspace::new("search-fallback-");
    fs::write(root.join("n.md"), "磁盘兜底目标").unwrap();
    fs::create_dir_all(root.join(".隐藏笔记.md.sub")).unwrap();
    fs::write(
        root.join(".隐藏笔记.md.sub").join("child.md"),
        "隐藏子目录目标",
    )
    .unwrap();

    let idx = Arc::new(MetadataIndexService::new(&root));
    idx.open().unwrap();
    let svc = SearchService::new(idx.workspace_path(), Arc::clone(&idx));

    let r = svc.search("兜底", &opts());
    assert_eq!(r.groups.len(), 1, "索引为空时应回退磁盘扫描");
    assert_eq!(svc.search("子目录目标", &opts()).groups.len(), 1);
}

#[test]
fn normalize_rank_maps_bm25_into_zero_to_three() {
    assert_eq!(normalize_rank(0.0), 0.0);
    assert_eq!(normalize_rank(5.0), 0.0, "正的 bm25 无意义");
    assert_eq!(normalize_rank(-4.0), 1.0);
    assert_eq!(normalize_rank(-100.0), 3.0, "应被夹到 3");
    assert_eq!(normalize_rank(f64::NAN), 0.0);
}

#[test]
fn recency_decays_over_time() {
    let now = 1_700_000_000_000;
    let fresh = score_recency(now, now);
    let week_old = score_recency(now - 7 * DAY_MS as i64, now);
    let year_old = score_recency(now - 365 * DAY_MS as i64, now);
    assert!(fresh > week_old && week_old > year_old);
    assert_eq!(score_recency(0, now), 0.0, "无 mtime 不参与打分");
}
