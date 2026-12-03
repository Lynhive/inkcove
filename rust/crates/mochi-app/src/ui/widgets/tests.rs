use super::*;
use crate::ui::draw::DrawCmd;

const VIEW: Rect = Rect {
    left: 0.0,
    top: 0.0,
    right: 1200.0,
    bottom: 800.0,
};

fn p() -> Palette {
    *theme::tokens().palette(false)
}

#[test]
fn multi_field_form_dialog_lays_out_labels_hits_each_field_and_cycles_focus() {
    let mut dialog: Dialog<u8> = Dialog::form(
        "新建链接",
        "",
        vec![
            DialogField::new("名称", TextField::new("输入显示名称").with_text("官网")),
            DialogField::new(
                "网址",
                TextField::new("https://").with_text("https://inkcove.com"),
            ),
        ],
        vec![
            DialogButton {
                label: "取消".into(),
                kind: ButtonKind::Ghost,
                action: 0,
            },
            DialogButton {
                label: "创建".into(),
                kind: ButtonKind::Primary,
                action: 1,
            },
        ],
        0,
    );

    let outer = dialog.rect(VIEW);
    assert_eq!(outer.width(), 440.0);
    let r0 = dialog.field_rect_at(VIEW, 0).unwrap();
    let r1 = dialog.field_rect_at(VIEW, 1).unwrap();
    assert!(
        r0.bottom + 20.0 <= r1.top,
        "second field leaves room for its label"
    );
    assert_eq!(
        dialog.hit(VIEW, r0.left + 8.0, r0.top + 8.0),
        DialogHit::Field(0)
    );
    assert_eq!(
        dialog.hit(VIEW, r1.left + 8.0, r1.top + 8.0),
        DialogHit::Field(1)
    );

    assert_eq!(dialog.active_field_index(), 0);
    assert!(dialog.cycle_field(false));
    assert_eq!(dialog.active_field_index(), 1);
    assert_eq!(
        dialog.focused_field().unwrap().text(),
        "https://inkcove.com"
    );
    assert!(dialog.cycle_field(true));
    assert_eq!(dialog.active_field_index(), 0);

    let mut list = DrawList::new();
    dialog.paint(&mut list, VIEW, &p());
    let carets: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Caret { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(carets.len(), 1);
    assert!(r0.contains(carets[0].left, (carets[0].top + carets[0].bottom) * 0.5));
    assert!(list.finish().is_ok());
}

#[test]
fn script_dialog_uses_semantic_code_field_in_english_locale() {
    mochi_i18n::with_locale("en", || {
        let dialog: Dialog<u8> = Dialog::prompt(
            mochi_i18n::text("app.script.edit_title"),
            "",
            TextField::localized("app.script.json_placeholder").code_multiline(),
            vec![],
            0,
        );

        assert_eq!(dialog.title, "Edit script button");
        assert!(dialog.is_multiline_editor());
        assert_eq!(
            dialog.rect(VIEW),
            crate::ui::math_editor::layout(VIEW).dialog
        );
    });
}

#[test]
fn multiline_wheel_keeps_viewport_until_the_caret_or_text_changes() {
    let mut field = TextField::new("").with_text(&"中文参数\n".repeat(80));
    let area = Rect::from_size(0., 0., 320., 200.);
    let mut list = DrawList::new();
    let p = theme::tokens().palette(false);
    field.paint_multiline(&mut list, area, true, p);
    let bottom = field.scroll_y;
    assert!(bottom > 0.);
    field.scroll_multiline(area, 160.);
    let scrolled = field.scroll_y;
    assert!(scrolled < bottom);
    field.paint_multiline(&mut list, area, true, p);
    assert_eq!(field.scroll_y, scrolled);
    field.char('新');
    field.paint_multiline(&mut list, area, true, p);
    assert!(field.scroll_y > scrolled);
}

#[test]
fn singleline_arrows_move_to_edges_and_extend_utf8_selection() {
    let mut field = TextField::new("").with_text("文件😀名称");
    field.buffer.set_cursor("文件".len(), false);
    assert_eq!(field.key(40, true, false), FieldKey::Edited);
    assert_eq!(field.buffer.cursor(), field.text().len());
    assert_eq!(field.buffer.selected_text(), "😀名称");
    assert_eq!(field.key(38, false, false), FieldKey::Edited);
    assert_eq!(field.buffer.cursor(), 0);
    assert!(!field.buffer.has_selection());
}

#[test]
fn manual_multiline_scroll_is_clamped_after_composer_grows() {
    for focused in [false, true] {
        let mut field = TextField::new("").with_text(&"Draft line\n".repeat(20));
        let small = Rect::from_size(0.0, 0.0, 400.0, 80.0);
        let mut list = DrawList::new();
        let palette = theme::tokens().palette(false);
        field.paint_multiline(&mut list, small, focused, palette);
        field.scroll_multiline(small, -1000.0);
        assert!(field.scroll_y > 0.0);
        field.paint_multiline(
            &mut list,
            Rect::from_size(0.0, 0.0, 400.0, 1000.0),
            focused,
            palette,
        );
        assert_eq!(field.scroll_y, 0.0);
    }
}

#[test]
fn multiline_arrows_keep_column_and_reach_document_boundaries() {
    let source = "abcdefgh\nx\nabcdefgh";
    let mut field = TextField::new("").with_text(source);
    let area = Rect::from_size(0.0, 0.0, 600.0, 220.0);
    field.buffer.set_cursor(6, false);
    field.multiline_key(area, 40, false, false);
    assert_eq!(field.buffer.cursor(), 10);
    field.multiline_key(area, 40, false, false);
    assert_eq!(
        field.buffer.cursor(),
        17,
        "keep the original column after a short line"
    );
    field.multiline_key(area, 40, true, false);
    assert_eq!(field.buffer.cursor(), source.len());
    assert_eq!(field.buffer.selected_text(), "gh");
    field.multiline_key(area, 36, false, true);
    assert_eq!(field.buffer.cursor(), 0);
    field.buffer.set_cursor(4, false);
    field.multiline_key(area, 38, false, false);
    assert_eq!(field.buffer.cursor(), 0);
}

#[test]
fn multiline_page_up_down_and_scrollbar_thumb_work_for_overflowing_fields() {
    let lines = (0..40)
        .map(|i| format!("line-{i:02}\n"))
        .collect::<String>();
    let mut field = TextField::new("").with_text(&lines);
    let area = Rect::from_size(10.0, 20.0, 300.0, 100.0);
    field.buffer.set_cursor(0, false);

    assert_eq!(
        field.multiline_key(area, 0x22, false, false),
        FieldKey::Edited
    );
    let after_pgdn = field.buffer.cursor();
    assert!(after_pgdn > "line-00\n".len());
    assert_eq!(
        field.multiline_key(area, 0x22, true, false),
        FieldKey::Edited
    );
    assert!(field.buffer.has_selection() && field.buffer.cursor() > after_pgdn);
    assert_eq!(
        field.multiline_key(area, 0x21, false, false),
        FieldKey::Edited
    );
    assert!(field.buffer.cursor() < lines.len());

    let mut list = DrawList::new();
    let pal = theme::tokens().palette(false);
    field.paint_multiline(&mut list, area, true, pal);
    assert!(
        list.cmds().iter().any(|cmd| matches!(
            cmd,
            DrawCmd::RoundedRectAlpha { rect, .. }
                if (rect.width() - 3.0).abs() < 0.01 && rect.right <= area.right
        )),
        "overflowing multiline field must paint right-edge scrollbar thumb"
    );
}

#[test]
fn click_selection_and_ime_caret_share_the_complete_shaped_line() {
    use super::super::measurement::{Backend, Cluster, Shape};
    use std::rc::Rc;
    struct Shaping;
    impl Backend for Shaping {
        fn shape(&self, value: &str, _: TextStyle, _: text::Emphasis) -> Option<Rc<Shape>> {
            (value == "Wi中").then(|| {
                Rc::new(Shape {
                    width: 51.0,
                    clusters: vec![
                        Cluster {
                            start: 0,
                            end: 1,
                            leading: 0.0,
                            trailing: 30.0,
                            advance: 30.0,
                        },
                        Cluster {
                            start: 1,
                            end: 2,
                            leading: 30.0,
                            trailing: 33.0,
                            advance: 3.0,
                        },
                        Cluster {
                            start: 2,
                            end: 5,
                            leading: 33.0,
                            trailing: 51.0,
                            advance: 18.0,
                        },
                    ],
                })
            })
        }
    }
    let backend: Rc<dyn Backend> = Rc::new(Shaping);
    super::super::measurement::register(backend.clone());
    let mut field = TextField::new("").with_text("Wi中");
    field.buffer.set_cursor(1, false);
    assert_eq!(field.caret_x(), 30.0);
    field.click(32.5, false);
    assert_eq!(field.buffer.cursor(), 2);
    let mut list = DrawList::new();
    let rect = Rect::from_size(100.0, 50.0, 200.0, 38.0);
    field.paint(&mut list, rect, true, &p(), FieldLook::dialog(&p()));
    let caret = list.caret_rect().unwrap();
    assert_eq!(caret.left, 100.0 + 12.0 + 33.0);
    assert_eq!(caret.height(), field.style.line_height());
    assert!(list.set_caret_visible(false));
    assert_eq!(
        list.caret_rect(),
        Some(caret),
        "IME does not jump when caret blinks"
    );
}

#[test]
fn long_menu_scrolls_and_keyboard_skips_disabled_rows() {
    let items = (0..40)
        .map(|i| MenuItem::new(format!("项目 {i}"), i).disabled(i == 1))
        .collect();
    let area = Rect::new(0.0, 0.0, 600.0, 400.0);
    let mut menu = Menu::open_at(items, 10.0, 10.0, area);
    assert!(menu.rect.bottom <= area.bottom);
    menu.move_selection(1);
    assert_eq!(menu.hover, Some(0));
    menu.move_selection(1);
    assert_eq!(menu.hover, Some(2));
    for _ in 0..35 {
        menu.move_selection(1);
    }
    let i = menu.hover.unwrap();
    let (_, r) = menu
        .item_rects()
        .into_iter()
        .find(|(index, _)| *index == i)
        .unwrap();
    assert!(r.top >= menu.rect.top);
    assert!(r.bottom <= menu.rect.bottom);
    assert_eq!(menu.hit(r.left + 1.0, r.top + 1.0), Some(i));
    assert!(menu.hit(r.left, menu.rect.bottom + 1.0).is_none());
}

#[test]
fn searchable_menu_filters_without_losing_original_actions() {
    let items = vec![
        MenuItem::new("javascript", 1u8),
        MenuItem::new("rust", 2u8),
        MenuItem::new("ruby", 3u8),
    ];
    let mut menu = Menu::open_searchable(items, 10.0, 10.0, VIEW, "搜索语言");
    menu.search.as_mut().unwrap().char('r');
    menu.search.as_mut().unwrap().char('u');
    menu.search.as_mut().unwrap().char('s');
    let rows = menu.item_rects();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, 1);
    assert_eq!(menu.hit(rows[0].1.left + 2.0, rows[0].1.top + 2.0), Some(1));
}

fn many_menu_items() -> Vec<MenuItem<usize>> {
    (0..100)
        .map(|i| MenuItem::new(format!("提供商或节点变量 {i}"), i))
        .collect()
}

#[test]
fn searchable_dropdown_fits_small_viewports_and_keeps_a_scrollable_list() {
    for (width, height) in [(360.0, 240.0), (800.0, 600.0), (1280.0, 900.0)] {
        let viewport = Rect::from_size(20.0, 30.0, width, height);
        let anchor = Rect::from_size(viewport.right - 80.0, viewport.bottom - 60.0, 72.0, 32.0);
        let mut menu =
            Menu::open_searchable_anchored(many_menu_items(), anchor, viewport, "搜索提供商");
        assert!(menu.rect.left >= viewport.left && menu.rect.top >= viewport.top);
        assert!(menu.rect.right <= viewport.right && menu.rect.bottom <= viewport.bottom);
        assert!(menu.rect.bottom <= anchor.top && menu.list_rect().height() > 0.0);
        assert!(
            menu.rect.height() <= MENU_MAX_LIST_HEIGHT + MENU_SEARCH_HEIGHT + MENU_PADDING * 2.0
        );
        assert!(menu.scrollbar_bar().is_some());
        menu.scroll_by(-100_000.0);
        let body = menu.list_rect();
        assert_eq!(menu.hit(body.left + 20.0, body.bottom - 1.0), Some(99));
    }
    for viewport in [
        Rect::from_size(10.0, 20.0, 100.0, 80.0),
        Rect::from_size(10.0, 20.0, 0.0, 0.0),
    ] {
        let menu = Menu::open_searchable(many_menu_items(), -500.0, -500.0, viewport, "搜索");
        assert!(menu.rect.left >= viewport.left && menu.rect.top >= viewport.top);
        assert!(menu.rect.right <= viewport.right && menu.rect.bottom <= viewport.bottom);
        let mut list = DrawList::new();
        menu.paint(&mut list, &p());
        assert!(list.finish().is_ok());
    }
}

#[test]
fn scrolled_rows_cannot_paint_or_receive_clicks_over_the_search_field() {
    let mut menu = Menu::open_searchable(many_menu_items(), 20.0, 20.0, VIEW, "搜索提供商");
    menu.scroll_by(-270.0);
    let search = menu.search_rect().unwrap();
    assert_eq!(menu.hit(search.left + 20.0, search.top + 10.0), None);
    let mut list = DrawList::new();
    menu.paint(&mut list, &p());
    let mut clips = vec![];
    let mut rows = 0;
    for cmd in list.cmds() {
        match cmd {
            DrawCmd::PushClip { rect } => clips.push(*rect),
            DrawCmd::PopClip => {
                clips.pop();
            }
            DrawCmd::Text { text, .. } if text.starts_with("提供商或节点变量") => {
                rows += 1;
                assert_eq!(clips.last(), Some(&menu.list_rect()));
            }
            _ => {}
        }
    }
    let visible_limit = (menu.list_rect().height()
        / crate::ui::settings_values::number("menu.itemHeight", MENU_ITEM_HEIGHT))
    .ceil() as usize
        + 1;
    assert!(
        rows > 0 && rows <= visible_limit,
        "only visible rows should be drawn"
    );
    assert!(list.finish().is_ok());
}

#[test]
fn filtering_a_scrolled_menu_resets_offset_and_empty_results_cannot_select() {
    let mut menu = Menu::open_searchable(many_menu_items(), 20.0, 20.0, VIEW, "搜索");
    menu.scroll_by(-100_000.0);
    menu.search_mut().unwrap().set_text("变量 2");
    menu.search_changed();
    assert_eq!(menu.scroll, 0.0);
    menu.move_selection(1);
    assert_eq!(menu.hover, Some(2));
    let row = menu.item_rect(2).unwrap();
    assert_eq!(menu.hit(row.left + 10.0, row.top + 10.0), Some(2));
    menu.search_mut().unwrap().set_text("没有匹配项");
    menu.search_changed();
    menu.move_selection(1);
    assert!(menu.hover.is_none());
    assert_eq!(menu.max_scroll(), 0.0);
    assert!(menu.scrollbar_bar().is_none());
    assert!(menu
        .hit(menu.rect.left + 20.0, menu.list_rect().top + 10.0)
        .is_none());
}

#[test]
fn submenu_wheel_and_keyboard_only_change_the_child() {
    let mut menu = Menu::open_at(vec![MenuItem::new("更多", 0usize)], 100.0, 100.0, VIEW);
    menu.open_searchable_submenu_at(0, 0, many_menu_items(), VIEW, "搜索");
    let child_rect = menu.submenu.as_ref().unwrap().rect;
    assert!(menu.scroll_at(child_rect.left + 20.0, child_rect.bottom - 10.0, -10_000.0));
    assert_eq!(menu.scroll, 0.0);
    assert!(menu.submenu.as_ref().unwrap().scroll > 0.0);
    assert_eq!(menu.submenu.as_ref().unwrap().hover, Some(99));
    menu.move_selection(-1);
    assert_eq!(menu.submenu.as_ref().unwrap().hover, Some(98));
    menu.search_mut().unwrap().set_text("变量 0");
    menu.search_changed();
    menu.move_selection(1);
    assert_eq!(menu.submenu.as_ref().unwrap().hover, Some(0));
    assert!(menu.search.is_none());
}

#[test]
fn menu_scrollbar_drag_reaches_last_item_without_activating_a_row() {
    let mut menu = Menu::open_searchable(many_menu_items(), 20.0, 20.0, VIEW, "搜索");
    let bar = menu.scrollbar_bar().unwrap();
    let x = bar.thumb.left + 1.0;
    let y = bar.thumb.top + 1.0;
    assert_eq!(menu.hit(x, y), None);
    assert!(menu.begin_scrollbar_drag(x, y));
    assert!(menu.is_scrollbar_dragging());
    assert!(menu.pointer_move(x, VIEW.bottom + 200.0));
    assert_eq!(menu.scroll, menu.max_scroll());
    assert!(menu.end_scrollbar_drag());
    assert!(!menu.is_scrollbar_dragging());
    let row = menu.item_rect(99).unwrap();
    assert_eq!(menu.hit(row.left + 10.0, row.bottom - 1.0), Some(99));
    menu.constrain_to_viewport(Rect::from_size(0.0, 0.0, 160.0, 180.0));
    assert!(menu.rect.right <= 160.0 && menu.rect.bottom <= 180.0);
    menu.move_selection(-1);
    let last = menu.item_rect(99).unwrap();
    assert!(last.top >= menu.list_rect().top && last.bottom <= menu.list_rect().bottom);
}

#[test]
fn submenu_stays_attached_to_its_parent_row_and_keeps_parent_visible() {
    let mut menu = Menu::open_at(
        vec![MenuItem::new("切换格式", 1u8), MenuItem::new("删除", 2u8)],
        100.0,
        100.0,
        VIEW,
    );
    let parent_row = menu.item_rect(0).unwrap();
    assert!(menu.open_submenu_at(0, 0, vec![MenuItem::new("加粗", 3u8)], VIEW));
    let child = menu.submenu.as_ref().unwrap();
    assert_eq!(child.rect.left, menu.rect.right + 4.0);
    assert_eq!(child.item_rect(0).unwrap().top, parent_row.top);
    assert_eq!(menu.hover, Some(0));
    assert!(menu
        .rect
        .contains(parent_row.left + 1.0, parent_row.top + 1.0));
    let child_row = child.item_rect(0).unwrap();
    assert_eq!(
        menu.hit_path(child_row.left + 1.0, child_row.top + 1.0),
        Some((1, 0))
    );

    let mut edge_menu = Menu::open_at(vec![MenuItem::new("父项", 1u8)], 980.0, 100.0, VIEW);
    assert!(edge_menu.open_submenu_at(0, 0, vec![MenuItem::new("子项", 2u8)], VIEW));
    assert!(edge_menu.submenu.as_ref().unwrap().rect.right <= VIEW.right);
    assert!(edge_menu.submenu.as_ref().unwrap().rect.left < edge_menu.rect.left);

    let mut searchable_parent =
        Menu::open_at(vec![MenuItem::new("图标选择", 1u8)], 100.0, 100.0, VIEW);
    assert!(searchable_parent.open_searchable_submenu_at(
        0,
        0,
        vec![MenuItem::new("Smile", 2u8)],
        VIEW,
        "搜索图标…",
    ));
    let searchable_child = searchable_parent.submenu.as_ref().unwrap();
    assert!(searchable_child.search.is_some());
    assert_eq!(
        searchable_child.rect.left,
        searchable_parent.rect.right + 4.0
    );
    assert_eq!(searchable_parent.hover, Some(0));
}

#[test]
fn beside_menu_flips_sides_and_caps_width_to_the_larger_available_gap() {
    let parent = Rect::new(100.0, 100.0, 300.0, 300.0);
    let anchor = Rect::new(110.0, 164.0, 290.0, 200.0);
    let right = Menu::open_beside(vec![MenuItem::new("子项", 1u8)], parent, anchor, VIEW);
    assert_eq!(right.rect.left, parent.right + 4.0);
    assert_eq!(right.item_rect(0).unwrap().top, anchor.top);
    assert!(right.rect.intersect(&parent).is_empty());

    let narrow_view = Rect::from_size(0.0, 0.0, 500.0, 400.0);
    let crowded_parent = Rect::new(160.0, 120.0, 390.0, 280.0);
    let crowded_anchor = Rect::new(170.0, 190.0, 380.0, 226.0);
    let flipped = Menu::open_beside(
        vec![MenuItem::new("子项", 2u8)],
        crowded_parent,
        crowded_anchor,
        narrow_view,
    );
    let left_available = crowded_parent.left - 4.0 - 8.0;
    assert!(flipped.rect.width() <= left_available);
    assert_eq!(flipped.rect.right, crowded_parent.left - 4.0);
    assert_eq!(flipped.item_rect(0).unwrap().top, crowded_anchor.top);
    assert!(flipped.rect.intersect(&crowded_parent).is_empty());
    assert!(flipped.rect.left >= narrow_view.left + 8.0);
}

#[test]
fn beside_menu_falls_back_above_or_below_when_parent_spans_the_viewport() {
    let parent = Rect::new(VIEW.left, 240.0, VIEW.right, 340.0);
    let anchor = Rect::new(100.0, 250.0, 1100.0, 286.0);
    let menus = [
        Menu::open_beside(vec![MenuItem::new("子项", 1u8)], parent, anchor, VIEW),
        Menu::open_searchable_beside(
            vec![MenuItem::new("可搜索子项", 2u8)],
            parent,
            anchor,
            VIEW,
            "搜索",
        ),
    ];

    for menu in menus {
        assert!(menu.rect.width() >= 80.0 && menu.rect.height() > 0.0);
        assert!(menu.rect.left >= VIEW.left && menu.rect.top >= VIEW.top);
        assert!(menu.rect.right <= VIEW.right && menu.rect.bottom <= VIEW.bottom);
        assert!(
            menu.rect.bottom <= parent.top - 4.0 || menu.rect.top >= parent.bottom + 4.0,
            "fallback menu must sit above or below the full parent frame"
        );
    }
    let searchable = Menu::open_searchable_beside(
        vec![MenuItem::new("可搜索子项", 2u8)],
        parent,
        anchor,
        VIEW,
        "搜索",
    );
    assert!(searchable.search.is_some());
}

#[test]
fn submenu_gap_keeps_parent_highlight_and_does_not_activate_items() {
    for x in [100.0, VIEW.right - 40.0] {
        let mut parent = Menu::open_at(vec![MenuItem::new("行操作", 0u8)], x, 100.0, VIEW);
        parent.open_submenu_at(0, 0, vec![MenuItem::new("上方插入行", 1u8)], VIEW);
        let child = parent.submenu.as_ref().unwrap().rect;
        let bridge = parent.submenu_bridge(child);
        let point = ((bridge.left + bridge.right) / 2.0, bridge.top + 10.0);
        assert!(parent.contains_tree(point.0, point.1));
        assert_eq!(parent.hit_path(point.0, point.1), None);
        parent.set_hover(point.0, point.1);
        let mut list = DrawList::new();
        parent.paint(&mut list, &p());
        let trigger = parent.item_rect(0).unwrap();
        assert!(list.cmds().iter().any(|cmd| matches!(cmd,
            DrawCmd::RoundedRect { rect, .. } if *rect == trigger
        )));
    }
}

#[test]
fn submenu_reanchors_without_overlap_when_viewport_shrinks() {
    let mut parent = Menu::open_at(vec![MenuItem::new("列操作", 0u8)], 500.0, 100.0, VIEW);
    parent.open_submenu_at(0, 0, vec![MenuItem::new("右侧插入列", 1u8)], VIEW);
    let smaller = Rect::from_size(0.0, 0.0, 650.0, 450.0);
    parent.constrain_to_viewport(smaller);
    let child = parent.submenu.as_ref().unwrap();
    assert!(child.rect.intersect(&parent.rect).is_empty());
    assert!(child.rect.right <= parent.rect.left - 4.0);
    assert_eq!(
        child.item_rect(0).unwrap().top,
        parent.item_rect(0).unwrap().top
    );
}

#[test]
fn submenu_trigger_stays_visible_after_the_parent_height_shrinks() {
    let mut parent = Menu::open_at(many_menu_items(), 100.0, 100.0, VIEW);
    parent.open_submenu_at(0, 8, vec![MenuItem::new("子项", 1usize)], VIEW);
    parent.constrain_to_viewport(Rect::from_size(0.0, 0.0, 900.0, 150.0));
    let trigger = parent.item_rect(8).unwrap();
    assert!(trigger.top >= parent.list_rect().top);
    assert!(trigger.bottom <= parent.list_rect().bottom);
    let child = parent.submenu.as_ref().unwrap();
    assert!(child.rect.intersect(&parent.rect).is_empty());
    assert!(child.rect.bottom <= 150.0);
    assert_eq!(parent.submenu_source, Some(8));
}

#[test]
fn menu_width_accounts_for_shared_icon_gutter_and_branch_arrow() {
    let label = "很长的菜单标签需要完整显示";
    let mut branch = MenuItem::new(label, 0u8);
    branch.has_submenu = true;
    let menu = Menu::open_at(
        vec![branch, MenuItem::new("图标", 1u8).icon(Icon::COPY)],
        100.0,
        100.0,
        VIEW,
    );
    let mut list = DrawList::new();
    menu.paint(&mut list, &p());
    assert!(list.cmds().iter().any(|cmd| matches!(cmd,
        DrawCmd::Text { text, .. } if text == label
    )));
}

#[test]
fn nested_submenu_close_removes_only_the_deepest_layer() {
    let mut parent = Menu::open_at(many_menu_items(), 100.0, 100.0, VIEW);
    parent.scroll_by(-100.0);
    let scroll = parent.scroll;
    let row = parent.item_rect(4).unwrap();
    assert!(row.top >= parent.list_rect().top && row.bottom <= parent.list_rect().bottom);
    assert!(parent.open_submenu_at(0, 4, many_menu_items(), VIEW));
    assert_eq!(parent.hover, Some(4));
    parent.submenu.as_deref_mut().unwrap().scroll_by(-90.0);
    let child_scroll = parent.submenu.as_ref().unwrap().scroll;
    let child_row = parent.submenu.as_ref().unwrap().item_rect(3).unwrap();
    let child_list = parent.submenu.as_ref().unwrap().list_rect();
    assert!(child_row.top >= child_list.top && child_row.bottom <= child_list.bottom);
    assert!(parent.open_submenu_at(1, 3, vec![MenuItem::new("最深", 2usize)], VIEW));
    assert_eq!(parent.submenu.as_ref().unwrap().hover, Some(3));
    let grandchild = parent.submenu.as_ref().unwrap().submenu.as_ref().unwrap();
    assert!(parent.contains_tree(parent.rect.left + 1.0, parent.rect.top + 1.0));
    assert!(parent.contains_tree(grandchild.rect.left + 1.0, grandchild.rect.top + 1.0));
    assert!(!parent.contains_tree(-10.0, -10.0));

    assert!(parent.close_deepest_submenu());
    assert!(parent.submenu.is_some());
    assert!(parent.submenu.as_ref().unwrap().submenu.is_none());
    assert_eq!(parent.hover, Some(4));
    assert_eq!(parent.scroll, scroll);
    assert_eq!(parent.submenu.as_ref().unwrap().hover, Some(3));
    assert_eq!(parent.submenu.as_ref().unwrap().scroll, child_scroll);

    assert!(parent.close_deepest_submenu());
    assert!(parent.submenu.is_none());
    assert_eq!(parent.hover, Some(4));
    assert_eq!(parent.scroll, scroll);
    assert!(!parent.close_deepest_submenu());
}

#[test]
fn markdown_note_renders_and_scrolls_without_moving_dialog_buttons() {
    let mut d: Dialog<u8> = Dialog::confirm(
        "发现新版本",
        "v1.1.0",
        Some(DialogNote::Markdown {
            source: format!(
                "## 更新日志\n\n- **桌面卡片**\n\n{}\n\n末尾内容",
                "说明段落。\n\n".repeat(100)
            ),
            scroll: 0.0,
        }),
        vec![DialogButton {
            label: "下载并安装".into(),
            kind: ButtonKind::Primary,
            action: 1,
        }],
        0,
    );
    let layout = d.markdown_layout().unwrap();
    let rendered = layout
        .selectable_text(None)
        .into_iter()
        .map(|run| run.text)
        .collect::<String>();
    assert!(rendered.contains("更新日志"));
    assert!(rendered.contains("桌面卡片"));
    assert!(rendered.contains("末尾内容"));
    assert!(!rendered.contains("##"));
    assert!(!rendered.contains("**"));
    let viewport = Rect::from_size(0.0, 0.0, 800.0, 600.0);
    let rect = d.rect(viewport);
    assert!(rect.top >= viewport.top && rect.bottom <= viewport.bottom);
    let (_, _, note, buttons, _) = d.parts(viewport);
    let note = note.unwrap();
    assert!(buttons[0].top >= note.bottom);
    assert!(buttons[0].bottom < viewport.bottom);
    d.scroll_note(viewport, note.left + 20.0, note.top + 20.0, -100_000.0);
    match d.note.as_ref().unwrap() {
        DialogNote::Markdown { scroll, .. } => {
            assert!((*scroll - (layout.height - note.height() + 24.0)).abs() < 0.1)
        }
        _ => panic!("expected Markdown"),
    }
    assert_eq!(d.parts(viewport).3, buttons);
    d.scroll_note(viewport, note.left + 20.0, note.top + 20.0, 100_000.0);
    assert!(matches!(
        d.note,
        Some(DialogNote::Markdown { scroll: 0.0, .. })
    ));
}

#[test]
fn multiline_warning_is_drawn_completely_and_pushes_buttons_down() {
    let mut d: Dialog<u8> = Dialog::confirm("冲突", "", Some("第一行".into()), vec![], 0);
    let before = d.rect(VIEW).height();
    d.note = Some("第一行\n用本地：覆盖磁盘；副本：保留两者。".into());
    assert_eq!(d.rect(VIEW).height(), before + 20.0);
    let mut list = DrawList::new();
    d.paint(&mut list, VIEW, theme::tokens().palette(false));
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { text, .. } if text == "用本地：覆盖磁盘；副本：保留两者。")
    ));
}

#[test]
fn a_dialog_is_400_wide_and_centered_with_buttons_flush_right() {
    let mut d: Dialog<u8> = Dialog::confirm(
        "删除文件",
        "是否将 “a.md” 移动到系统回收站？",
        Some("移动到系统回收站后仍可恢复。".into()),
        vec![
            DialogButton {
                label: "取消".into(),
                kind: ButtonKind::Ghost,
                action: 0,
            },
            DialogButton {
                label: "永久删除".into(),
                kind: ButtonKind::Danger,
                action: 1,
            },
            DialogButton {
                label: "移到系统回收站".into(),
                kind: ButtonKind::Primary,
                action: 2,
            },
        ],
        0,
    );
    let r = d.rect(VIEW);
    assert_eq!(r.width(), 400.0);
    assert_eq!((r.left + r.right) / 2.0, 600.0);
    let (_, _, _, buttons, _) = d.parts(VIEW);
    assert_eq!(buttons.len(), 3);
    assert_eq!(buttons[2].right, r.right - 24.0);
    assert!(buttons[0].right < buttons[1].left && buttons[1].right < buttons[2].left);
    assert_eq!(
        d.hit(VIEW, buttons[1].left + 2.0, buttons[1].top + 2.0),
        DialogHit::Button(1)
    );
    assert_eq!(d.hit(VIEW, 5.0, 5.0), DialogHit::Outside);

    let mut list = DrawList::new();
    d.paint(&mut list, VIEW, theme::tokens().palette(false));
    let p = theme::tokens().palette(false);
    assert!(list.cmds().iter().any(|c| matches!(c, DrawCmd::Text { text, color, .. } if text == "永久删除" && *color == p.danger)));
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Icon { icon, .. } if *icon == Icon::ALERT_TRIANGLE)));
    assert!(list.finish().is_ok());
}

#[test]
fn a_dialog_with_a_field_grows_when_an_error_is_shown() {
    let mut d: Dialog<u8> = Dialog::prompt(
        "新建文件",
        "",
        TextField::new("文件名（自动添加 .mc）"),
        vec![DialogButton {
            label: "创建".into(),
            kind: ButtonKind::Primary,
            action: 1,
        }],
        0,
    );
    let h = d.rect(VIEW).height();
    d.error = "文件名不能为空".into();
    assert_eq!(d.rect(VIEW).height() - h, 18.0);
    let f = d.field_rect(VIEW).unwrap();
    assert_eq!(d.hit(VIEW, f.left + 5.0, f.top + 5.0), DialogHit::Field(0));
}

#[test]
fn typing_and_backspace_round_trip() {
    let mut f = TextField::new("库名称");
    assert!(f.is_empty());
    f.char('a');
    f.char('中');
    assert_eq!(f.text(), "a中");
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_BACK;
    assert_eq!(f.key(VK_BACK.0, false, false), FieldKey::Edited);
    assert_eq!(f.text(), "a");
}

#[test]
fn control_characters_are_rejected_but_enter_and_escape_are_reported() {
    let mut f = TextField::new("");
    assert!(!f.char('\u{8}'));
    assert!(!f.char('\r'));
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    assert_eq!(f.key(VK_RETURN.0, false, false), FieldKey::Submit);
    assert_eq!(f.key(VK_ESCAPE.0, false, false), FieldKey::Cancel);
    assert_eq!(f.text(), "");
}

#[test]
fn an_empty_field_paints_its_placeholder_in_muted() {
    let mut f = TextField::new("库名称");
    let mut list = DrawList::new();
    f.paint(
        &mut list,
        Rect::new(0.0, 0.0, 200.0, 28.0),
        false,
        &p(),
        FieldLook::inline(&p()),
    );
    assert!(list.cmds().iter().any(|c| matches!(c, DrawCmd::Text { text, color, .. } if text == "库名称" && *color == p().muted)));
    assert!(list.finish().is_ok());
}

#[test]
fn text_field_backgrounds_are_semantic_surfaces() {
    let palette = p();
    let rect = Rect::new(0.0, 0.0, 240.0, 72.0);
    let mut single = TextField::new("").with_text("single line");
    let mut single_list = DrawList::new();
    single.paint(
        &mut single_list,
        rect,
        false,
        &palette,
        FieldLook::inline(&palette),
    );
    assert!(single_list.cmds().iter().any(|command| matches!(
        command,
        DrawCmd::Surface { rect: painted, color, .. }
            if *painted == rect && *color == palette.surface
    )));

    let mut multiline = TextField::new("").with_text("multiline\nfield");
    let mut multiline_list = DrawList::new();
    multiline.paint_multiline(&mut multiline_list, rect, false, &palette);
    assert!(multiline_list.cmds().iter().any(|command| matches!(
        command,
        DrawCmd::Surface { rect: painted, color, .. }
            if *painted == rect && *color == palette.background
    )));
}

#[test]
fn a_focused_field_paints_a_caret_and_an_unfocused_one_does_not() {
    let mut f = TextField::new("").with_text("abc");
    let rect = Rect::new(0.0, 0.0, 200.0, 28.0);
    let caret_cmds = |focused: bool| {
        let mut list = DrawList::new();
        let mut f = f.clone();
        f.paint(&mut list, rect, focused, &p(), FieldLook::bare());
        list.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::Caret { rect, .. } if rect.width() == 1.0))
            .count()
    };
    assert_eq!(caret_cmds(true), 1);
    assert_eq!(caret_cmds(false), 0);
    f.clear();
}

#[test]
fn painting_ime_composition_over_a_selection_does_not_panic() {
    let mut f = TextField::new("").with_text("Mochi User");
    f.select_all();
    f.buffer.set_composition("中", "中".len());

    let mut list = DrawList::new();
    f.paint(
        &mut list,
        Rect::new(0.0, 0.0, 200.0, 28.0),
        true,
        &p(),
        FieldLook::bare(),
    );

    assert!(list.finish().is_ok());
}

#[test]
fn long_text_scrolls_so_the_caret_stays_visible() {
    let mut f = TextField::new("").with_text(&"x".repeat(200));
    let mut list = DrawList::new();
    let rect = Rect::new(0.0, 0.0, 100.0, 28.0);
    f.paint(&mut list, rect, true, &p(), FieldLook::bare());
    let caret = f.caret_x();
    assert!(caret <= rect.width() && caret >= 0.0, "caret_x = {caret}");
    assert!(f.scroll_x > 0.0);
}

#[test]
fn clicking_maps_x_to_the_nearest_boundary() {
    let s = "abcd";
    let w = TextStyle::Body.advance_em('a') * TextStyle::Body.font_size();
    assert_eq!(offset_at_x(s, TextStyle::Body, 0.0), 0);
    assert_eq!(offset_at_x(s, TextStyle::Body, w * 0.75), 1);
    assert_eq!(offset_at_x(s, TextStyle::Body, w * 10.0), 4);
}

#[test]
fn a_menu_opens_at_the_pointer_and_folds_back_inside_the_viewport() {
    let items = vec![
        MenuItem::new("复制为 Mochi 链接", 1u8),
        MenuItem::new("删除", 2u8).danger().separated(),
    ];
    let m = Menu::open_at(items.clone(), 100.0, 100.0, VIEW);
    assert_eq!((m.rect.left, m.rect.top), (100.0, 100.0));
    assert!(m.rect.width() >= super::super::popup_menu::MENU_MIN_WIDTH);

    let m = Menu::open_at(items, 1190.0, 790.0, VIEW);
    assert!(m.rect.right <= VIEW.right);
    assert!(m.rect.bottom <= VIEW.bottom);
}

#[test]
fn dropdown_stays_attached_to_its_control_and_scrolls_when_space_is_limited() {
    let items = (0..40)
        .map(|i| MenuItem::new(format!("助手 {i}"), i))
        .collect();
    let anchor = Rect::new(900.0, 680.0, 1120.0, 716.0);
    let mut menu = Menu::open_anchored(items, anchor, VIEW);
    assert_eq!(menu.rect.bottom, anchor.top - 4.0);
    assert!(menu.rect.top >= VIEW.top + 8.0);
    assert!(menu.rect.right <= VIEW.right - 8.0);
    let first = menu.hit(menu.rect.left + 30.0, menu.rect.top + MENU_PADDING + 10.0);
    assert_eq!(first, Some(0));
    menu.scroll_by(-10000.0);
    let last = menu.hit(
        menu.rect.left + 30.0,
        menu.rect.bottom - MENU_PADDING - 10.0,
    );
    assert_eq!(last, Some(39));
    let small = Menu::open_anchored(
        vec![MenuItem::new("挂载文档", 0)],
        Rect::new(20.0, 20.0, 240.0, 56.0),
        VIEW,
    );
    assert_eq!(small.rect.top, 60.0);
}

#[test]
fn menu_hit_testing_skips_the_separator_and_disabled_items() {
    let items = vec![
        MenuItem::new("一", 1u8),
        MenuItem::new("二", 2u8).separated(),
        MenuItem::new("三", 3u8).disabled(true),
    ];
    let m = Menu::open_at(items, 0.0, 0.0, VIEW);
    let top = m.rect.top;
    let first_mid = top + MENU_PADDING + MENU_ITEM_HEIGHT / 2.0;
    assert_eq!(m.hit(50.0, first_mid), Some(0));
    assert_eq!(
        m.hit(50.0, top + MENU_PADDING + MENU_ITEM_HEIGHT + 2.0),
        None
    );
    assert_eq!(
        m.hit(
            50.0,
            top + MENU_PADDING + MENU_ITEM_HEIGHT + MENU_SEPARATOR_HEIGHT + 2.0
        ),
        Some(1)
    );
    let third = top + MENU_PADDING + MENU_ITEM_HEIGHT * 2.0 + MENU_SEPARATOR_HEIGHT + 2.0;
    assert_eq!(m.hit(50.0, third), None, "禁用项不可点");
}

#[test]
fn a_danger_item_is_painted_in_the_danger_color() {
    let items = vec![MenuItem::new("删除", 1u8).danger()];
    let m = Menu::open_at(items, 0.0, 0.0, VIEW);
    let mut list = DrawList::new();
    m.paint(&mut list, &p());
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { text, color, .. } if text == "删除" && *color == p().danger)
    ));
}

#[test]
fn dialog_wraps_many_buttons_onto_multiple_rows_inside_bounds() {
    let labels = [
        "取消",
        "空白",
        "产品开发",
        "项目管理",
        "内容策划",
        "绑定本地文件夹",
    ];
    let mut dialog: Dialog<usize> = Dialog::prompt(
        "选择多维表格模板",
        "挑选预设数据源或空白表",
        TextField::new("名称"),
        labels
            .iter()
            .enumerate()
            .map(|(i, &label)| DialogButton {
                label: label.into(),
                kind: if i == 1 {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Ghost
                },
                action: i,
            })
            .collect(),
        99,
    );
    dialog.note = Some("说明文本".into());
    let outer = dialog.rect(VIEW);
    let (_, _, _, buttons, _) = dialog.parts(VIEW);
    assert_eq!(buttons.len(), labels.len());
    for (idx, br) in buttons.iter().enumerate() {
        assert!(
            br.left >= outer.left + DIALOG_PADDING - 0.5
                && br.right <= outer.right - DIALOG_PADDING + 0.5
                && br.bottom <= outer.bottom - DIALOG_PADDING + 0.5,
            "button {idx} ({br:?}) overflowed dialog rect ({outer:?})"
        );
        let cx = (br.left + br.right) * 0.5;
        let cy = (br.top + br.bottom) * 0.5;
        assert_eq!(dialog.hit(VIEW, cx, cy), DialogHit::Button(idx));
    }
}

#[test]
fn multiline_dialog_field_scrollbar_drags_and_preserves_scroll_when_focused() {
    let source = (0..80)
        .map(|i| format!("<div>第 {i} 行内嵌 HTML 源码测试内容</div>"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut dialog: Dialog<u8> = Dialog::prompt(
        "编辑内嵌 HTML 源码",
        "支持标准 HTML 与内联 CSS 卡片",
        TextField::new("HTML").with_text(&source).code_multiline(),
        vec![DialogButton {
            label: "保存".into(),
            kind: ButtonKind::Primary,
            action: 1,
        }],
        0,
    );
    let field_rect = dialog.field_rect(VIEW).unwrap();
    dialog.field.as_mut().unwrap().buffer.set_cursor(0, false);
    let mut list = DrawList::new();
    dialog.paint(&mut list, VIEW, &p());
    assert_eq!(
        dialog.field.as_ref().unwrap().multiline_scroll_offset(),
        0.0
    );

    let bar = dialog
        .field
        .as_ref()
        .unwrap()
        .multiline_scrollbar_bar(field_rect)
        .expect("overflowing multiline field should expose scrollbar");
    let gx = (bar.thumb.left + bar.thumb.right) * 0.5;
    let gy = bar.thumb.top + 4.0;
    assert!(dialog.multiline_scrollbar_hit(VIEW, gx, gy));
    assert!(dialog.set_hover(VIEW, gx, gy));

    let field = dialog.field.as_mut().unwrap();
    assert!(field.multiline_scrollbar_begin(field_rect, gx, gy));
    assert!(field.multiline_scrollbar_dragging());
    assert!(field.multiline_scrollbar_drag(field_rect, gx, field_rect.bottom + 200.0));
    assert!((field.multiline_scroll_offset() - bar.max).abs() < 0.5);
    assert_eq!(
        field.buffer.cursor(),
        0,
        "dragging scrollbar must not move text caret"
    );

    // 即使光标仍在第 1 行且处于聚焦重绘，手动拖动的滚动位置也不能被拉回顶部。
    let mut list2 = DrawList::new();
    dialog.paint(&mut list2, VIEW, &p());
    assert!(
        (dialog.field.as_ref().unwrap().multiline_scroll_offset() - bar.max).abs() < 0.5,
        "focused repaint snapped scroll back to caret"
    );

    assert!(dialog.end_scrollbar_drag());
    assert!(!dialog
        .field
        .as_ref()
        .unwrap()
        .multiline_scrollbar_dragging());
}
