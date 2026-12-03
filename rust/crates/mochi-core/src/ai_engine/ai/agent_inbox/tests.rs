use super::*;

fn temp(tag: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::tagged("mochi-inbox", tag)
}

// 样本里有 `"# a\n"`，`r#"…"#` 会在 `"#` 处提前结束，所以用两个井号
const SAMPLE: &str = r##"{
  "version": 1,
  "entries": [
    {
      "id": "inbox-1",
      "createdAt": 1756800000000,
      "taskId": "t1",
      "taskName": "每日整理",
      "operation": {
        "id": "op-1",
        "kind": "write",
        "path": "PATH",
        "title": "写入 a.md",
        "summary": "新建一篇笔记",
        "content": "# a\n",
        "reason": "permission-suggest",
        "status": "pending",
        "extraFieldFromFuture": 42
      }
    },
    {
      "id": "inbox-2",
      "createdAt": 1756800001000,
      "taskId": null,
      "taskName": null,
      "operation": {
        "id": "op-2",
        "kind": "delete-file",
        "path": "x.md",
        "title": "删除 x.md",
        "summary": "",
        "reason": "destructive",
        "status": "rejected"
      }
    }
  ]
}
"##;

fn operation(status: &str) -> Value {
    serde_json::json!({
        "id": "op-test",
        "kind": "write",
        "path": "test.md",
        "title": "测试",
        "summary": "测试收件箱",
        "content": "content",
        "status": status,
    })
}

fn raw_entry(id: &str, status: &str) -> Value {
    serde_json::json!({
        "id": id,
        "createdAt": 1,
        "taskId": null,
        "taskName": null,
        "operation": operation(status),
    })
}

#[test]
fn only_pending_entries_are_listed_and_unknown_fields_survive_a_round_trip() {
    let ws = temp("roundtrip");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, SAMPLE).unwrap();
    let svc = AgentInboxService::new(&ws);
    let pending = svc.list_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].title(), "写入 a.md");
    assert_eq!(pending[0].task_name(), Some("每日整理"));

    // 写回：未知字段、键序、尾换行都要保住
    svc.resolve("inbox-1", "pending", None).unwrap();
    let after = std::fs::read_to_string(&file).unwrap();
    assert!(after.contains("\"extraFieldFromFuture\": 42"));
    assert!(after.ends_with("}\n"));
    assert_eq!(after, SAMPLE, "没有实质改动时应逐字节一致");
}

#[test]
fn resolving_updates_the_status_and_prune_archives_the_settled_ones() {
    let ws = temp("resolve");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, SAMPLE).unwrap();
    let svc = AgentInboxService::new(&ws);
    svc.resolve("inbox-1", "error", Some("磁盘满")).unwrap();
    assert_eq!(svc.count_pending(), 0);
    let raw = std::fs::read_to_string(&file).unwrap();
    assert!(raw.contains("\"error\": \"磁盘满\""));
    assert_eq!(svc.prune().unwrap(), 2);
    let active: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(active["entries"].as_array().unwrap().is_empty());
    assert_eq!(svc.find("inbox-1").unwrap().status(), "error");
    assert_eq!(svc.find("inbox-2").unwrap().status(), "rejected");
    assert_eq!(
        std::fs::read_to_string(ws.join(INBOX_HISTORY_REL_PATH))
            .unwrap()
            .lines()
            .count(),
        2
    );
}

#[test]
fn large_processed_backlog_is_compacted_without_losing_entry_references() {
    let ws = temp("compact-history");
    let svc = AgentInboxService::new(&ws);
    let mut entries = (0..=ARCHIVE_AFTER_PROCESSED_ENTRIES)
        .map(|index| {
            InboxEntry::from_value(&raw_entry(&format!("done-{index}"), "applied")).unwrap()
        })
        .collect::<Vec<_>>();
    entries[0]
        .fields
        .insert("cardReference".into(), Value::String("chat-card-1".into()));
    entries.push(InboxEntry::from_value(&raw_entry("pending", "pending")).unwrap());

    svc.write(&entries).unwrap();

    let active = svc.read_strict().unwrap();
    assert_eq!(
        active.iter().filter(|entry| is_processed(entry)).count(),
        KEEP_RECENT_PROCESSED_ENTRIES
    );
    assert_eq!(
        svc.list_pending()
            .iter()
            .map(|entry| entry.id().to_owned())
            .collect::<Vec<_>>(),
        vec!["pending"]
    );
    let archived = svc.find("done-0").unwrap();
    assert_eq!(archived.status(), "applied");
    assert_eq!(archived.to_value()["cardReference"], "chat-card-1");
    let last_archived = ARCHIVE_AFTER_PROCESSED_ENTRIES - KEEP_RECENT_PROCESSED_ENTRIES;
    for index in [last_archived, last_archived + 1] {
        assert_eq!(
            svc.find(&format!("done-{index}")).unwrap().status(),
            "applied"
        );
    }
}

#[test]
fn a_large_legacy_inbox_is_compacted_only_by_an_explicit_mutation() {
    let ws = temp("large-legacy-inbox");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut processed = raw_entry("done", "applied");
    let payload_len = ARCHIVE_AFTER_INBOX_BYTES as usize + 1024;
    processed["historyPayload"] = Value::String("x".repeat(payload_len));
    let value = serde_json::json!({
        "version": 1,
        "entries": [processed, raw_entry("pending", "pending")],
    });
    std::fs::write(&file, format!("{}\n", json2::serialize(&value).unwrap())).unwrap();
    let original_size = std::fs::metadata(&file).unwrap().len();
    assert!(original_size > ARCHIVE_AFTER_INBOX_BYTES);

    let svc = AgentInboxService::new(&ws);
    assert_eq!(svc.list_pending().len(), 1);
    assert_eq!(std::fs::metadata(&file).unwrap().len(), original_size);
    assert_eq!(svc.prune_if_large().unwrap(), 1);

    assert!(std::fs::metadata(&file).unwrap().len() < original_size);
    assert_eq!(svc.find("done").unwrap().status(), "applied");
    let archived = svc.find("done").unwrap().to_value();
    assert_eq!(
        archived["historyPayload"].as_str().unwrap().len(),
        payload_len
    );
    assert_eq!(
        svc.list_pending()
            .iter()
            .map(|entry| entry.id().to_owned())
            .collect::<Vec<_>>(),
        vec!["pending"]
    );
}

#[test]
fn a_damaged_history_file_does_not_remove_processed_inbox_entries() {
    let ws = temp("damaged-history");
    let file = ws.join(INBOX_REL_PATH);
    let history_file = ws.join(INBOX_HISTORY_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        format!(
            "{}\n",
            json2::serialize(&serde_json::json!({
                "version": 1,
                "entries": [raw_entry("done", "applied")],
            }))
            .unwrap()
        ),
    )
    .unwrap();
    std::fs::write(&history_file, "not-json\n").unwrap();
    let before = std::fs::read_to_string(&file).unwrap();
    let svc = AgentInboxService::new(&ws);

    assert!(svc.prune().is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), before);
    assert!(svc.find("done").is_some());
}

#[test]
fn resolving_many_updates_one_snapshot_and_preserves_unknown_entries() {
    let ws = temp("resolve-many");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut value: Value = serde_json::from_str(SAMPLE).unwrap();
    let mut second = value["entries"][0].clone();
    second["id"] = "inbox-3".into();
    second["operation"]["id"] = "op-3".into();
    value["entries"].as_array_mut().unwrap().push(second);
    let mut unrelated = value["entries"][0].clone();
    unrelated["id"] = "inbox-4".into();
    unrelated["operation"]["id"] = "op-4".into();
    value["entries"].as_array_mut().unwrap().push(unrelated);
    std::fs::write(&file, format!("{}\n", json2::serialize(&value).unwrap())).unwrap();

    let svc = AgentInboxService::new(&ws);
    assert_eq!(
        svc.resolve_many(
            &[
                "inbox-1".to_owned(),
                "inbox-3".to_owned(),
                "missing".to_owned()
            ],
            "rejected",
            None,
        )
        .unwrap(),
        2
    );
    assert_eq!(
        svc.list_pending()
            .iter()
            .map(InboxEntry::id)
            .collect::<Vec<_>>(),
        vec!["inbox-4"]
    );
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(stored["entries"][0]["operation"]["status"], "rejected");
    assert_eq!(stored["entries"][1]["operation"]["status"], "rejected");
    assert_eq!(stored["entries"][2]["operation"]["status"], "rejected");
    assert_eq!(stored["entries"][3]["operation"]["status"], "pending");
}

#[test]
fn applying_a_write_creates_the_file_and_a_missing_inbox_is_just_empty() {
    let ws = temp("apply");
    let svc = AgentInboxService::new(&ws);
    assert!(svc.list_pending().is_empty(), "没有文件时不该报错");
    let target = ws.join("笔记/a.md");
    let sample = SAMPLE.replace("PATH", &crate::paths::forward_slash_path(&target));
    let v: Value = serde_json::from_str(&sample).unwrap();
    let entry = InboxEntry::from_value(&v["entries"][0]).unwrap();
    let summary = svc.apply(&entry).unwrap();
    assert!(summary.starts_with("已写入"));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "# a\n");
}

#[test]
fn corrupt_inbox_is_rejected_by_every_mutation_and_stays_unchanged() {
    let ws = temp("corrupt");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = "{\"version\":1,\"entries\":[";
    std::fs::write(&file, original).unwrap();
    let svc = AgentInboxService::new(&ws);

    assert!(svc.list_pending().is_empty());
    assert!(svc.add(operation("pending"), None, None).is_err());
    assert!(svc.add_raw(&raw_entry("new", "pending")).is_err());
    assert!(svc.resolve("missing", "rejected", None).is_err());
    assert!(svc
        .resolve_many(&["missing".to_owned()], "rejected", None)
        .is_err());
    assert!(svc.claim_many_pending(&["missing".to_owned()]).is_err());
    assert!(svc.remove("missing").is_err());
    assert!(svc.prune().is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn claim_many_pending_is_all_or_nothing_and_release_handles_running_entries() {
    let ws = temp("claim");
    let svc = AgentInboxService::new(&ws);
    for (id, status) in [("one", "pending"), ("two", "pending"), ("done", "rejected")] {
        svc.add_raw(&raw_entry(id, status)).unwrap();
    }

    let file = ws.join(INBOX_REL_PATH);
    let before = std::fs::read_to_string(&file).unwrap();
    assert!(svc
        .claim_many_pending(&["one".to_owned(), "missing".to_owned()])
        .unwrap()
        .is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    assert_eq!(svc.list_pending().len(), 2);

    let claimed = svc
        .claim_many_pending(&["one".to_owned(), "two".to_owned()])
        .unwrap();
    assert_eq!(claimed.len(), 2);
    assert!(claimed.iter().all(|entry| entry.status() == "running"));
    let token = claimed[0].claim_token().unwrap().to_owned();
    assert!(claimed
        .iter()
        .all(|entry| entry.claim_token() == Some(token.as_str())));
    assert!(svc.list_pending().is_empty());

    assert_eq!(
        svc.release_many_claimed(
            &["one".to_owned(), "two".to_owned()],
            "foreign-claim",
            "rejected",
            None,
        )
        .unwrap(),
        0,
        "另一个审批流程不能结束当前 claim"
    );
    assert_eq!(
        svc.release_many_claimed(
            &["one".to_owned(), "two".to_owned()],
            &token,
            "rejected",
            Some("用户拒绝"),
        )
        .unwrap(),
        2
    );
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(stored["entries"][0]["operation"]["status"], "rejected");
    assert_eq!(stored["entries"][1]["operation"]["status"], "rejected");
    assert_eq!(stored["entries"][1]["operation"]["error"], "用户拒绝");
    assert!(stored["entries"][0]["operation"]
        .get("approvalClaimToken")
        .is_none());
}

#[test]
fn conditional_status_transition_never_overwrites_another_decision() {
    let ws = temp("conditional-resolve");
    let svc = AgentInboxService::new(&ws);
    svc.add_raw(&raw_entry("pending", "pending")).unwrap();
    svc.add_raw(&raw_entry("settled", "applied")).unwrap();

    assert_eq!(
        svc.resolve_many_if_status(
            &["pending".to_owned(), "settled".to_owned()],
            "pending",
            "rejected",
            None,
        )
        .unwrap(),
        0
    );
    assert_eq!(svc.list_pending().len(), 1);
    assert_eq!(
        svc.resolve_many_if_status(
            &["pending".to_owned()],
            "pending",
            "error",
            Some("验证失败"),
        )
        .unwrap(),
        1
    );
    let entries = svc.read_strict().unwrap();
    assert_eq!(entries[0].status(), "error");
    assert_eq!(entries[1].status(), "applied");
}

#[test]
fn concurrent_claimers_have_one_owner_and_stale_claims_recover() {
    use std::sync::{Arc, Barrier};

    let ws = temp("claim-owner");
    AgentInboxService::new(&ws)
        .add_raw(&raw_entry("one", "pending"))
        .unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let workers = (0..2)
        .map(|_| {
            let workspace = ws.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                AgentInboxService::new(workspace)
                    .claim_many_pending(&["one".to_owned()])
                    .unwrap()
            })
        })
        .collect::<Vec<_>>();
    let claims = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(claims.iter().filter(|claim| claim.len() == 1).count(), 1);
    assert_eq!(claims.iter().filter(|claim| claim.is_empty()).count(), 1);

    let file = ws.join(INBOX_REL_PATH);
    let mut stored: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    stored["entries"][0]["operation"]["approvalClaimedAt"] = Value::from(0_u64);
    std::fs::write(&file, format!("{}\n", json2::serialize(&stored).unwrap())).unwrap();

    let pending = AgentInboxService::new(&ws).list_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].status(), "pending");
    assert!(pending[0].claim_token().is_none());
    assert_eq!(
        pending[0].to_value()["operation"]["error"],
        "上次审批执行中断，请重新确认"
    );
}

#[test]
fn concurrent_add_and_resolve_across_service_instances_keep_all_updates() {
    use std::sync::{Arc, Barrier};

    let ws = temp("concurrent");
    let seed = AgentInboxService::new(&ws);
    let seeded = (0..16)
        .map(|index| {
            seed.add_raw(&raw_entry(&format!("seed-{index}"), "pending"))
                .unwrap()
                .id()
                .to_owned()
        })
        .collect::<Vec<_>>();

    let barrier = Arc::new(Barrier::new(32));
    let mut workers = Vec::new();
    let worker_inputs = seeded
        .iter()
        .cloned()
        .map(Some)
        .chain((16..32).map(|_| None));
    for (index, resolve_id) in worker_inputs.enumerate() {
        let workspace = ws.clone();
        let barrier = Arc::clone(&barrier);
        workers.push(std::thread::spawn(move || {
            barrier.wait();
            let service = AgentInboxService::new(workspace);
            if let Some(id) = resolve_id {
                service.resolve(&id, "applied", None).unwrap();
            } else {
                service
                    .add_raw(&raw_entry(&format!("new-{index}"), "pending"))
                    .unwrap();
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }

    let entries = AgentInboxService::new(&ws).read_strict().unwrap();
    assert_eq!(entries.len(), 32);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.status() == "applied")
            .count(),
        16
    );
    assert_eq!(AgentInboxService::new(&ws).count_pending(), 16);
}

#[test]
fn failed_atomic_replace_leaves_the_existing_inbox_intact() {
    let ws = temp("atomic");
    let file = ws.join(INBOX_REL_PATH);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = "old inbox\n";
    std::fs::write(&file, original).unwrap();
    let missing_temporary = file.with_file_name(".inbox.json.missing-temp");

    assert!(atomic_replace(&missing_temporary, &file).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);

    let svc = AgentInboxService::new(&ws);
    // 成功写入后也不该留下写了一半的兄弟文件。旧的、故意写坏的
    // 文件，只有先修好，才能走正常的变更路径替换。
    std::fs::write(&file, "{\"version\":1,\"entries\":[]}\n").unwrap();
    svc.add(operation("pending"), None, None).unwrap();
    let temporary_left = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.file_name().to_string_lossy().contains(".tmp-"));
    assert!(!temporary_left);
    assert!(!std::fs::read_to_string(&file).unwrap().is_empty());
}
