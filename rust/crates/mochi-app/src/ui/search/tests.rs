use super::*;
use crate::ui::draw::DrawCmd;
use mochi_core::search::{saved::SavedSearch, SearchMatchSpan, SearchStats};

const VIEW: Rect = Rect {
    left: 0.0,
    top: 0.0,
    right: 1200.0,
    bottom: 800.0,
};

fn result() -> SearchQueryResult {
    let m = |line: u32, content: &str, s: u32, e: u32| SearchResultLine {
        id: format!("m{line}"),
        path: "D:/ws/a.md".into(),
        line,
        content: content.into(),
        score: 1.0,
        match_start: s,
        match_end: e,
        spans: vec![SearchMatchSpan { start: s, end: e }],
        match_text: content[..0].into(),
        occurrence: 0,
        base_location: None,
        image_ocr_location: None,
    };
    SearchQueryResult {
        groups: vec![
            SearchFileGroup {
                path: "D:/ws/a.md".into(),
                title: "操作系统".into(),
                rel_path: "知识库/计算机通识/a.md".into(),
                score: 2.0,
                match_count: 2,
                title_matched: false,
                mtime_ms: 0,
                matches: vec![m(3, "进程与线程", 0, 2), m(9, "线程共享进程资源", 4, 6)],
            },
            SearchFileGroup {
                path: "D:/ws/b.md".into(),
                title: "进程".into(),
                rel_path: "b.md".into(),
                score: 1.0,
                match_count: 1,
                title_matched: true,
                mtime_ms: 0,
                matches: vec![m(1, "# 进程", 2, 4)],
            },
        ],
        stats: SearchStats {
            total_matches: 3,
            total_files: 2,
            truncated: false,
            duration_ms: 7,
        },
        error: None,
    }
}

fn with_results() -> SearchState {
    let mut s = SearchState::default();
    s.query.set_text("进程");
    s.apply_result(result());
    s
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn rows_flatten_groups_and_skip_collapsed_ones() {
    let mut s = with_results();
    assert_eq!(
        s.rows(),
        vec![
            RowKind::File(0),
            RowKind::Match(0, 0),
            RowKind::Match(0, 1),
            RowKind::File(1),
            RowKind::Match(1, 0)
        ]
    );
    s.collapsed.insert("D:/ws/a.md".into());
    assert_eq!(
        s.rows(),
        vec![RowKind::File(0), RowKind::File(1), RowKind::Match(1, 0)]
    );
}

#[test]
fn the_panel_is_at_most_768_wide_and_starts_at_12_percent_of_the_viewport() {
    let s = with_results();
    let lay = layout(&s, VIEW);
    assert_eq!(lay.panel.width(), 768.0);
    assert_eq!(lay.panel.top, 96.0);
    assert_eq!((lay.panel.left + lay.panel.right) / 2.0, 600.0);
    assert!(lay.panel.height() <= 800.0 * 0.72 + 1.0);
}

#[test]
fn file_rows_have_a_collapse_arrow_that_hits_separately() {
    let s = with_results();
    let lay = layout(&s, VIEW);
    let arrow = lay.rect_of(SearchHit::Collapse(0)).unwrap();
    assert_eq!(
        lay.hit(arrow.left + 3.0, arrow.top + 3.0),
        SearchHit::Collapse(0)
    );
    let row = lay.rect_of(SearchHit::Row(0)).unwrap();
    assert_eq!(lay.hit(row.left + 200.0, row.top + 3.0), SearchHit::Row(0));
    assert!(
        lay.rect_of(SearchHit::Collapse(1)).is_none(),
        "命中行没有箭头"
    );
    assert_eq!(row.height(), 32.0);
}

#[test]
fn the_selected_row_is_neutral_and_matches_are_marked() {
    let mut s = with_results();
    s.selected = 1;
    let lay = layout(&s, VIEW);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, &mut s, &lay, VIEW, &p);
    let row = lay.rect_of(SearchHit::Row(1)).unwrap();
    let tint = p.selection_background_on(p.surface_elevated);
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Rect { rect, color } if *rect == row && *color == tint)));
    let mark = theme::mix(p.accent, p.surface_elevated, 0.34);
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Rect { color, .. } | DrawCmd::RoundedRect { color, .. } if *color == mark)));
    let t = texts(&list);
    // UTF-16 span (0,2) 切出「进程」
    assert!(t.contains(&"进程".to_owned()));
    assert!(t.contains(&"操作系统".to_owned()));
    assert!(t.iter().any(|x| x.contains("2 个文件 · 3 处匹配")), "{t:?}");
    assert!(t.contains(&"Enter 打开 · Esc 关闭".to_owned()));
    assert!(list.finish().is_ok());
}

#[test]
fn metadata_only_result_is_shown_as_a_condition_match_without_a_zero_badge() {
    let mut s = SearchState::default();
    s.query.set_text("path:课程");
    s.apply_result(SearchQueryResult {
        groups: vec![SearchFileGroup {
            path: "D:/ws/课程/矩阵.md".into(),
            title: "矩阵笔记".into(),
            rel_path: "课程/矩阵.md".into(),
            score: 1.0,
            match_count: 0,
            title_matched: false,
            mtime_ms: 0,
            matches: Vec::new(),
        }],
        stats: SearchStats {
            total_matches: 0,
            total_files: 1,
            truncated: false,
            duration_ms: 7,
        },
        error: None,
    });

    let lay = layout(&s, VIEW);
    let mut list = DrawList::new();
    paint(
        &mut list,
        &mut s,
        &lay,
        VIEW,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(
        t.iter()
            .any(|line| line.contains("1 个文件 · 条件匹配 · 7ms")),
        "{t:?}"
    );
    assert!(t.contains(&"矩阵笔记".to_owned()));
    assert!(!t.iter().any(|line| line == "0"), "{t:?}");
}

#[test]
fn an_empty_query_with_no_history_shows_the_hint_and_no_footer() {
    let mut s = SearchState::default();
    let lay = layout(&s, VIEW);
    let mut list = DrawList::new();
    paint(
        &mut list,
        &mut s,
        &lay,
        VIEW,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.contains(&"输入关键词，搜索工作区内的所有笔记".to_owned()));
    assert!(!t.contains(&"Enter 打开 · Esc 关闭".to_owned()));
}

#[test]
fn history_rows_appear_when_the_query_is_empty() {
    let mut s = SearchState::default();
    s.add_to_history("进程");
    s.add_to_history("线程");
    s.add_to_history("进程");
    assert_eq!(
        s.history,
        vec!["进程", "线程"],
        "重复的词提到最前，不重复出现"
    );
    let lay = layout(&s, VIEW);
    assert!(lay.rect_of(SearchHit::History(0)).is_some());
    assert!(lay.rect_of(SearchHit::ClearHistory).is_some());
}

#[test]
fn saved_queries_and_history_have_separate_rows_and_remove_hits() {
    let mut s = SearchState::default();
    s.saved_queries.push(SavedSearch {
        id: "one".into(),
        name: "path:课程 [状态:待复习]".into(),
        query: "path:课程 [状态:待复习]".into(),
        options: SearchOptions::default(),
    });
    s.add_to_history("最近查询");
    let lay = layout(&s, VIEW);
    let saved = lay.rect_of(SearchHit::Saved(0)).unwrap();
    let remove = lay.rect_of(SearchHit::RemoveSaved(0)).unwrap();
    let history = lay.rect_of(SearchHit::History(0)).unwrap();
    assert!(remove.left > saved.left && remove.right <= saved.right);
    assert!(history.top >= saved.bottom);
    assert_eq!(
        lay.hit(remove.left + 4.0, remove.top + 4.0),
        SearchHit::RemoveSaved(0)
    );
    assert_eq!(
        lay.hit(saved.left + 40.0, saved.top + 12.0),
        SearchHit::Saved(0)
    );
    assert_eq!(s.empty_item_at(0), Some(EmptySearchItem::Saved(0)));
    assert_eq!(s.empty_item_at(1), Some(EmptySearchItem::History(0)));
    assert!(s.move_empty_selection(1));
    assert_eq!(s.empty_selected, 1);
    assert!(s.move_empty_selection(100));
    assert_eq!(s.empty_selected, 1);
}

#[test]
fn compact_search_controls_and_scroll_hits_fit_narrow_windows() {
    let viewport = Rect::from_size(0.0, 0.0, 400.0, 600.0);
    let mut s = SearchState::default();
    for i in 0..12 {
        s.saved_queries.push(SavedSearch {
            id: format!("saved-{i}"),
            name: if i == 0 {
                "a long saved query that should truncate cleanly".into()
            } else {
                format!("saved query {i}")
            },
            query: format!("path:课程{i}"),
            options: SearchOptions::default(),
        });
    }
    s.syntax_help_open = true;
    let lay = layout(&s, viewport);
    let syntax = lay.rect_of(SearchHit::SyntaxHelp).unwrap();
    let save = lay.rect_of(SearchHit::SaveQuery).unwrap();
    assert!(syntax.right < save.left);
    assert_eq!(
        lay.hit(
            (save.left + save.right) / 2.0,
            (save.top + save.bottom) / 2.0
        ),
        SearchHit::Inside,
        "blank-query save control is visibly disabled and not clickable"
    );
    assert!(lay.syntax_help.unwrap().bottom < lay.list.top);

    s.scroll = 50.0;
    let scrolled = layout(&s, viewport);
    let clipped_saved = scrolled
        .hit_entries
        .iter()
        .find(|(_, hit)| *hit == SearchHit::Saved(0))
        .map(|(rect, _)| *rect)
        .unwrap();
    assert!(clipped_saved.top >= scrolled.list.top);
    assert_eq!(
        scrolled.hit(clipped_saved.left + 4.0, clipped_saved.top + 4.0),
        SearchHit::Saved(0)
    );
}

#[test]
fn keyboard_selection_scrolls_long_saved_lists_to_the_active_row() {
    let viewport = Rect::from_size(0.0, 0.0, 400.0, 600.0);
    let mut s = SearchState::default();
    for i in 0..20 {
        s.saved_queries.push(SavedSearch {
            id: format!("saved-{i}"),
            name: format!("saved query {i}"),
            query: format!("path:课程{i}"),
            options: SearchOptions::default(),
        });
    }
    let mut lay = layout(&s, viewport);
    while s.empty_selected + 1 < s.empty_item_count() {
        assert!(s.move_empty_selection(1));
        s.keep_empty_selection_visible(lay.list.height(), lay.max_scroll());
        lay = layout(&s, viewport);
    }
    let last = lay.rect_of(SearchHit::Saved(19)).unwrap();
    assert!(last.top >= lay.list.top);
    assert!(last.bottom <= lay.list.bottom);
    assert!(s.scroll > 0.0);
}

#[test]
fn saved_queries_and_syntax_help_are_visible_in_the_empty_query_view() {
    let mut s = SearchState::default();
    s.saved_queries.push(SavedSearch {
        id: "one".into(),
        name: "待复习课程".into(),
        query: "path:课程 [状态:待复习]".into(),
        options: SearchOptions::default(),
    });
    s.add_to_history("最近查询");
    s.syntax_help_open = true;
    s.storage_message = Some(("查询已保存".into(), false));
    let lay = layout(&s, VIEW);
    let mut list = DrawList::new();
    paint(
        &mut list,
        &mut s,
        &lay,
        VIEW,
        theme::tokens().palette(false),
    );
    let painted = texts(&list);
    for expected in [
        "语法提示 F1",
        "保存查询",
        "已保存的查询 · 1",
        "待复习课程",
        "最近搜索",
        "最近查询",
        "删除",
        "查询已保存",
    ] {
        assert!(
            painted.iter().any(|text| text == expected),
            "missing {expected:?}: {painted:?}"
        );
    }
    assert!(painted.iter().any(|text| text.contains("task-todo:复习")));
    assert!(painted.iter().any(|text| text.contains("path:课程")));
    assert!(list.finish().is_ok());
}

#[test]
fn syntax_help_examples_are_accepted_by_the_core_query_parser() {
    use mochi_core::search::query::{parse_expression, OPERATORS};

    for query in [
        "path:课程 [状态:待复习] tag:数学",
        "task-todo:复习 paragraph:(矩阵 特征值)",
        "(矩阵 OR 特征值) -tag:归档",
    ] {
        parse_expression(query).unwrap();
    }
    for name in [
        "path",
        "tag",
        "task-todo",
        "paragraph",
        "OR",
        "-",
        "property_eq",
    ] {
        assert!(
            OPERATORS.iter().any(|operator| operator.name == name),
            "{name}"
        );
    }
}

#[test]
fn legacy_regex_and_phrase_modes_explain_structured_syntax_is_off() {
    for options in [
        SearchOptions {
            use_regex: true,
            ..Default::default()
        },
        SearchOptions {
            match_phrase: true,
            ..Default::default()
        },
    ] {
        let mut s = SearchState {
            options,
            syntax_help_open: true,
            ..Default::default()
        };
        let lay = layout(&s, VIEW);
        let mut list = DrawList::new();
        paint(
            &mut list,
            &mut s,
            &lay,
            VIEW,
            theme::tokens().palette(false),
        );
        assert!(texts(&list)
            .iter()
            .any(|text| { text == "结构化语法仅在普通查询模式生效" }));
    }
}

#[test]
fn preset_toggling_adds_and_removes_the_whole_group() {
    let mut s = SearchState::default();
    let exts = FILE_TYPE_PRESETS[0].2;
    s.toggle_preset(exts);
    assert!(s.preset_active(exts));
    assert_eq!(s.options.extensions.len(), 4);
    s.toggle_preset(exts);
    assert!(s.options.extensions.is_empty());
}

#[test]
fn selection_is_clamped_to_the_row_count() {
    let mut s = with_results();
    s.move_selection(100);
    assert_eq!(s.selected, 4);
    s.move_selection(-100);
    assert_eq!(s.selected, 0);
    // 结果变少时选中项跟着夹
    s.selected = 4;
    s.collapsed.insert("D:/ws/a.md".into());
    s.apply_result(result());
    assert_eq!(s.selected, 2);
}

#[test]
fn clicking_outside_the_panel_is_the_backdrop() {
    let s = with_results();
    let lay = layout(&s, VIEW);
    assert_eq!(lay.hit(5.0, 5.0), SearchHit::Backdrop);
    assert_eq!(lay.hit(600.0, lay.panel.top + 5.0), SearchHit::Inside);
}
