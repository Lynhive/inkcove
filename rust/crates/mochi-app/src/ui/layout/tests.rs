use super::*;

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn a_fixed_child_keeps_its_size_and_the_grow_child_takes_the_rest() {
    let mut tree = Tree::new(Style::column());
    let bar = tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::column().h(Size::Fixed(32.0)),
    );
    let body = tree.add(NodeId::ROOT, NodeKey::EditorColumn, Style::row());
    tree.layout(Rect::new(0.0, 0.0, 1200.0, 800.0));

    assert_eq!(tree.rect(bar), Rect::new(0.0, 0.0, 1200.0, 32.0));
    assert_eq!(tree.rect(body), Rect::new(0.0, 32.0, 1200.0, 800.0));
}

#[test]
fn generic_tree_supports_panel_local_hit_keys_without_chrome_coupling() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PanelHit {
        Search,
        AddGroup,
        AddItem,
    }

    let mut tree = Tree::empty(Style::column().padding(Edges::xy(16.0, 12.0)).gap(10.0));
    let header = tree.add_box(NodeId::ROOT, Style::row().h(Size::Fixed(36.0)).gap(8.0));
    let title = tree.add_box(header, Style::row().w(Size::Grow(1.0)).min_w(100.0));
    let search = tree.add_hit(header, PanelHit::Search, Style::row().w(Size::Fixed(180.0)));
    let add_group = tree.add_hit(
        header,
        PanelHit::AddGroup,
        Style::row().w(Size::Fixed(88.0)),
    );
    let add_item = tree.add_hit(header, PanelHit::AddItem, Style::row().w(Size::Fixed(88.0)));
    let body = tree.add_box(NodeId::ROOT, Style::column().h(Size::Grow(1.0)));

    tree.layout(Rect::new(0.0, 0.0, 640.0, 480.0));
    assert!(tree.rect(title).right <= tree.rect(search).left);
    assert_eq!(tree.rect(body).top, 12.0 + 36.0 + 10.0);
    assert_eq!(
        tree.hit_key(tree.rect(search).left + 4.0, 24.0),
        Some(PanelHit::Search)
    );
    assert_eq!(
        tree.hit_key(tree.rect(add_group).left + 4.0, 24.0),
        Some(PanelHit::AddGroup)
    );
    assert_eq!(
        tree.hit_key(tree.rect(add_item).left + 4.0, 24.0),
        Some(PanelHit::AddItem)
    );
    assert_eq!(tree.hit_key(tree.rect(title).left + 4.0, 24.0), None);
}

#[test]
fn two_grow_children_split_the_space_by_weight() {
    let mut tree = Tree::new(Style::row());
    let a = tree.add(
        NodeId::ROOT,
        NodeKey::Editor,
        Style::row().w(Size::Grow(1.0)),
    );
    let b = tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Grow(3.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 400.0, 100.0));

    assert!(approx(tree.rect(a).width(), 100.0));
    assert!(approx(tree.rect(b).width(), 300.0));
}

#[test]
fn gap_is_inserted_between_siblings_but_not_at_the_edges() {
    let mut tree = Tree::new(Style::row().gap(10.0));
    let a = tree.add(
        NodeId::ROOT,
        NodeKey::Editor,
        Style::row().w(Size::Fixed(30.0)),
    );
    let b = tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Fixed(30.0)),
    );
    let c = tree.add(
        NodeId::ROOT,
        NodeKey::TabBar,
        Style::row().w(Size::Fixed(30.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 200.0, 50.0));

    assert!(approx(tree.rect(a).left, 0.0));
    assert!(approx(tree.rect(b).left, 40.0));
    assert!(approx(tree.rect(c).left, 80.0));
}

#[test]
fn padding_shrinks_the_content_box_on_all_four_sides() {
    let mut tree = Tree::new(Style::column().padding(Edges::xy(8.0, 4.0)));
    let child = tree.add(NodeId::ROOT, NodeKey::Editor, Style::column());
    tree.layout(Rect::new(0.0, 0.0, 100.0, 100.0));

    assert_eq!(tree.rect(child), Rect::new(8.0, 4.0, 92.0, 96.0));
}

#[test]
fn a_hidden_child_takes_no_space_at_all() {
    let mut tree = Tree::new(Style::row());
    let side = tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Fixed(260.0)),
    );
    let main = tree.add(NodeId::ROOT, NodeKey::Editor, Style::row());
    tree.set_hidden(side, true);
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 100.0));

    assert_eq!(tree.rect(side), Rect::ZERO);
    assert_eq!(tree.rect(main), Rect::new(0.0, 0.0, 1000.0, 100.0));
}

#[test]
fn hiding_a_container_collapses_its_whole_subtree() {
    let mut tree = Tree::new(Style::row());
    let panel = tree.add(
        NodeId::ROOT,
        NodeKey::RightSidebar,
        Style::column().w(Size::Fixed(420.0)),
    );
    let toolbar = tree.add(
        panel,
        NodeKey::RightSidebarToolbar,
        Style::row().h(Size::Fixed(40.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 600.0));
    assert!(!tree.rect(toolbar).is_empty());

    tree.set_hidden(panel, true);
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 600.0));
    assert_eq!(tree.rect(toolbar), Rect::ZERO);
    assert_eq!(tree.hit(10.0, 10.0), None);
}

#[test]
fn min_width_wins_over_the_weighted_share() {
    let mut tree = Tree::new(Style::row());
    let editor = tree.add(
        NodeId::ROOT,
        NodeKey::Editor,
        Style::row().w(Size::Grow(1.0)),
    );
    let ai = tree.add(
        NodeId::ROOT,
        NodeKey::RightSidebar,
        Style::row().w(Size::Grow(1.0)).min_w(340.0),
    );
    tree.layout(Rect::new(0.0, 0.0, 400.0, 100.0));

    assert!(approx(tree.rect(ai).width(), 340.0));
    assert!(approx(tree.rect(editor).width(), 60.0));
}

#[test]
fn a_grow_child_is_never_given_negative_space() {
    let mut tree = Tree::new(Style::row());
    let fixed = tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Fixed(500.0)),
    );
    let grow = tree.add(
        NodeId::ROOT,
        NodeKey::Editor,
        Style::row().w(Size::Grow(1.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 300.0, 100.0));

    assert!(approx(tree.rect(fixed).width(), 500.0));
    assert_eq!(tree.rect(grow).width(), 0.0);
}

#[test]
fn hit_test_returns_the_deepest_keyed_node() {
    let mut tree = Tree::new(Style::column());
    let bar = tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row().h(Size::Fixed(32.0)),
    );
    let _toggle = tree.add(
        bar,
        NodeKey::TitleBarAiToggle,
        Style::row().w(Size::Fixed(32.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 1200.0, 800.0));

    assert_eq!(
        tree.hit(10.0, 10.0).map(|h| h.1),
        Some(NodeKey::TitleBarAiToggle)
    );
    assert_eq!(tree.hit(500.0, 10.0).map(|h| h.1), Some(NodeKey::TitleBar));
}

#[test]
fn an_overlay_anchors_to_the_padding_box_not_the_content_box() {
    let mut tree = Tree::new(Style::column());
    let bar = tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row()
            .h(Size::Fixed(32.0))
            .padding(Edges::xy(16.0, 0.0)),
    );
    let toggle = tree.add(
        bar,
        NodeKey::TitleBarAiToggle,
        Style::row()
            .w(Size::Fixed(32.0))
            .overlay(Position::Overlay {
                left: None,
                top: Some(0.0),
                right: Some(138.0),
                bottom: Some(0.0),
            }),
    );
    tree.layout(Rect::new(0.0, 0.0, 1200.0, 800.0));

    assert_eq!(tree.rect(toggle).right, 1062.0);
}

#[test]
fn an_overlay_wins_the_hit_test_over_a_later_flow_sibling() {
    let mut tree = Tree::new(Style::row());
    let panel = tree.add(
        NodeId::ROOT,
        NodeKey::RightSidebar,
        Style::column().w(Size::Fixed(420.0)),
    );
    let handle = tree.add(
        panel,
        NodeKey::RightSidebarResize,
        Style::column()
            .w(Size::Fixed(4.0))
            .overlay(Position::Overlay {
                left: Some(0.0),
                top: Some(0.0),
                right: None,
                bottom: Some(0.0),
            }),
    );
    tree.add(
        panel,
        NodeKey::RightSidebarBody,
        Style::column().h(Size::Grow(1.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 420.0, 600.0));

    assert_eq!(tree.rect(handle), Rect::new(0.0, 0.0, 4.0, 600.0));
    assert_eq!(
        tree.hit(2.0, 300.0).map(|h| h.1),
        Some(NodeKey::RightSidebarResize)
    );
    assert_eq!(
        tree.hit(200.0, 300.0).map(|h| h.1),
        Some(NodeKey::RightSidebarBody)
    );
}

#[test]
fn an_overlay_child_sits_on_top_of_its_flow_siblings() {
    let mut tree = Tree::new(Style::row());
    let nav = tree.add(
        NodeId::ROOT,
        NodeKey::Navigation,
        Style::column().w(Size::Fixed(220.0)),
    );
    let handle = tree.add(
        nav,
        NodeKey::NavigationResize,
        Style::column()
            .w(Size::Fixed(4.0))
            .overlay(Position::Overlay {
                left: None,
                top: Some(0.0),
                right: Some(0.0),
                bottom: Some(0.0),
            }),
    );
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 600.0));

    assert_eq!(tree.rect(handle), Rect::new(216.0, 0.0, 220.0, 600.0));
    assert_eq!(
        tree.hit(218.0, 300.0).map(|h| h.1),
        Some(NodeKey::NavigationResize)
    );
    assert_eq!(
        tree.hit(100.0, 300.0).map(|h| h.1),
        Some(NodeKey::Navigation)
    );
}

#[test]
fn an_overlay_child_consumes_no_main_axis_space() {
    let mut tree = Tree::new(Style::column());
    let overlay = tree.add(
        NodeId::ROOT,
        NodeKey::NavigationResize,
        Style::column()
            .h(Size::Fixed(4.0))
            .overlay(Position::inset(0.0, 0.0, 0.0, 0.0)),
    );
    let body = tree.add(NodeId::ROOT, NodeKey::Editor, Style::column());
    tree.layout(Rect::new(0.0, 0.0, 100.0, 600.0));

    assert_eq!(tree.rect(body).height(), 600.0);
    assert_eq!(tree.rect(overlay), Rect::new(0.0, 0.0, 100.0, 600.0));
}

#[test]
fn an_overlay_anchored_to_the_right_offsets_from_the_right_edge() {
    let mut tree = Tree::new(Style::column());
    let bar = tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row().h(Size::Fixed(32.0)),
    );
    let toggle = tree.add(
        bar,
        NodeKey::TitleBarAiToggle,
        Style::row()
            .w(Size::Fixed(32.0))
            .h(Size::Fixed(32.0))
            .overlay(Position::Overlay {
                left: None,
                top: Some(0.0),
                right: Some(138.0),
                bottom: None,
            }),
    );
    tree.layout(Rect::new(0.0, 0.0, 1200.0, 800.0));

    assert_eq!(tree.rect(toggle), Rect::new(1030.0, 0.0, 1062.0, 32.0));
    assert_eq!(
        tree.hit(1040.0, 16.0).map(|h| h.1),
        Some(NodeKey::TitleBarAiToggle)
    );
    assert_eq!(tree.hit(1100.0, 16.0).map(|h| h.1), Some(NodeKey::TitleBar));
}

#[test]
fn hit_test_misses_outside_the_viewport() {
    let mut tree = Tree::new(Style::column());
    tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row().h(Size::Fixed(32.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 100.0, 100.0));

    assert_eq!(tree.hit(-1.0, 10.0), None);
    assert_eq!(tree.hit(10.0, 200.0), None);
}

#[test]
fn a_child_drawn_past_its_parent_is_clipped_out_of_hit_testing() {
    let mut tree = Tree::new(Style::column());
    let panel = tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::column().h(Size::Fixed(50.0)),
    );
    let tall = tree.add(
        panel,
        NodeKey::Editor,
        Style::column().h(Size::Fixed(200.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 100.0, 300.0));

    assert_eq!(tree.rect(tall).bottom, 200.0);
    assert_eq!(tree.clip(tall).bottom, 50.0);
    assert_eq!(tree.hit(10.0, 20.0).map(|h| h.1), Some(NodeKey::Editor));
    assert_eq!(tree.hit(10.0, 80.0), None);
}

#[test]
fn the_boundary_pixel_belongs_to_the_right_hand_panel() {
    let mut tree = Tree::new(Style::row());
    tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Fixed(260.0)),
    );
    tree.add(NodeId::ROOT, NodeKey::Editor, Style::row());
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 100.0));

    assert_eq!(tree.hit(259.0, 10.0).map(|h| h.1), Some(NodeKey::Sidebar));
    assert_eq!(tree.hit(260.0, 10.0).map(|h| h.1), Some(NodeKey::Editor));
}

#[test]
fn rect_split_helpers_never_overshoot_the_source() {
    let r = Rect::new(0.0, 0.0, 100.0, 40.0);
    let (top, rest) = r.split_top(500.0);
    assert_eq!(top, r);
    assert_eq!(rest.height(), 0.0);

    let (left, right) = r.split_left(30.0);
    assert_eq!(left.right, 30.0);
    assert_eq!(right.left, 30.0);
}

#[test]
fn visible_rows_draws_one_extra_row_so_a_half_scrolled_row_is_not_blank() {
    let v = visible_rows(100, 26.0, 0, 100.0);
    assert_eq!(v.start, 0);
    assert_eq!(v.end, 5);
}

#[test]
fn visible_rows_is_clamped_by_the_total_count() {
    let v = visible_rows(3, 26.0, 0, 1000.0);
    assert_eq!(v.range().len(), 3);

    let v = visible_rows(10, 26.0, 8, 1000.0);
    assert_eq!(v.start, 8);
    assert_eq!(v.end, 10);
}

#[test]
fn visible_rows_of_an_empty_list_is_an_empty_range() {
    assert_eq!(visible_rows(0, 26.0, 0, 500.0).range().len(), 0);
    assert_eq!(visible_rows(10, 26.0, 0, 0.0).range().len(), 0);
}

#[test]
fn row_at_maps_pixels_to_indices_and_misses_below_the_list() {
    assert_eq!(row_at(0.0, 26.0, 0, 5), Some(0));
    assert_eq!(row_at(25.9, 26.0, 0, 5), Some(0));
    assert_eq!(row_at(26.0, 26.0, 0, 5), Some(1));
    assert_eq!(row_at(26.0 * 5.0, 26.0, 0, 5), None);
    assert_eq!(row_at(-1.0, 26.0, 0, 5), None);
}

#[test]
fn row_at_accounts_for_the_scroll_offset() {
    assert_eq!(row_at(0.0, 26.0, 7, 100), Some(7));
    assert_eq!(row_at(26.0, 26.0, 7, 100), Some(8));
}

#[test]
fn physical_pixels_convert_to_dips_by_the_dpi_ratio() {
    assert_eq!(to_dips(400.0, 96), 400.0);
    assert_eq!(to_dips(600.0, 144), 400.0);
    assert_eq!(to_dips(800.0, 192), 400.0);
}

#[test]
fn a_zero_dpi_falls_back_to_one_to_one_instead_of_dividing_by_zero() {
    assert_eq!(to_dips(400.0, 0), 400.0);
}

#[test]
fn without_the_dpi_conversion_a_click_lands_in_the_wrong_panel() {
    let mut tree = Tree::new(Style::row());
    tree.add(
        NodeId::ROOT,
        NodeKey::Navigation,
        Style::row().w(Size::Fixed(220.0)),
    );
    tree.add(
        NodeId::ROOT,
        NodeKey::Sidebar,
        Style::row().w(Size::Fixed(260.0)),
    );
    tree.add(NodeId::ROOT, NodeKey::EditorColumn, Style::row());
    tree.layout(Rect::new(
        0.0,
        0.0,
        to_dips(785.0, 144),
        to_dips(496.0, 144),
    ));

    assert_eq!(tree.hit(300.0, 100.0).map(|h| h.1), Some(NodeKey::Sidebar));
    assert_eq!(
        tree.hit(to_dips(300.0, 144), to_dips(100.0, 144))
            .map(|h| h.1),
        Some(NodeKey::Navigation)
    );
    assert_eq!(tree.hit(600.0, 100.0), None);
    assert_eq!(
        tree.hit(to_dips(600.0, 144), to_dips(100.0, 144))
            .map(|h| h.1),
        Some(NodeKey::Sidebar)
    );
}

#[test]
fn the_full_main_layout_matches_the_electron_geometry() {
    let mut tree = Tree::new(Style::column());
    let title = tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row().h(Size::Fixed(32.0)),
    );
    let body = tree.add(NodeId::ROOT, NodeKey::None, Style::row());
    let nav = tree.add(
        body,
        NodeKey::Navigation,
        Style::column().w(Size::Fixed(220.0)),
    );
    let side = tree.add(
        body,
        NodeKey::Sidebar,
        Style::column().w(Size::Fixed(260.0)),
    );
    let editor = tree.add(
        body,
        NodeKey::EditorColumn,
        Style::column().w(Size::Grow(1.0)),
    );
    let ai = tree.add(
        body,
        NodeKey::RightSidebar,
        Style::column().w(Size::Fixed(420.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 1200.0, 800.0));

    assert_eq!(tree.rect(title), Rect::new(0.0, 0.0, 1200.0, 32.0));
    assert_eq!(tree.rect(body), Rect::new(0.0, 32.0, 1200.0, 800.0));
    assert_eq!(tree.rect(nav), Rect::new(0.0, 32.0, 220.0, 800.0));
    assert_eq!(tree.rect(side), Rect::new(220.0, 32.0, 480.0, 800.0));
    assert_eq!(tree.rect(editor), Rect::new(480.0, 32.0, 780.0, 800.0));
    assert_eq!(tree.rect(ai), Rect::new(780.0, 32.0, 1200.0, 800.0));
}

#[test]
fn the_status_bar_lives_inside_the_editor_column_not_across_the_window() {
    let mut tree = Tree::new(Style::column());
    tree.add(
        NodeId::ROOT,
        NodeKey::TitleBar,
        Style::row().h(Size::Fixed(32.0)),
    );
    let body = tree.add(NodeId::ROOT, NodeKey::None, Style::row());
    tree.add(
        body,
        NodeKey::Sidebar,
        Style::column().w(Size::Fixed(260.0)),
    );
    let editor_col = tree.add(
        body,
        NodeKey::EditorColumn,
        Style::column().w(Size::Grow(1.0)),
    );
    tree.add(
        editor_col,
        NodeKey::TabBar,
        Style::row().h(Size::Fixed(36.0)),
    );
    tree.add(
        editor_col,
        NodeKey::Editor,
        Style::column().h(Size::Grow(1.0)),
    );
    let status = tree.add(
        editor_col,
        NodeKey::StatusBar,
        Style::row().h(Size::Fixed(24.0)),
    );
    tree.layout(Rect::new(0.0, 0.0, 1000.0, 600.0));

    assert_eq!(tree.rect(status), Rect::new(260.0, 576.0, 1000.0, 600.0));
    assert_eq!(tree.hit(100.0, 590.0).map(|h| h.1), Some(NodeKey::Sidebar));
}
