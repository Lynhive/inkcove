//! 前向兼容测试：在当前客户端尚不能安全编辑新格式文件前，必须完整保留磁盘原文件。

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

use super::{AgendaData, AgendaStore, ChangeSet, Kind, RecordChange, Source, Task, DATA_VERSION};

const BACKUP_FILE: &str = "agenda.v1.backup.json";

struct Workspace {
    store: AgendaStore,
    _workspace: crate::test_support::TempWorkspace,
}

impl Workspace {
    fn new() -> Self {
        let root = crate::test_support::TempWorkspace::new("mochi-agenda-compat-tests-");
        fs::create_dir(root.join("agenda")).unwrap();
        let store = AgendaStore::new(&root);
        Self {
            _workspace: root,
            store,
        }
    }

    fn write(&self, value: &Value) -> Vec<u8> {
        let bytes = format!("{}\r\n", serde_json::to_string_pretty(value).unwrap()).into_bytes();
        self.write_bytes(&bytes);
        bytes
    }

    fn write_bytes(&self, bytes: &[u8]) {
        fs::write(self.store.data_path(), bytes).unwrap();
    }

    fn backup_path(&self) -> PathBuf {
        self.store.dir().join(BACKUP_FILE)
    }

    fn assert_bytes(&self, expected: &[u8]) {
        assert_eq!(fs::read(self.store.data_path()).unwrap(), expected);
    }

    fn files(&self) -> Vec<std::ffi::OsString> {
        let mut files: Vec<_> = fs::read_dir(self.store.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        files.sort();
        files
    }
}

fn fixture() -> Value {
    json!({
        "version": DATA_VERSION,
        "wishes": [{"id": "wish-known", "title": "Known wish", "status": "open"}],
        "goals": [{"id": "goal-known", "title": "Known goal", "status": "active"}],
        "tasks": [{
            "id": "task-known", "title": "Known task", "status": "todo", "priority": "normal"
        }],
        "entries": [{
            "id": "ent-known", "title": "Known entry", "status": "planned",
            "schedule_type": "standard", "start": "2026-10-17T09:00", "end": "2026-10-17T10:00"
        }],
        "routines": [{
            "id": "rtn-known", "title": "Known routine", "status": "paused",
            "schedule_type": "standard", "rule": "FREQ=DAILY", "start_date": "2026-10-17",
            "duration_minutes": 30
        }],
        "projects": [{"id": "proj-known", "name": "Known project", "status": "active"}],
        "countdowns": [{"id": "cd-known", "title": "Known countdown", "target_date": "2026-12-25", "repeat": "once"}],
        "settings": {}
    })
}

fn count(data: &AgendaData, kind: Kind) -> usize {
    match kind {
        Kind::Wish => data.wishes.len(),
        Kind::Goal => data.goals.len(),
        Kind::Task => data.tasks.len(),
        Kind::Entry => data.entries.len(),
        Kind::Routine => data.routines.len(),
        Kind::Project => data.projects.len(),
        Kind::Countdown => data.countdowns.len(),
    }
}

fn create_change() -> ChangeSet {
    ChangeSet {
        changes: vec![RecordChange {
            collection: "task".into(),
            id: "task-added".into(),
            before: None,
            after: Some(
                serde_json::to_value(Task {
                    id: "task-added".into(),
                    title: "Must not be written".into(),
                    ..Default::default()
                })
                .unwrap(),
            ),
        }],
    }
}

fn assert_writes_rejected(workspace: &Workspace, original: &[u8]) {
    let files = workspace.files();
    assert!(workspace.store.load().is_err());
    workspace.assert_bytes(original);
    assert!(workspace.store.save(&AgendaData::default()).is_err());
    workspace.assert_bytes(original);
    let called = Cell::new(false);
    assert!(workspace
        .store
        .mutate(Source::User, |editor| {
            called.set(true);
            editor.data.tasks.clear();
            Ok(())
        })
        .is_err());
    assert!(
        !called.get(),
        "an incompatible file must reject before editing"
    );
    workspace.assert_bytes(original);
    assert!(workspace
        .store
        .apply(Source::User, &create_change(), false)
        .is_err());
    workspace.assert_bytes(original);
    assert_eq!(
        workspace.files(),
        files,
        "rejected writes must create no files"
    );
}

#[test]
fn current_schema_remains_writable_with_defaulted_optional_fields() {
    let workspace = Workspace::new();
    workspace.write(&fixture());
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(!snapshot.compatibility.is_read_only());
    assert!(snapshot.compatibility.reasons.is_empty());
    assert!(snapshot.unsupported_records.is_empty());
    for kind in Kind::ALL {
        assert_eq!(count(&snapshot.data, kind), 1);
    }
    workspace
        .store
        .mutate(Source::User, |editor| {
            editor.data.tasks[0].title = "Edited normally".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(
        workspace.store.load().unwrap().tasks[0].title,
        "Edited normally"
    );
    assert!(!workspace.backup_path().exists());
}

#[test]
fn future_version_is_visible_and_blocks_every_write_entry_point() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["version"] = json!(DATA_VERSION + 1);
    let original = workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(snapshot.compatibility.is_read_only());
    assert!(!snapshot.compatibility.reasons.is_empty());
    assert!(!snapshot.compatibility.summary().is_empty());
    assert_eq!(snapshot.data.version, DATA_VERSION + 1);
    assert_eq!(snapshot.data.tasks[0].title, "Known task");
    assert!(snapshot.unsupported_records.is_empty());
    workspace.assert_bytes(&original);
    assert_writes_rejected(&workspace, &original);
}

#[test]
fn future_enum_values_retain_raw_records_for_every_kind() {
    let cases = [
        ("wishes", Kind::Wish, "status"),
        ("goals", Kind::Goal, "status"),
        ("tasks", Kind::Task, "status"),
        ("tasks", Kind::Task, "priority"),
        ("entries", Kind::Entry, "status"),
        ("entries", Kind::Entry, "schedule_type"),
        ("routines", Kind::Routine, "status"),
        ("routines", Kind::Routine, "schedule_type"),
        ("projects", Kind::Project, "status"),
        ("countdowns", Kind::Countdown, "repeat"),
    ];
    for (collection, kind, field) in cases {
        let workspace = Workspace::new();
        let mut value = fixture();
        value[collection][0][field] = json!("future_value");
        let raw = value[collection][0].clone();
        let original = workspace.write(&value);
        let snapshot = workspace.store.load_for_display().unwrap();
        assert!(
            snapshot.compatibility.is_read_only(),
            "{collection}.{field}"
        );
        assert!(!snapshot.compatibility.summary().is_empty());
        assert_eq!(
            snapshot.unsupported_records.len(),
            1,
            "{collection}.{field}"
        );
        let record = &snapshot.unsupported_records[0];
        assert_eq!(record.kind, kind);
        assert_eq!(record.id, raw["id"].as_str().unwrap());
        let title = if kind == Kind::Project {
            "name"
        } else {
            "title"
        };
        assert_eq!(record.title, raw[title].as_str().unwrap());
        assert_eq!(record.raw, raw);
        assert!(!record.reason.is_empty());
        for supported_kind in Kind::ALL {
            assert_eq!(
                count(&snapshot.data, supported_kind),
                usize::from(supported_kind != kind),
                "{collection}.{field} must not hide other kinds"
            );
        }
        workspace.assert_bytes(&original);
        assert_writes_rejected(&workspace, &original);
    }
}

#[test]
fn dependent_records_keep_their_raw_links_when_a_parent_is_unsupported() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["wishes"][0]["status"] = json!("future_status");
    value["goals"][0]["wish_id"] = json!("wish-known");
    value["tasks"][0]["goal_id"] = json!("goal-known");
    value["entries"][0]["task_id"] = json!("task-known");
    value["routines"][0]["goal_id"] = json!("goal-known");
    let original = workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(snapshot.compatibility.is_read_only());
    assert_eq!(snapshot.unsupported_records.len(), 5);
    for (collection, kind) in [
        ("wishes", Kind::Wish),
        ("goals", Kind::Goal),
        ("tasks", Kind::Task),
        ("entries", Kind::Entry),
        ("routines", Kind::Routine),
    ] {
        assert_eq!(count(&snapshot.data, kind), 0);
        let raw = &value[collection][0];
        let unsupported = snapshot
            .unsupported_records
            .iter()
            .find(|record| record.id == raw["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(unsupported.kind, kind);
        assert_eq!(&unsupported.raw, raw);
        assert!(!unsupported.reason.is_empty());
    }
    assert_eq!(snapshot.data.projects.len(), 1);
    workspace.assert_bytes(&original);
    assert_writes_rejected(&workspace, &original);
}

#[test]
fn unknown_fields_keep_supported_records_visible_and_block_writes() {
    let pointers = [
        "",
        "/wishes/0",
        "/goals/0",
        "/tasks/0",
        "/entries/0",
        "/routines/0",
        "/projects/0",
        "/settings",
        "/goals/0/criteria/0",
        "/tasks/0/steps/0",
        "/occurrence_backlog/0",
    ];
    for pointer in pointers {
        let workspace = Workspace::new();
        let mut value = fixture();
        value["goals"][0]["criteria"] = json!([{"id": "criterion", "title": "Criterion"}]);
        value["tasks"][0]["steps"] = json!([{"id": "step", "title": "Step"}]);
        value["occurrence_backlog"] = json!([{
            "routine_id": "rtn-known", "from": "2026-10-17", "to": "2026-10-18"
        }]);
        value.pointer_mut(pointer).unwrap()["future_field"] = json!({"preserve": [1, 2, 3]});
        let original = workspace.write(&value);
        let snapshot = workspace.store.load_for_display().unwrap();
        assert!(
            snapshot.compatibility.is_read_only(),
            "unknown field at {pointer}"
        );
        assert!(!snapshot.compatibility.reasons.is_empty());
        assert!(snapshot.unsupported_records.is_empty());
        for kind in Kind::ALL {
            assert_eq!(count(&snapshot.data, kind), 1, "unknown field at {pointer}");
        }
        assert_eq!(snapshot.data.tasks[0].title, "Known task");
        assert_eq!(snapshot.data.tasks[0].steps[0].title, "Step");
        assert_eq!(snapshot.data.goals[0].criteria[0].title, "Criterion");
        assert_eq!(snapshot.data.occurrence_backlog.len(), 1);
        workspace.assert_bytes(&original);
        assert_writes_rejected(&workspace, &original);
    }
}

#[test]
fn incompatible_v1_preview_never_reconciles_or_creates_a_backup() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["version"] = json!(1);
    value["future_field"] = json!(true);
    value["tasks"][0]["recurrence_template"] = json!(true);
    value["routines"][0]["status"] = json!("active");
    value["routines"][0]["start_date"] = json!("2000-01-01");
    let original = workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(snapshot.compatibility.is_read_only());
    assert_eq!(snapshot.data.version, 1);
    assert_eq!(snapshot.data.tasks.len(), 1);
    assert!(snapshot.data.tasks[0].recurrence_template);
    assert!(snapshot.data.routines[0].materialized_through.is_none());
    assert!(!workspace.backup_path().exists());
    workspace.assert_bytes(&original);
    assert_writes_rejected(&workspace, &original);
}

#[test]
fn malformed_known_data_is_an_error_even_with_unknown_enum_values() {
    let cases = [
        ("/version", json!("2")),
        ("/settings", json!([])),
        ("/settings/day_start_hour", json!("six")),
        ("/tasks", json!({})),
        ("/tasks/0", json!(17)),
        ("/tasks/0/title", json!(17)),
        ("/tasks/0/status", json!(17)),
        ("/tasks/0/priority", Value::Null),
        ("/entries/0/schedule_type", json!(false)),
        ("/tasks/0/steps", json!([{"done": "yes"}])),
        ("/goals/0/criteria", json!([{"id": 7}])),
        (
            "/occurrence_backlog",
            json!([{"routine_id": "rtn-known", "from": 7, "to": "2026-10-18"}]),
        ),
    ];
    for (pointer, malformed) in cases {
        let workspace = Workspace::new();
        let mut value = fixture();
        // Future features must not turn damage to a known field into a read-only success.
        value["version"] = json!(DATA_VERSION);
        value["tasks"][0]["status"] = json!("future_status");
        value["tasks"][0]["steps"] = json!([]);
        value["goals"][0]["criteria"] = json!([]);
        if pointer == "/occurrence_backlog" {
            value["occurrence_backlog"] = malformed;
        } else if pointer == "/settings/day_start_hour" {
            value["settings"]["day_start_hour"] = malformed;
        } else {
            *value.pointer_mut(pointer).unwrap() = malformed;
        }
        let original = workspace.write(&value);
        assert!(
            workspace.store.load_for_display().is_err(),
            "malformed {pointer}"
        );
        assert_writes_rejected(&workspace, &original);
    }
    for malformed in [
        b"{\"version\":2,".as_slice(),
        b"[]".as_slice(),
        b"null".as_slice(),
    ] {
        let workspace = Workspace::new();
        workspace.write_bytes(malformed);
        assert!(workspace.store.load_for_display().is_err());
        assert_writes_rejected(&workspace, malformed);
    }
}

#[test]
fn save_rechecks_external_changes_after_a_compatible_preview() {
    let workspace = Workspace::new();
    let mut value = fixture();
    workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(!snapshot.compatibility.is_read_only());
    value["tasks"][0]["future_field"] = json!("written by a newer client");
    let external_bytes = workspace.write(&value);
    assert!(workspace.store.save(&snapshot.data).is_err());
    workspace.assert_bytes(&external_bytes);
    assert_writes_rejected(&workspace, &external_bytes);
}

#[test]
fn compatibility_is_recomputed_after_external_replacement() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["version"] = json!(DATA_VERSION + 1);
    workspace.write(&value);
    assert!(workspace
        .store
        .load_for_display()
        .unwrap()
        .compatibility
        .is_read_only());
    value["version"] = json!(DATA_VERSION);
    workspace.write(&value);
    assert!(!workspace
        .store
        .load_for_display()
        .unwrap()
        .compatibility
        .is_read_only());
    workspace
        .store
        .mutate(Source::User, |editor| {
            editor.data.tasks[0].title = "Compatible replacement".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(
        workspace.store.load().unwrap().tasks[0].title,
        "Compatible replacement"
    );
}

#[test]
fn save_rejects_an_in_memory_future_version_before_creating_a_file() {
    let workspace = Workspace::new();
    let data = AgendaData {
        version: DATA_VERSION + 1,
        ..Default::default()
    };
    assert!(workspace.store.save(&data).is_err());
    assert!(workspace.files().is_empty());
}

fn v1_bytes() -> &'static [u8] {
    b" {\r\n  \"version\" : 1,\r\n  \"tasks\" : [{ \"id\" : \"task-v1\", \"title\" : \"Legacy task\", \"status\":\"todo\", \"priority\":\"normal\" }]\r\n }\r\n"
}

#[test]
fn migration_backs_up_exact_v1_bytes_before_the_first_write() {
    let workspace = Workspace::new();
    let original = v1_bytes();
    workspace.write_bytes(original);
    let data = workspace.store.load().unwrap();
    assert_eq!(data.version, DATA_VERSION);
    assert_eq!(data.tasks[0].title, "Legacy task");
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), original);
    let saved: Value =
        serde_json::from_slice(&fs::read(workspace.store.data_path()).unwrap()).unwrap();
    assert_eq!(saved["version"], DATA_VERSION);
    workspace
        .store
        .mutate(Source::User, |editor| {
            editor.data.tasks[0].title = "Edited after migration".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), original);
}

#[test]
fn direct_save_also_backs_up_existing_v1_bytes() {
    let workspace = Workspace::new();
    let original = v1_bytes();
    workspace.write_bytes(original);
    let mut data: AgendaData = serde_json::from_slice(original).unwrap();
    data.version = DATA_VERSION;
    data.tasks[0].title = "Saved directly".into();
    workspace.store.save(&data).unwrap();
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), original);
    assert_eq!(
        workspace.store.load().unwrap().tasks[0].title,
        "Saved directly"
    );
}

#[test]
fn a_matching_existing_backup_allows_migration() {
    let workspace = Workspace::new();
    let original = v1_bytes();
    workspace.write_bytes(original);
    fs::write(workspace.backup_path(), original).unwrap();
    let data = workspace.store.load().unwrap();
    assert_eq!(data.version, DATA_VERSION);
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), original);
}

#[test]
fn a_different_existing_backup_aborts_before_changing_either_file() {
    let workspace = Workspace::new();
    let original = v1_bytes();
    let other_backup = b"a backup from a different original file\n";
    workspace.write_bytes(original);
    fs::write(workspace.backup_path(), other_backup).unwrap();
    assert_writes_rejected(&workspace, original);
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), other_backup);
}

#[test]
fn a_read_only_projection_cannot_be_saved_after_disk_changes_or_to_another_store() {
    let source = Workspace::new();
    let destination = Workspace::new();
    let mut value = fixture();
    value["tasks"][0]["future_field"] = json!({"keep": "exactly"});
    source.write(&value);
    let snapshot = source.store.load_for_display().unwrap();
    assert!(snapshot.data.compatibility_read_only);
    let restored = source.write(&fixture());
    assert!(source.store.save(&snapshot.data).is_err());
    source.assert_bytes(&restored);
    assert!(destination.store.save(&snapshot.data).is_err());
    assert!(destination.files().is_empty());
}

#[test]
fn missing_version_is_backed_up_before_migration() {
    let workspace = Workspace::new();
    let original = b"{\"tasks\":[{\"id\":\"task-old\",\"title\":\"Old file\"}]}\r\n";
    workspace.write_bytes(original);
    let data = workspace.store.load().unwrap();
    assert_eq!(data.version, DATA_VERSION);
    assert_eq!(fs::read(workspace.backup_path()).unwrap(), original);
}

#[test]
fn future_structure_is_quarantined_without_hiding_other_collections() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["tasks"] = json!({"future-layout": []});
    let original = workspace.write(&value);
    let error = workspace.store.load_for_display().unwrap_err();
    assert!(format!("{error:#}").contains("数据损坏"));
    workspace.assert_bytes(&original);
    value["version"] = json!(DATA_VERSION + 1);
    let original = workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(snapshot.compatibility.is_read_only());
    assert!(snapshot.data.tasks.is_empty());
    assert_eq!(snapshot.data.wishes.len(), 1);
    assert_eq!(snapshot.raw_document.as_ref(), Some(&value));
    assert_writes_rejected(&workspace, &original);
}

#[test]
fn future_field_type_changes_keep_original_records_and_readable_neighbours() {
    let workspace = Workspace::new();
    let mut value = fixture();
    value["version"] = json!(DATA_VERSION + 1);
    value["tasks"][0]["title"] = json!({"rich-text": "Future title"});
    value["tasks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"task-readable","title":"Readable"}));
    value["entries"][0]["task_id"] = json!("task-known");
    value["settings"] = json!(["future-settings"]);
    let original = workspace.write(&value);
    let snapshot = workspace.store.load_for_display().unwrap();
    assert!(snapshot.compatibility.is_read_only());
    assert_eq!(snapshot.data.tasks.len(), 1);
    assert_eq!(snapshot.data.tasks[0].title, "Readable");
    assert!(snapshot.data.entries.is_empty());
    assert_eq!(snapshot.unsupported_records.len(), 2);
    assert_eq!(
        snapshot
            .unsupported_records
            .iter()
            .find(|r| r.id == "task-known")
            .unwrap()
            .raw,
        value["tasks"][0]
    );
    assert_eq!(snapshot.raw_document.as_ref(), Some(&value));
    assert_writes_rejected(&workspace, &original);
}

#[cfg(windows)]
#[test]
fn failed_atomic_replacement_never_falls_back_to_truncating_the_original() {
    use std::os::windows::fs::OpenOptionsExt;
    let workspace = Workspace::new();
    workspace.write(&fixture());
    let mut data = workspace.store.load().unwrap();
    let original = fs::read(workspace.store.data_path()).unwrap();
    // Permit direct writes but deny delete/rename: a truncating fallback would
    // incorrectly succeed here even though the atomic replacement is blocked.
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(workspace.store.data_path())
        .unwrap();
    data.tasks[0].title = "Must not overwrite".into();
    assert!(workspace.store.save(&data).is_err());
    workspace.assert_bytes(&original);
    drop(lock);
    assert_eq!(workspace.files(), [std::ffi::OsString::from("agenda.json")]);
}
