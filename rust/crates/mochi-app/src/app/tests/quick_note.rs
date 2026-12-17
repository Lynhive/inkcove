use std::sync::Arc;

use crate::app::{App, Focus, MainContent};
use crate::ui::chrome::WorkspaceView;
use crate::ui::layout::Rect;
use crate::ui::navigation::{self, NavHit, NavItem, NavModel};
use mochi_core::settings::SettingsService;
use windows::Win32::Foundation::HWND;

fn temp_workspace(label: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::Builder::new()
        .prefix(&format!("mochi-quick-note-{label}-"))
        .tempdir()
        .unwrap();
    let root = directory.path().to_path_buf();
    (directory, root)
}

fn app_for(root: &std::path::Path) -> App {
    // Rust 测试运行器可能把这个模块放到一个之前没有任何 UI 测试初始化过的
    // 工作线程上。DirectWrite/D2D 的初始化是线程本地的。
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let settings = root.join("profile").join("settings.json");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings)))).unwrap();
    app.open_workspace(HWND::default(), root.to_path_buf(), false)
        .unwrap();
    app
}

/// 只构建导航命中表。测试不需要真实的 HWND；所有坐标仍来自与绘制
/// 相同的布局函数。
fn prepare_navigation_hit(app: &mut App) -> Rect {
    let (types, libraries) = app.nav_types();
    let expanded = app.nav.expanded_types.clone();
    let model = NavModel {
        types: &types,
        libraries: &libraries,
        library_ids: &[],
        expanded_types: &expanded,
        creating: None,
        inbox_count: 0,
        peers_unread: 0,
        collapsed: false,
        active_item: None,
        plugin_entries: &[],
        active_plugin: None,
        selected_library: None,
        hidden_libraries: Default::default(),
        hover: None,
        disabled: &[],
    };
    let area = Rect::new(0.0, 0.0, 280.0, 800.0);
    app.nav_layout = navigation::layout(&model, area, 0.0);
    app.nav_layout
        .rect_of(NavHit::Item(NavItem::QuickNote))
        .unwrap()
}

/// 准备真实的 Direct2D 目标，让 App::on_click/on_paint 走与生产窗口
/// 相同的 chrome 命中测试和编辑器坐标。
#[cfg(debug_assertions)]
fn prepare_target(app: &mut App) {
    app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
}

#[test]
fn quick_note_has_one_title_and_no_extra_workspace_header() {
    use crate::ui::draw::{DrawCmd, TextStyle};
    let (_temp_dir, root) = temp_workspace("single-title");
    let original = "周四 操作系统\n\n周五 现代密码学 数据库\n\n周一 习概\n";
    let path = root.join("小记.md");
    std::fs::write(&path, original).unwrap();
    let mut app = app_for(&root);
    app.settings.set("app.editorLayout.cardEnabled", "false");
    app.load_chrome_settings();
    app.state.view = WorkspaceView::QuickNote;
    assert!(app.ensure_quick_note_tab());
    #[cfg(debug_assertions)]
    prepare_target(&mut app);
    app.paint(HWND::default()).unwrap();

    // 断言实际绘制输出以验证界面渲染结果（曾发生同时渲染文档标题与工作区标题的回归）。
    let titles: Vec<_> = app
        .list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text {
                rect,
                text,
                style: TextStyle::DocumentTitle | TextStyle::Display,
                ..
            } if text == "小记" => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(titles.len(), 1, "小记不应叠加第二套工作区标题");
    assert_eq!(
        app.editor_area.top,
        app.toolbar_area.bottom + 28.0,
        "工具栏与编辑器之间除 28px 面包屑外不应再塞入 78px 页头"
    );
    assert_eq!(
        titles[0],
        app.doc
            .title_rect(app.editor_area, app.shell.active_scroll())
    );
    assert!(!app
        .list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "随手记下，慢慢整理。")));
    assert_eq!(app.shell.active_buffer_mut().unwrap().text(), original);
    assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    drop(app);
}

#[test]
fn quick_note_and_editor_share_geometry_in_rendered_and_source_modes() {
    let (_temp_dir, root) = temp_workspace("shared-geometry");
    std::fs::write(root.join("小记.md"), "第一行\n\n第二行\n\n第三行").unwrap();
    let mut app = app_for(&root);
    app.state.view = WorkspaceView::QuickNote;
    assert!(app.ensure_quick_note_tab());
    #[cfg(debug_assertions)]
    prepare_target(&mut app);
    let p = crate::ui::theme::configured_palette(false);
    for source_mode in [false, true] {
        if app.shell.active().unwrap().source_mode() != source_mode {
            app.toggle_source_mode();
        }
        // 保持外层 chrome 不变：切换导航入口不得在同一个编辑器面板内
        // 再插入一个偏移量。
        let chrome = app.build_chrome();
        app.state.view = WorkspaceView::Editor;
        app.list.clear();
        app.paint_main(&chrome, &p);
        let editor_area = app.editor_area;
        app.state.view = WorkspaceView::QuickNote;
        app.list.clear();
        app.paint_main(&chrome, &p);
        assert_eq!(app.editor_area, editor_area, "source_mode={source_mode}");
    }
    drop(app);
}

#[test]
fn quick_note_navigation_click_typing_ime_and_reopen_use_document_editor() {
    let (_temp_dir, root) = temp_workspace("editing");
    let mut app = app_for(&root);

    // 通过导航点击路径触发切换，以覆盖 App 侧在首帧前自动打开 小记.md 的导航处理逻辑。
    let quick_note = prepare_navigation_hit(&mut app);
    app.on_navigation_click(quick_note.left + 8.0, quick_note.top + 8.0);
    assert_eq!(app.state.view, WorkspaceView::QuickNote);
    let markdown = root.join("小记.md");
    assert_eq!(app.active_file_path(), Some(markdown.clone()));
    assert_eq!(
        app.shell
            .tabs()
            .iter()
            .filter(|tab| tab.path() == Some(markdown.as_path()))
            .count(),
        1
    );

    #[cfg(debug_assertions)]
    prepare_target(&mut app);
    // 绘制确立 editor_area 与渲染文档几何。
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.content(), MainContent::Document);

    let area = app.editor_area;
    assert!(!area.is_empty());
    let y = area.top + crate::ui::file_title::BODY_OFFSET + 12.0;
    app.on_click(area.left + 28.0, y);
    assert_eq!(app.focus, Focus::Main);
    assert!(app.editor_engaged);
    let clicked_cursor = app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .map(|b| b.cursor())
        .unwrap();
    assert!(clicked_cursor > 0, "点击小记正文应将光标放进文档");

    assert!(app.on_char('改'));
    let after_char = app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .text()
        .to_owned();
    assert!(after_char.contains('改'));

    // 组合串在缓冲区里可见，但在输入法提交之前不能进入源文本。
    app.on_ime_composition("输", "输".len());
    let buffer = app.shell.active().and_then(|tab| tab.buffer()).unwrap();
    assert_eq!(buffer.composition().map(|c| c.text.as_str()), Some("输"));
    assert!(!buffer.text().contains('输'));
    app.on_ime_commit("输入🙂");
    let edited = app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .text()
        .to_owned();
    assert!(edited.contains("输入🙂"));
    assert!(app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .dirty());

    assert!(app.shell.save_active(), "{}", app.shell.status());
    assert_eq!(std::fs::read_to_string(&markdown).unwrap(), edited);
    let tab = app.shell.active_tab().unwrap();
    app.shell.close_tab(tab);
    assert!(app.shell.open_file(&markdown));
    assert_eq!(
        app.shell
            .active()
            .and_then(|tab| tab.buffer())
            .unwrap()
            .text(),
        edited
    );
    assert!(!app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .dirty());

    drop(app);
}

#[test]
fn quick_note_reuses_the_same_mc_after_rich_save_and_does_not_create_md_again() {
    let (_temp_dir, root) = temp_workspace("format-upgrade");
    let mut app = app_for(&root);
    app.state.view = WorkspaceView::QuickNote;
    app.ensure_quick_note_tab();
    let markdown = root.join("小记.md");
    assert_eq!(app.active_file_path(), Some(markdown.clone()));

    #[cfg(debug_assertions)]
    prepare_target(&mut app);
    app.paint(HWND::default()).unwrap();
    let area = app.editor_area;
    app.on_click(
        area.left + 28.0,
        area.top + crate::ui::file_title::BODY_OFFSET + 12.0,
    );
    let replacement = "<span style=\"color: red\">同一份小记</span>";
    let source_len = app.shell.active_buffer_mut().unwrap().text().len();
    app.shell
        .active_buffer_mut()
        .unwrap()
        .replace_range(0..source_len, replacement);
    // 富格式化是 shell 既有的 Markdown → MC 升级触发器。
    assert!(app.shell.save_active(), "{}", app.shell.status());
    let compiled = root.join("小记.mc");
    assert!(compiled.is_file());
    assert!(!markdown.exists());
    assert_eq!(app.active_file_path(), Some(compiled.clone()));

    // 从导航路由离开再返回时必须解析到已编译路径，禁止新建空白的 小记.md。
    app.shell.close_tab(app.shell.active_tab().unwrap());
    let quick_note = prepare_navigation_hit(&mut app);
    app.on_navigation_click(quick_note.left + 8.0, quick_note.top + 8.0);
    assert_eq!(app.active_file_path(), Some(compiled.clone()));
    assert!(!markdown.exists());
    assert_eq!(
        app.shell
            .tabs()
            .iter()
            .filter(|tab| tab.path() == Some(compiled.as_path()))
            .count(),
        1
    );
    assert_eq!(std::fs::read_to_string(compiled).unwrap(), replacement);

    drop(app);
}
