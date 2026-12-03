//! 无界面的输入和几何测试：不截图，也不改动用户工作区。
use super::*;

fn with_app(test: impl FnOnce(&mut App, &Path)) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.tabs.openFileBehavior", "new-tab");
        app.load_chrome_settings();
        app.shell.open_workspace(&root, || {}).unwrap();
        for name in ["a.mc", "b.mc", "c.mc"] {
            std::fs::write(root.join(name), format!("# {name}\n\nA paragraph.\n")).unwrap();
        }
        assert!(app.shell.open_file_with_mode(&root.join("a.mc"), true));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        assert_eq!(app.content(), MainContent::Document);
        app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        test(&mut app, &root);
    }
}

fn click(app: &mut App, direction: usize) {
    let chrome = app.build_chrome();
    let rect = tab_bar::navigation_button_rects(chrome.tree.rect(chrome.tab_bar))[direction];
    let (x, y) = (
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
    app.on_mouse_move(x, y);
    app.on_click(x, y);
    app.paint(HWND::default()).unwrap();
}

fn tab_close_center(app: &mut App, index: usize) -> (f32, f32) {
    let chrome = app.build_chrome();
    let full = chrome.tree.rect(chrome.tab_bar);
    let area = tab_bar::tabs_content_area(full);
    let layout_area = Rect::new(
        area.left - app.tabs.scroll,
        area.top,
        area.right,
        area.bottom,
    );
    let tab = tab_bar::layout_with_fixed_width(
        layout_area,
        &app.tab_projection(),
        app.state.compact_tab_bar,
        app.tab_fixed_width(),
    )
    .get(index)
    .copied()
    .expect("tab should have a layout");
    (
        (tab.close.left + tab.close.right) * 0.5,
        (tab.close.top + tab.close.bottom) * 0.5,
    )
}

fn add_second_tab(app: &mut App, root: &Path) {
    assert!(app.open_file_from_ui(&root.join("b.mc")));
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.shell.tabs().len(), 2);
}

#[test]
fn tab_close_waits_for_release_and_closes_on_the_same_button() {
    with_app(|app, root| {
        add_second_tab(app, root);
        let (x, y) = tab_close_center(app, 1);

        app.on_mouse_move(x, y);
        assert_eq!(
            app.cursor_for(x, y),
            Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
        );
        app.on_click(x, y);
        assert_eq!(app.shell.tabs().len(), 2, "button down must not close yet");
        assert!(app.is_dragging(), "close press must keep pointer capture");

        app.end_drag_at(x, y);
        assert_eq!(app.shell.tabs().len(), 1);
        assert!(!app.is_dragging());
    });
}

#[test]
fn tab_close_drag_out_or_pointer_leave_cancels_the_press() {
    with_app(|app, root| {
        add_second_tab(app, root);
        let (x, y) = tab_close_center(app, 1);

        app.on_mouse_move(x, y);
        app.on_click(x, y);
        let chrome = app.build_chrome();
        let bar = chrome.tree.rect(chrome.tab_bar);
        let outside = (x, bar.bottom + 24.0);
        app.on_mouse_move(outside.0, outside.1);
        app.end_drag_at(outside.0, outside.1);
        assert_eq!(app.shell.tabs().len(), 2);
        assert!(!app.is_dragging());

        app.on_mouse_move(x, y);
        app.on_click(x, y);
        assert!(app.on_pointer_leave());
        assert!(
            !tab_bar::set_pointer_hit(None),
            "leave must clear tab hover"
        );
        app.end_drag_at(outside.0, outside.1);
        assert_eq!(app.shell.tabs().len(), 2);
        assert!(!app.is_dragging());
    });
}

#[test]
fn tab_close_release_rechecks_tab_identity_and_overlay_capture() {
    with_app(|app, root| {
        add_second_tab(app, root);
        let (x, y) = tab_close_center(app, 1);
        let ids = app
            .shell
            .tabs()
            .iter()
            .map(|tab| tab.id)
            .collect::<Vec<_>>();

        app.on_mouse_move(x, y);
        app.on_click(x, y);
        app.shell.tabs_mut().swap(0, 1);
        app.end_drag_at(x, y);
        assert_eq!(app.shell.tabs().len(), 2);
        assert_eq!(
            app.shell
                .tabs()
                .iter()
                .map(|tab| tab.id)
                .collect::<Vec<_>>(),
            vec![ids[1], ids[0]],
            "a different tab now at the release index must remain open"
        );

        let (x, y) = tab_close_center(app, 1);
        app.on_mouse_move(x, y);
        app.on_click(x, y);
        app.overlays.settings_overlay = Some(("general".into(), String::new()));
        app.end_drag_at(x, y);
        assert_eq!(app.shell.tabs().len(), 2, "overlay must block the release");
        assert!(!app.is_dragging());
    });
}

#[test]
fn arrows_navigate_in_place_and_disabled_clicks_never_select_or_close_tabs() {
    with_app(|app, root| {
        click(app, 0);
        assert_eq!(app.active_file_path(), Some(root.join("a.mc")));
        app.open_link("b.mc");
        assert_eq!(
            app.shell.tabs().len(),
            1,
            "normal document links stay in this tab"
        );
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
        app.paint(HWND::default()).unwrap();
        click(app, 0);
        assert_eq!(app.active_file_path(), Some(root.join("a.mc")));
        assert!(!app.tab_navigation_enabled(NavigationDirection::Back));
        assert!(app.tab_navigation_enabled(NavigationDirection::Forward));
        click(app, 1);
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
        click(app, 1);
        assert_eq!(app.shell.tabs().len(), 1);
        assert_eq!(app.shell.active_tab(), Some(0));
    });
}

#[test]
fn file_tree_new_tab_preference_and_replace_history_remain_distinct() {
    with_app(|app, root| {
        assert!(app.open_file_from_ui(&root.join("b.mc")));
        assert_eq!(app.shell.tabs().len(), 2);
        assert!(!app.tab_navigation_enabled(NavigationDirection::Back));
        app.settings.set("app.tabs.openFileBehavior", "replace");
        app.load_chrome_settings();
        assert!(app.open_file_from_ui(&root.join("c.mc")));
        assert_eq!(app.shell.tabs().len(), 2);
        app.sync_state();
        click(app, 0);
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
        assert_eq!(app.shell.active_tab(), Some(1));
        assert_eq!(
            app.shell.tabs()[0].path(),
            Some(root.join("a.mc").as_path())
        );
    });
}

#[test]
fn keyboard_matches_buttons_and_settings_modal_blocks_background_navigation() {
    with_app(|app, root| {
        app.open_link("b.mc");
        assert!(app.on_accelerator(HWND::default(), 0x25, false, false, true));
        assert_eq!(app.active_file_path(), Some(root.join("a.mc")));
        assert!(app.on_accelerator(HWND::default(), 0x27, false, false, true));
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
        app.overlays.settings_overlay = Some(("general".into(), "".into()));
        app.on_accelerator(HWND::default(), 0x25, false, false, true);
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
    });
}

#[test]
fn returning_to_chunked_document_restores_page_and_scroll_without_full_layout() {
    with_app(|app, root| {
        let source: String = (0..220)
            .map(|i| format!("## 标题 {i}\n\n词义{i} **内容**\n\n"))
            .collect();
        let path = root.join("large.mc");
        std::fs::write(&path, &source).unwrap();
        assert!(app.open_link_file_from_ui(&path));
        app.invalidate_main();
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        for _ in 0..1000 {
            if !app.doc.is_loading() {
                break;
            }
            app.on_timer(HWND::default(), platform::TIMER_DOCUMENT_LAYOUT);
        }
        assert!(app.doc.is_chunked());
        assert!(app.doc.select_chunk(app.editor_area, 3));
        for _ in 0..1000 {
            if !app.doc.is_loading() {
                break;
            }
            app.on_timer(HWND::default(), platform::TIMER_DOCUMENT_LAYOUT);
        }
        app.shell.set_active_scroll(120.0);
        // 光标会固定留在第 0 页：不能用光标位置还原阅读位置，
        // 因为光标可能远在视口之外。
        app.shell.active_buffer_mut().unwrap().set_cursor(0, false);
        app.open_link("b.mc");
        app.paint(HWND::default()).unwrap();
        click(app, 0);
        for _ in 0..1000 {
            if !app.doc.is_loading() {
                break;
            }
            app.on_timer(HWND::default(), platform::TIMER_DOCUMENT_LAYOUT);
        }
        assert_eq!(app.doc.chunk_index(), 3);
        assert_eq!(app.shell.active_scroll(), 120.0);
        assert!(app.doc.is_chunked());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    });
}

#[test]
fn history_navigation_preserves_other_split_document_and_shared_edits() {
    with_app(|app, root| {
        app.open_link("b.mc");
        app.split_to_right(root.join("b.mc"));
        click(app, 0);
        assert_eq!(app.active_file_path(), Some(root.join("a.mc")));
        assert!(app.visible_workspace_paths().contains(&root.join("b.mc")));
        assert_eq!(app.split.layout.pane_ids().len(), 2);
        click(app, 1);
        assert_eq!(app.active_file_path(), Some(root.join("b.mc")));
        let active = app.shell.active_tab().unwrap();
        app.shell
            .active_buffer_mut()
            .unwrap()
            .insert("live split edit");
        assert_eq!(app.shell.text_tab_index(&root.join("b.mc")), Some(active));
        app.paint(HWND::default()).unwrap();
        assert!(app.focus_other_editor());
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("live split edit"));
    });
}

#[test]
fn back_forward_survive_switching_from_a_document_to_a_base() {
    with_app(|app, root| {
        app.settings.set("app.tabs.openFileBehavior", "replace");
        app.load_chrome_settings();
        let base = root.join("表格.mcb");
        let mut document = mochi_core::base::create_base_document();
        let mut second = document.tables[0].clone();
        second.id = "second-table".into();
        second.name = "第二张表".into();
        document.tables.push(second);
        std::fs::write(
            &base,
            mochi_core::base::serialize_base_document(&document).unwrap(),
        )
        .unwrap();

        assert!(app.open_file_from_ui(&base));
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        assert!(app.tab_navigation_enabled(NavigationDirection::Back));
        // Interact with the base the way a user would: enter editing and switch tables.
        for hit in [base_view::Hit::ToggleEditing, base_view::Hit::Table(1)] {
            app.paint(HWND::default()).unwrap();
            let area = app.base_interaction_area();
            let rect = match app.viewer_tab() {
                Some((_, viewer::Content::Base(state))) => base_view::layout(state, area)
                    .entries
                    .iter()
                    .rev()
                    .find(|(_, entry)| *entry == hit)
                    .map(|(rect, _)| *rect)
                    .unwrap(),
                _ => panic!("base viewer missing"),
            };
            let (x, y) = (
                (rect.left + rect.right) / 2.0,
                (rect.top + rect.bottom) / 2.0,
            );
            app.on_mouse_move(x, y);
            app.on_click(x, y);
            app.on_base_pointer_up();
        }
        app.paint(HWND::default()).unwrap();
        let handled = app.on_key_down(HWND::default(), 0x25, false, false, true);
        assert!(handled);
        app.paint(HWND::default()).unwrap();
        assert_eq!(
            app.active_file_path().as_deref(),
            Some(root.join("a.mc").as_path())
        );
        assert!(app.tab_navigation_enabled(NavigationDirection::Forward));
        click(app, 1);
        assert_eq!(app.active_file_path().as_deref(), Some(base.as_path()));
        assert!(app.tab_navigation_enabled(NavigationDirection::Back));
        click(app, 0);
        assert_eq!(
            app.active_file_path().as_deref(),
            Some(root.join("a.mc").as_path())
        );
    });
}

#[test]
fn document_history_survives_opening_a_base_in_a_new_tab() {
    with_app(|app, root| {
        let base = root.join("表格.mcb");
        std::fs::write(
            &base,
            mochi_core::base::serialize_base_document(&mochi_core::base::create_base_document())
                .unwrap(),
        )
        .unwrap();
        // Build history in the document tab through in-tab link navigation.
        assert!(app.shell.navigate_file(&root.join("b.mc")));
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        assert!(app.tab_navigation_enabled(NavigationDirection::Back));

        assert!(app.open_file_from_ui(&base));
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        let doc_tab = app
            .shell
            .tabs()
            .iter()
            .position(|t| t.path() == Some(root.join("b.mc").as_path()))
            .unwrap();
        app.shell.select_tab(doc_tab);
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        click(app, 0);
        assert_eq!(
            app.active_file_path().as_deref(),
            Some(root.join("a.mc").as_path())
        );
    });
}
