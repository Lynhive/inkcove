use super::*;
use crate::ui::navigation_preferences::{Action, HIDDEN_KEY};

fn with_fixture(test: impl FnOnce(&mut App, &Path, &crate::gfx::Snapshot)) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    for name in ["工作记录", "资料库", "项目文档", "学习笔记"] {
        app.shell.create_library("knowledge-base", name).unwrap();
    }
    app.state.view = WorkspaceView::Editor;
    let snapshot = app.renderer.prepare_snapshot(1400, 1000, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    test(&mut app, &root, &snapshot);
    drop(app);
}

fn library(app: &App, name: &str) -> mochi_core::domain::Library {
    app.shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .find(|l| l.name == name)
        .unwrap()
        .clone()
}

fn rect(app: &App, name: &str) -> Rect {
    let id = library(app, name).id;
    let index = app
        .nav
        .painted_libraries
        .iter()
        .position(|painted| painted == &id)
        .unwrap();
    app.nav_layout.rect_of(NavHit::Library(index)).unwrap()
}

fn names(app: &App) -> Vec<String> {
    app.shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .filter(|l| l.kind == "knowledge-base")
        .map(|l| l.name.clone())
        .collect()
}

fn press(app: &mut App, name: &str) -> (f32, f32) {
    let r = rect(app, name);
    let point = (r.left + 70.0, (r.top + r.bottom) / 2.0);
    app.on_click(point.0, point.1);
    assert!(app.nav.library_drag.is_some());
    assert!(app.is_dragging());
    point
}

fn hold(app: &mut App) {
    app.nav.library_drag.as_mut().unwrap().pressed_at =
        Instant::now() - Duration::from_millis(u64::from(HOLD_MS) + 1);
    app.on_timer(HWND::default(), platform::TIMER_NAVIGATION_DRAG);
    assert!(app.navigation_library_drag_active());
}

fn save_frame(app: &mut App, snapshot: &crate::gfx::Snapshot, name: &str) {
    app.paint(HWND::default()).unwrap();
    if let Some(folder) = std::env::var_os("MOCHI_NAV_QA_DIR") {
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        app.renderer
            .save_snapshot(snapshot, &folder.join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn short_click_selects_and_ordinary_mouse_drag_reorders_without_waiting_for_long_press() {
    with_fixture(|app, _, _| {
        let selected = app.shell.selected_library();
        let point = press(app, "资料库");
        assert_eq!(
            app.shell.selected_library(),
            selected,
            "press must not switch the document"
        );
        assert!(app
            .take_timer_requests()
            .contains(&(platform::TIMER_NAVIGATION_DRAG, HOLD_MS)));
        // 首次提取计时请求可能初始化后台存储，这段耗时不属于模拟的短按。
        app.nav.library_drag.as_mut().unwrap().pressed_at = Instant::now();
        app.end_drag_at(point.0, point.1);
        let selected = app.shell.selected_library().unwrap();
        assert_eq!(
            app.shell.workspace().unwrap().libraries[selected].name,
            "资料库"
        );
        app.paint(HWND::default()).unwrap();
        let selected_id = app
            .shell
            .workspace()
            .unwrap()
            .libraries
            .get(app.shell.selected_library().unwrap())
            .unwrap()
            .id
            .clone();
        press(app, "学习笔记");
        let target = rect(app, "资料库");
        app.on_mouse_move(target.left + 70.0, target.top + 2.0);
        assert!(app.navigation_library_drag_active());
        app.end_drag_at(target.left + 70.0, target.top + 2.0);
        assert_eq!(names(app), ["工作记录", "学习笔记", "资料库", "项目文档"]);
        let index = app.shell.selected_library().unwrap();
        assert_eq!(
            app.shell.workspace().unwrap().libraries[index].id,
            selected_id
        );
        assert!(!app.is_dragging());
    });
}

#[test]
fn held_drag_persists_order_and_preserves_selected_library_and_dirty_document() {
    with_fixture(|app, root, snapshot| {
        let selected = library(app, "学习笔记");
        let note = PathBuf::from(&selected.path).join("保留的笔记.md");
        std::fs::write(&note, "# 排序验证\n\n当前笔记保持打开。\n").unwrap();
        assert!(app.shell.open_file(&note));
        app.shell
            .active_buffer_mut()
            .unwrap()
            .insert("未保存内容\n");
        let content = app.shell.active_buffer_mut().unwrap().text().to_owned();
        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        hold(app);
        let target = rect(app, "资料库");
        app.on_mouse_move(target.left + 70.0, target.top + 2.0);
        save_frame(app, snapshot, "navigation-drag");
        app.end_drag_at(target.left + 70.0, target.top + 2.0);
        assert_eq!(names(app), ["工作记录", "学习笔记", "资料库", "项目文档"]);
        let index = app.shell.selected_library().unwrap();
        assert_eq!(
            app.shell.workspace().unwrap().libraries[index].id,
            selected.id
        );
        assert_eq!(app.shell.active().unwrap().path(), Some(note.as_path()));
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), content);
        assert!(app.shell.active().unwrap().dirty());
        save_frame(app, snapshot, "navigation-reordered");
        let reopened = mochi_core::workspace::WorkspaceService::new(root)
            .unwrap()
            .open()
            .unwrap();
        let disk_names: Vec<_> = reopened
            .libraries
            .iter()
            .filter(|l| l.kind == "knowledge-base")
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(disk_names, ["工作记录", "学习笔记", "资料库", "项目文档"]);
        assert!(note.is_file(), "reorder must not relocate files");

        // 向下移动时，以移除源条目后的目标位置为准。
        press(app, "学习笔记");
        hold(app);
        let target = rect(app, "项目文档");
        app.end_drag_at(target.left + 70.0, target.bottom - 2.0);
        assert_eq!(names(app), ["工作记录", "资料库", "项目文档", "学习笔记"]);
    });
}

#[test]
fn escape_capture_loss_and_outside_release_do_not_reorder() {
    with_fixture(|app, _, _| {
        let original = names(app);
        for mode in [0, 1, 2] {
            press(app, "学习笔记");
            hold(app);
            let target = rect(app, "资料库");
            app.on_mouse_move(target.left + 70.0, target.top + 2.0);
            match mode {
                0 => {
                    assert!(app.on_edit_key(0x1b, false, false));
                }
                1 => {
                    assert!(app.cancel_navigation_library_drag());
                }
                _ => {
                    app.end_drag_at(800.0, target.top);
                }
            }
            assert!(!app.is_dragging());
            app.end_drag_at(target.left + 70.0, target.top + 2.0);
            assert_eq!(names(app), original);
        }
    });
}

#[test]
fn pending_click_and_drop_keep_the_painted_library_identity_after_refresh() {
    with_fixture(|app, _, _| {
        let source = library(app, "学习笔记");
        let target = library(app, "资料库");
        let point = press(app, "资料库");
        app.shell
            .reorder_library(&source.id, &target.id, false)
            .unwrap();
        app.end_drag_at(point.0, point.1);
        let index = app.shell.selected_library().unwrap();
        assert_eq!(
            app.shell.workspace().unwrap().libraries[index].id,
            target.id
        );
        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        hold(app);
        let drop = rect(app, "项目文档");
        // 下一帧绘制前刷新就会改变实时行号。
        app.shell
            .reorder_library(&target.id, &source.id, false)
            .unwrap();
        app.end_drag_at(drop.left + 70.0, drop.bottom - 2.0);
        assert_eq!(names(app), ["工作记录", "资料库", "项目文档", "学习笔记"]);
    });
}

#[test]
fn pending_library_hold_does_not_swallow_another_regions_wheel() {
    let fixture = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(fixture.service()).unwrap();
    app.nav.library_drag = Some(LibraryDrag {
        root: PathBuf::new(),
        source: "library".into(),
        start: (20.0, 100.0),
        pointer: (20.0, 100.0),
        pressed_at: Instant::now(),
        active: false,
        cancelled: false,
    });
    app.side.layout.content = Rect::new(300.0, 100.0, 600.0, 700.0);
    app.side.layout.content_height = 2000.0;
    for expected in [theme::SCROLL_STEP, theme::SCROLL_STEP * 2.0] {
        app.on_wheel(400.0, 300.0, -120);
        assert_eq!(app.side.scroll, expected);
        assert!(app.nav.library_drag.as_ref().unwrap().cancelled);
        assert!(!app.navigation_library_drag_active());
    }
}

#[test]
fn edge_hold_scrolls_and_wheel_before_hold_cancels() {
    with_fixture(|app, _, _| {
        for i in 0..15 {
            app.shell
                .create_library("knowledge-base", &format!("更多资料{i}"))
                .unwrap();
        }
        app.paint(HWND::default()).unwrap();
        press(app, "资料库");
        hold(app);
        let area = app.nav_layout.scroll_area;
        app.on_mouse_move(area.left + 70.0, area.bottom - 5.0);
        app.on_timer(HWND::default(), platform::TIMER_NAVIGATION_DRAG);
        assert!(app.nav.scroll > 0.0);
        assert!(app
            .take_timer_requests()
            .contains(&(platform::TIMER_NAVIGATION_DRAG, 40)));
        app.cancel_navigation_library_drag();
        app.nav.scroll = 0.0;
        app.paint(HWND::default()).unwrap();
        let point = press(app, "资料库");
        let original = names(app);
        app.on_wheel(point.0, point.1, -120);
        app.end_drag_at(point.0, point.1);
        assert_eq!(names(app), original);
    });
}

#[test]
fn menu_hide_persists_in_collapsed_and_expanded_navigation_and_settings_restore_it() {
    with_fixture(|app, root, snapshot| {
        for (collapsed, item) in [(false, NavItem::Inbox), (true, NavItem::Recent)] {
            app.state.navigation_collapsed = collapsed;
            app.paint(HWND::default()).unwrap();
            let r = app.nav_layout.rect_of(NavHit::Item(item)).unwrap();
            app.on_right_click(r.left + 15.0, r.top + 15.0);
            assert_eq!(
                app.overlays.menu.as_ref().unwrap().items[0].action,
                MenuAction::HideNavigation(item)
            );
            if !collapsed {
                save_frame(app, snapshot, "navigation-hide-menu");
            }
            app.activate_menu_item(0, 0);
            app.paint(HWND::default()).unwrap();
            assert!(app.nav_layout.rect_of(NavHit::Item(item)).is_none());
            let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))));
            let value = reopened.read(app_settings::descriptor(HIDDEN_KEY).unwrap());
            assert!(
                matches!(value, SettingValue::Text(hidden) if hidden.split(',').any(|id| id == item.id()))
            );
            // 已有的设置开关可以恢复被隐藏的条目。
            app.edit_navigation_preferences(Action::Toggle(item));
            app.paint(HWND::default()).unwrap();
            assert!(app.nav_layout.rect_of(NavHit::Item(item)).is_some());
        }
    });
}

#[test]
fn dropping_on_fixed_item_promotes_library_and_persists_without_touching_workspace_files() {
    with_fixture(|app, root, snapshot| {
        let learning = library(app, "学习笔记");
        let note = PathBuf::from(&learning.path).join("保留的笔记.md");
        std::fs::write(&note, "# promotion check\n\nKeep this note open.\n").unwrap();
        assert!(app.shell.open_file(&note));
        app.shell
            .active_buffer_mut()
            .unwrap()
            .insert("unsaved text\n");
        let buffer_text = app.shell.active_buffer_mut().unwrap().text().to_owned();
        let selected_id = app
            .shell
            .selected_library()
            .map(|index| app.shell.workspace().unwrap().libraries[index].id.clone());
        assert_eq!(selected_id.as_deref(), Some(learning.id.as_str()));

        let libraries_path = mochi_core::paths::libraries_file(root);
        let libraries_before = std::fs::read(&libraries_path).unwrap();
        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        let schedule = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap();
        let x = schedule.left + 70.0;
        let y = schedule.top + schedule.height() * 0.75;
        app.on_mouse_move(x, y);
        save_frame(app, snapshot, "navigation-promote-preview");
        app.end_drag_at(x, y);

        app.paint(HWND::default()).unwrap();
        save_frame(app, snapshot, "navigation-promoted");
        let library_index = app
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &learning.id)
            .unwrap();
        assert_eq!(
            app.nav_layout
                .entries
                .iter()
                .map(|(_, hit)| *hit)
                .filter(|hit| *hit == NavHit::Library(library_index))
                .count(),
            1,
            "a promoted library must paint exactly one row"
        );

        let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))));
        let SettingValue::Text(order) = reopened.read(app_settings::descriptor(ORDER_KEY).unwrap())
        else {
            panic!("navigation order must be stored as text");
        };
        let persisted = Preferences::parse(&order, "");
        let schedule_index = persisted
            .entries
            .iter()
            .position(|entry| entry == &Entry::Fixed(NavItem::Schedule))
            .unwrap();
        assert_eq!(
            persisted.entries.get(schedule_index + 1),
            Some(&Entry::Library(learning.id.clone()))
        );
        assert_eq!(
            persisted.entries.get(schedule_index + 2),
            Some(&Entry::Fixed(NavItem::MochiAi))
        );

        app.settings.reload().unwrap();
        crate::ui::settings_values::load(&app.app_settings);
        assert_eq!(Preferences::read().entries, persisted.entries);
        let collapse = app.nav_layout.rect_of(NavHit::Collapse).unwrap();
        let point = (
            (collapse.left + collapse.right) / 2.0,
            (collapse.top + collapse.bottom) / 2.0,
        );
        app.on_mouse_move(point.0, point.1);
        app.on_click(point.0, point.1);
        app.on_control_pointer_up();
        assert!(app.state.navigation_collapsed);
        app.paint(HWND::default()).unwrap();
        save_frame(app, snapshot, "navigation-promoted-collapsed");
        let schedule_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap()
            .top;
        let promoted_y = rect(app, "学习笔记").top;
        let mochi_ai_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::MochiAi))
            .unwrap()
            .top;
        assert!(schedule_y < promoted_y && promoted_y < mochi_ai_y);

        assert_eq!(
            app.shell
                .selected_library()
                .map(|index| app.shell.workspace().unwrap().libraries[index].id.clone()),
            selected_id
        );
        assert_eq!(app.shell.active().unwrap().path(), Some(note.as_path()));
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), buffer_text);
        assert!(app.shell.active().unwrap().dirty());
        assert!(note.is_file());
        assert_eq!(std::fs::read(&libraries_path).unwrap(), libraries_before);
    });
}

#[test]
fn promoted_libraries_reorder_and_return_to_the_library_group() {
    with_fixture(|app, _, _| {
        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        let schedule = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap();
        let x = schedule.left + 70.0;
        let y = schedule.top + schedule.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);

        app.paint(HWND::default()).unwrap();
        press(app, "项目文档");
        let learning = rect(app, "学习笔记");
        let x = learning.left + 70.0;
        let y = learning.top + learning.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);

        let preferences = Preferences::read();
        let schedule_index = preferences
            .entries
            .iter()
            .position(|entry| entry == &Entry::Fixed(NavItem::Schedule))
            .unwrap();
        assert_eq!(
            &preferences.entries[schedule_index..schedule_index + 4],
            &[
                Entry::Fixed(NavItem::Schedule),
                Entry::Library(library(app, "学习笔记").id),
                Entry::Library(library(app, "项目文档").id),
                Entry::Fixed(NavItem::MochiAi),
            ]
        );

        app.paint(HWND::default()).unwrap();
        press(app, "项目文档");
        let learning = rect(app, "学习笔记");
        let x = learning.left + 70.0;
        let y = learning.top + 1.0;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        let preferences = Preferences::read();
        let schedule_index = preferences
            .entries
            .iter()
            .position(|entry| entry == &Entry::Fixed(NavItem::Schedule))
            .unwrap();
        assert_eq!(
            &preferences.entries[schedule_index..schedule_index + 4],
            &[
                Entry::Fixed(NavItem::Schedule),
                Entry::Library(library(app, "项目文档").id),
                Entry::Library(library(app, "学习笔记").id),
                Entry::Fixed(NavItem::MochiAi),
            ]
        );

        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        let ordinary_library = rect(app, "资料库");
        let x = ordinary_library.left + 70.0;
        let y = ordinary_library.top + 1.0;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        let learning_id = library(app, "学习笔记").id;
        assert!(!Preferences::read().library_is_promoted(&learning_id));
        let order = names(app);
        assert!(
            order.iter().position(|name| name == "学习笔记").unwrap()
                < order.iter().position(|name| name == "资料库").unwrap()
        );

        app.paint(HWND::default()).unwrap();
        press(app, "项目文档");
        let group_index = app
            .shell
            .workspace()
            .unwrap()
            .library_types
            .iter()
            .position(|library_type| library_type.id == "knowledge-base")
            .unwrap();
        let group = app
            .nav_layout
            .rect_of(NavHit::TypeHeader(group_index))
            .unwrap();
        let x = group.left + 70.0;
        let y = group.top + group.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        let project_id = library(app, "项目文档").id;
        assert!(!Preferences::read().library_is_promoted(&project_id));
        let first_knowledge_library = app
            .shell
            .workspace()
            .unwrap()
            .libraries
            .iter()
            .find(|library| library.kind == "knowledge-base")
            .unwrap();
        assert_eq!(first_knowledge_library.id, project_id);
    });
}

#[test]
fn new_libraries_stay_grouped_hidden_items_restore_promotion_and_stale_tokens_are_ignored() {
    with_fixture(|app, root, _| {
        app.shell
            .create_library("knowledge-base", "新建组内库")
            .unwrap();
        app.paint(HWND::default()).unwrap();
        let new_library = library(app, "新建组内库");
        let new_index = app
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &new_library.id)
            .unwrap();
        assert!(!app.nav_layout.promoted_libraries.contains(&new_index));
        assert!(app.nav_layout.rect_of(NavHit::Library(new_index)).is_some());

        let learning = library(app, "学习笔记");
        press(app, "学习笔记");
        let schedule = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap();
        let x = schedule.left + 70.0;
        let y = schedule.top + schedule.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        let new_library_rect = rect(app, "新建组内库");
        let x = new_library_rect.left + 70.0;
        let y = new_library_rect.top + new_library_rect.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        assert!(!Preferences::read().library_is_promoted(&learning.id));
        let group_order = names(app);
        assert!(
            group_order
                .iter()
                .position(|name| name == "学习笔记")
                .unwrap()
                > group_order
                    .iter()
                    .position(|name| name == "新建组内库")
                    .unwrap()
        );

        app.paint(HWND::default()).unwrap();
        press(app, "学习笔记");
        let schedule = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap();
        let x = schedule.left + 70.0;
        let y = schedule.top + schedule.height() * 0.75;
        app.on_mouse_move(x, y);
        app.end_drag_at(x, y);
        let entries_before_hide = Preferences::read().entries;

        app.edit_navigation_preferences(Action::Toggle(NavItem::Schedule));
        app.paint(HWND::default()).unwrap();
        assert_eq!(Preferences::read().entries, entries_before_hide);
        let hidden_library_y = rect(app, "学习笔记").top;
        let mochi_ai_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::MochiAi))
            .unwrap()
            .top;
        assert!(hidden_library_y < mochi_ai_y);

        app.edit_navigation_preferences(Action::Toggle(NavItem::Schedule));
        app.paint(HWND::default()).unwrap();
        assert_eq!(Preferences::read().entries, entries_before_hide);
        let schedule_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap()
            .top;
        let restored_library_y = rect(app, "学习笔记").top;
        let mochi_ai_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::MochiAi))
            .unwrap()
            .top;
        assert!(schedule_y < restored_library_y && restored_library_y < mochi_ai_y);

        let learning_index = app
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &learning.id)
            .unwrap();
        app.set_library_hidden(&learning.id, true);
        app.paint(HWND::default()).unwrap();
        assert!(app
            .nav_layout
            .rect_of(NavHit::Library(learning_index))
            .is_none());
        assert_eq!(Preferences::read().entries, entries_before_hide);

        app.set_library_hidden(&learning.id, false);
        app.paint(HWND::default()).unwrap();
        assert_eq!(Preferences::read().entries, entries_before_hide);
        let restored_library_y = rect(app, "学习笔记").top;
        let schedule_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Schedule))
            .unwrap()
            .top;
        let mochi_ai_y = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::MochiAi))
            .unwrap()
            .top;
        assert!(schedule_y < restored_library_y && restored_library_y < mochi_ai_y);

        let libraries_path = mochi_core::paths::libraries_file(root);
        let mut disk_libraries = app.shell.workspace().unwrap().libraries.clone();
        disk_libraries.retain(|library| library.id != learning.id);
        mochi_core::json2::write(&libraries_path, &disk_libraries).unwrap();
        app.shell.open_workspace(root, || {}).unwrap();
        app.paint(HWND::default()).unwrap();

        assert!(!app
            .shell
            .workspace()
            .unwrap()
            .libraries
            .iter()
            .any(|library| library.id == learning.id));
        assert!(!app
            .nav
            .painted_libraries
            .iter()
            .any(|id| id == &learning.id));
        let painted_libraries = app.nav.painted_libraries.clone();
        assert!(!app.nav_layout.entries.iter().any(|(_, hit)| match hit {
            NavHit::Library(index) => painted_libraries
                .get(*index)
                .is_some_and(|id| id == &learning.id),
            _ => false,
        }));

        let new_index = app
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &new_library.id)
            .unwrap();
        assert!(!app.nav_layout.promoted_libraries.contains(&new_index));
        assert!(app.nav_layout.rect_of(NavHit::Library(new_index)).is_some());
    });
}

#[test]
fn reorder_preserves_other_types_and_latest_metadata_and_aborts_on_invalid_storage() {
    with_fixture(|app, root, _| {
        let source = library(app, "学习笔记");
        let target = library(app, "资料库");
        let path = mochi_core::paths::libraries_file(root);
        let mut disk = app.shell.workspace().unwrap().libraries.clone();
        let other = mochi_core::domain::Library {
            id: "other-kind".into(),
            name: "其他类型".into(),
            kind: "problem-set".into(),
            ..Default::default()
        };
        disk.insert(2, other.clone());
        disk.iter_mut().find(|l| l.id == target.id).unwrap().icon = Some("book".into());
        mochi_core::json2::write(&path, &disk).unwrap();
        assert!(app
            .shell
            .reorder_library(&source.id, &target.id, false)
            .unwrap());
        assert_eq!(app.shell.workspace().unwrap().libraries[2], other);
        assert_eq!(library(app, "资料库").icon.as_deref(), Some("book"));
        assert!(app
            .shell
            .reorder_library(&source.id, &other.id, false)
            .is_err());
        let original = names(app);
        std::fs::write(&path, "broken json").unwrap();
        assert!(app
            .shell
            .reorder_library(&target.id, &source.id, false)
            .is_err());
        assert_eq!(names(app), original);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken json");
    });
}

#[test]
fn dropping_in_gap_or_margin_of_top_nav_still_promotes_library() {
    with_fixture(|app, _, _| {
        let learning = library(app, "学习笔记");
        let home = app.nav_layout.rect_of(NavHit::Item(NavItem::Home)).unwrap();
        let inbox = app
            .nav_layout
            .rect_of(NavHit::Item(NavItem::Inbox))
            .unwrap();
        let gap_y = (home.bottom + inbox.top) * 0.5;
        let margin_x = app.nav_layout.scroll_area.left + 2.0;

        press(app, "学习笔记");
        app.on_mouse_move(margin_x, gap_y);
        assert!(app.navigation_library_drag_active());
        app.end_drag_at(margin_x, gap_y);
        app.paint(HWND::default()).unwrap();

        assert!(Preferences::read().library_is_promoted(&learning.id));
        let promoted_index = app
            .nav
            .painted_libraries
            .iter()
            .position(|id| id == &learning.id)
            .unwrap();
        assert!(app.nav_layout.promoted_libraries.contains(&promoted_index));
    });
}
