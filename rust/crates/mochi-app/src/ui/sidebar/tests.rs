use super::*;
use crate::ui::draw::DrawCmd;
#[path = "tests/sidebar_performance_tests.rs"]
mod performance;

#[test]
fn color_area_spans_the_row_or_starts_at_the_indentation() {
    use mochi_core::app_settings::SettingValue;
    let row = Rect::new(10.0, 0.0, 300.0, 28.0);
    crate::ui::settings_values::reset();
    assert_eq!(color_area(row, 3), row);
    crate::ui::settings_values::override_for_preview(&[(
        "sidebar.colorAreaWidth",
        SettingValue::Text("indent".into()),
    )]);
    let indented = color_area(row, 3);
    assert_eq!(indented.right, row.right);
    assert!(indented.left > color_area(row, 1).left);
    assert!(color_area(row, 0).left < row.left + indent());
    crate::ui::settings_values::reset();
}

fn row(name: &str, depth: usize, is_dir: bool, expanded: bool) -> Row {
    Row {
        name: name.to_owned(),
        path: PathBuf::from(name),
        depth,
        is_dir,
        is_mapped_folder: false,
        expanded,
        has_children: is_dir,
    }
}

fn tree() -> Vec<Row> {
    vec![
        row("网络", 0, true, true),
        row("TCP.md", 1, false, false),
        row("UDP.md", 1, false, false),
        row("操作系统.md", 0, false, false),
        row("索引.md", 0, false, false),
    ]
}

const AREA: Rect = Rect {
    left: 220.0,
    top: 32.0,
    right: 480.0,
    bottom: 800.0,
};

fn model<'a>(
    rows: &'a [Row],
    search: &'a TextField,
    editing: Option<&'a Editing>,
) -> SidebarModel<'a> {
    SidebarModel {
        icons: None,
        title: "计算机通识",
        rows,
        child_counts: None,
        pending_child_counts: None,
        loading_paths: Vec::new(),
        active_path: None,
        selected_row: None,
        hover_row: None,
        action_hover: None,
        search,
        search_focused: false,
        all_expanded: false,
        editing,
        drop_indicator: None,
    }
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

fn tree_icon_list(custom: Option<&str>, fallback: Icon) -> DrawList {
    let mut list = DrawList::default();
    paint_tree_icon(
        &mut list,
        Rect::from_size(20.0, 30.0, 16.0, 28.0),
        custom,
        fallback,
        16.0,
        0xff000000,
    );
    assert!(list.finish().is_ok());
    list
}

#[test]
fn tree_icons_render_known_ids_fall_back_and_clip_legacy_graphemes() {
    let known = tree_icon_list(Some("FluentAirplane"), Icon::FOLDER);
    assert!(known
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Icon { icon, .. } if icon.0 == "FluentAirplane")));
    assert!(texts(&known).is_empty());

    let unknown = tree_icon_list(Some("PhosphorFutureTestTube"), Icon::FOLDER_OPEN);
    assert!(unknown.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Icon {
            icon: Icon::FOLDER_OPEN,
            ..
        }
    )));
    assert!(texts(&unknown).is_empty());

    for glyph in ["📚", "👩‍💻"] {
        let rendered = tree_icon_list(Some(glyph), Icon::FILE);
        let clip = Rect::from_size(20.0, 30.0, 16.0, 28.0);
        assert!(matches!(
            rendered.cmds().first(),
            Some(DrawCmd::PushClip { rect }) if *rect == clip
        ));
        assert!(rendered
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == glyph)));
        assert!(matches!(rendered.cmds().last(), Some(DrawCmd::PopClip)));
    }

    for unsupported in [" ", "\t", "\u{200d}", "future folder icon"] {
        let rendered = tree_icon_list(Some(unsupported), Icon::FILE);
        assert!(rendered.cmds().iter().any(|cmd| matches!(
            cmd,
            DrawCmd::Icon {
                icon: Icon::FILE,
                ..
            }
        )));
        assert!(texts(&rendered).is_empty());
    }
}

#[test]
fn inline_editor_geometry_tracks_hidden_icons_and_retains_offscreen_position() {
    let rows = tree();
    let search = TextField::new("");
    let edit = Editing::new(EditKind::Rename { row: 1 }, "TCP.md");
    let model = model(&rows, &search, Some(&edit));
    let shown = layout_with_icons(&model, AREA, 0.0, true);
    let hidden = layout_with_icons(&model, AREA, 0.0, false);
    assert!(
        (shown.editor_text_left().unwrap()
            - hidden.editor_text_left().unwrap()
            - icon_size()
            - content_gap())
        .abs()
            < 0.01
    );
    assert_eq!(
        hidden.editor_text_left(),
        hidden.editor_field_rect().map(|rect| rect.left + 4.0)
    );
    let scrolled = layout_with_icons(&model, AREA, 1000.0, false);
    assert!(scrolled.editor_row_rect().is_some());
    assert!(
        scrolled.rect_of(SidebarHit::Editor).is_none(),
        "an offscreen editor cannot capture header clicks"
    );
}

#[test]
fn partially_scrolled_tree_row_cannot_capture_header_clicks() {
    let rows = tree();
    let search = TextField::new("");
    let lay = layout(&model(&rows, &search, None), AREA, 20.0);
    let top = lay.rect_of(SidebarHit::Row(0)).unwrap();
    assert!(top.top < lay.content.top);
    assert!(!matches!(
        lay.hit(top.left + 90.0, lay.content.top - 1.0),
        Some(SidebarHit::Row(_) | SidebarHit::RowChevron(_))
    ));
}

#[test]
fn rows_are_34_tall_with_a_3px_gap_below_the_97px_header() {
    let rows = tree();
    let search = TextField::new("");
    let lay = layout(&model(&rows, &search, None), AREA, 0.0);
    let r0 = lay.rect_of(SidebarHit::Row(0)).unwrap();
    let r1 = lay.rect_of(SidebarHit::Row(1)).unwrap();
    assert_eq!(r0.top, AREA.top + HEADER_HEIGHT);
    assert_eq!(HEADER_HEIGHT, 97.0);
    assert_eq!(r0.height(), 34.0);
    assert_eq!(r1.top - r0.bottom, 3.0);
    // mx-2
    assert_eq!(r0.left, AREA.left + 8.0);
    assert_eq!(r0.right, AREA.right - 8.0);
}

#[test]
fn hidden_tree_header_controls_leave_rows_visible_and_disable_hidden_search() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};

    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            crate::ui::settings_values::reset();
        }
    }

    let _reset = Reset;
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    for key in [
        "sidebar.top.treeTitle",
        "sidebar.top.treeRefresh",
        "sidebar.top.treeExpand",
        "sidebar.top.treeSearch",
    ] {
        settings.write(
            app_settings::descriptor(key).unwrap(),
            &SettingValue::Bool(false),
        );
    }
    crate::ui::settings_values::load(&settings);

    let rows = tree();
    let search = TextField::new("搜索").with_text("does-not-match");
    let lay = layout(&model(&rows, &search, None), AREA, 0.0);
    for hit in [
        SidebarHit::Title,
        SidebarHit::Refresh,
        SidebarHit::ExpandAll,
        SidebarHit::Search,
    ] {
        assert!(lay.rect_of(hit).is_none());
    }
    assert_eq!(lay.content.top, AREA.top);
    assert_eq!(
        lay.rows.len(),
        rows.len(),
        "hidden search must not filter rows"
    );
    assert!(lay.rect_of(SidebarHit::Row(0)).is_some());
}

#[test]
fn the_chevron_hit_zone_is_indented_by_level_and_only_exists_for_expandable_rows() {
    let rows = tree();
    let search = TextField::new("");
    let lay = layout(&model(&rows, &search, None), AREA, 0.0);
    let c0 = lay.rect_of(SidebarHit::RowChevron(0)).unwrap();
    assert_eq!(c0.left, AREA.left + 8.0 + 8.0);
    assert_eq!(c0.width(), 16.0);
    assert!(
        lay.rect_of(SidebarHit::RowChevron(1)).is_none(),
        "文件没有 chevron"
    );
    // 点击折叠箭头区域应命中 RowChevron
    assert_eq!(
        lay.hit(c0.left + 4.0, c0.top + 4.0),
        Some(SidebarHit::RowChevron(0))
    );
    assert_eq!(
        lay.hit(c0.right + 40.0, c0.top + 4.0),
        Some(SidebarHit::Row(0))
    );
}

#[test]
fn file_extensions_are_hidden_but_directory_names_are_kept_whole() {
    assert_eq!(display_name(&row("TCP.md", 0, false, false)), "TCP");
    assert_eq!(display_name(&row("v1.2", 0, true, false)), "v1.2");
    assert_eq!(
        display_name(&row(".gitignore", 0, false, false)),
        ".gitignore",
        "点开头不算扩展名"
    );
}

#[test]
fn tree_hidden_patterns_cover_internal_backups_and_literal_unicode_names() {
    assert!(wildcard_matches(
        "*.blocks-backup",
        "墨池-食用说明.mc.blocks-backup"
    ));
    assert!(wildcard_matches("*.backup", "草稿.md.backup"));
    assert!(wildcard_matches("图片", "图片"));
    assert!(!wildcard_matches("*.blocks-backup", "墨池-食用说明.mc"));
    assert!(!wildcard_matches("assets", "my-assets"));
    assert!(wildcard_matches("*.documents", "资料表.documents"));
}

#[test]
fn table_temporary_document_folders_are_hidden_with_the_default_rules() {
    let rows = vec![
        row("资料表.documents", 0, true, true),
        row("临时内容.md", 1, false, false),
        row("资料表.mcb", 0, false, false),
    ];
    assert_eq!(visible_rows(&rows, ""), vec![2]);
}

#[test]
fn the_active_file_is_bold_on_a_muted_surface_and_the_header_paints_its_tools() {
    let rows = tree();
    let search = TextField::new("搜索文件...");
    let mut m = model(&rows, &search, None);
    m.active_path = Some(Path::new("TCP.md"));
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &m, &lay, &p);

    let active_rect = lay.rect_of(SidebarHit::Row(1)).unwrap();
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::Rect { rect, color } | DrawCmd::RoundedRect { rect, color, .. }
            if *rect == active_rect && *color == p.surface_muted
    )));
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { text, emphasis: Emphasis::Bold, .. } if text == "TCP")
    ));
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { text, emphasis: Emphasis::None, .. } if text == "UDP")
    ));
    let t = texts(&list);
    assert!(t.contains(&"计算机通识".to_owned()));
    assert!(t.contains(&"搜索文件...".to_owned()), "{t:?}");
    let icons: Vec<Icon> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Icon { icon, .. } => Some(*icon),
            _ => None,
        })
        .collect();
    assert!(
        icons.contains(&Icon::ROTATE_CW)
            && icons.contains(&Icon::CHEVRONS_DOWN_UP)
            && icons.contains(&Icon::SEARCH)
    );
    assert!(
        icons.contains(&Icon::FOLDER_OPEN),
        "展开的目录用 FolderOpen"
    );
    assert!(list.finish().is_ok());
}

#[test]
fn folder_child_counts_are_visible_without_hovering_the_row() {
    let rows = tree();
    let search = TextField::new("");
    let mut m = model(&rows, &search, None);
    let counts = std::collections::HashMap::from([(PathBuf::from("网络"), 3)]);
    m.child_counts = Some(&counts);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &m, &lay, &p);
    assert!(texts(&list).contains(&"3".to_owned()));
}

#[test]
fn guide_lines_are_drawn_for_nested_rows_only() {
    let rows = tree();
    let search = TextField::new("");
    let m = model(&rows, &search, None);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &m, &lay, &p);
    let r1 = lay.rect_of(SidebarHit::Row(1)).unwrap();
    let branch_x = r1.left + 8.0 + INDENT - INDENT / 2.0;
    // TCP 还有下一个同级 UDP：竖线通到底
    assert!(list.cmds().iter().any(|c| matches!(c, DrawCmd::Rect { rect, color } if *color == p.border && rect.left == branch_x && rect.top == r1.top && rect.bottom == r1.bottom)));
    let r2 = lay.rect_of(SidebarHit::Row(2)).unwrap();
    let mid = (r2.top + r2.bottom) / 2.0;
    // UDP 是最后一个：竖线只到一半
    assert!(list.cmds().iter().any(|c| matches!(c, DrawCmd::Rect { rect, color } if *color == p.border && rect.left == branch_x && rect.top == r2.top && rect.bottom == mid)));
}

#[test]
fn searching_keeps_matching_files_and_directories_with_a_matching_direct_child() {
    let rows = tree();
    assert_eq!(
        visible_rows(&rows, "tcp"),
        vec![0, 1],
        "网络 因为直接子项 TCP 匹配而保留"
    );
    assert_eq!(visible_rows(&rows, "索引"), vec![4]);
    assert_eq!(visible_rows(&rows, ""), vec![0, 1, 2, 3, 4]);
}

#[test]
fn searching_nested_documents_preserves_the_ancestor_chain_for_painting() {
    let rows = vec![
        row("知识库", 0, true, true),
        row("学习", 1, true, true),
        row("网络", 2, true, true),
        row("TCP.md", 3, false, false),
        row("UDP.md", 3, false, false),
        row("其他", 1, true, true),
        row("笔记.md", 2, false, false),
    ];
    assert_eq!(visible_rows(&rows, "tcp"), vec![0, 1, 2, 3]);
    let search = TextField::new("").with_text("tcp");
    let m = model(&rows, &search, None);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    paint(&mut list, AREA, &m, &lay, theme::tokens().palette(false));
    assert!(lay.rect_of(SidebarHit::Row(3)).is_some());
    assert!(lay.rect_of(SidebarHit::Row(4)).is_none());
    assert!(!list.is_empty());
}

#[test]
fn the_search_clear_button_appears_only_with_text() {
    let rows = tree();
    let empty = TextField::new("搜索文件...");
    assert!(layout(&model(&rows, &empty, None), AREA, 0.0)
        .rect_of(SidebarHit::SearchClear)
        .is_none());
    let typed = TextField::new("").with_text("tcp");
    assert!(layout(&model(&rows, &typed, None), AREA, 0.0)
        .rect_of(SidebarHit::SearchClear)
        .is_some());
}

#[test]
fn a_new_file_editor_appears_right_after_its_parent_directory_one_level_deeper() {
    let rows = tree();
    let search = TextField::new("");
    let e = Editing::new(
        EditKind::NewFile {
            parent: PathBuf::from("网络"),
        },
        "",
    );
    let lay = layout(&model(&rows, &search, Some(&e)), AREA, 0.0);
    let dir = lay.rect_of(SidebarHit::Row(0)).unwrap();
    let editor = lay.rect_of(SidebarHit::Editor).unwrap();
    assert_eq!(editor.top, dir.bottom + ROW_GAP);
    // 后续行整体下移一行
    let tcp = lay.rect_of(SidebarHit::Row(1)).unwrap();
    assert_eq!(tcp.top, editor.bottom + ROW_GAP);
    assert_eq!(lay.editor_rect.unwrap().1, 1, "层级 = 父目录 + 1");
}

#[test]
fn a_root_level_new_folder_editor_sits_at_the_very_top() {
    let rows = tree();
    let search = TextField::new("");
    let e = Editing::new(
        EditKind::NewFolder {
            parent: PathBuf::new(),
        },
        "",
    );
    let lay = layout(&model(&rows, &search, Some(&e)), AREA, 0.0);
    let editor = lay.rect_of(SidebarHit::Editor).unwrap();
    assert_eq!(editor.top, AREA.top + HEADER_HEIGHT);
    assert_eq!(
        lay.rect_of(SidebarHit::Row(0)).unwrap().top,
        editor.bottom + ROW_GAP
    );
}

#[test]
fn renaming_replaces_the_row_with_the_editor_and_preselects_the_stem() {
    let rows = tree();
    let search = TextField::new("");
    let e = Editing::new(EditKind::Rename { row: 1 }, "TCP.md");
    assert_eq!(e.field.buffer.selection(), (0, 3), "只选中扩展名之前的部分");
    let lay = layout(&model(&rows, &search, Some(&e)), AREA, 0.0);
    assert!(lay.rect_of(SidebarHit::Row(1)).is_none());
    let editor = lay.rect_of(SidebarHit::Editor).unwrap();
    assert_eq!(
        editor.top,
        lay.rect_of(SidebarHit::Row(0)).unwrap().bottom + ROW_GAP
    );
}

#[test]
fn document_names_respect_the_mode_and_explicit_extensions() {
    crate::ui::settings_values::reset();
    assert_eq!(finalize_name("笔记", false), Ok("笔记.md".to_owned()));
    assert_eq!(
        finalize_name_with_extension("笔记", false, ".mc"),
        Ok("笔记.mc".to_owned())
    );
    assert_eq!(finalize_name("笔记.md", false), Ok("笔记.md".to_owned()));
    assert_eq!(finalize_name("笔记.mc", false), Ok("笔记.mc".to_owned()));
    assert_eq!(finalize_name("数据.mcb", false), Ok("数据.mcb".to_owned()));
    assert_eq!(
        finalize_name_with_extension("无扩展名文件", false, ""),
        Ok("无扩展名文件".to_owned())
    );
    assert_eq!(finalize_name("文件夹", true), Ok("文件夹".to_owned()));
    assert_eq!(
        finalize_name("2026.11 周报", false),
        Ok("2026.11 周报.md".to_owned())
    );
    assert_eq!(finalize_name("v1.5", false), Ok("v1.5.md".to_owned()));
    assert_eq!(
        finalize_name("3.14 笔记", false),
        Ok("3.14 笔记.md".to_owned())
    );
    assert_eq!(
        finalize_name_with_extension("GitHub", false, ".link.json"),
        Ok("GitHub.link.json".to_owned())
    );
    assert_eq!(
        finalize_name_with_extension("GitHub.link.json", false, ".link.json"),
        Ok("GitHub.link.json".to_owned())
    );
    let link_edit = Editing::new(EditKind::Rename { row: 0 }, "GitHub.link.json");
    assert_eq!(link_edit.field.buffer.selection(), (0, 6));
    assert_eq!(finalize_name("  ", false), Err("名称不能为空"));
    assert_eq!(finalize_name("a/b", false), Err("名称包含非法字符"));
}

#[test]
fn rows_scrolled_out_of_the_content_area_are_not_hittable_and_blank_space_is() {
    let rows = tree();
    let search = TextField::new("");
    let short = Rect::new(220.0, 32.0, 480.0, 32.0 + HEADER_HEIGHT + 60.0);
    let lay = layout(&model(&rows, &search, None), short, 0.0);
    assert!(lay.rect_of(SidebarHit::Row(3)).is_none());
    assert!(lay.max_scroll() > 0.0);
    let tall = layout(&model(&rows, &search, None), AREA, 0.0);
    assert_eq!(tall.hit(300.0, 700.0), Some(SidebarHit::Blank));
    // 标题行在 p-3 之后：32 + 12 .. 32 + 34
    assert_eq!(tall.hit(300.0, 50.0), Some(SidebarHit::Title));
    assert_eq!(tall.hit(300.0, 40.0), None, "p-3 的内边距不属于任何控件");
}

#[test]
fn a_zero_sized_panel_paints_nothing() {
    let rows = tree();
    let search = TextField::new("");
    let m = model(&rows, &search, None);
    let lay = layout(&m, Rect::ZERO, 0.0);
    let mut list = DrawList::new();
    paint(
        &mut list,
        Rect::ZERO,
        &m,
        &lay,
        theme::tokens().palette(false),
    );
    assert!(list.is_empty());
}

#[test]
fn search_matches_are_marked_inside_the_name() {
    let rows = tree();
    let search = TextField::new("").with_text("tc");
    let m = model(&rows, &search, None);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &m, &lay, &p);
    let mark = theme::mix(p.accent, p.surface, 0.20);
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Rect { color, .. } | DrawCmd::RoundedRect { color, .. } if *color == mark)));
    // 名字被切成「TC」+「P」两段画
    let t = texts(&list);
    assert!(
        t.contains(&"TC".to_owned()) && t.contains(&"P".to_owned()),
        "{t:?}"
    );
}
