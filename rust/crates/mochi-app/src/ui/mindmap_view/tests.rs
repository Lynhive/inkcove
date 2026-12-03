use super::*;

const MAP: &str = r#"<map version="1.0.1"><node ID="ID_1" TEXT="中心"><node ID="ID_2" TEXT="右支" POSITION="right"><node ID="ID_3" TEXT="右叶"/></node><node ID="ID_4" TEXT="左支" POSITION="left"/></node></map>"#;
const AREA: Rect = Rect {
    left: 0.0,
    top: 0.0,
    right: 1200.0,
    bottom: 800.0,
};

#[test]
fn layout_separates_nodes_and_respects_explicit_root_sides() {
    let state = State::parse(MAP).unwrap();
    let layout = layout(&state, AREA);
    assert_eq!(layout.body, AREA);
    assert_eq!(state.selected_path(), Some(&[][..]));
    assert_eq!(layout.nodes.len(), 4);
    assert_eq!(layout.nodes[0].path, Vec::<usize>::new());
    assert_eq!(layout.nodes[1].path, vec![0]);
    assert_eq!(layout.nodes[2].path, vec![0, 0]);
    assert_eq!(layout.nodes[3].path, vec![1]);
    assert!(layout.nodes[1].rect.left > layout.nodes[0].rect.right);
    assert!(layout.nodes[3].rect.right < layout.nodes[0].rect.left);
    for (index, node) in layout.nodes.iter().enumerate() {
        for other in &layout.nodes[index + 1..] {
            assert!(
                node.rect.intersect(&other.rect).is_empty(),
                "overlap: {:?} / {:?}",
                node.path,
                other.path
            );
        }
    }
}

#[test]
fn short_chinese_titles_use_compact_content_widths() {
    let state = State::parse(MAP).unwrap();
    let geometry = layout(&state, AREA);
    assert_eq!(geometry.nodes[0].world_rect.height(), 48.0);
    assert_eq!(geometry.nodes[1].world_rect.height(), 40.0);
    assert!(geometry.nodes[1].world_rect.width() < 132.0);
}

#[test]
fn same_side_siblings_align_their_inner_edges_without_overlapping() {
    let raw = r#"<map version="1.0.1"><node ID="ID_1" TEXT="根"><node ID="ID_2" TEXT="短" POSITION="right"/><node ID="ID_3" TEXT="A considerably wider sibling title with several words" POSITION="right"/></node></map>"#;
    let state = State::parse(raw).unwrap();
    let geometry = layout(&state, AREA);

    assert_eq!(geometry.nodes[1].side, 1);
    assert_eq!(geometry.nodes[2].side, 1);
    assert_eq!(
        geometry.nodes[1].world_rect.left,
        geometry.nodes[2].world_rect.left
    );
    for (index, node) in geometry.nodes.iter().enumerate() {
        for other in &geometry.nodes[index + 1..] {
            assert!(
                node.world_rect.intersect(&other.world_rect).is_empty(),
                "overlap: {:?} / {:?}",
                node.path,
                other.path
            );
        }
    }
}

#[test]
fn selection_uses_the_same_dfs_order_as_layout_and_mutations_are_undoable() {
    let mut state = State::parse(MAP).unwrap();
    let geometry = layout(&state, AREA);
    for (index, node) in geometry.nodes.iter().enumerate() {
        state.select(index);
        assert_eq!(state.selected_path(), Some(node.path.as_slice()));
    }

    assert!(state.select(1));
    assert!(state.add_sibling().unwrap());
    assert_eq!(state.selected_path(), Some(&[1][..]));
    assert_eq!(state.document.node_title(&[1]).as_deref(), Some("新节点"));
    assert!(state.has_unsaved_changes());
    assert!(state.undo_redo(false));
    assert_eq!(state.document.node_title(&[1]).as_deref(), Some("左支"));
    assert!(state.undo_redo(true));
    assert_eq!(state.document.node_title(&[1]).as_deref(), Some("新节点"));
}

#[test]
fn three_or_more_root_branches_keep_click_indices_in_document_order() {
    let raw = r#"<map version="1.0.1"><node ID="ID_1" TEXT="根"><node ID="ID_2" TEXT="右一" POSITION="right"/><node ID="ID_3" TEXT="右二" POSITION="right"/><node ID="ID_4" TEXT="左一" POSITION="left"/><node ID="ID_5" TEXT="左二" POSITION="left"/><node ID="ID_6" TEXT="右三" POSITION="right"/></node></map>"#;
    let mut state = State::parse(raw).unwrap();
    let geometry = layout(&state, AREA);
    assert_eq!(
        geometry
            .nodes
            .iter()
            .map(|node| node.path.clone())
            .collect::<Vec<_>>(),
        vec![vec![], vec![0], vec![1], vec![2], vec![3], vec![4]]
    );
    assert_eq!(geometry.nodes[1].side, 1);
    assert_eq!(geometry.nodes[2].side, 1);
    assert_eq!(geometry.nodes[3].side, -1);
    assert_eq!(geometry.nodes[4].side, -1);
    assert_eq!(geometry.nodes[5].side, 1);
    for (index, node) in geometry.nodes.iter().enumerate() {
        state.select(index);
        assert_eq!(state.selected_path(), Some(node.path.as_slice()));
    }
}

#[test]
fn folding_hides_descendants_and_adding_a_child_unfolds_its_parent() {
    let mut state = State::parse(MAP).unwrap();
    assert!(state.toggle_fold().unwrap());
    assert_eq!(layout(&state, AREA).nodes.len(), 1);
    assert!(state.document.node_folded(&[]).unwrap());
    assert!(state.undo_redo(false));
    assert_eq!(layout(&state, AREA).nodes.len(), 4);

    state.select(1);
    assert!(state.toggle_fold().unwrap());
    assert_eq!(layout(&state, AREA).nodes.len(), 3);
    assert!(state.add_child().unwrap());
    assert_eq!(state.document.node_folded(&[0]), Some(false));
    assert_eq!(state.selected_path(), Some(&[0, 1][..]));
    assert_eq!(layout(&state, AREA).nodes.len(), 5);
}

#[test]
fn zoom_and_fit_keep_a_finite_viewport() {
    let mut state = State::parse(MAP).unwrap();
    assert!(state.zoom_at(AREA, 460.0, 340.0, 1.4));
    assert!(state.view.zoom > 1.0);
    assert!(state.fit_to_content(AREA));
    assert!(state.view.zoom.is_finite() && state.view.zoom > 0.0);
    assert!(state.reset_view());
    assert_eq!(state.view, Viewport::default());
}

#[test]
fn long_titles_are_wrapped_inside_taller_nodes() {
    let long = "一个很长的思维导图节点标题用来检验中文字符会在节点边界内换行而不是被裁掉";
    let raw = format!(r#"<map version="1.0.1"><node ID="ID_1" TEXT="{long}"/></map>"#);
    let state = State::parse(&raw).unwrap();
    let node = &layout(&state, AREA).nodes[0];
    assert_eq!(node.title, long);
    assert!(node.display_title.lines().count() >= 2);
    let wrapped_line_count = node.display_title.lines().count();
    assert!(
        node.world_rect.height()
            >= 48.0
                + wrapped_line_count.saturating_sub(1) as f32
                    * crate::ui::draw::TextStyle::Large.line_height()
    );
}

#[test]
fn mixed_english_and_chinese_wraps_between_words_without_losing_text() {
    let style = crate::ui::draw::TextStyle::Label;
    let measure = |text: &str| {
        crate::ui::measurement::shape(text, style, crate::ui::text::Emphasis::None)
            .map(|shape| shape.width)
            .unwrap_or_else(|| {
                text.chars()
                    .map(|ch| style.advance_em(ch) * style.font_size())
                    .sum()
            })
    };
    let source = "Knowledge Workflow 知识图谱";
    let max_width = ["Knowledge", "Workflow", "知识图谱"]
        .iter()
        .map(|word| measure(word))
        .fold(0.0, f32::max)
        + 1.0;
    let lines = super::layout::wrap_line(source, style, max_width);

    assert_eq!(
        lines,
        vec![
            "Knowledge".to_owned(),
            "Workflow".to_owned(),
            "知识图谱".to_owned()
        ]
    );
    let without_whitespace = |text: &str| {
        text.chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
    };
    assert_eq!(
        lines.concat(),
        without_whitespace(source),
        "wrapping must preserve every non-whitespace character"
    );
}

#[test]
fn fallback_wrapping_keeps_combining_and_emoji_sequences_together() {
    let source = "A e\u{301} 👩‍👩‍👧‍👦";
    let lines = super::layout::wrap_fallback_line(source, crate::ui::draw::TextStyle::Label, 1.0);

    assert_eq!(
        lines,
        vec!["A".to_owned(), "e\u{301}".to_owned(), "👩‍👩‍👧‍👦".to_owned()]
    );
}

#[test]
fn fold_handle_is_a_top_level_hit_for_nodes_with_children() {
    let state = State::parse(MAP).unwrap();
    let geometry = layout(&state, AREA);
    let node = &geometry.nodes[0];
    let fold = super::layout::fold_rect(node, state.view.zoom as f32);
    let x = (fold.left + fold.right) / 2.0;
    let y = (fold.top + fold.bottom) / 2.0;

    assert_eq!(geometry.hit(x, y), Some(Hit::FoldNode(0)));
}

#[test]
fn toolbar_controls_float_over_nodes_and_cover_the_full_control_set() {
    let mut state = State::parse(MAP).unwrap();
    state.view.y = -360.0;
    let geometry = layout(&state, AREA);
    let controls: Vec<_> = geometry
        .entries
        .iter()
        .filter(|entry| is_toolbar_control(entry.1))
        .collect();
    assert_eq!(controls.len(), 12);
    assert_eq!(geometry.toolbar.width(), 464.0);
    assert!(geometry.nodes[0].rect.contains(600.0, 760.0));
    assert_eq!(geometry.hit(600.0, 760.0), Some(Hit::Undo));

    let background_x = geometry.toolbar.left + 2.0;
    let background_y = geometry.toolbar.top + 2.0;
    assert_eq!(geometry.hit(background_x, background_y), Some(Hit::Toolbar));
}

#[test]
fn narrow_toolbar_wraps_all_controls_into_two_rows_inside_the_viewport() {
    let narrow = Rect::new(10.0, 20.0, 290.0, 620.0);
    let state = State::parse(MAP).unwrap();
    let geometry = layout(&state, narrow);
    let controls: Vec<_> = geometry
        .entries
        .iter()
        .filter(|entry| is_toolbar_control(entry.1))
        .collect();

    assert_eq!(controls.len(), 12);
    assert!(narrow.left <= geometry.toolbar.left);
    assert!(geometry.toolbar.right <= narrow.right);
    assert!(narrow.top <= geometry.toolbar.top);
    assert!(geometry.toolbar.bottom <= narrow.bottom);
    assert_eq!(toolbar_row_counts(&geometry), vec![6, 6]);
    let rows: std::collections::BTreeSet<_> = controls
        .iter()
        .map(|(rect, _)| rect.top.to_bits())
        .collect();
    assert_eq!(rows.len(), 2);

    for (index, (rect, _)) in controls.iter().enumerate() {
        assert!(geometry.toolbar.left <= rect.left && rect.right <= geometry.toolbar.right);
        assert!(geometry.toolbar.top <= rect.top && rect.bottom <= geometry.toolbar.bottom);
        assert!(narrow.left <= rect.left && rect.right <= narrow.right);
        assert!(narrow.top <= rect.top && rect.bottom <= narrow.bottom);
        for (other, _) in &controls[index + 1..] {
            assert!(rect.intersect(other).is_empty());
        }
    }
}

#[test]
fn toolbar_rows_balance_editing_and_zoom_controls_at_444_dip() {
    let canvas = Rect::new(0.0, 0.0, 444.0, 600.0);
    let state = State::parse(MAP).unwrap();
    let geometry = layout(&state, canvas);

    assert_eq!(toolbar_row_counts(&geometry), vec![8, 4]);
}

#[test]
fn inline_editing_expands_live_node_box_and_commits_or_cancels_cleanly() {
    let mut state = State::parse(MAP).unwrap();
    state.select(1);
    assert!(state.begin_inline_edit(true));
    let initial_layout = layout(&state, AREA);
    let (box_before, input_before) = editing_box_and_input_rect(&state, &initial_layout).unwrap();
    assert!(box_before.contains(input_before.left, input_before.top));

    state
        .editing
        .as_mut()
        .unwrap()
        .field
        .set_text("这是一个直接在圆角节点框内输入的更长标题");
    let expanded_layout = layout(&state, AREA);
    assert!(expanded_layout.nodes[1].rect.width() > initial_layout.nodes[1].rect.width());
    assert!(state.commit_inline_edit().unwrap());
    assert!(state.editing.is_none());
    assert_eq!(
        state.document.node_title(&[0]).as_deref(),
        Some("这是一个直接在圆角节点框内输入的更长标题")
    );

    assert!(state.begin_inline_edit(true));
    state
        .editing
        .as_mut()
        .unwrap()
        .field
        .set_text("临时放弃的文本");
    assert!(state.cancel_inline_edit());
    assert_eq!(
        state.document.node_title(&[0]).as_deref(),
        Some("这是一个直接在圆角节点框内输入的更长标题")
    );
}

#[test]
fn spatial_arrow_navigation_switches_parent_child_and_same_side_siblings() {
    let raw = r#"<map version="1.0.1"><node ID="ID_1" TEXT="根"><node ID="ID_2" TEXT="右一" POSITION="right"><node ID="ID_3" TEXT="右一子" FOLDED="true"/></node><node ID="ID_4" TEXT="右二" POSITION="right"/><node ID="ID_5" TEXT="左一" POSITION="left"><node ID="ID_6" TEXT="左一子"/></node></node></map>"#;
    let mut state = State::parse(raw).unwrap();
    assert_eq!(state.selected_path(), Some(&[][..]));

    // Root -> Right branch -> Down to second right sibling -> Up -> Right into child -> Left back to parent -> Left back to root
    assert!(state.navigate_spatial(AREA, 0x27).unwrap());
    assert_eq!(state.selected_path(), Some(&[0][..]));
    assert!(state.navigate_spatial(AREA, 0x28).unwrap());
    assert_eq!(state.selected_path(), Some(&[1][..]));
    assert!(state.navigate_spatial(AREA, 0x26).unwrap());
    assert_eq!(state.selected_path(), Some(&[0][..]));
    assert!(state.navigate_spatial(AREA, 0x27).unwrap());
    assert_eq!(state.selected_path(), Some(&[0, 0][..]));
    assert!(state.navigate_spatial(AREA, 0x25).unwrap());
    assert_eq!(state.selected_path(), Some(&[0][..]));
    assert!(state.navigate_spatial(AREA, 0x25).unwrap());
    assert_eq!(state.selected_path(), Some(&[][..]));

    // Root -> Left branch -> Left into left child -> Right back to left branch -> Right back to root
    assert!(state.navigate_spatial(AREA, 0x25).unwrap());
    assert_eq!(state.selected_path(), Some(&[2][..]));
    assert!(state.navigate_spatial(AREA, 0x25).unwrap());
    assert_eq!(state.selected_path(), Some(&[2, 0][..]));
    assert!(state.navigate_spatial(AREA, 0x27).unwrap());
    assert_eq!(state.selected_path(), Some(&[2][..]));
    assert!(state.navigate_spatial(AREA, 0x27).unwrap());
    assert_eq!(state.selected_path(), Some(&[][..]));
}

#[test]
fn node_mochi_link_badge_and_reparent_drag_target_work_with_undo() {
    let mut state = State::parse(MAP).unwrap();
    assert!(state
        .set_node_link(&[0], Some("inkcove://document/notes/design.md"))
        .unwrap());
    let geometry = layout(&state, AREA);
    let badge = super::layout::link_badge_rect(&geometry.nodes[1], state.view.zoom as f32);
    let (bx, by) = center(badge);
    assert_eq!(geometry.hit(bx, by), Some(Hit::NodeLink(1)));

    // Hit reparent target: dragging [0, 0] ("右叶") over [1] ("左支") yields ([1], None),
    // while dragging [0] ("右支") over its own child [0, 0] is rejected.
    let (left_cx, left_cy) = center(geometry.nodes[3].rect);
    assert_eq!(
        hit_reparent_target(&geometry, &state, &[0, 0], left_cx, left_cy),
        Some((vec![1], None))
    );
    let (leaf_cx, leaf_cy) = center(geometry.nodes[2].rect);
    assert_eq!(
        hit_reparent_target(&geometry, &state, &[0], leaf_cx, leaf_cy),
        None
    );

    assert!(state.reparent_node(&[0, 0], &[1], None).unwrap());
    assert_eq!(state.selected_path(), Some(&[1, 0][..]));
    assert_eq!(state.document.node_title(&[1, 0]).as_deref(), Some("右叶"));
    assert!(state.undo_redo(false));
    assert_eq!(state.document.node_title(&[0, 0]).as_deref(), Some("右叶"));
}

fn toolbar_row_counts(geometry: &Layout) -> Vec<usize> {
    let mut counts = std::collections::BTreeMap::new();
    for (rect, hit) in &geometry.entries {
        if is_toolbar_control(*hit) {
            *counts.entry(rect.top.to_bits()).or_insert(0) += 1;
        }
    }
    counts.into_values().collect()
}

fn is_toolbar_control(hit: Hit) -> bool {
    matches!(
        hit,
        Hit::AddChild
            | Hit::AddSibling
            | Hit::Rename
            | Hit::LinkNode
            | Hit::ToggleFold
            | Hit::Delete
            | Hit::Undo
            | Hit::Redo
            | Hit::ZoomOut
            | Hit::ZoomIn
            | Hit::ResetZoom
            | Hit::FitContent
    )
}
