use super::*;

struct Workspace(crate::test_support::TempWorkspace);

impl Workspace {
    fn new() -> Self {
        Self(crate::test_support::TempWorkspace::new("mochi-appdata-"))
    }

    fn put(&self, rel: &str, text: &str) {
        write(&disk(&self.0, rel), text.as_bytes()).unwrap();
    }

    fn get(&self, rel: &str) -> Option<String> {
        fs::read_to_string(disk(&self.0, rel)).ok()
    }

    fn json(&self, rel: &str) -> Value {
        serde_json::from_str(&self.get(rel).unwrap()).unwrap()
    }
}

/// Copies the mirror from one device to another, as the engine would.
fn transfer(from: &Workspace, to: &Workspace) {
    let _ = fs::remove_dir_all(to.0.join(MIRROR_DIR));
    for rel in list_files(&from.0.join(MIRROR_DIR)) {
        let bytes = fs::read(from.0.join(MIRROR_DIR).join(&rel)).unwrap();
        write(&to.0.join(MIRROR_DIR).join(&rel), &bytes).unwrap();
    }
}

fn conversation(messages: &[(&str, i64)]) -> String {
    let messages: Vec<Value> = messages
        .iter()
        .map(|(text, at)| json!({"role":"user","content":text,"timestamp":at}))
        .collect();
    serde_json::to_string_pretty(&json!({"id":"c1","title":"对话","createdAt":1,"updatedAt":messages.len(),"messages":messages})).unwrap()
}

#[test]
fn local_data_is_published_and_received_on_another_device() {
    let (a, b) = (Workspace::new(), Workspace::new());
    a.put(
        ".mochi/ai-sessions/sessions/c1.json",
        &conversation(&[("你好", 1)]),
    );
    a.put(".mochi/templates/周报.md", "# 周报\n");
    let first = reconcile(&a.0).unwrap();
    assert_eq!(first.exported, 2);
    assert_eq!(
        a.get(".mochi-appdata/templates/周报.md").unwrap(),
        "# 周报\n"
    );

    transfer(&a, &b);
    let received = reconcile(&b.0).unwrap();
    assert_eq!(received.imported, 2);
    assert_eq!(b.get(".mochi/templates/周报.md").unwrap(), "# 周报\n");
    assert!(
        !reconcile(&b.0).unwrap().changed(),
        "a second pass must be a no-op"
    );
}

#[test]
fn deletions_propagate_but_a_missing_mirror_deletes_nothing() {
    let (a, b) = (Workspace::new(), Workspace::new());
    a.put(".mochi/templates/旧模板.md", "x");
    reconcile(&a.0).unwrap();
    transfer(&a, &b);
    reconcile(&b.0).unwrap();

    // Deleted on A: the mirror loses it, then B removes it (keeping a trash copy).
    fs::remove_file(a.0.join(".mochi/templates/旧模板.md")).unwrap();
    reconcile(&a.0).unwrap();
    assert!(a.get(".mochi-appdata/templates/旧模板.md").is_none());
    transfer(&a, &b);
    reconcile(&b.0).unwrap();
    assert!(b.get(".mochi/templates/旧模板.md").is_none());
    assert!(!list_files(&b.0.join(".mochi/sync/appdata/trash")).is_empty());

    // The whole mirror vanishing is treated as a first sync, never as a deletion.
    b.put(".mochi/templates/保留.md", "keep");
    reconcile(&b.0).unwrap();
    fs::remove_dir_all(b.0.join(MIRROR_DIR)).unwrap();
    reconcile(&b.0).unwrap();
    assert_eq!(b.get(".mochi/templates/保留.md").unwrap(), "keep");
    assert_eq!(b.get(".mochi-appdata/templates/保留.md").unwrap(), "keep");
}

#[test]
fn conversations_changed_on_both_devices_keep_every_message() {
    let (a, b) = (Workspace::new(), Workspace::new());
    a.put(
        ".mochi/ai-sessions/sessions/c1.json",
        &conversation(&[("开始", 1)]),
    );
    reconcile(&a.0).unwrap();
    transfer(&a, &b);
    reconcile(&b.0).unwrap();

    a.put(
        ".mochi/ai-sessions/sessions/c1.json",
        &conversation(&[("开始", 1), ("来自 A", 5)]),
    );
    b.put(
        ".mochi/ai-sessions/sessions/c1.json",
        &conversation(&[("开始", 1), ("来自 B", 3)]),
    );
    reconcile(&a.0).unwrap();
    transfer(&a, &b);
    let outcome = reconcile(&b.0).unwrap();
    assert_eq!(outcome.merged, 1);
    let merged = b.json(".mochi/ai-sessions/sessions/c1.json");
    let texts: Vec<&str> = merged["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["content"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["开始", "来自 B", "来自 A"]);
    assert_eq!(
        b.get(".mochi/ai-sessions/sessions/c1.json"),
        b.get(".mochi-appdata/ai-sessions/sessions/c1.json")
    );
}

#[test]
fn files_that_cannot_be_merged_are_kept_side_by_side() {
    let (a, b) = (Workspace::new(), Workspace::new());
    a.put(".mochi/templates/会议.md", "v1");
    reconcile(&a.0).unwrap();
    transfer(&a, &b);
    reconcile(&b.0).unwrap();
    a.put(".mochi/templates/会议.md", "A");
    b.put(".mochi/templates/会议.md", "B");
    reconcile(&a.0).unwrap();
    transfer(&a, &b);
    let outcome = reconcile(&b.0).unwrap();
    assert_eq!(outcome.kept_both, 1);
    assert_eq!(b.get(".mochi/templates/会议.md").unwrap(), "A");
    let copies: Vec<String> = list_files(&b.0.join(".mochi-appdata/templates"))
        .into_iter()
        .filter(|f| f.contains("conflict"))
        .collect();
    assert_eq!(copies.len(), 1);
    assert_eq!(
        b.get(&format!(".mochi-appdata/templates/{}", copies[0]))
            .unwrap(),
        "B"
    );
}

fn agenda(entries: &[(&str, &str, &str)]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(id, title, at)| json!({"id":id,"title":title,"updated_at":at}))
        .collect();
    serde_json::to_string_pretty(&json!({"version":3,"wishes":[],"goals":[],"tasks":[],"entries":entries,"routines":[],"projects":[],"settings":{}})).unwrap()
}

#[test]
fn agenda_conflicts_merge_records_three_ways() {
    let ws = Workspace::new();
    let base = agenda(&[
        ("ent-1", "晨跑", "2026-10-01T08:00"),
        ("ent-2", "读书", "2026-10-01T08:00"),
        ("ent-3", "组会", "2026-10-01T08:00"),
    ]);
    ws.put("agenda/agenda.json", &base);
    remember_synced(&ws.0, ["agenda/agenda.json"]);
    // This device deleted ent-1 and edited ent-3; the other device edited ent-2, ent-3
    // (later), and added ent-4. The engine left the remote version at the path.
    ws.put(
        "agenda/agenda (conflict 2026-10-19 2301).json",
        &agenda(&[
            ("ent-2", "读书", "2026-10-01T08:00"),
            ("ent-3", "组会·本机", "2026-10-02T09:00"),
        ]),
    );
    ws.put(
        "agenda/agenda.json",
        &agenda(&[
            ("ent-1", "晨跑", "2026-10-01T08:00"),
            ("ent-2", "读书·远端", "2026-10-02T08:00"),
            ("ent-3", "组会·远端", "2026-10-03T09:00"),
            ("ent-4", "新日程", "2026-10-03T10:00"),
        ]),
    );
    assert!(merge_conflict(
        &ws.0,
        "agenda/agenda.json",
        "agenda/agenda (conflict 2026-10-19 2301).json"
    )
    .unwrap());
    assert!(ws
        .get("agenda/agenda (conflict 2026-10-19 2301).json")
        .is_none());
    let merged = ws.json("agenda/agenda.json");
    let titles: Vec<&str> = merged["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        ["读书·远端", "组会·远端", "新日程"],
        "deleted stays deleted, newer edit wins, additions kept"
    );
}

#[test]
fn favorites_and_session_index_merge_additions_and_removals() {
    let ws = Workspace::new();
    ws.put(
        ".mochi-appdata/favorites.json",
        r#"{"version":1,"paths":["a.md","b.md"]}"#,
    );
    remember_synced(&ws.0, [".mochi-appdata/favorites.json"]);
    ws.put(
        ".mochi-appdata/favorites (conflict).json",
        r#"{"version":1,"paths":["b.md","c.md"]}"#,
    );
    ws.put(
        ".mochi-appdata/favorites.json",
        r#"{"version":1,"paths":["a.md","b.md","d.md"]}"#,
    );
    assert!(merge_conflict(
        &ws.0,
        ".mochi-appdata/favorites.json",
        ".mochi-appdata/favorites (conflict).json"
    )
    .unwrap());
    assert_eq!(
        ws.json(".mochi-appdata/favorites.json")["paths"],
        json!(["b.md", "d.md", "c.md"])
    );

    let local = json!({"version":1,"projects":[{"id":"p1","name":"论文","updatedAt":5}],"sessions":[{"id":"s1","title":"本机","updatedAt":9}]});
    let remote = json!({"version":1,"projects":[],"sessions":[{"id":"s1","title":"远端","updatedAt":7},{"id":"s2","title":"新","updatedAt":8}]});
    let merged = merge_ai_index(None, &local, &remote);
    assert_eq!(merged["sessions"][0]["title"], "本机");
    assert_eq!(merged["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(merged["projects"][0]["name"], "论文");
}

#[test]
fn unknown_conflicts_are_left_for_the_user() {
    let ws = Workspace::new();
    ws.put("笔记.md", "remote");
    ws.put("笔记 (conflict).md", "local");
    assert!(!merge_conflict(&ws.0, "笔记.md", "笔记 (conflict).md").unwrap());
    assert_eq!(ws.get("笔记 (conflict).md").unwrap(), "local");
}

fn sample_mcb(records: Value, fields: Option<Value>) -> String {
    let fields = fields.unwrap_or_else(|| {
        json!([
            {"id": "f_title", "name": "标题", "type": "text"},
            {"id": "f_status", "name": "状态", "type": "singleSelect", "options": [
                {"id": "opt_todo", "label": "待办", "color": "gray"},
                {"id": "opt_done", "label": "完成", "color": "green"}
            ]},
            {"id": "f_score", "name": "优先级", "type": "number"}
        ])
    });
    serde_json::to_string_pretty(&json!({
        "format": "mochi-base",
        "version": 1,
        "activeTableId": "tbl_1",
        "tables": [{
            "id": "tbl_1",
            "name": "任务看板",
            "activeViewId": "view_1",
            "fields": fields,
            "views": [{
                "id": "view_1",
                "name": "表格视图",
                "type": "grid",
                "sorts": [],
                "filters": []
            }],
            "records": records
        }]
    }))
    .unwrap()
}

#[test]
fn mcb_base_conflicts_merge_rows_and_cells_three_ways() {
    let ws = Workspace::new();
    let rel = "项目/任务看板.mcb";
    let copy = "项目/任务看板 (conflict Desktop 2026-11-16 1700).mcb";
    assert!(is_mergeable_path(rel));

    let base = sample_mcb(
        json!([
            {"id": "rec_del", "values": {"f_title": "旧草稿", "f_status": "opt_todo"}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_a",   "values": {"f_title": "接口联调", "f_status": "opt_todo", "f_score": 1}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_b",   "values": {"f_title": "文档归档", "f_status": "opt_todo", "f_score": 2}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_both","values": {"f_title": "发布检查", "f_status": "opt_todo", "f_score": 3}, "updatedAt": "2026-11-15T09:00"}
        ]),
        None,
    );
    ws.put(rel, &base);
    remember_synced(&ws.0, [rel]);

    // Local (this device): deleted rec_del, edited rec_a, updated rec_both.f_score, added rec_local.
    let local = sample_mcb(
        json!([
            {"id": "rec_a",    "values": {"f_title": "接口联调（已完成）", "f_status": "opt_done", "f_score": 1}, "updatedAt": "2026-11-16T10:00"},
            {"id": "rec_b",    "values": {"f_title": "文档归档", "f_status": "opt_todo", "f_score": 2}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_both", "values": {"f_title": "发布检查", "f_status": "opt_todo", "f_score": 10}, "updatedAt": "2026-11-16T10:05"},
            {"id": "rec_local","values": {"f_title": "本机新增行", "f_status": "opt_todo", "f_score": 5}, "updatedAt": "2026-11-16T10:10"}
        ]),
        None,
    );
    // Remote (other device): untouched rec_del, edited rec_b, updated rec_both.f_status, added rec_remote.
    let remote = sample_mcb(
        json!([
            {"id": "rec_del",   "values": {"f_title": "旧草稿", "f_status": "opt_todo"}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_a",     "values": {"f_title": "接口联调", "f_status": "opt_todo", "f_score": 1}, "updatedAt": "2026-11-15T09:00"},
            {"id": "rec_b",     "values": {"f_title": "文档归档（远端补充）", "f_status": "opt_done", "f_score": 2}, "updatedAt": "2026-11-16T11:00"},
            {"id": "rec_both",  "values": {"f_title": "发布检查", "f_status": "opt_done", "f_score": 3}, "updatedAt": "2026-11-16T11:05"},
            {"id": "rec_remote","values": {"f_title": "远端新增行", "f_status": "opt_done", "f_score": 8}, "updatedAt": "2026-11-16T11:10"}
        ]),
        None,
    );
    ws.put(copy, &local);
    ws.put(rel, &remote);

    assert!(merge_conflict(&ws.0, rel, copy).unwrap());
    assert!(ws.get(copy).is_none(), "conflict copy should be cleaned up");

    let parsed = crate::base::parse_base_document(&ws.get(rel).unwrap()).unwrap();
    let records = &parsed.tables[0].records;
    let ids: Vec<&str> = records.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        ["rec_a", "rec_b", "rec_both", "rec_remote", "rec_local"]
    );

    let by_id = |id: &str| records.iter().find(|r| r.id == id).unwrap();
    assert_eq!(by_id("rec_a").values["f_title"], "接口联调（已完成）");
    assert_eq!(by_id("rec_b").values["f_title"], "文档归档（远端补充）");
    // Same row edited in two different columns on two devices -> both cell edits preserved.
    assert_eq!(by_id("rec_both").values["f_status"], "opt_done");
    assert_eq!(by_id("rec_both").values["f_score"], 10);
}

#[test]
fn mcb_base_incompatible_schema_keeps_conflict_copy_without_data_loss() {
    let ws = Workspace::new();
    let rel = "表.mcb";
    let copy = "表 (conflict).mcb";
    // Remote changed f_x into a number column, while local added a row with text in f_x.
    let remote = sample_mcb(
        json!([{"id": "r1", "values": {"f_x": 42}}]),
        Some(json!([{"id": "f_x", "name": "数值", "type": "number"}])),
    );
    let local = sample_mcb(
        json!([{"id": "r2", "values": {"f_x": "文本无法放进数值列"}}]),
        Some(json!([{"id": "f_x", "name": "文本", "type": "text"}])),
    );
    ws.put(rel, &remote);
    ws.put(copy, &local);
    assert!(!merge_conflict(&ws.0, rel, copy).unwrap());
    assert!(
        ws.get(copy).is_some(),
        "must keep both copies on schema incompatibility"
    );
}

#[test]
fn remember_synced_deduplicates_mirror_base_and_conflict_still_three_way_merges() {
    let ws = Workspace::new();
    let base = json!({"paths": ["a.md", "b.md"]});
    ws.put(
        ".mochi/favorites.json",
        &serde_json::to_string_pretty(&base).unwrap(),
    );
    reconcile(&ws.0).unwrap();

    // Base already mirrors `.mochi-appdata/favorites.json`, so remember_synced must not write a 4th copy.
    remember_synced(&ws.0, [".mochi-appdata/favorites.json"]);
    assert!(ws.get(".mochi/sync/appdata/base/favorites.json").is_some());
    assert!(ws
        .get(".mochi/sync/appdata/synced/.mochi-appdata/favorites.json")
        .is_none());

    // Simulate a conflict where local removed a.md and remote kept b.md + added c.md.
    ws.put(
        ".mochi-appdata/favorites (conflict).json",
        &serde_json::to_string_pretty(&json!({"paths": ["b.md"]})).unwrap(),
    );
    ws.put(
        ".mochi-appdata/favorites.json",
        &serde_json::to_string_pretty(&json!({"paths": ["a.md", "b.md", "c.md"]})).unwrap(),
    );
    assert!(merge_conflict(
        &ws.0,
        ".mochi-appdata/favorites.json",
        ".mochi-appdata/favorites (conflict).json"
    )
    .unwrap());
    assert_eq!(
        ws.json(".mochi-appdata/favorites.json")["paths"],
        json!(["b.md", "c.md"])
    );
}

#[test]
fn future_clock_skew_is_clamped_and_empty_base_collection_preserves_has_base() {
    let ws = Workspace::new();
    let base_agenda = json!({
        "version": 1,
        "wishes": [],
        "goals": [],
        "tasks": [],
        "entries": [],
        "routines": [],
        "projects": []
    });
    ws.put(
        "agenda/agenda.json",
        &serde_json::to_string_pretty(&base_agenda).unwrap(),
    );
    remember_synced(&ws.0, ["agenda/agenda.json"]);

    // Local has a valid edit, remote has an implausibly future clock ("2099").
    let local_agenda = json!({
        "version": 1,
        "wishes": [],
        "goals": [],
        "tasks": [{"id": "t1", "title": "Valid local edit", "updated_at": "2026-10-02T09:00"}],
        "entries": [],
        "routines": [],
        "projects": []
    });
    let remote_agenda = json!({
        "version": 1,
        "wishes": [],
        "goals": [],
        "tasks": [{"id": "t1", "title": "Future broken clock", "updated_at": "2099-01-01T00:00:00Z"}],
        "entries": [],
        "routines": [],
        "projects": []
    });
    ws.put(
        "agenda/agenda (conflict).json",
        &serde_json::to_string_pretty(&local_agenda).unwrap(),
    );
    ws.put(
        "agenda/agenda.json",
        &serde_json::to_string_pretty(&remote_agenda).unwrap(),
    );
    assert!(merge_conflict(&ws.0, "agenda/agenda.json", "agenda/agenda (conflict).json").unwrap());
    let merged = ws.json("agenda/agenda.json");
    assert_eq!(merged["tasks"][0]["title"], "Valid local edit");

    // If both are future-skewed, the winner's timestamp is healed down to current wall time.
    let merged_both_future = merge_records(
        Some(&json!([])),
        Some(&json!([{"id": "x", "updated_at": "2098-01-01T00:00:00Z"}])),
        Some(&json!([{"id": "x", "updated_at": "2099-01-01T00:00:00Z"}])),
        "id",
        "updated_at",
    );
    let stamp = merged_both_future[0]["updated_at"].as_str().unwrap();
    assert!(
        !stamp.starts_with("2099") && !stamp.starts_with("2098"),
        "{stamp}"
    );
}
