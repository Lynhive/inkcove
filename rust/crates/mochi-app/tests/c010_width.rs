//! C-010 #46：三栏共用一个编辑器至少 300px 的宽度预算。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::tabs::MainView;
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::chrome::{Chrome, ChromeState, RightPanel, WorkspaceView};
use mochi_app::ui::layout::{NodeKey, Rect};

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    (runtime, dir)
}

fn editor_runtime() -> (Runtime, tempfile::TempDir) {
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    assert_eq!(rt.main_view, MainView::Editor);
    (rt, dir)
}

fn width(rect: Rect) -> f32 {
    rect.width()
}

fn assert_editor_budget(chrome: &Chrome, w: f32, label: &str) {
    let editor = chrome.tree.rect(chrome.editor);
    let column = chrome.tree.rect(chrome.editor_column);
    assert!(
        width(editor) >= 300.0,
        "{label}: editor width {} < 300 at window {w}",
        width(editor)
    );
    assert!(
        width(column) >= 300.0,
        "{label}: editor column width {} < 300 at window {w}",
        width(column)
    );
    assert!(
        (editor.right - column.right).abs() < 0.01 && (editor.left - column.left).abs() < 0.01,
        "{label}: editor and its column must use the same real geometry"
    );
    let tab = chrome.tree.rect(chrome.tab_bar);
    assert!(
        (tab.left - column.left).abs() < 0.01 && (tab.right - column.right).abs() < 0.01,
        "{label}: tab strip geometry follows the editor column"
    );
}

fn visible_widths(chrome: &Chrome) -> (f32, f32, f32) {
    let nav = chrome.tree.rect(chrome.navigation);
    let side = chrome.tree.rect(chrome.sidebar);
    let right = chrome.tree.rect(chrome.right_sidebar);
    (width(nav), width(side), width(right))
}

/// 旧 bug 的偏好量级放在 1000 宽窗口里：编辑器仍要够用，偏好不被求解器写回。
#[test]
fn overwide_preferences_keep_editor_usable() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = editor_runtime();
    rt.nav_collapsed = Some(false);
    rt.navigation_width = 260.0;
    rt.sidebar_width = 600.0;
    rt.ai_panel_width = 450.0;
    rt.outline_visible = true;

    let chrome = rt.build_chrome(1000.0, 700.0);
    assert_editor_budget(&chrome, 1000.0, "overwide preferences");
    assert!(!chrome.tree.is_hidden(chrome.sidebar), "workspace sidebar stays visible");
    assert!(width(chrome.tree.rect(chrome.sidebar)) >= 180.0);
    if !chrome.tree.is_hidden(chrome.right_sidebar) {
        assert!(width(chrome.tree.rect(chrome.right_sidebar)) >= 340.0);
    }
    let cols = visible_widths(&chrome);
    assert!((cols.0 + cols.1 + cols.2 + width(chrome.tree.rect(chrome.editor)) - 1000.0).abs() < 0.01,
        "effective columns must fill the window without overlap");

    // 这次只是投影：用户拖出来的偏好原样留着，下一次求解仍从它们出发。
    assert_eq!(rt.nav_collapsed, Some(false));
    assert_eq!(rt.navigation_width, 260.0);
    assert_eq!(rt.sidebar_width, 600.0);
    assert_eq!(rt.ai_panel_width, 450.0);
    assert!(rt.outline_visible);
}

/// 拖到边界时不能靠挤掉另一块可见面板来「成功」；上限外继续拖也不越界。
#[test]
fn drag_stops_at_budget_without_squeezing_visible_panels() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = editor_runtime();

    // 960×700 默认：导航折叠 60、工作区侧栏 260、右栏可见。先记有效值。
    let before = rt.build_chrome(960.0, 700.0);
    assert_editor_budget(&before, 960.0, "before sidebar drag");
    let (nav_before, side_before, right_before) = visible_widths(&before);
    assert!(right_before > 0.0, "right outline is visible before the drag");
    let side_rect = before.tree.rect(before.sidebar);
    let y = (side_rect.top + side_rect.bottom) * 0.5;
    let x = side_rect.right - 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("sidebar resize hit");
    assert!(matches!(action, mochi_app::platform_macos::actions::ChromeAction::Resize { key: NodeKey::SidebarResize, .. }));
    rt.apply_chrome_action(action);
    rt.pointer_drag(x + 5000.0, y);
    let after = rt.build_chrome(960.0, 700.0);
    assert_editor_budget(&after, 960.0, "after sidebar drag");
    let (nav_after, side_after, right_after) = visible_widths(&after);
    assert!((nav_after - nav_before).abs() < 0.01, "drag must not resize navigation");
    assert!((side_after - side_before).abs() < 0.01, "sidebar is already at its allowed max");
    assert!((right_after - right_before).abs() < 0.01, "drag must not squeeze the right panel");
    rt.pointer_up(x + 5000.0, y);

    // 关掉右栏腾出空间后，同一个拖柄应能真实长到 600 并在边界停住。
    rt.outline_visible = false;
    rt.sidebar_width = 260.0;
    let before = rt.build_chrome(960.0, 700.0);
    let (nav_before, side_before, right_before) = visible_widths(&before);
    assert_eq!(right_before, 0.0);
    let side_rect = before.tree.rect(before.sidebar);
    let y = (side_rect.top + side_rect.bottom) * 0.5;
    let x = side_rect.right - 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("sidebar resize hit without right panel");
    rt.apply_chrome_action(action);
    rt.pointer_drag(x + 5000.0, y);
    let after = rt.build_chrome(960.0, 700.0);
    assert_editor_budget(&after, 960.0, "sidebar after growing");
    let (nav_after, side_after, right_after) = visible_widths(&after);
    assert!((nav_after - nav_before).abs() < 0.01);
    assert!(side_after > side_before + 100.0, "with room the sidebar actually grows");
    assert!((side_after - 600.0).abs() < 0.01, "stop at sidebar max");
    assert_eq!(right_after, 0.0);
    rt.pointer_up(x + 5000.0, y);

    // 右栏自己的上限：把它的偏好从 340 往左拖，只能到留给编辑器的余量。
    rt.outline_visible = true;
    rt.sidebar_width = 180.0;
    rt.ai_panel_width = 340.0;
    let before = rt.build_chrome(960.0, 700.0);
    let (nav_before, side_before, right_before) = visible_widths(&before);
    assert!(right_before > 0.0);
    let right_rect = before.tree.rect(before.right_sidebar);
    let y = (right_rect.top + right_rect.bottom) * 0.5;
    let x = right_rect.left + 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("right resize hit");
    assert!(matches!(action, mochi_app::platform_macos::actions::ChromeAction::Resize { key: NodeKey::RightSidebarResize, .. }));
    rt.apply_chrome_action(action);
    rt.pointer_drag(0.0, y);
    let after = rt.build_chrome(960.0, 700.0);
    assert_editor_budget(&after, 960.0, "right after growing");
    let (nav_after, side_after, right_after) = visible_widths(&after);
    assert!((nav_after - nav_before).abs() < 0.01);
    assert!((side_after - side_before).abs() < 0.01);
    assert!(right_after > right_before + 50.0, "right panel grows only into its allowed budget");
    assert!((right_after - 420.0).abs() < 0.01, "960-60-180-300 = 420");
    rt.pointer_up(0.0, y);

    // 导航自己也不是例外：展开后有手柄，向右拖只能在保留侧栏与编辑器的余量内。
    rt.nav_collapsed = Some(false);
    rt.navigation_width = 220.0;
    let before = rt.build_chrome(960.0, 700.0);
    let (nav_before, side_before, _right_before) = visible_widths(&before);
    let nav_rect = before.tree.rect(before.navigation);
    let y = (nav_rect.top + nav_rect.bottom) * 0.5;
    let x = nav_rect.right - 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("navigation resize hit");
    assert!(matches!(action, mochi_app::platform_macos::actions::ChromeAction::Resize { key: NodeKey::NavigationResize, .. }));
    rt.apply_chrome_action(action);
    rt.pointer_drag(x + 5000.0, y);
    let after = rt.build_chrome(960.0, 700.0);
    assert_editor_budget(&after, 960.0, "navigation after growing");
    let (nav_after, side_after, _right_after) = visible_widths(&after);
    assert!(nav_after > nav_before + 10.0, "navigation grows into the room");
    assert!((side_after - side_before).abs() < 0.01, "navigation drag must not shrink the sidebar");
    rt.pointer_up(x + 5000.0, y);
}

/// 窄窗只是投影：关右栏、压侧栏，但偏好原样保留，回到宽窗全部恢复。
#[test]
fn shrinking_and_regrowing_restores_the_same_preferences() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = editor_runtime();
    rt.nav_collapsed = Some(false);
    rt.navigation_width = 220.0;
    rt.sidebar_width = 350.0;
    rt.ai_panel_width = 420.0;
    rt.outline_visible = true;

    let wide = rt.build_chrome(1400.0, 700.0);
    assert_editor_budget(&wide, 1400.0, "wide");
    let (nav_wide, side_wide, right_wide) = visible_widths(&wide);
    assert!(right_wide > 0.0);
    assert!((nav_wide - 220.0).abs() < 0.01);
    assert!((side_wide - 350.0).abs() < 0.01);
    assert!((right_wide - 420.0).abs() < 0.01);

    let narrow = rt.build_chrome(700.0, 700.0);
    assert_editor_budget(&narrow, 700.0, "narrow");
    let (nav_narrow, side_narrow, right_narrow) = visible_widths(&narrow);
    assert!(nav_narrow > 0.0);
    assert!(side_narrow >= 180.0 && side_narrow < side_wide, "sidebar shrinks but stays valid");
    assert_eq!(right_narrow, 0.0, "right panel is the first thing the narrow layout gives up");
    assert!(narrow.tree.is_hidden(narrow.right_sidebar));
    assert_eq!(rt.navigation_width, 220.0, "projection must not write the preference");
    assert_eq!(rt.sidebar_width, 350.0);
    assert_eq!(rt.ai_panel_width, 420.0);
    assert_eq!(rt.nav_collapsed, Some(false));
    assert!(rt.outline_visible, "closed-for-space is not the user's outline preference");

    let regrown = rt.build_chrome(1400.0, 700.0);
    assert_editor_budget(&regrown, 1400.0, "regrown");
    let (nav_regrown, side_regrown, right_regrown) = visible_widths(&regrown);
    assert!((nav_regrown - nav_wide).abs() < 0.01);
    assert!((side_regrown - side_wide).abs() < 0.01);
    assert!((right_regrown - right_wide).abs() < 0.01);
}

/// 议程停靠是保留旧优先级的特例：紧凑导航、保检查器和正文，不按普通布局先弃右栏。
#[test]
fn docked_agenda_inspector_keeps_its_existing_priority() {
    let mut state = ChromeState::default();
    state.view = WorkspaceView::Editor;
    state.navigation_collapsed = false;
    state.navigation_width = 220.0;
    state.sidebar_visible = true;
    state.sidebar_width = 300.0;
    state.ai_panel_width = 420.0;
    state.right_panel = RightPanel::AgendaInspector;
    state.agenda_panel_docked = true;

    let chrome = Chrome::build(&state, Rect::new(0.0, 0.0, 760.0, 700.0));
    assert!(chrome.agenda_responsive_compact_navigation);
    assert_editor_budget(&chrome, 760.0, "agenda docked");
    let nav = width(chrome.tree.rect(chrome.navigation));
    assert!((nav - 60.0).abs() < 0.01, "agenda compacts nav first, got {nav}");
    assert!(chrome.tree.is_hidden(chrome.sidebar), "agenda drops sidebar to retain inspector");
    let inspector = width(chrome.tree.rect(chrome.right_sidebar));
    assert!(!chrome.tree.is_hidden(chrome.right_sidebar));
    assert!(inspector >= 320.0, "docked inspector keeps its 320px floor, got {inspector}");
    // 隐藏/紧凑是投影，偏好值没被改。
    assert_eq!(state.navigation_width, 220.0);
    assert_eq!(state.sidebar_width, 300.0);
    assert!(state.sidebar_visible);

}
