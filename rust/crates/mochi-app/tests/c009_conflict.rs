//! C-009 #42：外部冲突条的两个真实动作（用磁盘 / 用本地）与失败路径。
#![cfg(target_os = "macos")]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use mochi_app::platform_macos::state::Session;
use mochi_app::platform_macos::Runtime;

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        std::fs::write(dir.path().join(name), source).unwrap();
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

fn dirty_local(rt: &mut Runtime, marker: &str) {
    let tab = &mut rt.tabs[rt.active.unwrap()];
    tab.buffer.set_cursor(tab.buffer.text().len(), false);
    tab.buffer.insert(marker);
}

fn make_conflict(rt: &mut Runtime, path: &std::path::Path, disk: &str) {
    std::fs::write(path, disk).unwrap();
    rt.last_external_poll = Instant::now() - Duration::from_secs(2);
    rt.poll_external_changes();
    assert!(rt.active_tab().unwrap().conflict, "conflict set");
}

fn click_button(rt: &mut Runtime, action: mochi_app::platform_macos::conflict_bar::ConflictAction) {
    let chrome = rt.build_chrome(960.0, 700.0);
    let layout = mochi_app::platform_macos::conflict_bar::layout(
        chrome.tree.rect(chrome.editor),
    )
    .expect("conflict bar layout");
    let rect = match action {
        mochi_app::platform_macos::conflict_bar::ConflictAction::UseDisk => layout.use_disk,
        mochi_app::platform_macos::conflict_bar::ConflictAction::UseLocal => layout.use_local,
    };
    rt.pointer_down(
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
}

#[test]
fn use_disk_button_reads_latest_disk_and_clears_conflict() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    dirty_local(&mut rt, "LOCAL_DISCARD_ME");
    make_conflict(&mut rt, &path, "first external\n");
    // 冲突显示后、点击之前盘上又变了一次：用磁盘必须用点击时的最新全文。
    std::fs::write(&path, "LATEST_DISK_AT_CLICK\n").unwrap();

    click_button(
        &mut rt,
        mochi_app::platform_macos::conflict_bar::ConflictAction::UseDisk,
    );

    let tab = rt.active_tab().unwrap();
    assert_eq!(tab.buffer.text(), "LATEST_DISK_AT_CLICK\n");
    assert!(!tab.buffer.dirty());
    assert!(!tab.conflict);
    assert!(tab.conflict_error.is_none());
    assert_eq!(tab.disk_text, "LATEST_DISK_AT_CLICK\n");
    assert_eq!(tab.document.source, "LATEST_DISK_AT_CLICK\n");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "LATEST_DISK_AT_CLICK\n",
        "use-disk must not write"
    );
    // 解除后正常保存可写盘。
    dirty_local(&mut rt, "NEXT_SAVE");
    assert!(rt.save_active_tab());
    assert!(std::fs::read_to_string(&path).unwrap().ends_with("NEXT_SAVE"));
}

#[test]
fn use_local_button_atomically_overwrites_disk_and_marks_saved() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    dirty_local(&mut rt, "LOCAL_KEEP_ME");
    let local = rt.active_tab().unwrap().buffer.text().to_owned();
    make_conflict(&mut rt, &path, "external lost\n");

    click_button(
        &mut rt,
        mochi_app::platform_macos::conflict_bar::ConflictAction::UseLocal,
    );

    let tab = rt.active_tab().unwrap();
    assert_eq!(tab.buffer.text(), local, "local text kept");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), local);
    assert!(!tab.buffer.dirty());
    assert!(!tab.conflict);
    assert_eq!(tab.disk_text, local);
    assert!(tab.conflict_error.is_none());
    assert!(tab.document.source.contains("LOCAL_KEEP_ME"));
}

#[test]
fn use_disk_failure_keeps_local_and_surfaces_error() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    dirty_local(&mut rt, "LOCAL_STAYS_ON_READ_FAIL");
    let local = rt.active_tab().unwrap().buffer.text().to_owned();
    make_conflict(&mut rt, &path, "external\n");
    std::fs::remove_file(&path).unwrap();

    let error = mochi_app::platform_macos::save::resolve_conflict_use_disk(&mut rt, 0)
        .expect_err("missing file must fail");
    assert!(error.contains("用磁盘失败"), "{error}");
    let tab = rt.active_tab().unwrap();
    assert_eq!(tab.buffer.text(), local);
    assert!(tab.buffer.dirty());
    assert!(tab.conflict);
    assert!(tab.conflict_error.as_deref().unwrap_or("").contains("用磁盘失败"));
}

#[test]
fn use_local_failure_keeps_local_and_conflict() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "base\n")]);
    let path = open_one(&mut rt, dir.path(), "a.md");
    dirty_local(&mut rt, "LOCAL_STAYS_ON_WRITE_FAIL");
    let local = rt.active_tab().unwrap().buffer.text().to_owned();
    make_conflict(&mut rt, &path, "external\n");
    // 把目标路径换成同名目录，让原子 rename 失败（读元数据仍可能成功）。
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    let error = mochi_app::platform_macos::save::resolve_conflict_use_local(&mut rt, 0)
        .expect_err("directory target must fail write");
    assert!(error.contains("用本地失败"), "{error}");
    let tab = rt.active_tab().unwrap();
    assert_eq!(tab.buffer.text(), local);
    assert!(tab.buffer.dirty());
    assert!(tab.conflict);
    assert!(tab.conflict_error.is_some());
    assert!(path.is_dir());
}

#[test]
fn conflict_action_only_affects_active_tab() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "a base\n"), ("b.md", "b base\n")]);
    let a = open_one(&mut rt, dir.path(), "a.md");
    dirty_local(&mut rt, "A_LOCAL");
    make_conflict(&mut rt, &a, "A_EXTERNAL\n");
    let b = dir.path().join("b.md");
    assert!(rt.open_path(&b), "open b");
    assert_eq!(rt.active, Some(1));
    assert!(!rt.active_tab().unwrap().conflict, "b has no conflict");
    // B 不应出现冲突条，即使点在 A 原本按钮坐标也是正文命中，不会改 A。
    let chrome = rt.build_chrome(960.0, 700.0);
    let editor = chrome.tree.rect(chrome.editor);
    let layout = mochi_app::platform_macos::conflict_bar::layout(editor).unwrap();
    let rect = layout.use_disk;
    rt.pointer_down(
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
    assert!(rt.tabs[0].conflict, "A still conflicted");
    assert!(rt.tabs[0].buffer.text().contains("A_LOCAL"));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "A_EXTERNAL\n");
    // 再切回 A，点击用磁盘只解决 A。
    rt.switch_tab(0);
    click_button(
        &mut rt,
        mochi_app::platform_macos::conflict_bar::ConflictAction::UseDisk,
    );
    assert!(!rt.tabs[0].conflict);
    assert_eq!(rt.tabs[0].buffer.text(), "A_EXTERNAL\n");
    assert_eq!(rt.tabs[1].buffer.text(), "b base\n");
}
