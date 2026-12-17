//! C-007 #23 保存 / 冲突 / 外部重载 / 单路径锁 / 最近工作区持久化。
#![cfg(target_os = "macos")]

use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mochi_app::platform_macos::state::Session;
use mochi_app::platform_macos::Runtime;
use mochi_app::platform_macos::{host, save};

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(Session::new().unwrap());
    (runtime, dir)
}

fn open_one(rt: &mut Runtime, dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    rt.open_workspace(dir);
    let path = dir.join(name);
    assert!(rt.open_path(&path), "open {name}");
    path
}

fn force_poll(rt: &mut Runtime) {
    rt.last_external_poll = Instant::now() - Duration::from_secs(2);
    rt.poll_external_changes();
}

#[test]
fn save_writes_atomic_keeps_permissions_and_clears_dirty() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# 标题\n\n原始正文\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;

    let tab = &mut rt.tabs[0];
    tab.buffer.set_cursor(tab.buffer.text().len(), false);
    tab.buffer.insert("追加 SAVED_TOKEN");
    assert!(tab.buffer.dirty());
    let text = tab.buffer.text().to_owned();

    assert!(save::save_tab(&mut rt, 0), "save_tab succeeds");
    let disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(disk, text, "disk bytes == buffer text");
    assert!(!rt.tabs[0].buffer.dirty(), "dirty cleared after save");
    let after_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(before_mode, after_mode, "permission bits preserved");
    // Document source also synced (find / slides read it).
    assert_eq!(rt.tabs[0].document.source, text);
    // No leftover staging file next to the document.
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".a.md") || name.contains("staged") || name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "staging cleaned: {leftovers:?}");
}

#[test]
fn save_refuses_when_disk_changed_since_last_save() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    {
        let tab = &mut rt.tabs[0];
        tab.buffer.set_cursor(tab.buffer.text().len(), false);
        tab.buffer.insert("LOCAL_EDIT");
    }
    let external = "someone else wrote this\n";
    std::fs::write(&path, external).unwrap();
    let refused = !save::save_tab(&mut rt, 0);
    assert!(refused, "save must refuse to overwrite external change");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external, "disk untouched");
    assert!(rt.tabs[0].conflict);
    assert!(rt.tabs[0].buffer.text().contains("LOCAL_EDIT"), "local edits kept");
}

#[test]
fn external_change_reloads_clean_tab() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "one\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    std::fs::write(&path, "one\nEXTERNAL_RELOAD_TOKEN\n").unwrap();
    force_poll(&mut rt);
    let tab = &rt.tabs[0];
    assert!(tab.buffer.text().contains("EXTERNAL_RELOAD_TOKEN"));
    assert!(!tab.buffer.dirty());
    assert!(!tab.conflict);
    assert!(tab.document.source.contains("EXTERNAL_RELOAD_TOKEN"));
}

#[test]
fn external_change_while_dirty_sets_conflict_and_refuses_save() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    {
        let tab = &mut rt.tabs[0];
        tab.buffer.set_cursor(tab.buffer.text().len(), false);
        tab.buffer.insert("LOCAL_DIRTY");
    }
    let external = "external change\n";
    std::fs::write(&path, external).unwrap();
    force_poll(&mut rt);
    assert!(rt.tabs[0].conflict, "conflict flag set");
    assert!(rt.tabs[0].buffer.text().contains("LOCAL_DIRTY"), "local edit not overwritten");
    assert!(!save::save_tab(&mut rt, 0), "save refused in conflict");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), external, "disk still external");
}

#[test]
fn same_path_lock_canonical_and_relative() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "a\n"), ("b.md", "b\n")]);
    rt.open_workspace(dir.path());
    let a = dir.path().join("a.md");
    assert!(rt.open_path(&a));
    let weird = dir.path().join(".").join("a.md");
    assert!(rt.open_path(&weird));
    assert_eq!(rt.tabs.len(), 1, "same canonical path only one tab");
    assert_eq!(rt.active, Some(0));
    rt.open_path(&dir.path().join("b.md"));
    assert_eq!(rt.tabs.len(), 2);
}

#[test]
fn recent_workspaces_state_roundtrip_filters_and_caps() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let missing = dir.path().join("missing");
    let recent = vec![a.clone(), missing.clone(), b.clone()];
    host::save_recent_workspaces(&recent).unwrap();
    let loaded = host::load_recent_workspaces();
    assert_eq!(loaded, vec![a.clone(), b.clone()], "missing directories filtered");
    // state.json stores only recent_workspaces
    let text = std::fs::read_to_string(dir.path().join("state.json")).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(value.get("recent_workspaces").is_some());
    assert_eq!(value.as_object().unwrap().len(), 1);
    // cap at 6 most recent
    let mut many = Vec::new();
    for i in 0..8 {
        let p = dir.path().join(format!("w{i}"));
        std::fs::create_dir_all(&p).unwrap();
        many.push(p);
    }
    host::save_recent_workspaces(&many).unwrap();
    assert_eq!(host::load_recent_workspaces().len(), 6);
    // Runtime.remember keeps newest first
    let mut rt = Runtime::new(Session::new().unwrap());
    rt.recent = many.clone();
    rt.remember_recent_workspace(&many[3]);
    assert_eq!(rt.recent[0], many[3]);
    assert!(rt.recent.len() <= 6);
}
