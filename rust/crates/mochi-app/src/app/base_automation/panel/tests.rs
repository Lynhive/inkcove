use super::*;

fn with_app(test: impl FnOnce(&mut App, &Path)) {
    // Each fixture owns a separate App, while structured writes share one
    // process-wide mutation gate. Model the real UI's serial write requests.
    static FIXTURE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _fixture = FIXTURE_GATE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let path = root.join("test.mcb");
    std::fs::write(
        &path,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/base-v1.mcb"
        )),
    )
    .unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file_with_mode(&path, true));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        app.on_base_click(base_view::Hit::Automations);
        assert!(app.automation.panel.is_some());
        test(&mut app, &path);
    }
}
fn click(app: &mut App, hit: Hit) {
    let viewport = app.renderer.viewport();
    let p = app.automation.panel.as_mut().unwrap();
    let lay = p.layout(viewport);
    let (rect, _) = lay.rows.iter().find(|(_, r)| r.hit == Some(hit)).unwrap();
    p.scroll = (p.scroll + rect.top - lay.body.top).clamp(0.0, lay.max_scroll);
    let lay = p.layout(viewport);
    let (rect, _) = lay.rows.iter().find(|(_, r)| r.hit == Some(hit)).unwrap();
    let r = rect.intersect(&lay.body);
    assert!(!r.is_empty(), "{hit:?}");
    app.on_click(r.left + 4.0, r.top + 4.0);
}
fn valid_draft(app: &mut App, trigger: Trigger) {
    click(app, Hit::New);
    let p = app.automation.panel.as_mut().unwrap();
    let r = p.draft.as_mut().unwrap();
    r.name = "标记完成".into();
    r.trigger = trigger;
    r.actions = vec![Action::UpdateRecord {
        values: BTreeMap::from([(
            "checked".into(),
            Input::Literal {
                value: serde_json::json!(true),
            },
        )]),
    }];
    p.record = Some("record_a".into());
}

#[test]
fn builder_can_preview_save_enable_pause_without_mutating_preview_records() {
    with_app(|app, path| {
        let original = std::fs::read_to_string(path).unwrap();
        valid_draft(app, Trigger::RecordCreated);
        click(app, Hit::Test);
        assert!(app.automation.panel.as_ref().unwrap().preview.is_some());
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        click(app, Hit::Save);
        let p = app.automation.panel.as_ref().unwrap();
        assert!(!p.draft.as_ref().unwrap().enabled);
        assert!(!p.changed());
        assert!(grants(&app.settings).is_empty());
        click(app, Hit::Enable);
        let p = app.automation.panel.as_ref().unwrap();
        assert!(p.draft.as_ref().unwrap().enabled);
        assert!(!p.changed());
        assert_eq!(grants(&app.settings).len(), 1);
        let parsed = model::parse_base_document(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(parsed.tables[0].records[0].values["checked"], false);
        click(app, Hit::Pause);
        assert!(grants(&app.settings).is_empty());
        assert!(
            !app.automation
                .panel
                .as_ref()
                .unwrap()
                .draft
                .as_ref()
                .unwrap()
                .enabled
        );
    });
}
#[test]
fn preview_run_once_updates_open_buffer_logs_and_preserves_scroll() {
    with_app(|app, path| {
        if let Some(viewer::Content::Base(s)) = app.viewer_content_mut() {
            s.scroll_x = 21.0;
            s.scroll_y = 48.0;
        }
        valid_draft(app, Trigger::Manual);
        click(app, Hit::Test);
        click(app, Hit::Run);
        let p = app.automation.panel.as_ref().unwrap();
        assert!(p.preview.is_none());
        assert_eq!(engine::runtime(&p.document).runs.len(), 1);
        assert!(engine::rules(p.view()).unwrap().is_empty());
        let Some((_, viewer::Content::Base(s))) = app.viewer_tab() else {
            panic!()
        };
        assert_eq!(s.scroll_x, 21.0);
        assert_eq!(s.scroll_y, 48.0);
        assert_eq!(s.document.tables[0].records[0].values["checked"], true);
        assert_eq!(s.saved_raw, std::fs::read_to_string(path).unwrap());
    });
}
#[test]
fn stale_disk_and_dirty_buffer_block_manual_write() {
    with_app(|app, path| {
        valid_draft(app, Trigger::Manual);
        click(app, Hit::Test);
        let disk = std::fs::read_to_string(path).unwrap();
        let mut external = model::parse_base_document(&disk).unwrap();
        let field_id = external.tables[0].fields[0].id.clone();
        external.tables[0].records[0]
            .values
            .insert(field_id, serde_json::json!("磁盘外部修改"));
        let external_raw = model::serialize_base_document(&external).unwrap();
        std::fs::write(path, &external_raw).unwrap();
        click(app, Hit::Run);
        let p = app.automation.panel.as_ref().unwrap();
        assert!(p.message.iter().any(|s| s.contains("已被修改")));
        assert_eq!(std::fs::read_to_string(path).unwrap(), external_raw);
        std::fs::write(path, &disk).unwrap();
        click(app, Hit::Test);
        if let Some(viewer::Content::Base(s)) = app.viewer_content_mut() {
            let field_id = s.document.tables[0].fields[0].id.clone();
            s.document.tables[0].records[0]
                .values
                .insert(field_id, serde_json::json!("本地未保存修改"));
            s.dirty = true;
        }
        click(app, Hit::Run);
        assert_eq!(std::fs::read_to_string(path).unwrap(), disk);
        assert!(app
            .automation
            .panel
            .as_ref()
            .unwrap()
            .message
            .iter()
            .any(|s| s.contains("未保存")));
    });
}
#[test]
fn narrow_layout_keeps_close_and_controls_separate_and_keyboard_reachable() {
    with_app(|app, _| {
        valid_draft(
            app,
            Trigger::Interval {
                minutes: 60,
                start_at: engine::now_ms(),
            },
        );
        for width in [320.0, 420.0, 780.0, 1280.0] {
            let p = app.automation.panel.as_ref().unwrap();
            let lay = p.layout(Rect::from_size(0.0, 0.0, width, 500.0));
            assert!(lay.close.intersect(&lay.body).is_empty());
            for pair in lay.rows.windows(2) {
                assert!(pair[0].0.intersect(&pair[1].0).is_empty());
            }
            assert!(lay.max_scroll > 0.0);
        }
        for _ in 0..28 {
            app.on_edit_key(0x09, false, false);
            let p = app.automation.panel.as_ref().unwrap();
            let lay = p.layout(app.renderer.viewport());
            let focused = p.focused.unwrap();
            let r = lay.rows[focused].0;
            assert!(r.top >= lay.body.top - 0.1 && r.bottom <= lay.body.bottom + 0.1);
        }
        app.paint(HWND::default()).unwrap();
    });
}
#[test]
fn modal_blocks_navigation_text_ime_and_underlying_scroll() {
    with_app(|app, path| {
        let original = std::fs::read_to_string(path).unwrap();
        let tab = app.shell.active_tab();
        assert!(app.on_accelerator(HWND::default(), 0x25, false, false, true));
        assert_eq!(app.shell.active_tab(), tab);
        assert!(app.on_char('x'));
        app.on_ime_commit("误输入");
        app.on_double_click(12.0, 140.0);
        app.on_right_click(12.0, 140.0);
        assert!(app.overlays.menu.is_none());
        app.on_wheel(12.0, 140.0, -120);
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        assert!(!app.shell.active().unwrap().dirty());
    });
}
#[test]
fn enabled_rule_plans_after_table_closes_and_rejects_stale_commit() {
    with_app(|app, path| {
        valid_draft(app, Trigger::RecordCreated);
        click(app, Hit::Enable);
        app.automation_activate(Hit::Close);
        assert!(app.automation.panel.is_none());
        app.shell.close_tab(app.shell.active_tab().unwrap());
        assert!(app.shell.tabs().is_empty());
        let path = path.canonicalize().unwrap();
        let consent = authorized(&grants(&app.settings), &path);
        let cache = app.automation.cache.get(&path).unwrap().clone();
        let mut doc = model::parse_base_document(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc.tables[0].records.push(model::BaseRecord {
            id: "new_record".into(),
            values: serde_json::from_value(serde_json::json!({"name":"new","checked":false}))
                .unwrap(),
            ..Default::default()
        });
        let raw = model::serialize_base_document(&doc).unwrap();
        std::fs::write(&path, &raw).unwrap();
        let plan = plan_file(&path, &cache, consent, engine::now_ms())
            .unwrap()
            .unwrap();
        assert!(plan.content.is_some());
        assert_eq!(
            plan.document.tables[0].records.last().unwrap().values["checked"],
            true
        );
        let mut externally_changed = model::parse_base_document(&raw).unwrap();
        externally_changed.tables[0].name = "磁盘上的真实修改".into();
        std::fs::write(
            &path,
            model::serialize_base_document(&externally_changed).unwrap(),
        )
        .unwrap();
        assert!(app
            .persist_automation(
                &path,
                &plan.original,
                plan.content.as_ref().unwrap(),
                &plan.document
            )
            .is_err());
    });
}

#[test]
fn structured_write_accepts_format_only_disk_change_and_refreshes_open_base_baseline() {
    with_app(|app, path| {
        let original = std::fs::read_to_string(path).unwrap();
        let mut updated = model::parse_base_document(&original).unwrap();
        let disk_representation = format!("{}\n", serde_json::to_string(&updated).unwrap());
        assert_ne!(disk_representation, original);
        std::fs::write(path, &disk_representation).unwrap();
        app.automation_activate(Hit::Close);
        assert!(!app.automation_file_busy(path));

        updated.tables[0].name = "结构写入成功".into();
        let content = model::serialize_base_document(&updated).unwrap();
        app.persist_automation(path, &original, &content, &updated)
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
        assert!(matches!(
            app.viewer_tab(),
            Some((_, viewer::Content::Base(state)))
                if state.table().name == "结构写入成功"
                    && !state.has_unsaved_changes()
                    && state.saved_raw == content
        ));
    });
}

#[test]
fn timer_executes_closed_table_and_dirty_document_defers_without_losing_event() {
    with_app(|app, path| {
        app.automation_timer();
        valid_draft(app, Trigger::RecordCreated);
        click(app, Hit::Enable);
        app.automation_activate(Hit::Close);
        let path = path.canonicalize().unwrap();
        let mut doc = model::parse_base_document(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc.tables[0].records.push(model::BaseRecord {
            id: "timer_record".into(),
            values: serde_json::from_value(serde_json::json!({"name":"timer","checked":false}))
                .unwrap(),
            ..Default::default()
        });
        let raw = model::serialize_base_document(&doc).unwrap();
        std::fs::write(&path, &raw).unwrap();
        if let Some(viewer::Content::Base(s)) = app.viewer_content_mut() {
            let field_id = s.document.tables[0].fields[0].id.clone();
            s.document.tables[0].records[0]
                .values
                .insert(field_id, serde_json::json!("本地未保存修改"));
            s.dirty = true;
        }
        app.automation_timer();
        assert!(app.automation.job.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        app.shell.reload_file(&path);
        app.shell.close_tab(app.shell.active_tab().unwrap());
        app.automation_timer();
        // Timer scheduling is polled and may defer while the reload/close
        // settles. The bounded loop below checks the observable contract:
        // the retained event is eventually written after the document is clean.
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.automation_timer();
            let written =
                model::parse_base_document(&std::fs::read_to_string(&path).unwrap()).unwrap();
            if engine::runtime(&written).runs.len() == 1 {
                assert_eq!(
                    written.tables[0].records.last().unwrap().values["checked"],
                    true
                );
                return;
            }
        }
        panic!("automation worker did not commit");
    });
}
#[test]
fn automation_panel_preview_when_requested() {
    let Some(dir) = std::env::var_os("MOCHI_AUTOMATION_PREVIEW") else {
        return;
    };
    with_app(|app, _| {
        let snapshot = app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &PathBuf::from(&dir).join("auto-list.png"))
            .unwrap();
        valid_draft(app, Trigger::RecordCreated);
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &PathBuf::from(&dir).join("auto-draft.png"))
            .unwrap();
        click(app, Hit::Test);
        click(app, Hit::Run);
        click(app, Hit::Enable);
        app.automation_activate(Hit::Back);
        click(app, Hit::Logs);
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &PathBuf::from(&dir).join("auto-rules.png"))
            .unwrap();
    });
}

#[test]
fn notify_action_is_configured_in_the_panel_and_published_on_run() {
    with_app(|app, _| {
        valid_draft(app, Trigger::Manual);
        click(app, Hit::AddAction);
        click(app, Hit::ActionType(1));
        let choice = app
            .automation
            .panel
            .as_ref()
            .unwrap()
            .choices
            .iter()
            .position(|(_, change)| matches!(change, Change::NotifyAction(1)))
            .expect("notify is offered as an action type");
        click(app, Hit::Choice(choice));
        {
            let p = app.automation.panel.as_mut().unwrap();
            p.draft.as_mut().unwrap().actions[1] = Action::Notify {
                message: "已处理 {名称}".into(),
            };
        }
        click(app, Hit::Test);
        click(app, Hit::Run);
        let p = app.automation.panel.as_ref().unwrap();
        let run = engine::runtime(&p.document).runs.last().cloned().unwrap();
        assert_eq!(run.notifications.len(), 1, "{:?}", p.message);
        let published = &app.notifications.view.history.entries[0];
        assert_eq!(published.message, run.notifications[0]);
        assert!(published.message.starts_with("已处理"));
    });
}
