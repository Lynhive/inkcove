//! C-010 #46：宽度预算的纯求解穷举（不依赖窗口、字体或运行时状态）。

use super::*;

fn ordinary_state(collapsed: bool, sidebar_visible: bool, right_visible: bool) -> ChromeState {
    let mut state = ChromeState::default();
    state.view = WorkspaceView::Editor;
    state.navigation_collapsed = collapsed;
    state.navigation_width = 220.0;
    state.sidebar_visible = sidebar_visible;
    state.sidebar_width = 300.0;
    state.outline_in_ai_sidebar = right_visible;
    state.ai_panel_width = 420.0;
    state
}

#[test]
fn ordinary_width_budget_holds_for_every_combination() {
    let widths_to_try = [480.0, 600.0, 760.0, 800.0, 1000.0, 1310.0, 1600.0];
    let side_prefs = [180.0, 300.0, 600.0];
    let right_prefs = [340.0, 450.0];

    for width in widths_to_try {
        for collapsed in [false, true] {
            for sidebar_visible in [false, true] {
                for sidebar_pref in side_prefs {
                    for right_visible in [false, true] {
                        for right_pref in right_prefs {
                            let mut state = ChromeState::default();
                            state.view = WorkspaceView::Editor;
                            state.navigation_collapsed = collapsed;
                            state.navigation_width = 220.0;
                            state.sidebar_visible = sidebar_visible;
                            state.sidebar_width = sidebar_pref;
                            state.outline_in_ai_sidebar = right_visible;
                            state.ai_panel_width = right_pref;

                            let solved = solve_widths(&state, width);
                            assert!(solved.editor >= MIN_EDITOR_WIDTH - 0.01,
                                "W={width} collapsed={collapsed} side={sidebar_pref}/{sidebar_visible} right={right_pref}/{right_visible}: editor={}", solved.editor);
                            let sum = solved.navigation + solved.sidebar + solved.right_sidebar + solved.editor;
                            assert!((sum - width).abs() < 0.02, "W={width}: columns {sum} must fill window");
                            assert!(solved.navigation >= 0.0 && solved.sidebar >= 0.0);
                            assert!(solved.right_sidebar >= 0.0);
                            if solved.sidebar_visible {
                                assert!(solved.sidebar >= SIDEBAR_MIN_WIDTH - 0.01);
                            }
                            if solved.right_sidebar_visible {
                                assert!(solved.right_sidebar >= theme::tokens().clamps.ai_panel_min - 0.01);
                            }
                            // 普通布局：右栏比工作区侧栏先退出。若侧栏想要却放不下，
                            // 剩下的空间一定更不够右栏的最小宽。
                            if sidebar_visible && !solved.sidebar_visible {
                                assert!(!solved.right_sidebar_visible,
                                    "W={width}: right must not survive after sidebar had to be dropped");
                            }
                            assert!(!solved.agenda_responsive_compact_navigation);
                            // 求解只读快照，不改用户偏好。
                            assert_eq!(state.sidebar_width, sidebar_pref);
                            assert_eq!(state.ai_panel_width, right_pref);
                            assert_eq!(state.navigation_collapsed, collapsed);
                            assert_eq!(state.sidebar_visible, sidebar_visible);
                            assert_eq!(state.outline_in_ai_sidebar, right_visible);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_policy_is_specific_not_accidental() {
    // 默认 960：折叠导航 60 + 侧栏 260 + 右栏 340 + 编辑器 300。
    let mut state = ordinary_state(true, true, true);
    state.sidebar_width = 260.0;
    state.ai_panel_width = 420.0;
    let solved = solve_widths(&state, 960.0);
    assert_eq!((solved.navigation, solved.sidebar, solved.right_sidebar, solved.editor),
               (60.0, 260.0, 340.0, 300.0));

    // 1000 宽、展开导航 220、侧栏想 600、右栏想 450：先保侧栏到 480，
    // 右栏没有达到最小宽所以退出，编辑器正好 300。
    let mut state = ordinary_state(false, true, true);
    state.sidebar_width = 600.0;
    state.ai_panel_width = 450.0;
    let solved = solve_widths(&state, 1000.0);
    assert_eq!((solved.navigation, solved.sidebar, solved.right_sidebar, solved.editor),
               (220.0, 480.0, 0.0, 300.0));
    assert!(solved.sidebar_visible && !solved.right_sidebar_visible);

    // 480 最小窗：导航 60 + 编辑器 420；两个侧栏都不足最小宽，只能退出，不能
    // 以 50px 的「仍可见」假象留下。偏好完全不动。
    let mut state = ordinary_state(true, true, true);
    state.sidebar_width = 600.0;
    state.ai_panel_width = 450.0;
    let solved = solve_widths(&state, 480.0);
    assert_eq!((solved.navigation, solved.sidebar, solved.right_sidebar, solved.editor),
               (60.0, 0.0, 0.0, 420.0));
    assert!(!solved.sidebar_visible && !solved.right_sidebar_visible);
    assert_eq!(state.sidebar_width, 600.0);
    assert!(state.sidebar_visible && state.outline_in_ai_sidebar);
}

#[test]
fn a_wider_window_restores_the_same_preferences() {
    let mut state = ordinary_state(false, true, true);
    state.navigation_width = 220.0;
    state.sidebar_width = 350.0;
    state.ai_panel_width = 420.0;

    let narrow = solve_widths(&state, 700.0);
    assert!(narrow.editor >= MIN_EDITOR_WIDTH - 0.01);
    assert!(narrow.sidebar_visible);
    assert!(narrow.sidebar >= SIDEBAR_MIN_WIDTH - 0.01);
    assert!(!narrow.right_sidebar_visible);

    let wide = solve_widths(&state, 1400.0);
    assert_eq!((wide.navigation, wide.sidebar, wide.right_sidebar, wide.editor),
               (220.0, 350.0, 420.0, 410.0));
    assert_eq!((state.navigation_width, state.sidebar_width, state.ai_panel_width),
               (220.0, 350.0, 420.0));
}

#[test]
fn docked_agenda_keeps_its_own_priority_and_editor_floor() {
    let mut state = ordinary_state(false, true, true);
    state.sidebar_width = 300.0;
    state.ai_panel_width = 420.0;
    state.right_panel = RightPanel::AgendaInspector;
    state.agenda_panel_docked = true;

    let solved = solve_widths(&state, 760.0);
    assert!(solved.agenda_responsive_compact_navigation);
    assert_eq!(solved.navigation, 60.0);
    assert!(!solved.sidebar_visible);
    assert!(solved.right_sidebar_visible);
    assert!(solved.right_sidebar >= MIN_DOCKED_INSPECTOR_WIDTH);
    assert!(solved.editor >= MIN_EDITOR_WIDTH - 0.01);
    assert!((solved.navigation + solved.sidebar + solved.right_sidebar + solved.editor - 760.0).abs() < 0.02);

    // 这里允许检查器小于普通布局的 340 下限——旧特例本来就会把它压到可用宽。
    let tiny = solve_widths(&state, 480.0);
    assert!(tiny.right_sidebar_visible);
    assert!(tiny.right_sidebar < theme::tokens().clamps.ai_panel_min);
    assert!(tiny.editor >= MIN_EDITOR_WIDTH - 0.01);
}
