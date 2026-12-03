use super::*;
use mochi_core::ai::permission::{AiPermissionLevel, AiPermissionService};

struct Fixture {
    app: App,
    root: PathBuf,
    _cleanup: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let cleanup = root_dir;
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("test-settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let permissions = Arc::new(AiPermissionService::new(&root));
        permissions
            .save_permissions(vec![mochi_core::domain::AiFolderPermission {
                path: root.to_string_lossy().into_owned(),
                level: "modify".into(),
                inherited: None,
            }])
            .unwrap();
        app.ai.permissions = Some(permissions.clone());
        app.ai.host = Some(Arc::new(crate::ai_runtime::AppHost::new(
            &root,
            Arc::new(std::sync::Mutex::new(Default::default())),
            permissions,
            || {},
        )));
        Self {
            app,
            root,
            _cleanup: cleanup,
        }
    }
    fn call(&mut self, name: &str, args: Value) -> Value {
        self.app
            .console_dispatch(HWND::default(), name, &args)
            .unwrap_or_else(|e| panic!("{name} {args}: {e:#}"))
    }
}

#[test]
fn console_pomodoro_requires_its_own_plugin_for_all_actions() {
    use mochi_core::official_packs::INSTALLED_PACKS_KEY;
    let mut fixture = Fixture::new();
    fixture.app.settings.set(INSTALLED_PACKS_KEY, "[]");
    for action in ["get", "history", "start", "resume", "pause", "reset"] {
        assert!(fixture
            .app
            .console_dispatch(
                HWND::default(),
                "pomodoro_manage",
                &json!({"action": action})
            )
            .is_err());
    }
    assert!(fixture.app.has_agenda());
    assert!(!fixture.app.panels.pomodoro.running);
    fixture
        .app
        .settings
        .set(INSTALLED_PACKS_KEY, r#"["pomodoro"]"#);
    assert_eq!(
        fixture.call("pomodoro_manage", json!({"action": "start"}))["running"],
        true
    );
}
// 应用退出前，Shell 监视器和 Git 工作线程可能仍持有句柄。测试目录
// 必须位于操作系统临时目录中；绝不能指向用户工作区。
#[test]
fn console_comments_crud_revisions_and_corrupt_file_preservation() {
    let mut f = Fixture::new();
    std::fs::write(f.root.join("note.md"), "text").unwrap();
    let read = f.call("comments_manage", json!({"action":"list","path":"note.md"}));
    let created=f.call("comments_manage",json!({"action":"create","path":"note.md","revision":read["revision"],"data":{"content":"comment"}}));
    let id = created["value"][0]["id"].clone();
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "comments_manage",
            &json!({"action":"delete","path":"note.md","revision":read["revision"],"id":id})
        )
        .is_err());
    let reply=f.call("comments_manage",json!({"action":"reply","path":"note.md","revision":created["revision"],"id":id,"data":{"content":"reply"}}));
    let resolved = f.call(
        "comments_manage",
        json!({"action":"resolve","path":"note.md","revision":reply["revision"],"id":id}),
    );
    assert_eq!(resolved["value"][0]["resolved"], true);
    let deleted = f.call(
        "comments_manage",
        json!({"action":"delete","path":"note.md","revision":resolved["revision"],"id":id}),
    );
    assert!(deleted["value"].as_array().unwrap().is_empty());
    let sidecar = sidecars::comment_sidecar_path(&f.root.join("note.md").to_string_lossy());
    std::fs::write(&sidecar, "broken").unwrap();
    assert!(f.app.console_dispatch(HWND::default(),"comments_manage",&json!({"action":"create","path":"note.md","revision":deleted["revision"],"data":{"content":"x"}})).is_err());
    assert_eq!(std::fs::read_to_string(sidecar).unwrap(), "broken");
}
#[test]
fn console_content_tools_persist_and_reject_restricted_descendants() {
    let mut f = Fixture::new();
    std::fs::write(f.root.join("a.md"), "A").unwrap();
    std::fs::write(f.root.join("b.md"), "B").unwrap();
    f.call("favorites_manage", json!({"action":"add","path":"a.md"}));
    let v = f.call("favorites_manage", json!({"action":"add","path":"b.md"}));
    let paths = v["value"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .cloned()
        .collect::<Vec<_>>();
    let v = f.call(
        "favorites_manage",
        json!({"action":"reorder","revision":v["revision"],"data":{"paths":paths}}),
    );
    assert!(v["value"][0].as_str().unwrap().ends_with("b.md"));
    let marked = f.call(
        "unread_manage",
        json!({"action":"mark","data":{"paths":["a.md"]}}),
    );
    let token = marked.as_object().unwrap().values().next().unwrap();
    f.call(
        "unread_manage",
        json!({"action":"read","path":"a.md","data":{"token":token}}),
    );
    let t = f.call(
        "templates_manage",
        json!({"action":"create","data":{"name":"AgentTest","content":"body","group":"未分组"}}),
    );
    let path = t["templates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "AgentTest")
        .unwrap()["path"]
        .clone();
    let original = f.call("templates_manage", json!({"action":"get","path":path}));
    f.call("templates_manage",json!({"action":"update","path":path,"revision":original["revision"],"data":{"content":"new"}}));
    f.app
        .ai
        .permissions
        .as_ref()
        .unwrap()
        .set_folder_permission(
            &f.root.join(".mochi/templates/未分组").to_string_lossy(),
            AiPermissionLevel::ReadOnly,
        )
        .unwrap();
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "templates_manage",
            &json!({"action":"create","data":{"name":"Blocked","content":"x"}})
        )
        .is_err());
    let item = f.call(
        "inbox_manage",
        json!({"action":"create","data":{"content":"capture"}}),
    );
    assert!(item["id"].is_string());
    f.call(
        "inbox_manage",
        json!({"action":"update","id":item["id"],"data":{"content":"edited"}}),
    );
    f.call("inbox_manage", json!({"action":"delete","id":item["id"]}));
}
#[test]
fn console_base_batch_and_canvas_pure_delete() {
    let mut f = Fixture::new();
    let doc = mochi_core::base::create_base_document();
    std::fs::write(
        f.root.join("table.mcb"),
        mochi_core::base::serialize_base_document(&doc).unwrap(),
    )
    .unwrap();
    let v = f.call("base_manage", json!({"action":"get","path":"table.mcb"}));
    let changed=f.call("base_manage",json!({"action":"batch","path":"table.mcb","revision":v["revision"],"operations":[{"op":"table_rename","tableId":doc.tables[0].id,"name":"renamed"}]}));
    assert_eq!(changed["value"]["tables"][0]["name"], "renamed");
    let mut doc = mochi_core::canvas::CanvasDocument::empty();
    doc.add_pdf_annotation("paper.pdf", "one").unwrap();
    std::fs::write(
        f.root.join("canvas.mcanvas"),
        mochi_core::canvas::serialize(&doc).unwrap(),
    )
    .unwrap();
    let v = f.call(
        "canvas_manage",
        json!({"action":"get","path":"canvas.mcanvas"}),
    );
    f.call("canvas_manage",json!({"action":"batch","path":"canvas.mcanvas","revision":v["revision"],"operations":[{"kind":"cards","op":"delete","id":doc.cards[0].id}]}));
    assert!(mochi_core::canvas::parse(
        &std::fs::read_to_string(f.root.join("canvas.mcanvas")).unwrap()
    )
    .unwrap()
    .cards
    .is_empty());
}

#[test]
fn console_base_write_saves_pending_edits_then_requires_a_fresh_revision() {
    let mut f = Fixture::new();
    let doc = mochi_core::base::create_base_document();
    let path = f.root.join("table.mcb");
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&doc).unwrap(),
    )
    .unwrap();
    assert!(f.app.shell.open_file(&path));
    let initial = f.call("base_manage", json!({"action":"get","path":"table.mcb"}));
    if let Some(viewer::Content::Base(state)) = f.app.viewer_content_mut() {
        state.document.tables[0].name = "待保存修改".into();
    } else {
        panic!("expected base viewer");
    }
    let stale = f.app.console_dispatch(
        HWND::default(),
        "base_manage",
        &json!({
            "action":"batch",
            "path":"table.mcb",
            "revision":initial["revision"],
            "operations":[{"op":"table_rename","tableId":doc.tables[0].id,"name":"API重命名"}]
        }),
    );
    assert!(stale.is_err(), "writes must still reject a stale revision");
    let saved =
        mochi_core::base::parse_base_document(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.tables[0].name, "待保存修改");
    assert!(!f.app.shell.active().unwrap().dirty());

    let current = f.call("base_manage", json!({"action":"get","path":"table.mcb"}));
    let changed = f.call(
        "base_manage",
        json!({
            "action":"batch",
            "path":"table.mcb",
            "revision":current["revision"],
            "operations":[{"op":"table_rename","tableId":doc.tables[0].id,"name":"API重命名"}]
        }),
    );
    assert_eq!(changed["value"]["tables"][0]["name"], "API重命名");
    assert!(matches!(
        f.app.viewer_content_for(&path),
        Some(viewer::Content::Base(state))
            if state.table().name == "API重命名" && !state.has_unsaved_changes()
    ));

    let latest = f.call("base_manage", json!({"action":"get","path":"table.mcb"}));
    if let Some(viewer::Content::Base(state)) = f.app.viewer_content_mut() {
        state.document.tables[0].name = "本地冲突草稿".into();
    }
    let mut external =
        mochi_core::base::parse_base_document(&std::fs::read_to_string(&path).unwrap()).unwrap();
    external.tables[0].name = "外部真实修改".into();
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&external).unwrap(),
    )
    .unwrap();
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "base_manage",
            &json!({
                "action":"batch",
                "path":"table.mcb",
                "revision":latest["revision"],
                "operations":[{"op":"table_rename","tableId":doc.tables[0].id,"name":"不应覆盖"}]
            }),
        )
        .is_err());
    assert_eq!(
        mochi_core::base::parse_base_document(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .tables[0]
            .name,
        "外部真实修改"
    );
    assert!(matches!(
        f.app.viewer_content_for(&path),
        Some(viewer::Content::Base(state))
            if state.table().name == "本地冲突草稿" && state.has_unsaved_changes()
    ));
}

#[test]
fn console_write_keeps_ime_composition_protected() {
    let mut f = Fixture::new();
    let path = f.root.join("note.md");
    std::fs::write(&path, "原文").unwrap();
    assert!(f.app.shell.open_file(&path));
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_composition("pinyin", 6);

    assert!(f.app.console_path("note.md", true).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "原文");
    assert!(f
        .app
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .composition()
        .is_some());
}
#[test]
fn console_definition_and_sessions_round_trip_and_menu_protection() {
    let mut f = Fixture::new();
    let svc = mochi_core::ai::agent_config::AgentConfigService::new(&f.root);
    svc.ensure_seeds().unwrap();
    let path = svc.root().join("Agents/test.md");
    f.call("agent_definitions_manage",json!({"action":"save","path":path,"data":{"content":"---\nname: test\ntools: [console_state]\n---\nbody"}}));
    let v = f.call(
        "agent_definitions_manage",
        json!({"action":"get","path":path}),
    );
    assert!(v["value"].as_str().unwrap().contains("console_state"));
    std::fs::write(
        svc.root().join("QuickActions/protected.md"),
        "---\nagent: test\nenabled: false\n---\nmenu",
    )
    .unwrap();
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "agent_definitions_manage",
            &json!({"action":"delete","path":path,"revision":v["revision"]})
        )
        .is_err());
    assert!(path.exists());
    f.app.ai_focus_surface(ai_surfaces::Surface::Page);
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    let c = f.call(
        "ai_sessions_manage",
        json!({"action":"create","data":{"title":"from tool"}}),
    );
    let meta = c["value"]["sessions"].as_array().unwrap().last().unwrap();
    let id = meta["id"].clone();
    assert!(f
        .app
        .ai_page_controller()
        .panel
        .sessions
        .iter()
        .any(|m| { Some(m.id.as_str()) == id.as_str() && m.title == "from tool" }));
    let c=f.call("ai_sessions_manage",json!({"action":"update","id":id,"revision":c["revision"],"data":{"title":"updated","pinned":true}}));
    assert!(c["value"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == id && s["pinned"] == true));
    assert!(f
        .app
        .ai_page_controller()
        .panel
        .sessions
        .iter()
        .any(|m| { Some(m.id.as_str()) == id.as_str() && m.title == "updated" && m.pinned }));
    f.call(
        "ai_sessions_manage",
        json!({"action":"delete","id":id,"revision":c["revision"]}),
    );
    assert!(!f
        .app
        .ai_page_controller()
        .panel
        .sessions
        .iter()
        .any(|m| { Some(m.id.as_str()) == id.as_str() }));
}
#[test]
fn console_learning_timer_and_navigation_are_live() {
    let mut f = Fixture::new();
    std::fs::write(f.root.join("note.md"), "line1\nline2\n").unwrap();
    let state = f.call(
        "console_tabs",
        json!({"action":"locate","path":"note.md","data":{"line":2}}),
    );
    assert!(!state["value"]["tabs"].as_array().unwrap().is_empty());
    assert_eq!(f.app.shell.active().unwrap().buffer().unwrap().cursor(), 6);
    assert_eq!(
        f.call("pomodoro_manage", json!({"action":"start"}))["running"],
        true
    );
    assert!(f.app.panels.pomodoro.running);
    f.call("pomodoro_manage", json!({"action":"pause"}));
    assert!(!f.app.panels.pomodoro.running);
    f.call("pomodoro_manage", json!({"action":"reset"}));
}

#[test]
fn console_pdf_annotations_exam_and_notification_workflows() {
    let mut f = Fixture::new();
    std::fs::write(f.root.join("paper.pdf"), b"%PDF").unwrap();
    let v = f.call(
        "annotations_manage",
        json!({"action":"list","path":"paper.pdf"}),
    );
    let v=f.call("annotations_manage",json!({"action":"create","path":"paper.pdf","revision":v["revision"],"data":{"type":"rect","page":1,"x":0.1,"y":0.1,"width":0.2,"height":0.3,"color":"#ffcc00"}}));
    let id = v["value"][0]["id"].clone();
    let v=f.call("annotations_manage",json!({"action":"update","id":id,"path":"paper.pdf","revision":v["revision"],"data":{"color":"#ff0000"}}));
    assert_eq!(v["value"][0]["color"], "#ff0000");
    f.call(
        "annotations_manage",
        json!({"action":"delete","id":id,"path":"paper.pdf","revision":v["revision"]}),
    );
    std::fs::write(f.root.join("quiz.exam"),":::exam\n{\"title\":\"test\",\"questions\":[{\"id\":\"q1\",\"type\":\"judge\",\"stem\":\"yes\",\"answer\":true}]}\n:::\n").unwrap();
    f.call(
        "exam_manage",
        json!({"action":"answer","path":"quiz.exam","data":{"questionId":"q1","answer":true}}),
    );
    let v = f.call("exam_manage", json!({"action":"get","path":"quiz.exam"}));
    assert_eq!(v["answers"][0]["q1"], true);
    f.call("exam_manage", json!({"action":"reset","path":"quiz.exam"}));
    f.app.publish_notification(
        crate::ui::notifications::Category::Assistant,
        "Test",
        "Tool notification",
    );
    let v = f.call("notifications_manage", json!({"action":"list"}));
    assert!(!v["entries"].as_array().unwrap().is_empty());
    f.call("notifications_manage", json!({"action":"read"}));
    assert_eq!(
        f.call("notifications_manage", json!({"action":"list"}))["unread"],
        0
    );
}

#[test]
fn console_mappings_and_background_export_report_durable_results() {
    let external_dir = tempfile::tempdir().unwrap();
    let mut f = Fixture::new();
    let external = external_dir.path().to_path_buf();
    let library = f.root.join("MyLibrary");
    std::fs::create_dir(&library).unwrap();
    let v = f.call("mapped_folders_manage", json!({"action":"list"}));
    let v=f.call("mapped_folders_manage",json!({"action":"add","revision":v["revision"],"data":{"libraryPath":library,"source":external,"name":"External"}}));
    let id = v["value"]["folders"][0]["id"].clone();
    let v = f.call(
        "mapped_folders_manage",
        json!({"action":"update","revision":v["revision"],"id":id,"data":{"name":"Renamed"}}),
    );
    f.call(
        "mapped_folders_manage",
        json!({"action":"delete","revision":v["revision"],"id":id}),
    );
    assert!(external.is_dir());
    // 通过 inspect 调用真实宿主队列，但不接触正在使用的工作区数据库。
    let zip = external.join("input.zip");
    let source = external.join("source");
    std::fs::create_dir_all(source.join("empty")).unwrap();
    mochi_core::console_system::export_workspace(&source, &zip).unwrap();
    let queued = f.call("workspace_transfer", json!({"action":"inspect","path":zip}));
    assert_eq!(queued["status"], "running");
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let v = f.call(
            "workspace_transfer",
            json!({"action":"status","id":queued["jobId"]}),
        );
        if v["status"] != "running" {
            assert_eq!(v["status"], "completed", "{v}");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn console_host_queue_returns_real_response() {
    use mochi_core::ai::tools::host::ToolHost;
    let mut f = Fixture::new();
    let host = f.app.ai.host.clone().unwrap();
    let worker =
        std::thread::spawn(move || host.console("console_state", &json!({"action":"get"})));
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while !worker.is_finished() && Instant::now() < deadline {
        f.app.console_agent_requests(HWND::default());
        std::thread::yield_now();
    }
    let state = worker.join().unwrap().unwrap();
    assert!(state["value"]["workspace"].is_string());
}

#[test]
fn console_split_keeps_distinct_documents_and_close_refuses_dirty_tabs() {
    let mut f = Fixture::new();
    for name in ["left.md", "right.md"] {
        std::fs::write(f.root.join(name), name).unwrap();
    }
    f.call("console_tabs", json!({"action":"open","path":"left.md"}));
    f.call(
        "console_tabs",
        json!({"action":"split","path":"right.md","data":{"ratio":0.6}}),
    );
    assert!(f.app.active_file_path().unwrap().ends_with("right.md"));
    let panes = f.app.split.layout.pane_ids();
    assert_eq!(panes.len(), 2);
    let left = f.app.split.layout.pane(panes[0]).unwrap();
    let left_tab = f
        .app
        .shell
        .tab_index_by_id(left.active_tab().unwrap())
        .unwrap();
    assert!(f.app.shell.tabs()[left_tab]
        .path()
        .unwrap()
        .ends_with("left.md"));
    let geometry = f
        .app
        .split
        .layout
        .geometry(
            crate::workspace_layout::LayoutRect::new(0.0, 0.0, 1200.0, 800.0),
            crate::workspace_layout::LayoutSize::new(180.0, 120.0),
            6.0,
            5.0,
        )
        .unwrap();
    assert!((geometry.dividers[0].ratio - 0.6).abs() < 0.02);
    assert_eq!(f.app.split.layout.focused_pane, panes[1]);
    f.call(
        "console_tabs",
        json!({"action":"focus_pane","data":{"right":false}}),
    );
    assert!(f.app.active_file_path().unwrap().ends_with("left.md"));
    f.app.shell.active_buffer_mut().unwrap().insert("dirty");
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "console_tabs",
            &json!({"action":"close","path":"left.md"})
        )
        .is_err());
}

#[test]
fn console_approval_executes_once_without_changing_folder_permissions() {
    use mochi_core::ai::session::{AiConversation, AiStoredMessage};
    let mut f = Fixture::new();
    std::fs::write(f.root.join("note.md"), "note").unwrap();
    f.app
        .ai
        .permissions
        .as_ref()
        .unwrap()
        .set_folder_permission(&f.root.to_string_lossy(), AiPermissionLevel::Suggest)
        .unwrap();
    let initial = f.call("comments_manage", json!({"action":"list","path":"note.md"}));
    let result=f.call("comments_manage",json!({"action":"create","path":"note.md","revision":initial["revision"],"data":{"content":"needs review"}}));
    assert_eq!(result["applied"], false);
    let raw = result["pendingConsoleAction"].clone();
    assert_eq!(raw["status"], "pending");
    assert!(
        sidecars::load_comments(&f.root.join("note.md").to_string_lossy())
            .comments
            .is_empty()
    );
    let mut message = AiStoredMessage::new("assistant", "proposal");
    message.set("pendingConsoleAction", raw.clone());
    f.app.ai.panel.active = Some(AiConversation {
        id: "console-review-test".into(),
        title: "review".into(),
        messages: vec![message],
        ..Default::default()
    });
    assert!(f.app.open_console_review(raw.clone()));
    f.app.apply_console_review(raw.clone(), true);
    assert_eq!(
        sidecars::load_comments(&f.root.join("note.md").to_string_lossy())
            .comments
            .len(),
        1
    );
    assert!(!f.app.console_is_reviewing());
    assert_eq!(
        f.app.ai.panel.active.as_ref().unwrap().messages[0]
            .get("pendingConsoleAction")
            .unwrap()["status"],
        "applied"
    );
    f.app.apply_console_review(raw, true);
    assert_eq!(
        sidecars::load_comments(&f.root.join("note.md").to_string_lossy())
            .comments
            .len(),
        1
    );
    assert_eq!(
        f.app
            .ai
            .permissions
            .as_ref()
            .unwrap()
            .folder_permission_level(&f.root.to_string_lossy()),
        Some(AiPermissionLevel::Suggest)
    );
}

#[test]
fn console_proposal_transcript_creates_a_real_review_card() {
    use mochi_core::ai::{models::AiMessage, session::AiConversation};
    let mut f = Fixture::new();
    f.app.ai.panel.active = Some(AiConversation {
        id: "console-card-test".into(),
        ..Default::default()
    });
    let raw = json!({"id":"proposal-1","status":"pending","workspaceRoot":f.root,"toolName":"templates_manage","summary":"创建模板","args":{"action":"create","data":{"name":"Example","content":"Body"}}});
    let messages = vec![AiMessage::tool_result(
        "call-1",
        "templates_manage",
        &json!({"ok":true,"data":{"pendingConsoleAction":raw}}).to_string(),
    )];
    assert_eq!(f.app.ai_append_pending_cards(&messages), 1);
    assert_eq!(f.app.ai_append_pending_cards(&messages), 0);
    let m = f
        .app
        .ai
        .panel
        .active
        .as_ref()
        .unwrap()
        .messages
        .last()
        .unwrap();
    assert!(m.content().contains("Example"));
    assert!(crate::ui::assistant::context::pending_card_from_message(m)
        .unwrap()
        .review
        .is_available());
    assert!(f.app.open_console_review(raw));
    assert!(f.app.overlays.dialog.is_some());
}

#[test]
fn background_document_stream_does_not_capture_agenda_field_clicks() {
    use crate::ui::agenda::{self, panel};
    let Fixture {
        mut app,
        root,
        _cleanup,
    } = Fixture::new();
    let path = root.join("stream-focus.md");
    std::fs::write(&path, "abc").unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.streamingEdits.enabled").unwrap(),
        &SettingValue::Bool(true),
    );
    let read = app
        .console_dispatch(
            HWND::default(),
            "document_stream_edit",
            &json!({"action":"get"}),
        )
        .unwrap();
    app.console_dispatch(
        HWND::default(),
        "document_stream_edit",
        &json!({"action":"begin","revision":read["revision"],"data":{"start":0,"end":3}}),
    )
    .unwrap();
    assert!(app.stream_preview_active());
    app.state.view = WorkspaceView::Schedule;
    app.reload_schedule();
    app.agenda_new(mochi_core::agenda::Kind::Wish, None, None);
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    assert!(app.agenda_read_popup_frontmost());
    let rect = app
        .sched
        .inspector_layout
        .field(panel::Field::Note)
        .unwrap();
    app.on_click(
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    );
    app.sync_input_scopes();
    assert_eq!(app.focus, Focus::ScheduleForm);
    assert_eq!(
        app.agenda_focused(),
        Some(agenda::Focused::Field(panel::Field::Note))
    );
    assert!(app.on_char('x'));
    assert_eq!(app.agenda_field_mut().unwrap().text(), "x");
    assert!(
        app.stream_preview_active(),
        "the background preview remains intact"
    );
    drop(app);
}

#[test]
fn console_stream_preview_requires_setting_and_preserves_original_until_commit() {
    let mut f = Fixture::new();
    let path = f.root.join("stream.md");
    let original = "前文\n旧内容\n后文";
    std::fs::write(&path, original).unwrap();
    assert!(f.app.shell.open_file(&path));
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "document_stream_edit",
            &json!({"action":"get"})
        )
        .is_err());
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.streamingEdits.enabled").unwrap(),
        &SettingValue::Bool(true),
    );
    let read = f.call("document_stream_edit", json!({"action":"get"}));
    let begin = f.call(
        "document_stream_edit",
        json!({"action":"begin","revision":read["revision"],"data":{"start":7,"end":17}}),
    );
    let id = begin["id"].clone();
    f.call(
        "document_stream_edit",
        json!({"action":"append","id":id,"data":{"sequence":0,"text":"新内容\n"}}),
    );
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        original
    );
    assert!(!f.app.shell.active().unwrap().dirty());
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "document_stream_edit",
            &json!({"action":"append","id":id,"data":{"sequence":0,"text":"重复"}})
        )
        .is_err());
    let proposal = f.call("document_stream_edit", json!({"action":"commit","id":id}));
    assert_eq!(proposal["applied"], false);
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        original
    );
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.editApplyMode").unwrap(),
        &SettingValue::Text("auto".into()),
    );
    let applied = f.call("document_stream_edit", json!({"action":"commit","id":id}));
    assert_eq!(applied["applied"], true);
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        "前文\n新内容\n后文"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    f.app.shell.active_buffer_mut().unwrap().undo();
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        original
    );
}
#[test]
fn console_stream_refuses_external_change_and_cancel_discards_only_preview() {
    let mut f = Fixture::new();
    let path = f.root.join("stream.md");
    std::fs::write(&path, "原文").unwrap();
    assert!(f.app.shell.open_file(&path));
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.streamingEdits.enabled").unwrap(),
        &SettingValue::Bool(true),
    );
    let read = f.call("document_stream_edit", json!({"action":"get"}));
    let begin = f.call(
        "document_stream_edit",
        json!({"action":"begin","revision":read["revision"],"data":{"start":0,"end":6}}),
    );
    let id = begin["id"].clone();
    f.call(
        "document_stream_edit",
        json!({"action":"replace","id":id,"data":{"sequence":0,"text":"修改"}}),
    );
    std::fs::write(&path, "外部新文").unwrap();
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "document_stream_edit",
            &json!({"action":"commit","id":id})
        )
        .is_err());
    assert!(f.app.document_stream.session.is_some());
    f.call("document_stream_edit", json!({"action":"cancel","id":id}));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "外部新文");
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        "原文"
    );
    assert!(!f.app.shell.active().unwrap().dirty());
}
#[test]
fn console_stream_can_edit_successive_blocks_without_saving_local_changes() {
    let mut f = Fixture::new();
    let path = f.root.join("stream-sequential.md");
    std::fs::write(&path, "第一块\n第二块").unwrap();
    assert!(f.app.shell.open_file(&path));
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.streamingEdits.enabled").unwrap(),
        &SettingValue::Bool(true),
    );
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.editApplyMode").unwrap(),
        &SettingValue::Text("auto".into()),
    );
    for (start, end, text) in [(0, 9, "一"), (4, 13, "二")] {
        let read = f.call("document_stream_edit", json!({"action":"get"}));
        let begin = f.call(
            "document_stream_edit",
            json!({"action":"begin","revision":read["revision"],"data":{"start":start,"end":end}}),
        );
        let id = begin["id"].clone();
        f.call(
            "document_stream_edit",
            json!({"action":"replace","id":id,"data":{"sequence":0,"text":text}}),
        );
        assert_eq!(
            f.call("document_stream_edit", json!({"action":"commit","id":id}))["applied"],
            true
        );
    }
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        "一\n二"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "第一块\n第二块");
    f.app.shell.active_buffer_mut().unwrap().undo();
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        "一\n第二块"
    );
    f.app.shell.active_buffer_mut().unwrap().undo();
    assert_eq!(
        f.app.shell.active().unwrap().buffer().unwrap().text(),
        "第一块\n第二块"
    );
}
#[test]
fn console_navigation_prefills_ai_composer_without_sending_or_erasing_draft() {
    let mut f = Fixture::new();
    f.app.setup_ai(HWND::default(), &f.root);
    f.app.ai_focus_surface(ai_surfaces::Surface::Page);
    f.app.ai.panel.input.set_text("草稿");
    f.call(
        "console_navigate",
        json!({"action":"open","data":{"module":"ai","prompt":"脚本问题"}}),
    );
    assert_eq!(f.app.state.view, WorkspaceView::MochiAi);
    assert_eq!(f.app.focus, Focus::AiInput);
    assert_eq!(f.app.ai.panel.input.text(), "草稿\n脚本问题");
    assert!(f.app.ai.run.is_none());
}
#[test]
fn console_navigation_targets_ai_page_when_companion_has_a_different_draft() {
    let mut f = Fixture::new();
    f.app.ai_focus_surface(ai_surfaces::Surface::Page);
    f.app.ai.panel.input.set_text("页面草稿");
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    f.app.ai.panel.input.set_text("侧栏草稿");
    f.call(
        "console_navigate",
        json!({"action":"open","data":{"module":"ai","prompt":"脚本问题"}}),
    );
    assert_eq!(f.app.state.view, WorkspaceView::MochiAi);
    assert_eq!(f.app.focus, Focus::AiInput);
    assert_eq!(f.app.ai_current_surface(), ai_surfaces::Surface::Page);
    assert_eq!(f.app.ai_surfaces.focused, ai_surfaces::Surface::Page);
    assert_eq!(f.app.ai.panel.input.text(), "页面草稿\n脚本问题");
    assert!(f.app.ai.run.is_none());
    f.app.renderer.prepare_snapshot(1600, 900, 96.0).unwrap();
    f.app.paint(HWND::default()).unwrap();
    assert!(f.app.ai.layout.rect_of(assistant::Hit::Input).is_some());
    assert_eq!(f.app.ai.panel.input.text(), "页面草稿\n脚本问题");
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    assert_eq!(f.app.ai.panel.input.text(), "侧栏草稿");
    assert!(f.app.ai.run.is_none());
}
#[test]
fn console_host_queue_click_then_text_keeps_the_clicked_ai_page_composer() {
    use mochi_core::ai::tools::host::ToolHost;
    let mut f = Fixture::new();
    f.app.setup_ai(HWND::default(), &f.root);
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.editApplyMode").unwrap(),
        &SettingValue::Text("auto".into()),
    );
    f.app.state.view = WorkspaceView::MochiAi;
    f.app.state.ai_panel_open = true;
    f.app.state.right_panel = RightPanel::Assistant;
    f.app.ai_focus_surface(ai_surfaces::Surface::Page);
    f.app.ai.panel.input.set_text("页面草稿");
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    f.app.ai.panel.input.set_text("侧栏草稿");
    let host = f.app.ai.host.clone().unwrap();
    f.app.renderer.prepare_snapshot(1600, 900, 96.0).unwrap();
    f.app.paint(HWND::default()).unwrap();
    let input = f
        .app
        .ai_page_controller()
        .layout
        .rect_of(assistant::Hit::Input)
        .unwrap();
    let x = input.right - 16.0;
    let y = input.top + 12.0;
    let worker = std::thread::spawn(move || {
        host.console(
            "console_input",
            &json!({"action":"click","data":{"x":x,"y":y}}),
        )?;
        host.console(
            "console_input",
            &json!({"action":"key","data":{"key":0x23}}),
        )?;
        host.console(
            "console_input",
            &json!({"action":"text","data":{"text":"＋队列输入"}}),
        )
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while !worker.is_finished() && Instant::now() < deadline {
        f.app.paint(HWND::default()).unwrap();
        std::thread::yield_now();
    }
    assert!(worker.is_finished(), "console input queue did not finish");
    assert_eq!(worker.join().unwrap().unwrap()["accepted"], true);
    assert_eq!(f.app.focus, Focus::AiInput);
    assert_eq!(f.app.ai_current_surface(), ai_surfaces::Surface::Page);
    assert_eq!(f.app.ai.panel.input.text(), "页面草稿＋队列输入");
    assert!(f.app.ai.run.is_none());
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    assert_eq!(f.app.ai.panel.input.text(), "侧栏草稿");
}
#[test]
fn console_host_queue_navigation_then_text_targets_ai_page_without_sending() {
    use mochi_core::ai::tools::host::ToolHost;
    let mut f = Fixture::new();
    f.app.setup_ai(HWND::default(), &f.root);
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.editApplyMode").unwrap(),
        &SettingValue::Text("auto".into()),
    );
    f.app.ai_focus_surface(ai_surfaces::Surface::Page);
    f.app.ai.panel.input.set_text("页面草稿");
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    f.app.ai.panel.input.set_text("侧栏草稿");
    let host = f.app.ai.host.clone().unwrap();
    f.app.renderer.prepare_snapshot(1600, 900, 96.0).unwrap();
    let worker = std::thread::spawn(move || {
        host.console(
            "console_navigate",
            &json!({"action":"open","data":{"module":"ai","prompt":"脚本问题"}}),
        )?;
        host.console(
            "console_input",
            &json!({"action":"text","data":{"text":"＋后续输入"}}),
        )
    });
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while !worker.is_finished() && Instant::now() < deadline {
        f.app.paint(HWND::default()).unwrap();
        std::thread::yield_now();
    }
    assert!(
        worker.is_finished(),
        "console navigation queue did not finish"
    );
    assert_eq!(worker.join().unwrap().unwrap()["accepted"], true);
    assert_eq!(f.app.state.view, WorkspaceView::MochiAi);
    assert_eq!(f.app.focus, Focus::AiInput);
    assert_eq!(f.app.ai_current_surface(), ai_surfaces::Surface::Page);
    assert_eq!(f.app.ai.panel.input.text(), "页面草稿\n脚本问题＋后续输入");
    assert!(f.app.ai.run.is_none());
    f.app.ai_focus_surface(ai_surfaces::Surface::Companion);
    assert_eq!(f.app.ai.panel.input.text(), "侧栏草稿");
}
#[test]
fn console_input_preserves_multiline_draft_and_enforces_ui_permissions() {
    let mut f = Fixture::new();
    f.app.focus = Focus::AiInput;
    f.app.ai.panel.input.set_text("草稿");
    let args = json!({"action":"text","data":{"text":"\n中文\t文本"}});
    assert_eq!(f.call("console_input", args.clone())["applied"], false);
    assert_eq!(f.app.ai.panel.input.text(), "草稿");
    f.app.app_settings.write(
        mochi_core::app_settings::descriptor("ai.editApplyMode").unwrap(),
        &SettingValue::Text("auto".into()),
    );
    f.call("console_input", args.clone());
    assert_eq!(f.app.ai.panel.input.text(), "草稿\n中文\t文本");
    assert!(f.app.ai.run.is_none());
    f.app
        .ai
        .permissions
        .as_ref()
        .unwrap()
        .set_folder_permission(&f.root.to_string_lossy(), AiPermissionLevel::ReadOnly)
        .unwrap();
    assert!(f
        .app
        .console_dispatch(HWND::default(), "console_input", &args)
        .is_err());
    assert_eq!(f.app.ai.panel.input.text(), "草稿\n中文\t文本");
    assert!(f
        .app
        .console_dispatch(
            HWND::default(),
            "console_input",
            &json!({"action":"move","data":{"x":-1,"y":-1}})
        )
        .is_err());
}
