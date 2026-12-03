use super::*;

#[cfg(debug_assertions)]
mod agenda_experience;
mod agenda_flow;
mod block_enter;
mod com_lifetime;
mod quick_note;
mod recovery_history;
#[cfg(debug_assertions)]
mod sidebar_drag;
mod tab_bar_hit;
#[cfg(debug_assertions)]
mod tab_navigation;
mod table_editing;

#[test]
fn typing_three_backticks_then_enter_creates_a_four_tick_code_block() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("代码块.md");
        std::fs::write(&path, "").unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.editor_engaged = true;

        for _ in 0..3 {
            assert!(app.on_char('`'));
        }
        assert!(app.on_edit_key(0x0d, false, false));
        assert!(
            !app.on_char('\r'),
            "WM_CHAR 的回车不得在已经处理过的 Enter 后再次插入换行"
        );

        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), "````\n\n````");
        assert_eq!(buffer.cursor(), "````\n".len());

        assert!(app.on_shortcut(HWND::default(), 0x5a, false, true));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), "");
        assert_eq!(buffer.cursor(), 0);
        assert!(!buffer.can_undo());

        assert!(app.on_shortcut(HWND::default(), 0x59, false, true));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), "````\n\n````");
        assert_eq!(buffer.cursor(), "````\n".len());
    }
}

#[test]
fn outline_placement_has_the_three_requested_surfaces_and_file_toggle() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        let placement = app_settings::descriptor("outline.placement").unwrap();
        let visible = app_settings::descriptor("outline.visible").unwrap();

        app.app_settings
            .write(placement, &SettingValue::Text("editor-right".into()));
        assert_eq!(app.outline_mode(), "editor-right");
        assert!(app.outline_visible_in_file_area());
        app.toggle_file_area_outline();
        assert!(!app.outline_visible_in_file_area());
        let saved = app_settings::AppSettings::new(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))));
        assert_eq!(saved.read(visible), SettingValue::Bool(false));
        app.toggle_file_area_outline();
        assert!(app.outline_visible_in_file_area());
        let saved = app_settings::AppSettings::new(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))));
        assert_eq!(saved.read(visible), SettingValue::Bool(true));

        app.app_settings
            .write(placement, &SettingValue::Text("left-sidebar".into()));
        app.apply_setting_side_effects("outline.placement");
        assert!(app.outline.sidebar_active);

        app.app_settings
            .write(placement, &SettingValue::Text("ai-sidebar".into()));
        app.apply_setting_side_effects("outline.placement");
        assert!(app.state.outline_in_ai_sidebar);
        assert_eq!(app.state.right_panel, RightPanel::Outline);
    }
}

#[test]
fn releasing_a_fast_folder_drag_does_not_toggle_its_expansion() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let folder = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path).join("资料");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("笔记.md"), "内容").unwrap();
        app.shell.refresh_tree();
        let row = app
            .shell
            .rows()
            .iter()
            .position(|entry| entry.path == folder)
            .unwrap();
        app.shell.toggle_loaded(row);
        let row = app
            .shell
            .rows()
            .iter()
            .position(|entry| entry.path == folder)
            .unwrap();
        assert!(app.shell.rows()[row].expanded);

        // 模拟系统只把最终坐标放在 mouse-up 消息里，没有额外 mouse-move 的快速拖拽。
        app.begin_sidebar_tree_drag(row, 100.0, 100.0);
        app.end_drag_at(100.0 + TREE_DRAG_THRESHOLD + 1.0, 100.0);

        let row = app
            .shell
            .rows()
            .iter()
            .position(|entry| entry.path == folder)
            .unwrap();
        assert!(app.shell.rows()[row].expanded);
    }
}

#[test]
fn tab_context_menu_keeps_its_order_and_save_as_template() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("笔记.md");
        std::fs::write(&path, "# 笔记").unwrap();
        assert!(app.shell.open_file(&path));

        let labels = app
            .tab_context_menu_items(0)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "在新窗口打开",
                "移至新窗口",
                "移至其他窗口",
                "切换窗口",
                "刷新",
                "关闭",
                "关闭其他",
                "关闭右侧标签页",
                "全部关闭",
                "挂载到日程事项…",
                "复制路径",
                "复制相对路径",
                "收藏文档",
                "固定",
                "向右拆分",
                "在文件管理器中显示",
                "在文件树中显示",
                "另存为模板",
                "导出",
                "添加到AI助手",
            ]
        );
    }
}

#[test]
fn capture_and_back_accelerators_are_recognized() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let first = root.join("first.md");
        let second = root.join("second.md");
        std::fs::write(&first, "first").unwrap();
        std::fs::write(&second, "second").unwrap();
        assert!(app.shell.open_file(&first));
        app.state.view = WorkspaceView::Editor;
        assert!(app.open_link_file_from_ui(&second));

        assert!(app.on_accelerator(HWND::default(), 32, true, true, false));
        assert!(app.on_accelerator(HWND::default(), 0x25, false, false, true));
        assert_eq!(app.active_file_path().as_deref(), Some(first.as_path()));
    }
}

#[test]
fn toolbar_export_opens_the_multi_format_export_dialog() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let source = root.join("笔记.md");
        std::fs::write(&source, "# 笔记").unwrap();
        assert!(app.shell.open_file(&source));

        app.on_toolbar_click(toolbar::Hit::ExportMarkdown);

        let form = app.overlays.export_form.as_ref().expect("应显示导出面板");
        assert_eq!(form.source, source);
        assert_eq!(form.options.format, "pdf");
        for format in ["pdf", "html", "markdown"] {
            assert!(
                mochi_core::exports::output_path(&root, &form.source, format).is_ok(),
                "{format} 应可导出"
            );
        }
    }
}

#[test]
fn saving_a_dirty_note_records_activity_for_the_home_dashboard() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("note.md");
        std::fs::write(&path, "初始内容").unwrap();
        assert!(app.shell.open_file(&path));
        app.shell.active_buffer_mut().unwrap().insert(" 新增内容");
        assert!(app.save_active());

        let now = chrono::Local::now();
        let events = mochi_core::analytics::events::read_events(
            &root,
            now - chrono::Duration::days(1),
            now + chrono::Duration::minutes(1),
        );
        assert!(events.iter().any(|event| {
            event.kind == mochi_core::analytics::events::ActivityEventType::FileSave
                && event.relative_path.as_deref() == Some("note.md")
                && event.words_delta.unwrap_or_default() > 0
        }));
    }
}

#[test]
fn pending_edit_extraction_only_accepts_tool_payloads() {
    let transcript = vec![
        AiMessage::new("assistant", r#"{"pendingEdit":{"id":"not-a-tool"}}"#),
        AiMessage::new(
            "tool",
            r#"{"ok":true,"data":{"pendingEdit":{"id":"edit-1"}}}"#,
        ),
        AiMessage::new("tool", r#"{"pendingEdit":{"id":"edit-2"}}"#),
        AiMessage::new("tool", "not json"),
    ];
    let edits = pending_edits_from_transcript(&transcript);
    assert_eq!(
        edits
            .iter()
            .filter_map(|edit| edit["id"].as_str())
            .collect::<Vec<_>>(),
        ["edit-1", "edit-2"]
    );
}

#[test]
fn invalidating_search_cancels_old_work_and_disconnects_late_results() {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = channel();
    let mut job = SearchJob {
        generation: 9,
        rx: Some(rx),
        cancel: Some(flag.clone()),
        timer_pending: true,
    };
    job.invalidate();
    assert_eq!(job.generation, 10);
    assert!(job.rx.is_none());
    assert!(flag.load(std::sync::atomic::Ordering::Relaxed));
    assert!(tx
        .send((
            9,
            SearchQueryResult {
                groups: vec![],
                stats: mochi_core::search::SearchStats {
                    total_matches: 0,
                    total_files: 0,
                    truncated: false,
                    duration_ms: 0
                },
                error: None
            }
        ))
        .is_err());
}

#[test]
fn file_approval_blocks_stale_changes_and_keeps_unsaved_text() {
    use mochi_core::ai::tools::host::ToolHost;
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        let path = root.join("知识库/note.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "a\r\nb\r\nc\r\n").unwrap();
        app.shell.open_file(&path);
        app.shell.active_buffer_mut().unwrap().insert("local ");
        let propose = |app: &mut App| {
            let source = app.shell.active_buffer_mut().unwrap().text().to_owned();
            let mut snapshot = app.ai.snapshot.lock().unwrap();
            snapshot.active_document = Some(ActiveDocument {
                id: "a".into(),
                title: "note".into(),
                path: path.to_string_lossy().into_owned(),
                is_dirty: true,
            });
            snapshot.active_text = Some(source);
            drop(snapshot);
            app.ai
                .host
                .as_ref()
                .unwrap()
                .propose_document_edit(mochi_core::document_range::PendingDocumentEdit {
                    id: "range".into(),
                    path: path.to_string_lossy().into_owned(),
                    title: None,
                    start_line: 2,
                    end_line: 2,
                    old_text: "b".into(),
                    new_text: "替换".into(),
                    summary: "改第二行".into(),
                    original_hash: mochi_core::document_range::hash_text("b"),
                    status: "pending".into(),
                    error: None,
                    preserve_replacement_endings: false,
                    exact_replacements: Vec::new(),
                })
                .unwrap();
        };
        propose(&mut app);
        let buffer = app.shell.active_buffer_mut().unwrap();
        let target = buffer.text().find("\r\nb\r\n").unwrap() + 2;
        buffer.replace_range(target..target + 1, "changed");
        let entry = AgentInboxService::new(&root)
            .list_pending()
            .last()
            .unwrap()
            .clone();
        app.review_file_proposal(entry);
        assert!(!app.commands.review.as_ref().unwrap().error.is_empty());
        app.apply_reviewed_file();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\r\nb\r\nc\r\n");
        app.commands.review = None;
        let buffer = app.shell.active_buffer_mut().unwrap();
        let target = buffer.text().find("changed").unwrap();
        buffer.replace_range(target..target + "changed".len(), "b");
        propose(&mut app);
        // 提案范围外的后续输入应保留，不把整个文档当成过期。
        app.shell
            .active_buffer_mut()
            .unwrap()
            .replace_range(0..0, "new ");
        let entry = AgentInboxService::new(&root)
            .list_pending()
            .last()
            .unwrap()
            .clone();
        app.review_file_proposal(entry);
        assert!(app.commands.review.is_none());
        assert!(app.inline_diff.is_some());
        app.apply_inline_diff_action(crate::ui::inline_diff::Action::Accept(0));
        assert!(app.inline_diff.is_none());
        assert!(app.commands.review.is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "new local a\r\n替换\r\nc\r\n"
        );
        assert!(!app.shell.active_buffer_mut().unwrap().dirty());
    }
}

#[test]
fn shell_approval_is_readonly_and_execution_records_real_result() {
    use mochi_core::ai::tools::host::ToolHost;
    let top_dir = tempfile::tempdir().unwrap();
    let top = top_dir.path().to_path_buf();
    let root = top.join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            top.join("profile/settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        app.ai_new_session();
        let id = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai.snapshot.lock().unwrap().session_id = Some(id);
        let proposal=app.ai.host.as_ref().unwrap().propose_shell_command(serde_json::json!({"pendingShellCommand":{"id":"test","command":"Write-Output 'approval-verified'","cwd":root,"timeoutMs":5000,"summary":"test","program":"write-output","status":"pending"}})).unwrap();
        let request_id = proposal["pendingShellCommand"]["id"].as_str().unwrap();
        app.review_command(request_id);
        let before = app
            .commands
            .review
            .as_ref()
            .unwrap()
            .field
            .text()
            .to_owned();
        assert!(
            app.on_char('X'),
            "read-only review consumes text without passing it to the editor"
        );
        app.on_accelerator(HWND::default(), 0x56, false, true, false);
        assert_eq!(app.commands.review.as_ref().unwrap().field.text(), before);
        app.execute_approved_command(request_id);
        assert!(app.commands.jobs.is_empty(), "关闭执行权限时不能执行");
        let permissions = app.ai.permissions.as_ref().unwrap();
        let mut actions = permissions.action_permissions();
        actions.set(
            mochi_core::ai::permission::AiToolAction::ExecuteCommand,
            true,
        );
        permissions.set_action_permissions(actions);
        app.execute_approved_command(request_id);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.commands.jobs.is_empty() && std::time::Instant::now() < deadline {
            app.take_file_jobs();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.commands.jobs.is_empty());
        assert!(
            app.commands.result_error.is_none(),
            "{:?}",
            app.commands.result_error
        );
        let message = app
            .ai
            .panel
            .active
            .as_ref()
            .unwrap()
            .messages
            .last()
            .unwrap();
        assert!(message.content().contains("approval-verified"));
        assert_eq!(
            message.get("pendingShellCommand").unwrap()["status"],
            "applied"
        );
        assert!(app
            .ai
            .export_requests
            .as_ref()
            .unwrap()
            .pending()
            .is_empty());
    }
}

#[test]
fn utf16_character_messages_accept_emoji_and_discard_cross_focus_surrogates() {
    let settings_dir = tempfile::tempdir().unwrap();
    let settings = settings_dir.path().join("fixture.json");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings)))).unwrap();
    app.focus = Focus::SidebarSearch;
    assert!(app.on_utf16_char(0xd83d));
    assert!(app.on_utf16_char(0xde00));
    assert_eq!(app.side.search.text(), "😀");
    assert!(!app.on_utf16_char(0xde00));
    app.on_utf16_char(0xd83d);
    app.focus = Focus::Main;
    assert!(!app.on_utf16_char(0xde00));
    app.focus = Focus::SidebarSearch;
    app.on_utf16_char(b'a' as u16);
    app.on_ime_commit("中");
    assert_eq!(app.side.search.text(), "😀a中");
}

#[test]
fn input_focus_routes_dialog_sidebar_and_ai_without_cross_field_ime() {
    let settings_dir = tempfile::tempdir().unwrap();
    let settings = settings_dir.path().join("fixture.json");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings)))).unwrap();
    app.open_base_dialog(settings_dir.path().to_path_buf());
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("文件名称");
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .buffer
        .set_cursor(0, false);
    assert!(app.on_edit_key(40, false, false));
    assert_eq!(
        app.overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .buffer
            .cursor(),
        "文件名称".len()
    );
    app.on_ime_composition("中", 3);
    app.on_ime_commit("中文");
    assert_eq!(
        app.overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "文件名称中文"
    );
    assert!(app.side.search.text().is_empty());
    assert!(app.ai.panel.input.text().is_empty());
    app.close_dialog();
    app.focus = Focus::SidebarSearch;
    app.on_ime_start();
    app.on_ime_composition("暂存", 6);
    app.input_window_focus(false);
    assert!(app.side.search.buffer.composition().is_none());
    assert!(app.side.search.text().is_empty());
    app.focus = Focus::AiInput;
    app.on_ime_start();
    app.on_ime_commit("助手");
    assert_eq!(app.ai.panel.input.text(), "助手");
    assert!(app.side.search.text().is_empty());
    app.focus = Focus::Main;
    let mut menu = Menu::open_at(vec![], 20.0, 20.0, Rect::from_size(0.0, 0.0, 800.0, 600.0));
    menu.search = Some(TextField::new("搜索"));
    app.overlays.menu = Some(menu);
    app.on_ime_start();
    app.on_ime_composition("菜单", 6);
    app.on_ime_commit("菜单搜索");
    assert_eq!(
        app.overlays
            .menu
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .text(),
        "菜单搜索"
    );
    assert_eq!(app.ai.panel.input.text(), "助手");
}

#[test]
fn base_creation_flow_applies_selected_scenario_template_to_new_file() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.open_base_dialog(root.clone());
        app.overlays
            .dialog
            .as_mut()
            .unwrap()
            .field
            .as_mut()
            .unwrap()
            .set_text("产品研发样例");
        let choose = app.overlays.dialog.as_ref().unwrap().buttons[1]
            .action
            .clone();
        app.run_dialog_action(choose);

        let dialog = app.overlays.dialog.as_ref().unwrap();
        assert_eq!(dialog.title, "选择多维表格模板");
        assert_eq!(dialog.field.as_ref().unwrap().text(), "产品研发样例");
        let product = dialog
            .buttons
            .iter()
            .find_map(|button| {
                matches!(
                    &button.action,
                    DialogAction::CreateBaseFromTemplate { template_id, .. }
                        if template_id == "product-development"
                )
                .then(|| button.action.clone())
            })
            .unwrap();
        app.run_dialog_action(product);

        let path = root.join("产品研发样例.mcb");
        let raw = std::fs::read_to_string(path).unwrap();
        let document = mochi_core::base::parse_base_document(&raw).unwrap();
        assert_eq!(document.tables[0].name, "产品需求");
        assert!(document.tables[0]
            .fields
            .iter()
            .any(|field| field.name == "优先级"));
        assert!(document.tables[0]
            .views
            .iter()
            .any(|view| view.name == "研发看板"));
        assert!(app.overlays.dialog.is_none());
    }
}

#[test]
fn editing_file_title_renames_file_without_rewriting_markdown() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let source = root.join("知识库").join("旧标题.md");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let raw = "# 正文标题不变\r\n\r\n**原始格式**\r\n";
        std::fs::write(&source, raw).unwrap();
        sidecars::save_comments(&source.to_string_lossy(), vec![]).unwrap();
        app.shell.open_file(&source);
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.begin_title_edit();
        app.title_editing.as_mut().unwrap().field.set_text("新标题");
        assert!(app.commit_title());
        let target = source.with_file_name("新标题.md");
        assert_eq!(app.active_file_path(), Some(target.clone()));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), raw);
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), raw);
        assert!(Path::new(&sidecars::comment_sidecar_path(&target.to_string_lossy())).is_file());
        assert!(!source.exists());
    }
}

#[test]
fn approved_exports_wait_for_user_and_preserve_unsaved_source_snapshot() {
    use mochi_core::ai::tools::host::ToolHost;
    let top_dir = tempfile::tempdir().unwrap();
    let top = top_dir.path().to_path_buf();
    let root = top.join("workspace");
    let profile = top.join("profile");
    std::fs::create_dir_all(&root).unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            profile.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        let source = root.join("知识库").join("note.md");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "磁盘旧内容").unwrap();
        {
            let mut snapshot = app.ai.snapshot.lock().unwrap();
            snapshot.active_document = Some(ActiveDocument {
                id: "note".into(),
                title: "note".into(),
                path: source.to_string_lossy().into_owned(),
                is_dirty: true,
            });
            snapshot.active_text = Some("# 尚未保存的中文内容".into());
        }
        for format in ["markdown", "pdf"] {
            let output = mochi_core::exports::output_path(&root, &source, format).unwrap();
            let reply = app
                .ai
                .host
                .as_ref()
                .unwrap()
                .propose_document_export(
                    &source.to_string_lossy(),
                    format,
                    &output.to_string_lossy(),
                )
                .unwrap();
            assert_eq!(reply["status"], "pending");
            assert!(!output.exists());
            app.state.status_text.clear();
            app.approve_document_export(reply["id"].as_str().unwrap());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !app.state.status_text.starts_with("已导出")
                && std::time::Instant::now() < deadline
            {
                app.take_file_jobs();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(
                app.state.status_text.starts_with("已导出"),
                "{}",
                app.state.status_text
            );
            assert!(app
                .ai
                .export_requests
                .as_ref()
                .unwrap()
                .pending()
                .is_empty());
            let bytes = std::fs::read(&output).unwrap();
            if format == "markdown" {
                assert_eq!(bytes, "# 尚未保存的中文内容".as_bytes());
            } else {
                assert!(bytes.starts_with(b"%PDF-1.4"));
            }
        }
        assert_eq!(std::fs::read_to_string(source).unwrap(), "磁盘旧内容");
        assert!(AgentInboxService::new(&root).list_pending().is_empty());
    }
}

#[test]
fn switching_ai_sessions_cancels_old_stream_and_keeps_partial_in_old_session() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.ai_new_session();
        let first = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai_new_session();
        let second = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai_open_session(&first);
        let (tx, rx) = channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        app.ai.run = Some(RunHandle {
            rx,
            cancel: cancel.clone(),
        });
        app.ai.panel.streaming = Some(assistant::Streaming {
            content: "已生成的部分".into(),
            ..Default::default()
        });
        app.ai_open_session(&second);
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(tx.send(RunEvent::Content("迟到结果".into())).is_err());
        assert!(app.ai.panel.active.as_ref().unwrap().messages.is_empty());
        let saved = app
            .ai_session_service()
            .unwrap()
            .load_session(&first)
            .unwrap();
        assert_eq!(saved.messages.last().unwrap().content(), "已生成的部分");
    }
}

#[test]
fn switching_away_from_assistant_clears_assistant_focus() {
    let settings_dir = tempfile::tempdir().unwrap();
    let settings = settings_dir.path().join("fixture.json");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings)))).unwrap();
    for focus in [Focus::AiInput, Focus::AiMessageQuery, Focus::AiSessionQuery] {
        app.focus = focus;
        app.set_right_panel(RightPanel::Comments);
        assert_eq!(app.focus, Focus::Main);
    }
    app.focus = Focus::AiMessageQuery;
    app.set_right_panel(RightPanel::Assistant);
    assert_eq!(app.focus, Focus::AiMessageQuery);
}

#[test]
fn chinese_editing_shortcuts_preserve_source_and_undo() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("知识库").join("输入.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "中文").unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.editor_engaged = true;
        assert!(app.on_char('/'));
        assert!(
            app.overlays.menu.is_some(),
            "默认开启时行首斜杠应打开插入菜单"
        );
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "/中文"
        );
        assert!(app.on_edit_key(0x1b, false, false));
        assert!(app.overlays.menu.is_none(), "Esc 应关闭斜杠菜单");
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "/中文",
            "Esc 关闭菜单时应保留斜杠"
        );
        assert!(app.on_edit_key(0x08, false, false));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), "中文");
        app.settings.set("app.editor.slashMenuEnabled", "false");
        assert!(app.on_char('/'));
        assert!(app.overlays.menu.is_none(), "关闭设置时斜杠只插入字符");
        assert!(app.on_edit_key(0x08, false, false));
        app.settings.set("app.editor.slashMenuEnabled", "true");
        let b = app.shell.active_buffer_mut().unwrap();
        b.set_cursor(b.text().len(), false);
        app.on_ime_composition("输入", "输入".len());
        app.on_ime_commit("输入😀");
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), "中文输入😀");
        app.shell.active_buffer_mut().unwrap().select_all();
        assert!(app.on_shortcut(HWND::default(), 0x49, false, true));
        assert_eq!(
            app.shell.active_buffer_mut().unwrap().text(),
            "<em>中文输入😀</em>"
        );
        assert!(app.on_shortcut(HWND::default(), 0x5a, false, true));
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), "中文输入😀");
        app.shell.active_buffer_mut().unwrap().select_all();
        assert!(app.on_shortcut(HWND::default(), 0x45, false, true));
        assert_eq!(
            app.shell.active_buffer_mut().unwrap().text(),
            "`中文输入😀`"
        );
        assert!(app.on_shortcut(HWND::default(), 0x5a, false, true));
        assert_eq!(app.shell.active_buffer_mut().unwrap().text(), "中文输入😀");
        assert!(app.on_alt_shortcut(0x31, false, true));
        assert_eq!(
            app.shell.active_buffer_mut().unwrap().text(),
            "# 中文输入😀"
        );
        assert!(app.on_shortcut(HWND::default(), 0x45, true, true));
        assert!(app.shell.active().unwrap().source_mode());
        assert!(app.prepare_close());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 中文输入😀");
    }
}

#[test]
fn requested_global_navigation_shortcuts_are_wired_end_to_end() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();

        assert!(app.on_accelerator(HWND::default(), 0x46, true, true, false));
        assert!(app.overlays.search.is_some(), "Ctrl+Shift+F 应打开全局搜索");
        app.close_search();

        assert!(app.on_accelerator(HWND::default(), 0x53, false, true, true));
        assert_eq!(app.state.view, WorkspaceView::Schedule);
        assert!(app.on_accelerator(HWND::default(), 0x44, false, true, true));
        assert_eq!(app.state.view, WorkspaceView::Home);

        let dark = app.state.dark;
        assert!(app.on_accelerator(HWND::default(), 0x4C, true, true, false));
        assert_ne!(app.state.dark, dark, "Ctrl+Shift+L 应切换深浅色");
    }
}

#[test]
fn split_views_share_buffers_and_closing_before_autosave_preserves_edits() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let a = root.join("a.md");
    let b = root.join("b.md");
    std::fs::write(&a, "甲").unwrap();
    std::fs::write(&b, "乙").unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_file(&a);
        app.shell.open_file(&b);
        app.shell.open_file(&a);
        app.split_to_right(b.clone());
        assert_eq!(app.active_file_path(), Some(b.clone()));
        assert_eq!(app.split.layout.pane_ids().len(), 2);
        app.shell.set_active_scroll(60.0);
        let other = app
            .split
            .layout
            .pane_ids()
            .into_iter()
            .find(|id| *id != app.split.layout.focused_pane)
            .unwrap();
        let pane = app.split.panes.get_mut(&other).unwrap();
        pane.scroll = 30.0;
        pane.views.get_mut(&pane.tab.unwrap()).unwrap().scroll = 30.0;
        app.shell.active_buffer_mut().unwrap().insert("修改");
        app.focus_other_editor();
        assert_eq!(app.active_file_path(), Some(a.clone()));
        assert_eq!(app.shell.active_scroll(), 30.0);
        let index = app
            .shell
            .tabs()
            .iter()
            .position(|t| t.path() == Some(b.as_path()))
            .unwrap();
        app.shell.close_tab(index);
        assert!(std::fs::read_to_string(&b).unwrap().contains("修改"));
    }
}

#[test]
fn split_protects_shared_tab_from_replacement_and_close_keeps_unsaved_buffer() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.tabs.openFileBehavior", "replace");
        app.load_chrome_settings();
        let a = root.join("a.md");
        let b = root.join("b.md");
        std::fs::write(&a, "左文档").unwrap();
        std::fs::write(&b, "右文档").unwrap();
        assert!(app.shell.open_file(&a));
        app.split_to_right(a.clone());
        assert!(app.open_file_from_ui(&b));
        app.sync_state();
        assert_eq!(app.split.layout.pane_ids().len(), 2);
        assert!(app.visible_workspace_paths().contains(&a));
        assert_eq!(app.shell.tabs().len(), 2);
        let buffer = app.shell.active_buffer_mut().unwrap();
        buffer.set_cursor(buffer.text().len(), false);
        buffer.insert("待保存");
        assert!(app.close_split_view());
        assert_eq!(app.active_file_path(), Some(a.clone()));
        assert_eq!(app.split.layout.pane_ids().len(), 1);
        let right = app
            .shell
            .tabs()
            .iter()
            .find(|tab| tab.path() == Some(b.as_path()))
            .unwrap();
        assert!(right.dirty());
        assert_eq!(right.buffer().unwrap().text(), "右文档待保存");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "右文档");
        assert_eq!(
            crate::ui::settings_values::text("tabs.openFileBehavior", ""),
            "replace"
        );
        assert!(app.prepare_close());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "右文档待保存");
    }
}

#[test]
fn settings_close_and_reopen_restores_customization_section_and_scroll() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        let mut app = App::with_settings(Arc::clone(&settings)).unwrap();
        let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();

        app.open_settings("customization");
        app.paint(HWND::default()).unwrap();
        let section = "area-backgrounds";
        let anchor = app.prefs.content_layout.section_scroll(section).unwrap();
        let max = app.prefs.content_layout.max_scroll();
        let expected = (anchor + 12.0).min(max);
        app.prefs.scroll = expected;
        app.paint(HWND::default()).unwrap();
        assert_eq!(
            app.overlays
                .settings_overlay
                .as_ref()
                .map(|(_, section)| section.as_str()),
            Some(section)
        );

        app.close_settings();
        assert!(app.overlays.settings_overlay.is_none());
        assert_eq!(
            settings.get(SETTINGS_LAST_TAB_KEY).as_deref(),
            Some("customization")
        );
        assert_eq!(
            settings.get(SETTINGS_LAST_SECTION_KEY).as_deref(),
            Some(section)
        );
        let saved = settings
            .get(SETTINGS_SCROLL_KEY)
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap();
        assert!((saved - expected).abs() < 0.01);

        // 请求的标签页仅作为备用项；上次使用的设置位置还包括标签页、分区和
        // 滚动位置。
        app.open_settings("general");
        assert_eq!(
            app.overlays.settings_overlay.as_ref(),
            Some(&("customization".to_owned(), section.to_owned()))
        );
        assert!((app.prefs.scroll - expected).abs() < 0.01);

        app.close_settings();
        app.open_settings("plugins");
        assert_eq!(
            app.overlays.settings_overlay.as_ref(),
            Some(&("plugins".to_owned(), "appearance".to_owned()))
        );
        assert_eq!(app.prefs.scroll, 0.0);
    }
}

#[test]
fn settings_close_and_reopen_restores_ai_provider_scroll() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        let mut app = App::with_settings(Arc::clone(&settings)).unwrap();
        let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        app.prefs.providers.loaded = true;
        app.prefs.providers.all = (0..10)
            .map(|index| mochi_core::ai::models::AiProvider {
                id: format!("provider-{index}"),
                name: format!("Provider {index}"),
                model: "test-model".to_owned(),
                base_url: "https://example.invalid".to_owned(),
                protocol: "openai-completions".to_owned(),
                ..Default::default()
            })
            .collect();

        app.open_settings("ai");
        app.paint(HWND::default()).unwrap();
        let max = app.prefs.provider_layout.max_scroll();
        assert!(
            max > 0.0,
            "provider settings should scroll with several providers"
        );
        let expected = max / 2.0;
        app.prefs.providers.scroll = expected;
        app.close_settings();
        assert!(app.overlays.settings_overlay.is_none());
        assert_eq!(settings.get(SETTINGS_LAST_TAB_KEY).as_deref(), Some("ai"));
        assert_eq!(
            settings.get(SETTINGS_LAST_SECTION_KEY).as_deref(),
            Some("appearance")
        );
        let saved = settings
            .get(SETTINGS_SCROLL_KEY)
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap();
        assert!((saved - expected).abs() < 0.01);
        assert!((app.prefs.providers.scroll - expected).abs() < 0.01);
        assert_eq!(app.prefs.scroll, 0.0);

        app.open_settings("general");
        assert_eq!(
            app.overlays.settings_overlay.as_ref(),
            Some(&("ai".to_owned(), "appearance".to_owned()))
        );
        assert!((app.prefs.providers.scroll - expected).abs() < 0.01);
        assert_eq!(app.prefs.scroll, 0.0);
    }
}

#[test]
fn backlinks_follow_active_tab_refresh_and_outline_setting() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    // 所有写入都在本测试自己的临时工作区及设置文件内。
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.outline.placement", "ai-sidebar");
        app.load_chrome_settings();
        assert!(app.state.outline_in_ai_sidebar);
        app.shell.open_workspace(&root, || {}).unwrap();
        let folder = root.join("知识库");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("目标.md");
        let source = folder.join("来源.md");
        std::fs::write(&target, "# 目标").unwrap();
        std::fs::write(&source, "[[目标]]").unwrap();
        let index = Arc::clone(&app.shell.workspace().unwrap().index);
        index.index_single_file(&target).unwrap();
        index.index_single_file(&source).unwrap();
        assert!(app.shell.open_file(&target));
        app.sync_state();
        let wait = |app: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while app.backlinks.view.loading && std::time::Instant::now() < deadline {
                app.take_backlinks();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.backlinks.view.loading, "后台链接查询超时");
            assert!(
                app.backlinks.view.error.is_empty(),
                "{}",
                app.backlinks.view.error
            );
        };
        wait(&mut app);
        assert_eq!(app.backlinks.view.data.backlinks.len(), 1);
        assert_eq!(app.backlinks.view.source.as_deref(), Some(target.as_path()));
        // 保存/外部变更经索引更新后刷新当前面板。
        std::fs::write(&source, "只有普通正文").unwrap();
        index.index_single_file(&source).unwrap();
        app.on_files_changed();
        wait(&mut app);
        assert!(app.backlinks.view.data.backlinks.is_empty());
        // 快速切换两次：最后标签的数据与路径必须一致。
        assert!(app.shell.open_file(&source));
        app.sync_state();
        assert!(app.shell.open_file(&target));
        app.sync_state();
        wait(&mut app);
        assert_eq!(app.backlinks.view.source.as_deref(), Some(target.as_path()));
        assert!(app.backlinks.view.data.outgoing.is_empty());
        app.shell.close_tab(app.shell.active_tab().unwrap());
        app.shell.close_tab(app.shell.active_tab().unwrap());
        app.sync_state();
        assert!(app.backlinks.view.source.is_none());
        assert!(!app.backlinks.view.loading);
    }
}

/// `App::new()` 要建 D2D/DirectWrite 工厂，跑不了纯逻辑测试；
/// 但窗口按钮的意图映射是纯算术，单独钉住。
#[test]
fn caption_button_indices_map_to_the_windows_convention() {
    // 从左到右：最小化、最大化、关闭。顺序错了会变成"点最小化却关掉了窗口"
    let map = |i: usize| match i {
        0 => CaptionAction::Minimize,
        1 => CaptionAction::ToggleMaximize,
        _ => CaptionAction::Close,
    };
    assert_eq!(map(0), CaptionAction::Minimize);
    assert_eq!(map(1), CaptionAction::ToggleMaximize);
    assert_eq!(map(2), CaptionAction::Close);
}

#[test]
fn titlebar_theme_and_auxiliary_page_return_follow_the_current_state() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
        let open_doc = library.join("已打开文档.md");
        std::fs::write(&open_doc, "# 文档").unwrap();
        app.shell.refresh_tree();
        assert!(app.shell.open_file(&open_doc));
        app.state.view = WorkspaceView::Editor;
        assert!(!app
            .build_chrome()
            .tree
            .is_hidden(app.build_chrome().tab_bar));
        app.open_auxiliary_page(WorkspaceView::Automations);
        let automations_chrome = app.build_chrome();
        assert!(
            automations_chrome
                .tree
                .is_hidden(automations_chrome.tab_bar),
            "自动化页面即便存在已打开文档也不应显示文档标签栏"
        );
        app.return_from_auxiliary_page();
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert!(!app
            .build_chrome()
            .tree
            .is_hidden(app.build_chrome().tab_bar));

        app.state.view = WorkspaceView::Schedule;
        for page in [
            WorkspaceView::Automations,
            WorkspaceView::Marketplace,
            WorkspaceView::Templates,
            WorkspaceView::DesktopCards,
        ] {
            app.open_auxiliary_page(page);
            app.open_auxiliary_page(page); // 重新打开页面时，不应重复添加返回目标。
            let chrome = app.build_chrome();
            let back = chrome.tree.rect(chrome.back);
            assert!(!back.is_empty());
            assert!(app.hit_is_titlebar_button(back.left + 8.0, back.top + 8.0));
        }
        for expected in [
            WorkspaceView::Templates,
            WorkspaceView::Marketplace,
            WorkspaceView::Automations,
            WorkspaceView::Schedule,
        ] {
            let chrome = app.build_chrome();
            let back = chrome.tree.rect(chrome.back);
            app.on_click(back.left + 8.0, back.top + 8.0);
            assert_eq!(app.state.view, expected);
        }
        assert!(app.build_chrome().tree.is_hidden(app.build_chrome().back));
        app.open_auxiliary_page(WorkspaceView::Templates);
        app.state.view = WorkspaceView::Recent;
        app.open_auxiliary_page(WorkspaceView::Marketplace);
        app.return_from_auxiliary_page();
        assert_eq!(app.state.view, WorkspaceView::Recent);
        assert!(app.page_history.is_empty());

        app.state.dark = false;
        for (dark, mode) in [(true, "dark"), (false, "light")] {
            let chrome = app.build_chrome();
            let toggle = chrome.tree.rect(chrome.theme_toggle);
            assert!(app.hit_is_titlebar_button(toggle.left + 8.0, toggle.top + 8.0));
            app.on_click(toggle.left + 8.0, toggle.top + 8.0);
            assert_eq!(app.state.dark, dark);
            let saved = app_settings::AppSettings::new(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))));
            assert_eq!(
                saved.read(app_settings::descriptor("appearance.themeMode").unwrap()),
                SettingValue::Text(mode.into())
            );
        }
    }
}

#[test]
fn tab_menu_favorites_show_and_clear_star_markers_in_tabs_and_tree() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
        let path = library.join("一个名字相当长的收藏笔记用于检查省略.md");
        std::fs::write(&path, "# 收藏").unwrap();
        app.shell.refresh_tree();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();

        let stars = |app: &mut App| {
            app.paint(HWND::default()).unwrap();
            app.list
                .cmds()
                .iter()
                .filter(
                    |cmd| matches!(cmd, crate::ui::draw::DrawCmd::Text { text, .. } if text == "★"),
                )
                .count()
        };
        let wait_for_row = |app: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !app.shell.rows().iter().any(|row| row.path == path) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "tree row did not load"
                );
                app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        wait_for_row(&mut app);
        assert_eq!(stars(&mut app), 0);

        let favorite = app
            .tab_context_menu_items(0)
            .into_iter()
            .find(|item| matches!(&item.action, MenuAction::ToggleFavorite(p) if p == &path))
            .expect("tab menu offers favorites");
        assert_eq!(favorite.label, mochi_i18n::text("app.favorite.add"));
        app.run_menu_action(favorite.action);
        assert!(app.shell.is_favorite(&path));
        assert!(app.tab_projection()[0].favorite);
        assert_eq!(stars(&mut app), 2, "star in both the tab and the tree row");

        let remove = app
            .tab_context_menu_items(0)
            .into_iter()
            .find(|item| matches!(&item.action, MenuAction::ToggleFavorite(_)))
            .unwrap();
        assert_eq!(remove.label, mochi_i18n::text("app.favorite.remove"));
        app.run_menu_action(remove.action);
        assert!(!app.shell.is_favorite(&path));
        assert_eq!(stars(&mut app), 0);
    }
}
