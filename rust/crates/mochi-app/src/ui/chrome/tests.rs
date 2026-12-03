use super::*;
use crate::ui::draw::DrawCmd;

const VIEW: Rect = Rect {
    left: 0.0,
    top: 0.0,
    right: 1200.0,
    bottom: 800.0,
};

/// 大多数几何用例验的是编辑器视图（三栏俱全）。
fn editor_state() -> ChromeState {
    ChromeState {
        view: WorkspaceView::Editor,
        main_file_open: true,
        ..Default::default()
    }
}

fn painted(state: &ChromeState) -> (Chrome, DrawList) {
    let chrome = Chrome::build(state, VIEW);
    let mut list = DrawList::new();
    chrome.paint(state, &mut list);
    assert!(list.finish().is_ok(), "裁剪栈没配平");
    (chrome, list)
}

/// 查找覆盖指定坐标点的最后一条矩形绘制指令颜色，即该像素的最终着色结果。
fn color_at(list: &DrawList, x: f32, y: f32) -> Option<u32> {
    list.cmds().iter().rev().find_map(|c| match c {
        DrawCmd::Rect { rect, color } | DrawCmd::RoundedRect { rect, color, .. }
            if rect.contains(x, y) =>
        {
            Some(*color)
        }
        _ => None,
    })
}

#[test]
fn hidden_title_bar_entries_release_space_and_can_be_restored() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    let descriptor = app_settings::descriptor("navigation.titleBar.assistant").unwrap();
    let original = Chrome::build(&editor_state(), VIEW);
    let ai = original.tree.rect(original.ai_toggle);
    settings.write(descriptor, &SettingValue::Bool(false));
    super::super::settings_values::load(&settings);
    let hidden = Chrome::build(&editor_state(), VIEW);
    assert!(hidden.tree.rect(hidden.ai_toggle).is_empty());
    assert_eq!(hidden.tree.rect(hidden.notifications_toggle), ai);
    assert_eq!(
        hidden.hit(ai.left + 2.0, ai.top + 2.0),
        Some(NodeKey::TitleBarNotifications)
    );
    settings.write(descriptor, &SettingValue::Bool(true));
    super::super::settings_values::load(&settings);
    let restored = Chrome::build(&editor_state(), VIEW);
    assert_eq!(restored.tree.rect(restored.ai_toggle), ai);
    super::super::settings_values::reset();
}

#[test]
fn the_default_layout_matches_the_electron_geometry() {
    let state = editor_state();
    let chrome = Chrome::build(&state, VIEW);

    // 标题栏 32 通栏
    assert_eq!(
        chrome.tree.rect(chrome.title_bar),
        Rect::new(0.0, 0.0, 1200.0, 32.0)
    );
    // 导航 220 + 侧栏 260 → 编辑器列从 480 起
    assert_eq!(
        chrome.tree.rect(chrome.navigation),
        Rect::new(0.0, 32.0, 220.0, 800.0)
    );
    assert_eq!(
        chrome.tree.rect(chrome.sidebar),
        Rect::new(220.0, 32.0, 480.0, 800.0)
    );
    // 右侧栏默认关着，编辑器列吃满剩余
    assert_eq!(
        chrome.tree.rect(chrome.editor_column),
        Rect::new(480.0, 32.0, 1200.0, 800.0)
    );
    assert!(chrome.tree.is_hidden(chrome.right_sidebar));
}

#[test]
fn the_status_bar_spans_only_the_editor_column() {
    // 状态栏只占编辑器列的宽度。
    let state = editor_state();
    let chrome = Chrome::build(&state, VIEW);
    let status = chrome.tree.rect(chrome.status_bar);

    assert_eq!(status.left, 480.0);
    assert_eq!(status.right, 1200.0);
    assert_eq!(status.bottom, 800.0);
    assert_eq!(status.height(), 24.0);
    // 侧栏（220..480）最底下那格属于侧栏，状态栏没有伸到它上面
    assert_eq!(chrome.hit(300.0, 795.0), Some(NodeKey::Sidebar));
    // 导航轨（0..220）同理
    assert_eq!(chrome.hit(100.0, 795.0), Some(NodeKey::Navigation));
}

#[test]
fn opening_the_ai_panel_shrinks_the_editor_column_by_exactly_its_width() {
    let mut state = editor_state();
    let before = Chrome::build(&state, VIEW).tree.rect(NodeId::ROOT);
    let _ = before;
    let closed = Chrome::build(&state, VIEW);
    let closed_width = closed.tree.rect(closed.editor_column).width();

    state.ai_panel_open = true;
    let open = Chrome::build(&state, VIEW);
    assert_eq!(open.tree.rect(open.right_sidebar).width(), 420.0);
    assert_eq!(
        closed_width - open.tree.rect(open.editor_column).width(),
        420.0
    );
}

#[test]
fn the_outline_placement_alone_is_enough_to_show_the_right_sidebar() {
    // showRightSidebar = aiPanelOpen || outlineInAISidebar
    let mut state = editor_state();
    state.ai_panel_open = false;
    state.outline_in_ai_sidebar = true;
    let chrome = Chrome::build(&state, VIEW);
    assert!(!chrome.tree.is_hidden(chrome.right_sidebar));
}

#[test]
fn hiding_the_sidebar_gives_its_width_to_the_editor_column() {
    let mut state = editor_state();
    state.sidebar_visible = false;
    let chrome = Chrome::build(&state, VIEW);

    assert_eq!(chrome.tree.rect(chrome.sidebar), Rect::ZERO);
    // 编辑器列从导航右缘接上，不留空隙
    assert_eq!(chrome.tree.rect(chrome.editor_column).left, 220.0);
    assert_eq!(chrome.hit(300.0, 400.0), Some(NodeKey::Editor));
}

#[test]
fn a_collapsed_navigation_is_60_wide_and_has_no_resize_handle() {
    let mut state = editor_state();
    state.navigation_collapsed = true;
    let chrome = Chrome::build(&state, VIEW);

    assert_eq!(chrome.tree.rect(chrome.navigation).width(), 60.0);
    assert!(chrome.tree.is_hidden(chrome.navigation_resize));
    // 折叠时点导航右缘拿到的是导航本身，不是手柄
    assert_eq!(chrome.hit(58.0, 400.0), Some(NodeKey::Navigation));
}

#[test]
fn the_resize_handles_sit_on_the_inner_edges_of_their_panels() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let chrome = Chrome::build(&state, VIEW);

    // 导航手柄贴右缘
    assert_eq!(
        chrome.tree.rect(chrome.navigation_resize),
        Rect::new(216.0, 32.0, 220.0, 800.0)
    );
    // AI 面板手柄贴左缘
    assert_eq!(
        chrome.tree.rect(chrome.right_sidebar_resize),
        Rect::new(780.0, 32.0, 784.0, 800.0)
    );

    assert_eq!(chrome.hit(218.0, 400.0), Some(NodeKey::NavigationResize));
    assert_eq!(chrome.hit(782.0, 400.0), Some(NodeKey::RightSidebarResize));
}

#[test]
fn outer_splitters_keep_four_dip_visuals_but_accept_an_eight_dip_grab_area() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let chrome = Chrome::build(&state, VIEW);

    // 绘制和布局用的矩形仍保持样式变量规定的原始宽度。
    assert_eq!(chrome.tree.rect(chrome.navigation_resize).width(), 4.0);
    assert_eq!(chrome.tree.rect(chrome.sidebar_resize).width(), 4.0);
    assert_eq!(chrome.tree.rect(chrome.right_sidebar_resize).width(), 4.0);

    // 多出来的四个不可见 DIP 加在所属面板那一侧。
    assert_eq!(chrome.hit(212.1, 400.0), Some(NodeKey::NavigationResize));
    assert_eq!(chrome.hit(472.1, 400.0), Some(NodeKey::SidebarResize));
    assert_eq!(chrome.hit(787.9, 400.0), Some(NodeKey::RightSidebarResize));
}

#[test]
fn expanded_right_splitter_hit_covers_both_sides_without_covering_toolbar_buttons() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let chrome = Chrome::build(&state, VIEW);

    // 右侧栏从 x=780 开始。对称的命中区域向编辑器和面板各延伸八个
    // DIP。第一个工具条按钮仍在 x=788。
    assert_eq!(chrome.hit(772.0, 50.0), Some(NodeKey::RightSidebarResize));
    assert_eq!(chrome.hit(779.9, 50.0), Some(NodeKey::RightSidebarResize));
    assert_eq!(chrome.hit(788.0, 50.0), Some(NodeKey::RightSidebarToolbar));
}

#[test]
fn the_ai_toggle_avoids_the_window_control_buttons() {
    let state = editor_state();
    let chrome = Chrome::build(&state, VIEW);
    let toggle = chrome.tree.rect(chrome.ai_toggle);

    // 主题切换按钮位于 AI 开关和窗口控制按钮之间。
    assert_eq!(
        toggle.right,
        1200.0 - theme::tokens().layout.title_bar_controls_width - 32.0
    );
    assert_eq!(toggle.width(), 32.0);
    // 让开的那段仍归标题栏（真实版里那是最小化/最大化/关闭）
    assert_eq!(chrome.hit(1150.0, 16.0), Some(NodeKey::TitleBar));
    assert_eq!(chrome.hit(1018.0, 16.0), Some(NodeKey::TitleBarAiToggle));
    assert_eq!(chrome.hit(1050.0, 16.0), Some(NodeKey::TitleBarThemeToggle));
    assert_eq!(chrome.tree.rect(chrome.theme_toggle).left, toggle.right);
}

#[test]
fn the_editor_column_is_the_one_that_gets_squeezed_on_a_narrow_window() {
    // min-w-0：窗口拖到比 导航+侧栏+AI面板 还窄时，被挤扁的是编辑器列
    let mut state = editor_state();
    state.ai_panel_open = true;
    let narrow = Rect::new(0.0, 0.0, 700.0, 600.0);
    let chrome = Chrome::build(&state, narrow);

    assert_eq!(chrome.tree.rect(chrome.navigation).width(), 220.0);
    assert_eq!(chrome.tree.rect(chrome.sidebar).width(), 260.0);
    // AI 面板被钳到 max(340, 700*0.45=315) = 340
    assert_eq!(chrome.tree.rect(chrome.right_sidebar).width(), 340.0);
    assert_eq!(chrome.tree.rect(chrome.editor_column).width(), 0.0);
}

#[test]
fn docked_agenda_inspector_stays_in_bounds_at_narrow_widths() {
    let mut state = editor_state();
    state.agenda_panel_docked = true;
    state.right_panel = RightPanel::AgendaInspector;

    for (width, sidebar_visible) in [(760.0, false), (1024.0, true)] {
        let viewport = Rect::new(0.0, 0.0, width, 700.0);
        let chrome = Chrome::build(&state, viewport);
        let navigation = chrome.tree.rect(chrome.navigation);
        let sidebar = chrome.tree.rect(chrome.sidebar);
        let main = chrome.tree.rect(chrome.editor_column);
        let inspector = chrome.tree.rect(chrome.right_sidebar);
        let inspector_body = chrome.tree.rect(chrome.right_sidebar_body);
        let available_inspector_width =
            (viewport.width() - navigation.width() - sidebar.width() - 300.0).max(0.0);
        let configured_inspector_width = theme::tokens()
            .clamps
            .ai_panel(state.ai_panel_width, viewport.width());

        assert!(chrome.agenda_responsive_compact_navigation);
        assert_eq!(navigation.width(), 60.0);
        assert_eq!(chrome.tree.is_hidden(chrome.sidebar), !sidebar_visible);
        assert_eq!(sidebar.is_empty(), !sidebar_visible);
        assert!(
            main.width() >= 300.0,
            "main width: {} at {width}",
            main.width()
        );
        assert_eq!(
            inspector.width(),
            configured_inspector_width.min(available_inspector_width)
        );
        assert!(inspector.width() <= available_inspector_width);
        assert_eq!(inspector.right, viewport.right);
        assert_eq!(inspector_body.right, viewport.right);
        assert!(!chrome.tree.is_hidden(chrome.right_sidebar));
    }

    // Responsive geometry must not turn into a persisted navigation change.
    assert!(!state.navigation_collapsed);
    assert!(state.sidebar_visible);
    assert_eq!(state.ai_panel_width, theme::tokens().layout.ai_panel_width);
}

#[test]
fn each_area_is_painted_with_its_own_background_token() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let (_, list) = painted(&state);
    let p = theme::tokens().palette(false);

    assert_eq!(
        color_at(&list, 100.0, 400.0),
        Some(p.area_navigation_default)
    );
    assert_eq!(color_at(&list, 300.0, 400.0), Some(p.area_sidebar_default));
    assert_eq!(color_at(&list, 600.0, 400.0), Some(p.area_main_default));
    assert_eq!(
        color_at(&list, 900.0, 400.0),
        Some(p.area_assistant_default)
    );
    assert_eq!(color_at(&list, 600.0, 16.0), Some(p.surface)); // 标题栏
}

#[test]
fn the_dark_theme_paints_dark_colors() {
    let mut state = editor_state();
    state.dark = true;
    let (_, list) = painted(&state);
    let p = theme::tokens().palette(true);

    assert_eq!(
        color_at(&list, 100.0, 400.0),
        Some(p.area_navigation_default)
    );
    assert_eq!(color_at(&list, 600.0, 16.0), Some(p.surface));
    // 确认明暗两套主题的配色确实存在差异
    assert_ne!(p.surface, theme::tokens().palette(false).surface);
}

#[test]
fn nothing_from_a_hidden_panel_is_painted() {
    // 右侧栏关着时，工具条/边框都不该出现在指令里
    let state = editor_state();
    let (chrome, list) = painted(&state);
    let toolbar = chrome.tree.rect(chrome.right_sidebar_toolbar);
    assert_eq!(toolbar, Rect::ZERO);
    assert!(list.cmds().iter().all(
        |c| !matches!(c, DrawCmd::Rect { rect, .. } if rect.left >= 780.0 && rect.right <= 784.0)
    ));
}

#[test]
fn the_toolbar_shows_the_pdf_button_only_for_pdf_files() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let chrome = Chrome::build(&state, VIEW);
    assert!(!chrome
        .toolbar_buttons(&state)
        .contains(&RightPanel::Annotations));

    state.active_file_is_pdf = true;
    assert!(chrome
        .toolbar_buttons(&state)
        .contains(&RightPanel::Annotations));
}

#[test]
fn agenda_control_bar_sits_immediately_before_the_assistant_and_can_open_alone() {
    let mut state = ChromeState {
        view: WorkspaceView::Schedule,
        ai_panel_open: true,
        ..Default::default()
    };
    let chrome = Chrome::build(&state, VIEW);
    let buttons = chrome.toolbar_buttons(&state);
    let adjacent = buttons
        .windows(2)
        .any(|pair| pair[0] == RightPanel::AgendaInspector && pair[1] == RightPanel::Assistant);
    assert!(adjacent);

    state.ai_panel_open = false;
    state.agenda_panel_docked = true;
    assert!(state.right_sidebar_visible());
}

#[test]
fn the_outline_button_appears_only_when_the_outline_lives_in_the_sidebar() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    let chrome = Chrome::build(&state, VIEW);
    assert_eq!(
        chrome.toolbar_buttons(&state).first(),
        Some(&RightPanel::Comments)
    );

    state.outline_in_ai_sidebar = true;
    assert_eq!(
        chrome.toolbar_buttons(&state).first(),
        Some(&RightPanel::Outline)
    );
}

#[test]
fn the_active_toolbar_button_gets_a_neutral_selection_background() {
    let mut state = editor_state();
    state.ai_panel_open = true;
    state.right_panel = RightPanel::Assistant;
    let (_, list) = painted(&state);
    let p = theme::tokens().palette(false);
    let tint = p.selection_background_on(p.area_assistant_default);

    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::Rect { color, .. } | DrawCmd::RoundedRect { color, .. } if *color == tint
    )));
}

#[test]
fn the_ai_toggle_lights_up_only_for_the_assistant_view() {
    // AI 面板打开且当前是助手页
    let p = theme::tokens().palette(false);
    let tint = p.selection_background_on(p.surface);

    let mut state = editor_state();
    state.ai_panel_open = true;
    state.right_panel = RightPanel::Pomodoro;
    let (_, list) = painted(&state);
    assert_eq!(color_at(&list, 1018.0, 16.0), Some(p.surface));

    state.right_panel = RightPanel::Assistant;
    let (_, list) = painted(&state);
    assert_eq!(color_at(&list, 1018.0, 16.0), Some(tint));
}

#[test]
fn the_tab_bar_is_tinted_three_percent_over_the_main_area() {
    // index.css: color-mix(in srgb, var(--foreground) 3%, var(--area-main-default))
    let state = editor_state();
    let (chrome, list) = painted(&state);
    let p = theme::tokens().palette(false);
    let tabs = chrome.tree.rect(chrome.tab_bar);

    assert_eq!(
        color_at(&list, tabs.left + 10.0, tabs.top + 5.0),
        Some(theme::mix(p.foreground, p.area_main_default, 0.03))
    );
}

#[test]
fn the_compact_tab_bar_shortens_the_row_and_the_editor_grows_to_match() {
    let mut state = editor_state();
    let normal = Chrome::build(&state, VIEW);
    let normal_editor = normal.tree.rect(normal.editor).height();

    state.compact_tab_bar = true;
    let compact = Chrome::build(&state, VIEW);
    assert_eq!(compact.tree.rect(compact.tab_bar).height(), 33.0);
    assert_eq!(
        compact.tree.rect(compact.editor).height() - normal_editor,
        4.0
    );
}

#[test]
fn the_title_bar_says_only_mochi_even_with_a_workspace_open() {
    // 标题栏仅显示产品名称，不拼接工作区名称。
    let mut state = editor_state();
    state.workspace_name = Some("mochi".to_owned());
    let (_, list) = painted(&state);

    assert!(list.cmds().iter().any(
            |c| matches!(c, DrawCmd::Text { text, style: TextStyle::Title, .. } if text == mochi_i18n::text("ui.chrome.app_name"))
        ));
    assert!(!list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Text { text, .. } if text.contains("mochi"))));
}

#[test]
fn the_status_text_is_drawn_inside_the_status_bar() {
    let mut state = editor_state();
    state.status_text = "771 个文件 · 软件光栅".to_owned();
    let (chrome, list) = painted(&state);
    let bar = chrome.tree.rect(chrome.status_bar);

    let drawn = list
        .cmds()
        .iter()
        .find_map(|c| match c {
            DrawCmd::Text { rect, text, .. } if text.contains("771") => Some(*rect),
            _ => None,
        })
        .expect("状态栏文字没画出来");
    assert!(drawn.top >= bar.top && drawn.bottom <= bar.bottom);
    assert!(drawn.left >= bar.left);
}

#[test]
fn the_home_view_takes_over_the_whole_main_area() {
    // 首页替换掉标签栏、编辑区和状态栏，
    // 左侧栏也不显示
    let state = ChromeState {
        view: WorkspaceView::Home,
        ..Default::default()
    };
    let chrome = Chrome::build(&state, VIEW);

    assert!(chrome.tree.is_hidden(chrome.sidebar), "首页不该显示左侧栏");
    assert!(chrome.tree.is_hidden(chrome.tab_bar), "首页不该有标签栏");
    assert!(chrome.tree.is_hidden(chrome.status_bar), "首页不该有状态栏");
    // 主区从导航轨右缘一路铺到底
    let editor = chrome.tree.rect(chrome.editor);
    assert_eq!(editor.left, 220.0);
    assert_eq!(editor.top, 32.0);
    assert_eq!(editor.bottom, 800.0);
}

#[test]
fn dedicated_views_with_their_own_navigation_keep_the_left_panel_but_drop_the_tab_bar() {
    // 只有首页、最近、小记和收件箱隐藏左侧栏；
    // 日程、墨池 AI 与 Agent 配置把左侧栏换成自己的内容；但它们仍是独立视图，没有标签栏
    for view in [
        WorkspaceView::Schedule,
        WorkspaceView::MochiAi,
        WorkspaceView::AgentConfig,
        WorkspaceView::AiMemory,
    ] {
        let state = ChromeState {
            view,
            ..Default::default()
        };
        let chrome = Chrome::build(&state, VIEW);
        assert!(
            !chrome.tree.is_hidden(chrome.sidebar),
            "{view:?} 该有左侧栏"
        );
        assert!(
            chrome.tree.is_hidden(chrome.tab_bar),
            "{view:?} 不该有标签栏"
        );
        assert!(chrome.tree.is_hidden(chrome.status_bar));
    }
    for view in [
        WorkspaceView::Recent,
        WorkspaceView::QuickNote,
        WorkspaceView::Inbox,
        WorkspaceView::Automations,
        WorkspaceView::Templates,
        WorkspaceView::Marketplace,
        WorkspaceView::DesktopCards,
        WorkspaceView::Graph,
    ] {
        let state = ChromeState {
            view,
            ..Default::default()
        };
        let chrome = Chrome::build(&state, VIEW);
        assert!(
            chrome.tree.is_hidden(chrome.sidebar),
            "{view:?} 不该有左侧栏"
        );
        assert!(
            chrome.tree.is_hidden(chrome.tab_bar),
            "{view:?} 不该有文档标签栏"
        );
        assert!(chrome.tree.is_hidden(chrome.status_bar));
        assert_eq!(chrome.tree.rect(chrome.editor).top, 32.0);
    }
}

#[test]
fn switching_back_to_the_editor_view_restores_all_three() {
    let chrome = Chrome::build(&editor_state(), VIEW);
    assert!(!chrome.tree.is_hidden(chrome.sidebar));
    assert!(!chrome.tree.is_hidden(chrome.tab_bar));
    assert!(!chrome.tree.is_hidden(chrome.status_bar));
}

#[test]
fn nothing_from_the_hidden_tab_bar_or_status_bar_is_painted_on_home() {
    // 隐藏的标签栏不应参与绘制，否则首页顶部会出现一条空白灰带
    let state = ChromeState {
        view: WorkspaceView::Home,
        ..Default::default()
    };
    let (_, list) = painted(&state);
    let p = theme::tokens().palette(false);
    let tab_tint = theme::mix(p.foreground, p.area_main_default, 0.03);
    assert!(!list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Rect { color, .. } if *color == tab_tint)));
}

#[test]
fn a_degenerate_viewport_does_not_panic_or_produce_garbage() {
    // 窗口最小化时 WM_SIZE 会给 0x0
    let state = editor_state();
    let chrome = Chrome::build(&state, Rect::new(0.0, 0.0, 0.0, 0.0));
    let mut list = DrawList::new();
    chrome.paint(&state, &mut list);
    assert!(list.finish().is_ok());
    assert_eq!(chrome.hit(0.0, 0.0), None);
}

#[test]
fn title_bar_new_window_button_is_clickable_and_respects_visibility_preference() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};

    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    let descriptor = app_settings::descriptor("navigation.titleBar.newWindow").unwrap();
    super::super::settings_values::load(&settings);

    let (chrome, list) = painted(&editor_state());
    let rect = chrome.tree.rect(chrome.new_window_toggle);
    assert!(!rect.is_empty());
    assert_eq!(
        chrome.hit(
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5
        ),
        Some(NodeKey::TitleBarNewWindow)
    );
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Icon { icon, .. } if *icon == crate::ui::icons::Icon::APP_WINDOW
    )));

    settings.write(descriptor, &SettingValue::Bool(false));
    super::super::settings_values::load(&settings);
    let hidden = Chrome::build(&editor_state(), VIEW);
    assert!(hidden.tree.is_hidden(hidden.new_window_toggle));
    assert!(hidden.tree.rect(hidden.new_window_toggle).is_empty());
    super::super::settings_values::reset();
}
