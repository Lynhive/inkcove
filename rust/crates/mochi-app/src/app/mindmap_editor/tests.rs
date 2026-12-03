use super::*;

fn with_mindmap(test: impl FnOnce(&mut App, &Path)) {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = app.shell.create_mindmap(&root, "计划.mm").unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.focus = Focus::Main;
        app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        test(&mut app, &path);
    }
}

fn disk(path: &Path) -> mochi_core::mindmap::MindMapDocument {
    mochi_core::mindmap::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn mindmap_hit_center(app: &App, expected: Hit) -> (f32, f32) {
    let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
        panic!("mind map")
    };
    let layout = mindmap_view::layout(state, app.editor_area);
    let rect = layout
        .entries
        .iter()
        .find_map(|(rect, hit)| (*hit == expected).then_some(*rect))
        .unwrap_or_else(|| panic!("missing hit region: {expected:?}"));
    let point = (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    );
    assert_eq!(layout.hit(point.0, point.1), Some(expected));
    point
}

#[test]
fn mindmap_keyboard_rename_undo_and_reopen_preserve_chinese_text() {
    with_mindmap(|app, path| {
        assert!(app.mindmap_key(0x09, false, false));
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        app.active_mindmap_inline_field_mut()
            .unwrap()
            .set_text("设计 & 验证 <XML>");
        app.on_edit_key(0x0d, false, false);
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::Main);
        assert_eq!(
            disk(path).node_title(&[0]).as_deref(),
            Some("设计 & 验证 <XML>")
        );
        assert!(app.mindmap_key(0x5a, false, true));
        assert_eq!(disk(path).node_title(&[0]).as_deref(), Some("新节点"));
        assert!(app.mindmap_key(0x59, false, true));
        assert_eq!(
            disk(path).node_title(&[0]).as_deref(),
            Some("设计 & 验证 <XML>")
        );
        assert!(!app.shell.active().unwrap().dirty());
        app.shell.reload_file(path);
        assert!(matches!(
            app.viewer_tab(),
            Some((_, viewer::Content::MindMap(_)))
        ));
        app.paint(HWND::default()).unwrap();
    });
}

#[test]
fn mindmap_shortcuts_do_not_edit_behind_a_dialog_or_settings() {
    with_mindmap(|app, path| {
        let original = std::fs::read_to_string(path).unwrap();
        app.overlays.settings_overlay = Some(("general".into(), String::new()));
        assert!(!app.mindmap_key(0x09, false, false));
        assert!(!app.mindmap_key(0x2e, false, false));
        app.overlays.settings_overlay = None;
        assert!(app.mindmap_key(0x71, false, false));
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        assert!(!app.mindmap_key(0x09, false, false));
        app.on_edit_key(0x1b, false, false);
        assert_eq!(app.focus, Focus::Main);
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    });
}

#[test]
fn mindmap_canvas_pan_does_not_modify_the_document() {
    with_mindmap(|app, path| {
        let original = std::fs::read_to_string(path).unwrap();
        let body = app.viewer_layout.body;
        app.on_viewer_click(body.left + 8.0, body.top + 8.0);
        assert_eq!(app.drag.map(|d| d.target), Some(DragTarget::ViewerPan));
        assert!(app.on_viewer_pan(body.left + 100.0, body.top + 60.0));
        let (_, viewer::Content::MindMap(state)) = app.viewer_tab().unwrap() else {
            panic!("mind map")
        };
        assert_ne!(state.view, mindmap_view::Viewport::default());
        assert!(!state.has_unsaved_changes());
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        app.paint(HWND::default()).unwrap();
    });
}

#[test]
fn mindmap_fold_handle_targets_its_node_and_toolbar_gap_is_not_a_pan_surface() {
    with_mindmap(|app, path| {
        {
            let Some(viewer::Content::MindMap(state)) = app.viewer_content_mut() else {
                panic!("mind map")
            };
            assert!(state.add_child().unwrap());
            assert_eq!(state.selected_path(), Some(&[0][..]));
        }
        assert!(app.shell.save_active());
        assert_eq!(disk(path).node_title(&[0]).as_deref(), Some("新节点"));

        // The selected node is the child; the root fold handle must still fold the root.
        let before_gap = disk(path);
        let (gap_x, gap_y) = {
            let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
                panic!("mind map")
            };
            let layout = mindmap_view::layout(state, app.editor_area);
            let gap = (layout.toolbar.left + 2.0, layout.toolbar.top + 2.0);
            assert_eq!(layout.hit(gap.0, gap.1), Some(Hit::Toolbar));
            assert_eq!(state.selected_path(), Some(&[0][..]));
            gap
        };
        assert_eq!(app.drag.map(|drag| drag.target), None);
        app.on_viewer_click(gap_x, gap_y);
        assert_eq!(app.drag.map(|drag| drag.target), None);
        assert_eq!(disk(path), before_gap);
        let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
            panic!("mind map")
        };
        assert_eq!(state.selected_path(), Some(&[0][..]));

        let (fold_x, fold_y) = mindmap_hit_center(app, Hit::FoldNode(0));
        app.on_viewer_click(fold_x, fold_y);
        assert_eq!(disk(path).node_folded(&[]), Some(true));
        assert_eq!(disk(path).node_folded(&[0]), Some(false));
        let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
            panic!("mind map")
        };
        assert_eq!(state.selected_path(), Some(&[][..]));

        let (fold_x, fold_y) = mindmap_hit_center(app, Hit::FoldNode(0));
        app.on_viewer_click(fold_x, fold_y);
        assert_eq!(disk(path).node_folded(&[]), Some(false));
        assert!(app.mindmap_key(0x5a, false, true));
        assert_eq!(disk(path).node_folded(&[]), Some(true));
        assert!(!app.shell.active().unwrap().dirty());
    });
}

#[test]
fn mindmap_initial_view_fits_once_then_preserves_user_camera() {
    with_mindmap(|app, _path| {
        let fixture = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/mindmap-knowledge.mm"
        ));
        {
            let Some(viewer::Content::MindMap(state)) = app.viewer_content_mut() else {
                panic!("mind map")
            };
            *state = mindmap_view::State::parse(fixture).unwrap();
            assert!(state.needs_initial_fit);
        }

        let body = app.editor_area;
        app.paint(HWND::default()).unwrap();

        let content = mindmap_view::content_area(body);
        let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
            panic!("mind map")
        };
        let fitted = mindmap_view::layout(state, body);
        assert!(!fitted.nodes.is_empty());
        assert!(!state.needs_initial_fit);
        for node in &fitted.nodes {
            assert!(
                node.rect.left >= content.left - 0.5,
                "{}: {node:?}",
                node.title
            );
            assert!(
                node.rect.top >= content.top - 0.5,
                "{}: {node:?}",
                node.title
            );
            assert!(
                node.rect.right <= content.right + 0.5,
                "{}: {node:?}",
                node.title
            );
            assert!(
                node.rect.bottom <= content.bottom + 0.5,
                "{}: {node:?}",
                node.title
            );
        }

        let manual_view = {
            let Some(viewer::Content::MindMap(state)) = app.viewer_content_mut() else {
                panic!("mind map")
            };
            assert!(state.pan_by(37.0, -21.0));
            assert!(state.zoom_at(
                body,
                (body.left + body.right) / 2.0 + 70.0,
                (body.top + body.bottom) / 2.0 - 45.0,
                1.15,
            ));
            state.view
        };

        app.paint(HWND::default()).unwrap();
        let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
            panic!("mind map")
        };
        assert_eq!(state.view, manual_view);
    });
}

#[test]
fn mindmap_double_click_and_tab_chain_edit_inline_without_modal() {
    with_mindmap(|app, path| {
        let (rx, ry) = mindmap_hit_center(app, Hit::Node(0));
        assert!(app.mindmap_double_click(rx, ry));
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        for ch in "核心路线图".chars() {
            app.on_char(ch);
        }
        // Tab while editing inline commits the root title and creates + activates child [0] inline.
        app.on_edit_key(0x09, false, false);
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        assert_eq!(disk(path).node_title(&[]).as_deref(), Some("核心路线图"));
        for ch in "第一阶段".chars() {
            app.on_char(ch);
        }
        // Shift+Tab while editing inline commits [0] and creates + activates sibling [1] inline.
        app.on_edit_key(0x09, true, false);
        assert!(app.overlays.dialog.is_none());
        assert_eq!(app.focus, Focus::MindMapNode);
        for ch in "第二阶段".chars() {
            app.on_char(ch);
        }
        app.on_edit_key(0x0d, false, false);
        assert_eq!(app.focus, Focus::Main);
        let saved = disk(path);
        assert_eq!(saved.node_title(&[]).as_deref(), Some("核心路线图"));
        assert_eq!(saved.node_title(&[0]).as_deref(), Some("第一阶段"));
        assert_eq!(saved.node_title(&[1]).as_deref(), Some("第二阶段"));
        app.paint(HWND::default()).unwrap();
    });
}

#[test]
fn mindmap_spatial_arrows_and_drag_reparent_update_tree_and_disk() {
    with_mindmap(|app, path| {
        let xml = r#"<map version="1.0.1"><node TEXT="中心"><node POSITION="right" TEXT="右一"><node TEXT="右一子"/></node><node POSITION="right" TEXT="右二"/><node POSITION="left" TEXT="左一"/></node></map>"#;
        std::fs::write(path, xml).unwrap();
        app.shell.reload_file(path);
        app.paint(HWND::default()).unwrap();

        // Root -> Right selects first right child [0]; Down selects second right sibling [1];
        // Left returns to root []; Left again enters left branch [2].
        assert!(app.mindmap_key(0x27, false, false));
        assert_eq!(
            match app.viewer_tab() {
                Some((_, viewer::Content::MindMap(s))) => s.selected_path(),
                _ => None,
            },
            Some(&[0][..])
        );
        assert!(app.mindmap_key(0x28, false, false));
        assert_eq!(
            match app.viewer_tab() {
                Some((_, viewer::Content::MindMap(s))) => s.selected_path(),
                _ => None,
            },
            Some(&[1][..])
        );
        assert!(app.mindmap_key(0x25, false, false));
        assert!(app.mindmap_key(0x25, false, false));
        assert_eq!(
            match app.viewer_tab() {
                Some((_, viewer::Content::MindMap(s))) => s.selected_path(),
                _ => None,
            },
            Some(&[2][..])
        );

        // Drag "右二" ([1]) onto "左一" ([2]) to reparent it under the left branch.
        app.paint(HWND::default()).unwrap();
        let (src_index, dst_index) = {
            let Some((_, viewer::Content::MindMap(state))) = app.viewer_tab() else {
                panic!("mind map")
            };
            let layout = mindmap_view::layout(state, app.editor_area);
            let s = layout
                .nodes
                .iter()
                .position(|n| n.path == [1])
                .expect("source node");
            let d = layout
                .nodes
                .iter()
                .position(|n| n.path == [2])
                .expect("target node");
            (s, d)
        };
        let (sx, sy) = mindmap_hit_center(app, Hit::Node(src_index));
        let (dx, dy) = mindmap_hit_center(app, Hit::Node(dst_index));
        app.on_viewer_click(sx, sy);
        assert_eq!(
            app.drag.map(|d| d.target),
            Some(DragTarget::MindMapNodeDrag)
        );
        assert!(app.on_mouse_move(dx, dy));
        app.end_drag();
        assert_eq!(app.drag.map(|d| d.target), None);

        // After moving [1] under [2], the former [2] shifts to [1] and its new child is [1, 0].
        let saved = disk(path);
        assert_eq!(saved.node_title(&[1]).as_deref(), Some("左一"));
        assert_eq!(saved.node_title(&[1, 0]).as_deref(), Some("右二"));
        assert!(app.mindmap_key(0x5a, false, true));
        assert_eq!(disk(path).node_title(&[1]).as_deref(), Some("右二"));
    });
}

#[test]
fn mindmap_mochi_document_link_mounts_renders_badge_and_opens_target_tab() {
    with_mindmap(|app, path| {
        let root = path.parent().unwrap().to_path_buf();
        let doc_path = root.join("架构说明.md");
        std::fs::write(&doc_path, "# 架构说明\n\n正文内容\n").unwrap();
        let url = mochi_core::object_reference::build_document_reference(
            &doc_path,
            mochi_core::object_reference::ObjectKind::Document,
            Some(&root),
            Some("架构说明"),
        );

        app.apply_mindmap_picked_link(path, &[], vec![url.clone()]);
        assert_eq!(disk(path).node_link(&[]), Some(url.as_str()));
        app.paint(HWND::default()).unwrap();

        let (bx, by) = mindmap_hit_center(app, Hit::NodeLink(0));
        app.on_viewer_click(bx, by);
        assert_eq!(
            app.active_file_path().and_then(|p| p.canonicalize().ok()),
            doc_path.canonicalize().ok()
        );
    });
}
