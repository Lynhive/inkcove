use super::*;
use mochi_core::base::{create_base_document, parse_base_document, serialize_base_document};
use mochi_core::capture::triage::{resolve_daily_note_path, TriageSuggestion, TriageTarget};

fn with_app(test: impl FnOnce(&mut App, &Path)) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::Builder::new()
        .prefix("mochi-inbox-page-")
        .tempdir()
        .unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        test(&mut app, &root);
    }
    let resolved = root.canonicalize().unwrap();
    assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    assert!(resolved
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("mochi-inbox-page-"));
}

#[test]
fn submit_inbox_quick_and_key_shortcuts_save_and_clear_inline_note() {
    with_app(|app, root| {
        app.focus = Focus::InboxQuick;
        app.views.inbox.quick.set_text("   ");
        app.submit_inbox_quick();
        assert_eq!(CaptureService::new(root).count_inbox(), 0);

        app.views.inbox.quick.set_text("立刻记下一条产品灵感");
        assert!(app.inbox_quick_key(0x0D, false, false)); // VK_RETURN
        assert!(app.views.inbox.quick.text().is_empty());
        assert_eq!(app.nav.inbox_count, 1);

        let items = CaptureService::new(root).list_items("inbox");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].content, "立刻记下一条产品灵感");

        // Escape clears non-empty text first, then blurs on second Escape.
        app.views.inbox.quick.set_text("草稿");
        assert!(app.inbox_quick_key(0x1B, false, false)); // VK_ESCAPE
        assert!(app.views.inbox.quick.text().is_empty());
        assert_eq!(app.focus, Focus::InboxQuick);
        assert!(app.inbox_quick_key(0x1B, false, false));
        assert_eq!(app.focus, Focus::Main);
    });
}

#[test]
fn archive_to_subfolder_dirty_journal_and_dirty_base_preserve_open_tab_edits() {
    with_app(|app, root| {
        let svc = CaptureService::new(root);
        svc.initialize().unwrap();

        // 1. Archive to custom subfolder
        let subfolder = root.join("知识库/项目A/会议纪要");
        std::fs::create_dir_all(&subfolder).unwrap();
        let item_folder = svc
            .add("架构评审纪要\n整理网关限流方案", "quick-capture")
            .unwrap()
            .unwrap();
        app.reload_inbox();
        app.inbox_archive_item_to_folder(&item_folder.id, &subfolder);
        let archived_folder = svc
            .list_items("archived")
            .into_iter()
            .find(|i| i.id == item_folder.id)
            .expect("subfolder item archived");
        let note_path = PathBuf::from(archived_folder.archived_path.unwrap());
        assert!(note_path.starts_with(&subfolder));
        assert!(std::fs::read_to_string(&note_path)
            .unwrap()
            .contains("整理网关限流方案"));

        // 2. Append to Today's Journal while journal tab is open AND dirty
        let today = chrono::Local::now().date_naive();
        let journal_path = resolve_daily_note_path(root, today);
        std::fs::create_dir_all(journal_path.parent().unwrap()).unwrap();
        std::fs::write(&journal_path, "# 今日日记\n\n原始磁盘段落\n").unwrap();
        assert!(app.shell.open_file(&journal_path));
        {
            let buffer = app.shell.active_buffer_mut().unwrap();
            let draft = "# 今日日记\n\n未保存的编辑器草稿内容 🚀\n";
            buffer.replace_range(0..buffer.text().len(), draft);
            assert!(buffer.dirty());
        }
        let item_journal = svc
            .add("散步时想到新的 UI 动效节奏", "quick-capture")
            .unwrap()
            .unwrap();
        app.reload_inbox();
        let out_journal = app
            .inbox_append_item_to_today_journal(&item_journal.id)
            .expect("append to dirty journal");
        assert_eq!(
            out_journal.canonicalize().unwrap(),
            journal_path.canonicalize().unwrap()
        );
        let buffer = app.shell.active_buffer().unwrap();
        assert!(!buffer.dirty(), "journal buffer should be saved cleanly");
        assert!(buffer.text().contains("未保存的编辑器草稿内容 🚀"));
        assert!(buffer.text().contains("散步时想到新的 UI 动效节奏"));
        let disk_journal = std::fs::read_to_string(&journal_path).unwrap();
        assert_eq!(disk_journal, buffer.text());

        // 3. Archive to .mcb Base while Base viewer tab is open AND dirty
        let base_path = root.join("知识库/阅读书单.mcb");
        std::fs::create_dir_all(base_path.parent().unwrap()).unwrap();
        let initial_doc = create_base_document();
        std::fs::write(&base_path, serialize_base_document(&initial_doc).unwrap()).unwrap();
        assert!(app.shell.open_file(&base_path));
        if let TabKind::Viewer {
            content: viewer::Content::Base(state),
            ..
        } = &mut app.shell.active_mut().unwrap().kind
        {
            state.document.tables[0].name = "未保存自定义表名".into();
            state.dirty = true;
            assert!(state.has_unsaved_changes());
        } else {
            panic!("expected open Base viewer tab");
        }

        let item_base = svc
            .add(
                "《Designing Data-Intensive Applications》精读",
                "quick-capture",
            )
            .unwrap()
            .unwrap();
        app.reload_inbox();
        app.inbox_archive_item_to_base(&item_base.id, &base_path)
            .expect("append to dirty .mcb base");

        if let TabKind::Viewer {
            content: viewer::Content::Base(state),
            ..
        } = &app.shell.active().unwrap().kind
        {
            assert!(!state.has_unsaved_changes());
            assert_eq!(state.document.tables[0].name, "未保存自定义表名");
            assert_eq!(state.document.tables[0].records.len(), 1);
        } else {
            panic!("expected Base viewer tab");
        }
        let disk_base = parse_base_document(&std::fs::read_to_string(&base_path).unwrap()).unwrap();
        assert_eq!(disk_base.tables[0].name, "未保存自定义表名");
        assert_eq!(disk_base.tables[0].records.len(), 1);
    });
}

#[test]
fn poll_and_apply_ai_triage_executes_all_four_target_variants() {
    with_app(|app, root| {
        let svc = CaptureService::new(root);
        svc.initialize().unwrap();
        std::fs::create_dir_all(root.join("知识库/技术笔记")).unwrap();
        let base_path = root.join("知识库/灵感台账.mcb");
        std::fs::write(
            &base_path,
            serialize_base_document(&create_base_document()).unwrap(),
        )
        .unwrap();

        let i_folder = svc
            .add("Rust 异步调度器笔记", "quick-capture")
            .unwrap()
            .unwrap();
        let i_journal = svc
            .add("今天阳光很好，心情不错", "quick-capture")
            .unwrap()
            .unwrap();
        let i_base = svc
            .add("收藏一个优秀的设计系统案例", "quick-capture")
            .unwrap()
            .unwrap();
        let i_task = svc
            .add("周五前提交里程碑 3.8 验收报告", "quick-capture")
            .unwrap()
            .unwrap();
        let i_unselected = svc.add("暂不处理的条目", "quick-capture").unwrap().unwrap();
        app.reload_inbox();

        let suggestions = vec![
            TriageSuggestion {
                item_id: i_folder.id.clone(),
                target: TriageTarget::ArchiveFolder {
                    rel_path: "知识库/技术笔记".into(),
                },
                reason: "技术专题资料".into(),
                selected: true,
            },
            TriageSuggestion {
                item_id: i_journal.id.clone(),
                target: TriageTarget::AppendJournal,
                reason: "日常心情记录".into(),
                selected: true,
            },
            TriageSuggestion {
                item_id: i_base.id.clone(),
                target: TriageTarget::AppendBase {
                    rel_path: "知识库/灵感台账.mcb".into(),
                },
                reason: "适合沉淀到灵感表格".into(),
                selected: true,
            },
            TriageSuggestion {
                item_id: i_task.id.clone(),
                target: TriageTarget::ScheduleTask {
                    date: "2026-11-20".into(),
                    title: "提交里程碑 3.8 验收报告".into(),
                },
                reason: "明确待办事项".into(),
                selected: true,
            },
            TriageSuggestion {
                item_id: i_unselected.id.clone(),
                target: TriageTarget::AppendJournal,
                reason: "未勾选不应执行".into(),
                selected: false,
            },
        ];

        // Verify inbox_poll_ai_triage ignores stale generations and accepts current generation.
        let (tx, rx) = std::sync::mpsc::channel();
        app.views.inbox_triage_generation = 7;
        app.views.inbox_triage_rx = Some(rx);
        app.views.inbox.triage_running = true;
        tx.send((6, Err("stale".into()))).unwrap();
        tx.send((7, Ok(suggestions))).unwrap();
        assert!(app.inbox_poll_ai_triage());
        assert!(!app.views.inbox.triage_running);
        assert!(app.views.inbox.error.is_empty());
        assert_eq!(app.views.inbox.triage_suggestions.len(), 5);

        // Apply all selected (4 items); unselected item remains in inbox & suggestions.
        app.apply_inbox_triage_suggestions(None);
        assert!(
            app.views.inbox.error.is_empty(),
            "err={}",
            app.views.inbox.error
        );
        assert_eq!(app.views.inbox.triage_suggestions.len(), 1);
        assert_eq!(
            app.views.inbox.triage_suggestions[0].item_id,
            i_unselected.id
        );
        assert_eq!(svc.count_inbox(), 1);

        // Verify all 4 destinations landed properly on disk:
        let folder_entries: Vec<_> = std::fs::read_dir(root.join("知识库/技术笔记"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(folder_entries.len(), 1);

        let today = chrono::Local::now().date_naive();
        let journal_text = std::fs::read_to_string(resolve_daily_note_path(root, today)).unwrap();
        assert!(journal_text.contains("今天阳光很好，心情不错"));

        let base_doc = parse_base_document(&std::fs::read_to_string(&base_path).unwrap()).unwrap();
        assert_eq!(base_doc.tables[0].records.len(), 1);

        let agenda_data = mochi_core::agenda::AgendaStore::new(root).load().unwrap();
        assert!(agenda_data.tasks.iter().any(|t| {
            t.title == "提交里程碑 3.8 验收报告" && t.planned_for.as_deref() == Some("2026-11-20")
        }));

        // Apply single remaining suggestion via only_index = Some(0).
        app.apply_inbox_triage_suggestions(Some(0));
        assert!(app.views.inbox.triage_suggestions.is_empty());
        assert_eq!(svc.count_inbox(), 0);
    });
}
