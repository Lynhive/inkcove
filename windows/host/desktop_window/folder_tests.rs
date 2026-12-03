use super::*;
use mochi_core::desktop_cards::{Module, RowMeta};

#[test]
fn folder_selection_supports_ranges_and_individual_toggles() {
    let (_, mut view, _) = fixture(480, false, true);
    folder::select(&mut view, None, "entry-2", false, false);
    folder::select(&mut view, Some("entry-2"), "entry-5", false, true);
    assert_eq!(view.folder_selected.len(), 4);
    folder::select(&mut view, None, "entry-3", true, false);
    assert_eq!(view.folder_selected.len(), 3);
    assert!(!view.folder_selected.contains("entry-3"));
    folder::select(&mut view, None, "entry-8", false, false);
    assert_eq!(
        view.folder_selected.iter().cloned().collect::<Vec<_>>(),
        vec!["entry-8"]
    );
}

#[test]
fn folder_stacks_collapse_without_losing_rows_and_capsules_hide_file_hits() {
    let (mut spec, mut view, area) = fixture(480, false, true);
    for row in &mut view.rows {
        row.meta.group = "文档".into();
    }
    assert!(painting::controls(&spec, &view, area, 0)
        .iter()
        .any(|(_, h)| matches!(h, Hit::FolderGroup(..))));
    view.collapsed.insert("folder-group:文档".into());
    assert_eq!(view.rows.len(), 18);
    assert!(!painting::controls(&spec, &view, area, 0)
        .iter()
        .any(|(_, h)| matches!(h, Hit::Row(..))));
    view.collapsed.clear();
    assert!(painting::controls(&spec, &view, area, 0)
        .iter()
        .any(|(_, h)| matches!(h, Hit::Row(..))));
    spec.appearance.capsule = true;
    let hits = painting::controls(&spec, &view, Rect::from_size(0.0, 0.0, 480.0, 44.0), 0);
    assert!(hits.iter().any(|(_, h)| *h == Hit::Capsule));
    assert!(!hits
        .iter()
        .any(|(_, h)| matches!(h, Hit::Row(..) | Hit::Page(..) | Hit::FolderCommand(..))));
}

fn fixture(width: u32, dark: bool, grid: bool) -> (Spec, View, Rect) {
    let spec = Spec {
        appearance: mochi_core::desktop_cards::Appearance {
            background_color: None,
            ..Default::default()
        },
        id: "folder-review".into(),
        title: "项目资料".into(),
        x: 0,
        y: 0,
        width,
        height: 480,
        locked: false,
        dark,
        embedded: false,
    };
    let mut view = View {
        module: Some(Module::Folder),
        page_id: "folder-page".into(),
        tabs: vec![("folder-page".into(), "文件夹映射".into())],
        subtitle: "已显示 18 项 · D:\\资料\\项目文档".into(),
        ..Default::default()
    };
    view.presentation.grid = grid;
    view.presentation.columns = 3;
    view.rows = (0..18)
        .map(|index| Row {
            id: format!("entry-{index}"),
            title: if index == 0 {
                "参考资料".into()
            } else {
                format!("项目记录 {index}.md")
            },
            detail: "修改于 2026-09-26".into(),
            meta: RowMeta {
                directory: index == 0,
                icon: if index == 0 {
                    "folder".into()
                } else {
                    "file".into()
                },
                ..Default::default()
            },
            ..Default::default()
        })
        .collect();
    (spec, view, Rect::from_size(0.0, 0.0, width as f32, 480.0))
}

#[test]
fn folder_directory_still_opens_when_imported_presentation_expands_libraries() {
    let (spec, mut view, area) = fixture(480, false, false);
    view.presentation.expand_libraries = true;
    let controls = painting::controls(&spec, &view, area, 0);
    assert!(controls
        .iter()
        .any(|(_, hit)| *hit == Hit::Row("entry-0".into(), false)));
    assert!(!controls
        .iter()
        .any(|(_, hit)| matches!(hit, Hit::Folder(_))));
}

#[test]
fn folder_shift_selection_keeps_its_anchor_across_repeated_and_ctrl_ranges() {
    let (_, mut view, _) = fixture(480, false, true);
    folder::select(&mut view, None, "entry-2", false, false);
    folder::select(&mut view, Some("entry-2"), "entry-5", false, true);
    folder::select(&mut view, Some("entry-2"), "entry-8", false, true);
    assert_eq!(view.folder_selected.len(), 7);
    assert!(view.folder_selected.contains("entry-2"));
    assert!(view.folder_selected.contains("entry-8"));

    folder::select(&mut view, Some("entry-2"), "entry-10", true, true);
    assert_eq!(view.folder_selected.len(), 9);
    assert!(view.folder_selected.contains("entry-10"));
    folder::select(&mut view, None, "entry-5", true, false);
    assert!(!view.folder_selected.contains("entry-5"));
    assert!(view.folder_selected.contains("entry-4"));
}

#[test]
fn folder_group_heading_is_a_collapse_hit_separate_from_file_rows() {
    let (spec, mut view, area) = fixture(480, false, true);
    for row in &mut view.rows {
        row.meta.group = "文档".into();
    }
    let hits = painting::controls(&spec, &view, area, 0);
    let heading = hits
        .iter()
        .find(|(_, hit)| matches!(hit, Hit::FolderGroup(_)))
        .unwrap();
    assert_eq!(heading.1, Hit::FolderGroup("folder-group:文档".into()));
    assert!(hits
        .iter()
        .filter(|(_, hit)| matches!(hit, Hit::Row(..)))
        .all(|(rect, _)| rect.intersect(&heading.0).is_empty()));
}

#[test]
fn folder_status_header_does_not_activate_rows_and_scrolling_reaches_last_entry() {
    for grid in [true, false] {
        for width in [280, 480] {
            let (spec, view, area) = fixture(width, false, grid);
            let header = painting::content_rect(&spec, &view, area);
            let controls = painting::controls(&spec, &view, area, 0);
            for (rect, hit) in controls
                .iter()
                .filter(|(_, hit)| matches!(hit, Hit::Row(..)))
            {
                assert!(
                    rect.top >= header.top + 32.0,
                    "{hit:?} overlaps folder status"
                );
                assert!(rect.left >= header.left && rect.right <= header.right);
            }
            let max = painting::scroll_max(&spec, &view, area);
            assert!(max > 0);
            let controls = painting::controls(&spec, &view, area, max);
            assert!(controls
                .iter()
                .any(|(_, hit)| *hit == Hit::Row("entry-17".into(), false)));
        }
    }
}

#[test]
fn utility_subtitles_reserve_matching_header_and_row_hit_geometry() {
    // 搜索卡：顶部挂载原生搜索输入栏（42px）+ 副标题栏（22px），搜索结果行严格位于其下方。
    {
        let (spec, mut view, area) = fixture(360, false, false);
        view.module = Some(Module::Search);
        view.subtitle = "实时来源 · 更新状态 · 3 项".into();
        let header = painting::content_rect(&spec, &view, area);
        let body = painting::scroll_body(&spec, &view, area);
        assert_eq!(body.top, header.top + 64.0);
        let top_chrome = Rect::from_size(header.left, header.top, header.width(), 60.0);

        let row_hits = painting::controls(&spec, &view, area, 0)
            .into_iter()
            .filter(|(_, hit)| matches!(hit, Hit::Row(..)))
            .collect::<Vec<_>>();
        assert!(!row_hits.is_empty());
        assert!(row_hits.iter().all(|(rect, _)| rect.top >= body.top));
        assert!(row_hits
            .iter()
            .all(|(rect, _)| rect.intersect(&top_chrome).is_empty()));
    }
}
