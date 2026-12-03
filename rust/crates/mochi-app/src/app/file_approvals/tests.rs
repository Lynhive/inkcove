use super::*;

#[test]
fn base_approval_ignores_formatting_and_navigation_but_preserves_data_conflicts() {
    let baseline = r#"{"tables":[{"id":"table","activeViewId":"one","records":[]}],"activeTableId":"one","extension":1}"#;
    let navigated = r#"{
        "extension": 1, "activeTableId": "two",
        "tables": [{"records":[],"activeViewId":"two","id":"table"}]
    }"#;
    assert!(same_proposal_content("data.mcb", baseline, navigated));
    assert!(!same_proposal_content("data.md", baseline, navigated));
    assert!(!same_proposal_content(
        "data.mcb",
        baseline,
        &navigated.replace("\"extension\": 1", "\"extension\": 2")
    ));
    assert!(!same_proposal_content(
        "data.mcb",
        baseline,
        &navigated.replace("\"records\":[]", "\"records\":[{\"id\":\"new\"}]")
    ));
    assert!(!same_proposal_content("data.mcb", baseline, "{broken"));
}

#[test]
fn force_overwrite_is_explicit_backed_up_and_rechecks_preview_snapshot() {
    use crate::ui::command_review::Hit;
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.setup_ai(HWND::default(), &root);
    let path = root.join("note.md");
    std::fs::write(&path, "current").unwrap();
    let service = AgentInboxService::new(&root);
    let entry = service
        .add(
            serde_json::json!({
                "kind":"overwrite", "path":path, "status":"pending",
                "previousContent":"outdated", "content":"proposed"
            }),
            None,
            Some("test"),
        )
        .unwrap();
    app.review_file_proposal(entry.clone());
    assert!(app.commands.review.as_ref().unwrap().can_force_overwrite());
    app.command_review_action(Hit::Cancel);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "current");
    assert!(service
        .list_pending()
        .iter()
        .any(|item| item.id() == entry.id()));

    app.review_file_proposal(entry.clone());
    // A change after preview must still block even a forced write.
    std::fs::write(&path, "newer").unwrap();
    app.command_review_action(Hit::Execute);
    app.drain_document_approval_backup_for_tests();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "newer");

    app.review_file_proposal(entry);
    app.command_review_action(Hit::Execute);
    app.drain_document_approval_backup_for_tests();
    assert!(app.commands.review.is_none(), "{}", app.state.status_text);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "proposed");
    let backup = mochi_core::document_backup::DocumentBackupService::new(&root).unwrap();
    assert!(backup
        .list(&path)
        .unwrap()
        .iter()
        .any(|snapshot| backup.read_text(&path, &snapshot.id).unwrap() == "newer"));
}

#[test]
fn real_block_host_persists_proposals_and_native_review_applies_or_rejects() {
    use crate::ui::command_review::Hit;
    use mochi_core::ai::tools::host::{BlockEditProposal, ToolHost};
    let root_dir = tempfile::Builder::new()
        .prefix("mochi-block-approval-")
        .tempdir()
        .unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        let path = root.join("note.md");
        // 审批兼容已有块文档；编辑器读取普通 Markdown 已不再自动转换。
        let legacy =
            mochi_core::document_blocks::prepare_conversion(&path, "第一块\n\n第二块\n").unwrap();
        std::fs::write(&path, legacy.converted_source).unwrap();
        assert!(app.shell.open_file(&path));
        let document = app.ensure_active_document_blocks().unwrap();
        let source = document.source().to_owned();
        {
            let mut snapshot = app.ai.snapshot.lock().unwrap();
            snapshot.edit_apply_mode = "auto".into();
            snapshot.active_document = Some(ActiveDocument {
                id: "note".into(),
                title: "note".into(),
                path: path.to_string_lossy().into_owned(),
                is_dirty: false,
            });
            snapshot.active_text = Some(source.clone());
        }
        let block = &document.blocks[0];
        let result = app
            .ai
            .host
            .as_ref()
            .unwrap()
            .propose_block_edit(BlockEditProposal {
                path: path.to_string_lossy().into_owned(),
                block_id: block.id.to_string(),
                original_hash: block.content_hash(),
                old_text: block.content.clone(),
                new_text: "第一块改进\n".into(),
                summary: "改进第一块".into(),
            })
            .unwrap();
        let id = result["inboxId"].as_str().unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            source,
            "automatic mode must not apply block proposals"
        );
        let entry = AgentInboxService::new(&root)
            .list_pending()
            .into_iter()
            .find(|entry| entry.id() == id)
            .unwrap();
        let buffer = app.shell.active_buffer_mut().unwrap();
        let at = buffer.text().find("第二块").unwrap();
        buffer.replace_range(at..at + "第二块".len(), "第二块本地编辑😀");
        app.review_file_proposal(entry.clone());
        assert!(app.commands.review.as_ref().unwrap().error.is_empty());
        app.apply_reviewed_file();
        app.apply_reviewed_file(); // 重复批准点击复用同一异步备份任务。
        app.drain_document_approval_backup_for_tests();
        assert!(app.commands.review.is_none(), "{}", app.state.status_text);
        let applied = std::fs::read_to_string(&path).unwrap();
        assert!(applied.contains("第一块改进"));
        assert!(applied.contains("第二块本地编辑😀"));
        assert!(!AgentInboxService::new(&root)
            .list_pending()
            .iter()
            .any(|entry| entry.id() == id));
        let history = mochi_core::document_backup::DocumentBackupService::new(&root)
            .unwrap()
            .list(&path)
            .unwrap();
        assert_eq!(history.len(), 1, "重复点击只产生一个原文备份");
        assert_eq!(
            mochi_core::document_backup::DocumentBackupService::new(&root)
                .unwrap()
                .read_text(&path, &history[0].id)
                .unwrap(),
            source,
            "备份保存磁盘原文，而不是未保存缓冲区"
        );
        assert!(!mochi_core::document_blocks::conversion_backup_path(&path).exists());
        // 再排入一个持久化提案，然后用与原生审查按钮相同的操作拒绝它。
        // 期间不允许发生任何文档写入。
        let mut operation = entry.to_value()["operation"].clone();
        operation["id"] = "reject-test".into();
        operation["status"] = "pending".into();
        let queued = AgentInboxService::new(&root)
            .add(operation, None, Some("test"))
            .unwrap();
        app.review_file_proposal(queued.clone());
        app.command_review_action(Hit::Reject);
        assert!(app.commands.review.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), applied);
        assert!(!AgentInboxService::new(&root)
            .list_pending()
            .iter()
            .any(|entry| entry.id() == queued.id()));
    }
    let resolved = root.canonicalize().unwrap();
    assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    assert!(resolved
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("mochi-block-approval-"));
}
fn block_entry(source: &str) -> InboxEntry {
    let document =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), source).unwrap();
    let block = &document.blocks[0];
    InboxEntry::from_value(&serde_json::json!({"id":"test-approval","operation":{"kind":"block-edit","path":"note.md","status":"pending","blockEdit":{
            "path":"note.md","blockId":block.id,"originalHash":block.content_hash(),"oldText":block.content,"newText":"修改后的第一块。\n","summary":"调整说明"
        }}})).unwrap()
}

fn block_entry_at(source: &str, index: usize, id: &str, new_text: &str) -> InboxEntry {
    let document =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), source).unwrap();
    let block = &document.blocks[index];
    InboxEntry::from_value(&serde_json::json!({
        "id": id,
        "operation": {
            "kind": "block-edit",
            "path": "note.md",
            "status": "pending",
            "blockEdit": {
                "path": "note.md",
                "blockId": block.id.to_string(),
                "originalHash": block.content_hash(),
                "oldText": block.content,
                "newText": new_text,
                "summary": "调整说明"
            }
        }
    }))
    .unwrap()
}

fn base_record(id: &str, field_id: &str, value: &str) -> mochi_core::base::BaseRecord {
    let mut values = serde_json::Map::new();
    values.insert(
        field_id.to_owned(),
        serde_json::Value::String(value.to_owned()),
    );
    mochi_core::base::BaseRecord {
        id: id.into(),
        values,
        ..Default::default()
    }
}

fn base_entry(id: &str, baseline: &str, content: &str) -> InboxEntry {
    InboxEntry::from_value(&serde_json::json!({
        "id": id,
        "operation": {
            "kind": "overwrite",
            "path": "data.mcb",
            "status": "pending",
            "previousContent": baseline,
            "content": content
        }
    }))
    .unwrap()
}

#[test]
fn directory_approval_snapshot_detects_content_and_tree_changes() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let file = root.join("same-size.txt");
    std::fs::write(&file, b"before").unwrap();
    let before = approval_disk_snapshot(&root).unwrap();
    std::fs::write(&file, b"after!").unwrap();
    let content_changed = approval_disk_snapshot(&root).unwrap();
    assert_ne!(before, content_changed);
    std::fs::create_dir_all(root.join("nested")).unwrap();
    std::fs::write(root.join("nested/new.txt"), b"new").unwrap();
    assert_ne!(content_changed, approval_disk_snapshot(&root).unwrap());
}

#[cfg(windows)]
#[test]
fn approval_path_identity_matches_windows_case_and_slashes() {
    assert!(same_approval_path(
        r"D:\Mochi\Knowledge\Note.mcb",
        "d:/mochi/knowledge/note.mcb"
    ));
}

#[test]
fn merge_base_proposals_keeps_independent_new_records() {
    let baseline_document = mochi_core::base::create_base_document();
    let field_id = baseline_document.tables[0].fields[0].id.clone();
    let baseline = mochi_core::base::serialize_base_document(&baseline_document).unwrap();

    let mut first_document = baseline_document.clone();
    first_document.tables[0]
        .records
        .push(base_record("record-a", &field_id, "甲"));
    let first = mochi_core::base::serialize_base_document(&first_document).unwrap();

    let mut second_document = baseline_document;
    second_document.tables[0]
        .records
        .push(base_record("record-b", &field_id, "乙"));
    let second = mochi_core::base::serialize_base_document(&second_document).unwrap();

    let merged = merge_base_proposals(
        &[
            base_entry("approval-a", &baseline, &first),
            base_entry("approval-b", &baseline, &second),
        ],
        &baseline,
    )
    .unwrap();
    let merged_document = mochi_core::base::parse_base_document(&merged).unwrap();
    let records = &merged_document.tables[0].records;
    assert_eq!(records.len(), 2);
    assert_eq!(
        records
            .iter()
            .find(|record| record.id == "record-a")
            .unwrap()
            .values[&field_id],
        serde_json::json!("甲")
    );
    assert_eq!(
        records
            .iter()
            .find(|record| record.id == "record-b")
            .unwrap()
            .values[&field_id],
        serde_json::json!("乙")
    );
}

#[test]
fn merge_base_proposals_rejects_conflicting_record_updates() {
    let mut baseline_document = mochi_core::base::create_base_document();
    let field_id = baseline_document.tables[0].fields[0].id.clone();
    baseline_document.tables[0]
        .records
        .push(base_record("record-shared", &field_id, "原值"));
    let baseline = mochi_core::base::serialize_base_document(&baseline_document).unwrap();

    let mut first_document = baseline_document.clone();
    first_document.tables[0].records[0]
        .values
        .insert(field_id.clone(), serde_json::json!("甲"));
    let first = mochi_core::base::serialize_base_document(&first_document).unwrap();

    let mut second_document = baseline_document;
    second_document.tables[0].records[0]
        .values
        .insert(field_id, serde_json::json!("乙"));
    let second = mochi_core::base::serialize_base_document(&second_document).unwrap();

    let error = merge_base_proposals(
        &[
            base_entry("approval-a", &baseline, &first),
            base_entry("approval-b", &baseline, &second),
        ],
        &baseline,
    )
    .unwrap_err();
    assert!(error.contains("record-shared"), "{error}");
}

#[test]
fn merge_base_proposals_rejects_mismatched_baselines_and_changed_current() {
    let baseline_document = mochi_core::base::create_base_document();
    let baseline = mochi_core::base::serialize_base_document(&baseline_document).unwrap();
    let mut changed_document = baseline_document.clone();
    changed_document.tables[0].name = "当前版本".into();
    let changed = mochi_core::base::serialize_base_document(&changed_document).unwrap();
    let mut proposed_document = baseline_document;
    let field_id = proposed_document.tables[0].fields[0].id.clone();
    proposed_document.tables[0]
        .records
        .push(base_record("record-a", &field_id, "甲"));
    let proposed = mochi_core::base::serialize_base_document(&proposed_document).unwrap();

    let entry = base_entry("approval-a", &baseline, &proposed);
    assert!(merge_base_proposals(std::slice::from_ref(&entry), &changed).is_err());

    let mismatched = base_entry("approval-b", &changed, &proposed);
    assert!(merge_base_proposals(&[entry, mismatched], &baseline).is_err());
}

#[test]
fn merge_block_proposals_combines_different_blocks_and_rejects_repeated_target() {
    let initial = mochi_core::document_blocks::prepare_conversion(
        Path::new("note.md"),
        "第一块。\n\n第二块。\n",
    )
    .unwrap()
    .converted_source;
    let initial_document =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), &initial).unwrap();
    let first_id = initial_document.blocks[0].id.to_string();
    let second_id = initial_document.blocks[1].id.to_string();
    let first = block_entry_at(&initial, 0, "approval-a", "第一块的新版本。\n");
    let second = block_entry_at(&initial, 1, "approval-b", "第二块的新版本。\n");

    let merged = merge_block_proposals(&[first, second], &initial).unwrap();
    let merged_document =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), &merged).unwrap();
    assert_eq!(
        merged_document.find_block(&first_id).unwrap().content,
        "第一块的新版本。"
    );
    assert_eq!(
        merged_document.find_block(&second_id).unwrap().content,
        "第二块的新版本。"
    );

    let first = block_entry_at(&initial, 0, "approval-c", "第一块的另一个版本。\n");
    let second = block_entry_at(&initial, 0, "approval-d", "第一块的冲突版本。\n");
    assert!(merge_block_proposals(&[first, second], &initial).is_err());
}

#[test]
fn block_approval_preserves_unrelated_edits_and_rejects_changed_target() {
    let initial = mochi_core::document_blocks::prepare_conversion(
        Path::new("note.md"),
        "第一块。\n\n第二块。\n",
    )
    .unwrap()
    .converted_source;
    let entry = block_entry(&initial);
    let current = initial.replace("第二块。", "第二块的本地修改😀。");
    let applied = block_writeback_source(&entry, &current).unwrap();
    assert!(applied.contains("修改后的第一块。"));
    assert!(applied.contains("第二块的本地修改😀。"));
    let before =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), &initial).unwrap();
    let after =
        mochi_core::document_blocks::document_from_source(Path::new("note.md"), &applied).unwrap();
    assert_eq!(
        before.blocks.iter().map(|b| &b.id).collect::<Vec<_>>(),
        after.blocks.iter().map(|b| &b.id).collect::<Vec<_>>()
    );
    assert!(
        block_writeback_source(&entry, &initial.replace("第一块。", "用户已编辑第一块。")).is_err()
    );
    assert!(block_writeback_source(&entry, &applied).is_err());
    let review = crate::ui::command_review::State::file(entry, Some(current), None);
    assert!(review.field.text().contains("- 第一块。"));
    assert!(review.field.text().contains("+ 修改后的第一块。"));
    assert!(!review.field.text().contains("第二块"));
}

#[test]
fn malformed_block_proposal_cannot_redirect_path_or_forge_original_hash() {
    let initial = mochi_core::document_blocks::prepare_conversion(Path::new("note.md"), "内容\n")
        .unwrap()
        .converted_source;
    let mut value = block_entry(&initial).to_value();
    value["operation"]["blockEdit"]["path"] = "other.md".into();
    assert!(block_writeback_source(&InboxEntry::from_value(&value).unwrap(), &initial).is_err());
    value["operation"]["blockEdit"]["path"] = "note.md".into();
    value["operation"]["blockEdit"]["oldText"] = "伪造原文".into();
    assert!(block_writeback_source(&InboxEntry::from_value(&value).unwrap(), &initial).is_err());
}

#[test]
fn inbox_row_approval_merges_independent_base_records_end_to_end() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let path = root.join("data.mcb");
        let baseline_document = mochi_core::base::create_base_document();
        let field_id = baseline_document.tables[0].fields[0].id.clone();
        let baseline = mochi_core::base::serialize_base_document(&baseline_document).unwrap();
        std::fs::write(&path, &baseline).unwrap();

        let mut first_document = baseline_document.clone();
        first_document.tables[0]
            .records
            .push(base_record("record-a", &field_id, "甲"));
        let first = mochi_core::base::serialize_base_document(&first_document).unwrap();

        let mut second_document = baseline_document;
        second_document.tables[0]
            .records
            .push(base_record("record-b", &field_id, "乙"));
        let second = mochi_core::base::serialize_base_document(&second_document).unwrap();

        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        assert!(app.shell.open_file(&path));

        let service = AgentInboxService::new(&root);
        let path_text = path.to_string_lossy().into_owned();
        let first_entry = service
            .add(
                serde_json::json!({
                    "kind": "overwrite",
                    "path": path_text,
                    "status": "pending",
                    "previousContent": baseline,
                    "content": first
                }),
                None,
                Some("测试审批"),
            )
            .unwrap();
        let second_entry = service
            .add(
                serde_json::json!({
                    "kind": "overwrite",
                    "path": path.to_string_lossy(),
                    "status": "pending",
                    "previousContent": baseline,
                    "content": second
                }),
                None,
                Some("测试审批"),
            )
            .unwrap();
        assert_ne!(first_entry.id(), second_entry.id());

        // Populate the legacy panel model from the real store. The sidebar
        // no longer exposes this panel; its approval handler remains shared.
        app.panels.inbox.entries = service.list_pending();
        assert_eq!(app.panels.inbox.entries.len(), 2);
        assert!(app
            .panels
            .inbox
            .entries
            .iter()
            .all(|entry| entry.is_pending()));
        assert_eq!(app.inbox_approval_group(0).len(), 2);

        // 这里走的正是面板用的紧凑行对勾路径。
        app.approve_inbox_approval_group(0);
        app.drain_document_approval_backup_for_tests();

        let applied =
            mochi_core::base::parse_base_document(&std::fs::read_to_string(&path).unwrap())
                .unwrap();
        let records = &applied.tables[0].records;
        assert_eq!(records.len(), 2);
        assert_eq!(
            records
                .iter()
                .find(|record| record.id == "record-a")
                .unwrap()
                .values[&field_id],
            serde_json::json!("甲")
        );
        assert_eq!(
            records
                .iter()
                .find(|record| record.id == "record-b")
                .unwrap()
                .values[&field_id],
            serde_json::json!("乙")
        );

        assert!(service.list_pending().is_empty());
        let inbox = serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(root.join(mochi_core::ai::agent_inbox::INBOX_REL_PATH))
                .unwrap(),
        )
        .unwrap();
        for id in [first_entry.id(), second_entry.id()] {
            let persisted = inbox["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"].as_str() == Some(id))
                .unwrap();
            assert_eq!(persisted["operation"]["status"], "applied");
        }
        assert!(app.commands.review.is_none(), "{}", app.state.status_text);
    }
    let resolved = root.canonicalize().unwrap();
    assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
}

#[test]
fn approve_all_keeps_processing_groups_while_each_backup_runs_async() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let first_path = root.join("first.md");
        let second_path = root.join("second.md");
        let original = "原文\n";
        std::fs::write(&first_path, original).unwrap();
        std::fs::write(&second_path, original).unwrap();

        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        assert!(app.shell.open_file(&first_path));
        assert!(app.shell.open_file(&second_path));

        let inbox = AgentInboxService::new(&root);
        for (path, content) in [
            (&first_path, "第一份修改\n"),
            (&second_path, "第二份修改\n"),
        ] {
            inbox
                .add(
                    serde_json::json!({
                        "kind": "overwrite",
                        "path": path.to_string_lossy(),
                        "status": "pending",
                        "previousContent": original,
                        "content": content
                    }),
                    None,
                    Some("批量备份测试"),
                )
                .unwrap();
        }
        app.panels.inbox.entries = inbox.list_pending();
        assert_eq!(app.panels.inbox.entries.len(), 2);
        assert_eq!(inbox::groups(&app.panels.inbox).len(), 2);

        app.approve_all_document_approvals();
        app.drain_document_approval_backup_for_tests();

        assert_eq!(std::fs::read_to_string(first_path).unwrap(), "第一份修改\n");
        assert_eq!(
            std::fs::read_to_string(second_path).unwrap(),
            "第二份修改\n"
        );
        assert!(inbox.list_pending().is_empty());
        assert!(app.commands.review.is_none());
        assert!(app.commands.approval_bulk.is_none());
    }
    let resolved = root.canonicalize().unwrap();
    assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
}

#[test]
fn stale_review_cannot_write_after_another_actor_resolves_the_approval() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let path = root.join("note.md");
        let original = "# 原文\n";
        std::fs::write(&path, original).unwrap();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        assert!(app.shell.open_file(&path));

        let service = AgentInboxService::new(&root);
        let entry = service
            .add(
                serde_json::json!({
                    "kind": "overwrite",
                    "path": path.to_string_lossy(),
                    "status": "pending",
                    "previousContent": original,
                    "content": "# 不应写入\n"
                }),
                None,
                Some("并发审批测试"),
            )
            .unwrap();
        app.review_file_proposal(entry.clone());
        assert!(app.commands.review.as_ref().unwrap().error.is_empty());

        service.resolve(entry.id(), "rejected", None).unwrap();
        app.apply_reviewed_file();
        app.drain_document_approval_backup_for_tests();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let review = app.commands.review.as_ref().unwrap();
        assert!(review.error.contains("其他窗口"), "{}", review.error);
        let stored: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(mochi_core::ai::agent_inbox::INBOX_REL_PATH))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(stored["entries"][0]["operation"]["status"], "rejected");
    }
}

#[test]
fn new_file_proposal_rejects_target_created_before_first_review() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let path = root.join("created-after-proposal.md");
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);

        let service = AgentInboxService::new(&root);
        let entry = service
            .add(
                serde_json::json!({
                    "kind": "write",
                    "path": path.to_string_lossy(),
                    "status": "pending",
                    "content": "AI 提案内容\n"
                }),
                None,
                Some("新建文件竞态测试"),
            )
            .unwrap();

        let external = "其他进程先创建的内容\n";
        std::fs::write(&path, external).unwrap();

        assert!(!app.approve_file_proposals(vec![entry.clone()]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        assert!(app
            .commands
            .review
            .as_ref()
            .is_some_and(|review| review.error.contains("新建文件提案目标")));
        assert_eq!(
            service
                .list_pending()
                .iter()
                .filter(|pending| pending.id() == entry.id())
                .count(),
            1
        );
    }
}

#[test]
fn proposals_compare_unsaved_base_state_and_accept_written_snapshots() {
    let root_dir = tempfile::Builder::new()
        .prefix("mochi-base-proposal-")
        .tempdir()
        .unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    let path = root.join("data.mcb");
    let raw = format!(
        "{}\n",
        mochi_core::base::serialize_base_document(&mochi_core::base::create_base_document())
            .unwrap()
    );
    std::fs::write(&path, &raw).unwrap();
    assert!(app.shell.open_file(&path));
    assert_eq!(
        app.current_proposal_text(&path).as_deref(),
        Some(raw.as_str())
    );
    if let Some(viewer::Content::Base(state)) = app.viewer_content_mut() {
        if !state.editing {
            state.activate(base_view::Hit::ToggleEditing);
        }
        state.activate(base_view::Hit::NewRecord);
        state
            .submit(base_view::Edit::Cell(0, 0), "未保存修改")
            .unwrap();
    }
    let current = app.current_proposal_text(&path).unwrap();
    assert!(current.contains("未保存修改"));
    assert_ne!(current, raw);
    let mut document = mochi_core::base::parse_base_document(&current).unwrap();
    document.tables[0].name = "更新的数据表".into();
    let written = mochi_core::base::serialize_base_document(&document).unwrap();
    std::fs::write(&path, &written).unwrap();
    app.shell.accept_written_text(&path, &written);
    assert_eq!(
        app.current_proposal_text(&path).as_deref(),
        Some(written.as_str())
    );
    assert!(!app.shell.active().unwrap().dirty());
    assert!(
        matches!(app.viewer_tab(),Some((_,viewer::Content::Base(state)))if state.table().name=="更新的数据表")
    );
    drop(app);
    let resolved = root.canonicalize().unwrap();
    let temporary = std::env::temp_dir().canonicalize().unwrap();
    assert!(
        resolved.starts_with(&temporary)
            && resolved
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("mochi-base-proposal-"))
    );
}

#[test]
fn external_mcp_write_and_patch_proposals_surface_in_agent_inbox_and_apply_cleanly() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let log_path = root.join("logs").join("dev.md");
    let initial_log: String = (1..=100)
        .map(|i| format!("Line {i:03}: 原始记录 #{i}\n"))
        .collect();

    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);
        std::fs::create_dir_all(log_path.parent().unwrap()).unwrap();
        std::fs::write(&log_path, &initial_log).unwrap();
        app.sync_state();
        assert!(!app.state.right_panel_available(RightPanel::AgentInbox));

        // 模拟外部 Claude Code / Cursor 通过 mochi-mcp 发起新建文档 + 局部行修改 + 末尾追加
        let mcp = mochi_core::mcp_server::McpServer::new(&root);
        for req in [
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "mochi_propose_write",
                    "arguments": {
                        "path": "notes/external-draft.md",
                        "content": "# 外部整理草案\n由 Cursor MCP 提交\n",
                        "reason": "新建架构草案"
                    }
                }
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "mochi_propose_patch",
                    "arguments": {
                        "path": "logs/dev.md",
                        "start_line": 2,
                        "end_line": 2,
                        "old_text": "Line 002: 原始记录 #2",
                        "new_text": "Line 002: 外部 Agent 局部修订 #2",
                        "reason": "修订第 2 行"
                    }
                }
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "mochi_propose_patch",
                    "arguments": {
                        "path": "logs/dev.md",
                        "append": true,
                        "new_text": "- 结论一\n- 结论二\n- 结论三",
                        "reason": "末尾追加三条结论"
                    }
                }
            }),
        ] {
            let resp: serde_json::Value =
                serde_json::from_str(&mcp.handle_line(&req.to_string()).unwrap()).unwrap();
            assert!(resp.get("error").is_none(), "MCP error: {resp}");
        }

        // 模拟用户从外部工具切回墨池窗口（触发 refresh_shared_settings）：
        // 无需重改偏好文件也应立即发现 inbox.json 变化并自动展开 RightPanel::AgentInbox。
        assert!(app.refresh_shared_settings());
        assert!(app.state.ai_panel_open);
        assert_eq!(app.state.right_panel, RightPanel::AgentInbox);
        assert!(app.state.right_panel_available(RightPanel::AgentInbox));
        assert_eq!(app.state.agent_inbox_pending_count, 3);
        let chrome = Chrome::build(&app.state, Rect::from_size(0.0, 0.0, 1280.0, 800.0));
        assert!(chrome
            .toolbar_buttons(&app.state)
            .contains(&RightPanel::AgentInbox));

        let groups = inbox::groups(&app.panels.inbox);
        assert_eq!(
            groups.len(),
            2,
            "同一日志文件的两个局部补丁应聚合为同一文件组"
        );

        // 批准第 0 组（新建 notes/external-draft.md）
        app.approve_inbox_approval_group(0);
        app.drain_document_approval_backup_for_tests();
        app.refresh_right_panel();
        app.sync_right_panel_context();
        assert_eq!(
            std::fs::read_to_string(root.join("notes/external-draft.md")).unwrap(),
            "# 外部整理草案\n由 Cursor MCP 提交\n"
        );
        assert_eq!(app.state.agent_inbox_pending_count, 2);

        // 批准剩余组（logs/dev.md 的两处局部补丁合并落盘 + 自动写前备份）
        app.approve_inbox_approval_group(0);
        app.drain_document_approval_backup_for_tests();
        app.refresh_right_panel();
        app.sync_right_panel_context();

        let final_log = std::fs::read_to_string(&log_path).unwrap();
        assert!(final_log.contains("Line 002: 外部 Agent 局部修订 #2\n"));
        assert!(final_log.ends_with("Line 100: 原始记录 #100\n- 结论一\n- 结论二\n- 结论三\n"));
        assert_eq!(app.state.agent_inbox_pending_count, 0);
        assert!(!app.state.right_panel_available(RightPanel::AgentInbox));
        assert_ne!(app.state.right_panel, RightPanel::AgentInbox);

        let backup = mochi_core::document_backup::DocumentBackupService::new(&root).unwrap();
        assert!(!backup.list(&log_path).unwrap().is_empty());
    }
}
