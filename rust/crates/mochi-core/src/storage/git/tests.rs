use super::*;
use std::fs;

struct TempWs(crate::test_support::TempWorkspace);
impl TempWs {
    fn new(tag: &str) -> Self {
        Self(crate::test_support::TempWorkspace::tagged("mochi-git", tag))
    }
    fn svc(&self) -> GitService {
        GitService::new(&self.0)
    }
    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.0.join(rel);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(&p, content).unwrap();
        p
    }
}

#[test]
fn message_prefix_round_trip() {
    assert_eq!(format_commit_message("  修改  ", "manual"), "manual: 修改");
    assert_eq!(format_commit_message("裸消息", "other"), "裸消息");
    assert_eq!(get_commit_type("auto: 定时记录"), "auto");
    assert_eq!(get_commit_type("ai-before: x"), "ai-before");
    assert_eq!(get_commit_type("未知前缀: x"), "other");
    assert_eq!(get_commit_type("没有冒号"), "other");
    assert_eq!(get_commit_type(":开头就是冒号"), "other");
}

#[test]
fn disabled_history_does_not_stage_or_commit_but_explicit_restore_can() {
    let ws = TempWs::new("disabled-history");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let path = ws.write("note.md", "draft");
    svc.mark_write(&path);
    svc.set_settings(GitSettings {
        version_history_enabled: false,
        ..Default::default()
    });
    for kind in ["manual", "auto", "ai-before", "ai-after"] {
        assert_eq!(svc.commit("disabled", kind).unwrap(), None);
    }
    assert_eq!(svc.pending_count(), 1);
    assert!(svc.open_repository().unwrap().index().unwrap().is_empty());
    assert!(svc
        .commit("requested restore", "restore")
        .unwrap()
        .is_some());
    assert_eq!(svc.pending_count(), 0);
}

#[test]
fn key_nodes() {
    for k in ["manual", "ai-before", "ai-after", "restore", "rename"] {
        assert!(is_key_node(k), "{k} 应是关键节点");
    }
    for k in ["auto", "delete", "import", "other"] {
        assert!(!is_key_node(k), "{k} 不应是关键节点");
    }
}

/// `.mochi/git` 本身即为 gitdir，内部直接包含 HEAD/config/objects/refs，
/// 不能再嵌套 `.git/`。真实工作区（由 isomorphic-git 创建）采用此布局；
/// 若多嵌套一层，Electron 版无法找到 `.mochi/git/HEAD`，导致两版无法共读同一仓库。
///
/// 本测试断言的是磁盘实际目录布局，不能仅依赖 `Repository::open` 能否成功：
/// 后者会自动向内探测 `.git/`，即便嵌套了一层也会打开成功从而掩盖布局错误。
#[test]
fn mochi_git_is_the_gitdir_itself_not_a_parent_of_dot_git() {
    let ws = TempWs::new("gitdir-layout");
    ws.svc().ensure_repository().unwrap();
    let gitdir = paths::git_dir(&ws.0);

    assert!(
        !gitdir.join(".git").exists(),
        "多套了一层 .git/，Electron 版会读不了"
    );
    for entry in ["HEAD", "config", "objects", "refs"] {
        assert!(gitdir.join(entry).exists(), "gitdir 里缺 {entry}");
    }
}

#[test]
fn ensure_repository_creates_mochi_git_with_worktree_and_main() {
    let ws = TempWs::new("init");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();

    assert!(svc.is_valid());
    assert!(paths::git_dir(&ws.0).is_dir(), "仓库不在 .mochi/git");
    assert!(!ws.0.join(".git").exists(), "不该在根目录建 .git");

    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    let cfg = repo.config().unwrap();
    // core.worktree 是打开自愈的关键，必须是绝对路径
    let wt = cfg.get_string("core.worktree").unwrap();
    assert!(
        Path::new(&wt).is_absolute(),
        "core.worktree 不是绝对路径: {wt}"
    );
    assert_eq!(cfg.get_string("user.name").unwrap(), DEFAULT_AUTHOR_NAME);

    let head = repo.find_reference("HEAD").unwrap();
    assert_eq!(head.symbolic_target().unwrap(), Some("refs/heads/main"));
}

#[test]
fn ensure_repository_is_idempotent() {
    let ws = TempWs::new("init-idem");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.ensure_repository().unwrap();
    assert!(svc.is_valid());
}

#[test]
fn automatic_commit_worker_does_not_keep_closed_workspace_alive() {
    let ws = TempWs::new("auto-lifetime");
    let svc = Arc::new(ws.svc());
    let weak = Arc::downgrade(&svc);
    svc.start_auto_commit();
    drop(svc);
    assert!(weak.upgrade().is_none());
}

#[test]
fn configured_author_changes_commit_not_repository_config() {
    let ws = TempWs::new("commit-author");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.set_author("测试作者", "writer@example.test");
    ws.write("note.md", "测试内容");
    let oid = svc.commit("保存", "manual").unwrap().unwrap();
    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    let commit = repo
        .find_commit(git2::Oid::from_str(&oid).unwrap())
        .unwrap();
    assert_eq!(commit.author().name().unwrap(), "测试作者");
    assert_eq!(commit.author().email().unwrap(), "writer@example.test");
    assert_eq!(
        repo.config().unwrap().get_string("user.name").unwrap(),
        DEFAULT_AUTHOR_NAME
    );
}

#[test]
fn first_commit_lands_on_main() {
    let ws = TempWs::new("commit");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    ws.write("note.md", "hello");

    let oid = svc.commit("初次提交", "manual").unwrap();
    assert!(oid.is_some(), "应产生提交");

    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    assert_eq!(repo.head().unwrap().shorthand().unwrap(), "main");

    let history = svc.get_history(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].message, "manual: 初次提交");
    assert_eq!(history[0].kind, "manual");
    assert!(history[0].is_key_node);
    assert_eq!(history[0].short_oid.len(), 8);
}

#[test]
fn empty_commit_is_refused() {
    let ws = TempWs::new("empty");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    ws.write("a.md", "x");
    svc.commit("first", "manual").unwrap();

    // 无任何改动，再提交应返回 None
    assert_eq!(svc.commit("再来一次", "manual").unwrap(), None);
}

#[test]
fn mochi_and_backup_paths_are_not_tracked() {
    let ws = TempWs::new("filter");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    ws.write(".mochi/config.json", "{}");
    ws.write("note.md.backup", "old");
    ws.write("note.md", "new");

    svc.commit("过滤检查", "manual").unwrap();

    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("note.md")).is_ok());
    assert!(
        tree.get_path(Path::new("note.md.backup")).is_err(),
        ".backup 被提交了"
    );
    assert!(
        tree.get_path(Path::new(".mochi/config.json")).is_err(),
        ".mochi 被提交了"
    );
}

#[test]
fn pending_staging_obeys_gitignore_and_internal_path_filters() {
    let ws = TempWs::new("pending-ignore");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    ws.write(".gitignore", "ignored.md\n");
    let ignored = ws.write("ignored.md", "ignored");
    let visible = ws.write("visible.md", "visible");
    let internal = ws.write(".mochi/config.json", "internal");
    svc.mark_write(ignored);
    svc.mark_write(visible);
    svc.mark_write(internal);

    svc.commit("路径过滤", "manual").unwrap();

    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("visible.md")).is_ok());
    assert!(tree.get_path(Path::new("ignored.md")).is_err());
    assert!(tree.get_path(Path::new(".mochi/config.json")).is_err());
}

#[test]
fn configured_size_limit_skips_only_oversized_pending_files() {
    let ws = TempWs::new("size-pending");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });
    let small = ws.write("small.md", "tiny");
    let large = ws.write("large.md", "too-large");
    svc.mark_write(&small);
    svc.mark_write(&large);

    assert!(svc.commit("限大小", "manual").unwrap().is_some());

    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("small.md")).is_ok());
    assert!(tree.get_path(Path::new("large.md")).is_err());
    assert_eq!(svc.pending_count(), 0);
    assert!(svc.last_error().unwrap().contains("large.md"));
}

#[test]
fn oversized_update_preserves_last_tracked_snapshot() {
    let ws = TempWs::new("size-tracked");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let path = ws.write("note.md", "old");
    svc.mark_write(&path);
    let original_oid = svc.commit("初始内容", "manual").unwrap().unwrap();

    svc.set_settings(GitSettings {
        max_file_size_bytes: 3,
        ..Default::default()
    });
    fs::write(&path, "new content exceeds the limit").unwrap();
    svc.mark_write(&path);
    assert_eq!(svc.commit("大文件修改", "manual").unwrap(), None);

    assert_eq!(svc.file_at_commit(&original_oid, "note.md").unwrap(), "old");
    assert_eq!(
        svc.file_at_commit_or_empty(&svc.get_history(1).unwrap()[0].oid, "note.md")
            .unwrap(),
        "old"
    );
    assert!(svc.last_error().unwrap().contains("note.md"));
}

#[test]
fn staged_only_oversized_update_is_reset_to_head_before_commit() {
    let ws = TempWs::new("size-staged-only");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let path = ws.write("note.md", "old");
    svc.mark_write(&path);
    let original_oid = svc.commit("初始内容", "manual").unwrap().unwrap();

    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });
    fs::write(&path, "too large staged blob").unwrap();
    let repo = svc.open_repository().unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("note.md")).unwrap();
    index.write().unwrap();
    let mut opts = status_options();
    let statuses = repo.statuses(Some(&mut opts)).unwrap();
    let status = statuses
        .iter()
        .find(|entry| entry.path().ok() == Some("note.md"))
        .expect("staged note status")
        .status();
    assert!(status.contains(Status::INDEX_MODIFIED));
    assert!(!status.intersects(Status::WT_NEW | Status::WT_MODIFIED));

    assert_eq!(svc.commit("超限暂存", "manual").unwrap(), None);
    assert_eq!(svc.file_at_commit(&original_oid, "note.md").unwrap(), "old");
    assert!(svc.last_error().unwrap().contains("note.md"));
}

#[test]
fn corrupt_prestaged_blobs_are_removed_individually_and_do_not_block_small_files() {
    let ws = TempWs::new("corrupt-staged-blob");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let tracked = ws.write("tracked.md", "old");
    svc.mark_write(&tracked);
    let original_oid = svc.commit("初始内容", "manual").unwrap().unwrap();

    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });
    ws.write("tracked.md", "oversized staged update");
    ws.write("new-bad.md", "new staged file");
    let repo = svc.open_repository().unwrap();
    {
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("tracked.md")).unwrap();
        index.add_path(Path::new("new-bad.md")).unwrap();
        index.write().unwrap();
    }
    let missing_blob = git2::Oid::from_str("ffffffffffffffffffffffffffffffffffffffff").unwrap();
    // A repository-attached index validates blob IDs in `add`. Open the
    // on-disk index without an ODB owner so this fixture can represent the
    // corrupt/missing-object state left by an external Git operation.
    let mut index = git2::Index::open(&repo.path().join("index")).unwrap();
    for path in ["tracked.md", "new-bad.md"] {
        let mut entry = index.get_path(Path::new(path), 0).unwrap();
        entry.id = missing_blob;
        index.add(&entry).unwrap();
    }
    index.write().unwrap();

    let small = ws.write("small.md", "ok");
    svc.mark_write(&small);
    let new_oid = svc
        .commit("跳过损坏暂存项", "manual")
        .unwrap()
        .expect("有效小文件仍应提交");

    assert_eq!(
        svc.file_at_commit(&original_oid, "tracked.md").unwrap(),
        "old"
    );
    assert_eq!(svc.file_at_commit(&new_oid, "tracked.md").unwrap(), "old");
    assert!(svc
        .file_at_commit_or_empty(&new_oid, "new-bad.md")
        .unwrap()
        .is_empty());
    assert_eq!(svc.file_at_commit(&new_oid, "small.md").unwrap(), "ok");
    let error = svc.last_error().unwrap();
    assert!(error.contains("tracked.md"), "{error}");
    assert!(error.contains("new-bad.md"), "{error}");
    assert!(error.contains("暂存对象失败"), "{error}");
}

#[test]
fn pending_commit_filters_prestaged_oversized_internal_and_ignored_files() {
    let ws = TempWs::new("size-staged-filters");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let ignore_file = ws.write(".gitignore", "ignored.md\n");
    svc.mark_write(&ignore_file);
    svc.commit("忽略规则", "manual").unwrap();
    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });

    ws.write("large.md", "too large");
    ws.write(".mochi/private.md", "secret");
    ws.write("ignored.md", "hidden");
    let repo = svc.open_repository().unwrap();
    let mut index = repo.index().unwrap();
    for path in ["large.md", ".mochi/private.md", "ignored.md"] {
        index.add_path(Path::new(path)).unwrap();
    }
    index.write().unwrap();

    let visible = ws.write("visible.md", "tiny");
    svc.mark_write(&visible);
    assert!(svc.commit("保留小文件", "manual").unwrap().is_some());

    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("visible.md")).is_ok());
    assert!(tree.get_path(Path::new("large.md")).is_err());
    assert!(tree.get_path(Path::new(".mochi/private.md")).is_err());
    assert!(tree.get_path(Path::new("ignored.md")).is_err());
    let error = svc.last_error().unwrap();
    assert!(error.contains("large.md"));
    assert!(error.contains(".mochi/private.md"));
    assert!(error.contains("ignored.md"));
}

#[test]
fn invalid_preexisting_dotgit_file_is_never_removed() {
    let ws = TempWs::new("dotgit-marker");
    let gitlink = ws.0.join(".git");
    let marker = b"user-owned .git data";
    fs::write(&gitlink, marker).unwrap();

    assert!(ws.svc().ensure_repository().is_err());

    assert_eq!(fs::read(gitlink).unwrap().as_slice(), marker);
}

#[test]
fn staged_size_filter_treats_brackets_as_literal_and_keeps_other_small_changes() {
    let ws = TempWs::new("size-literal-path");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    ws.write("note[1].md", "old");
    ws.write("note1.md", "a");
    svc.commit("baseline", "manual").unwrap();
    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });
    ws.write("note[1].md", "oversized staged text");
    ws.write("note1.md", "next");
    let repo = svc.open_repository().unwrap();
    let mut index = repo.index().unwrap();
    for path in ["note[1].md", "note1.md"] {
        index.add_path(Path::new(path)).unwrap();
    }
    index.write().unwrap();
    let oid = svc.commit("small only", "manual").unwrap().unwrap();
    assert_eq!(svc.file_at_commit(&oid, "note[1].md").unwrap(), "old");
    assert_eq!(svc.file_at_commit(&oid, "note1.md").unwrap(), "next");
}

#[test]
fn zero_size_limit_is_unlimited_and_full_scan_still_skips_over_limit() {
    let ws = TempWs::new("size-full");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.set_settings(GitSettings {
        max_file_size_bytes: 4,
        ..Default::default()
    });
    ws.write("small.md", "ok");
    ws.write("large.md", "too-large");

    assert!(svc.commit("全量限大小", "manual").unwrap().is_some());
    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("small.md")).is_ok());
    assert!(tree.get_path(Path::new("large.md")).is_err());

    svc.set_settings(GitSettings {
        max_file_size_bytes: 0,
        ..Default::default()
    });
    assert!(svc.commit("不限制", "manual").unwrap().is_some());
    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("large.md")).is_ok());
}

#[test]
fn pending_queue_is_capped_at_50() {
    let ws = TempWs::new("cap");
    let svc = ws.svc();
    for i in 0..80 {
        svc.mark_write(ws.0.join(format!("f{i}.md")));
    }
    assert_eq!(svc.pending_count(), MAX_PENDING_OPERATIONS);
}

#[test]
fn queue_overflow_falls_back_to_full_scan_without_losing_old_files() {
    let ws = TempWs::new("overflow-scan");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    for i in 0..=MAX_PENDING_OPERATIONS {
        let path = ws.write(&format!("f{i}.md"), "content");
        svc.mark_write(path);
    }
    assert_eq!(svc.pending_count(), MAX_PENDING_OPERATIONS);

    assert!(svc.commit("队列溢出", "manual").unwrap().is_some());

    let repo = svc.open_repository().unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    for i in 0..=MAX_PENDING_OPERATIONS {
        assert!(
            tree.get_path(Path::new(&format!("f{i}.md"))).is_ok(),
            "f{i}.md 丢失"
        );
    }
}

#[test]
fn workspace_relative_paths_resolve_and_parent_paths_are_rejected() {
    let ws = TempWs::new("relative-path");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let path = ws.write("sub/note.md", "hello");
    svc.mark_write(path);
    svc.commit("相对路径", "manual").unwrap();

    assert_eq!(
        svc.to_rel_path(Path::new("sub/note.md")).as_deref(),
        Some("sub/note.md")
    );
    assert_eq!(svc.to_rel_path(Path::new("../outside.md")), None);
    assert_eq!(
        svc.get_history_filtered(10, Some("sub/note.md"), None)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn exit_flush_returns_commit_and_commit_failures_are_observable() {
    let ws = TempWs::new("exit-flush");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.mark_write(ws.write("note.md", "saved"));

    assert!(svc.flush_on_exit().unwrap().is_some());
    assert_eq!(svc.last_error(), None);

    let broken_ws = TempWs::new("broken-repo");
    let broken = broken_ws.svc();
    assert!(broken.commit("broken", "manual").is_err());
    assert!(broken.last_error().is_some());
}

#[test]
fn auto_commit_message_counts_distinct_paths() {
    let ws = TempWs::new("msg");
    let svc = ws.svc();
    svc.mark_write(ws.0.join("a.md"));
    svc.mark_write(ws.0.join("a.md")); // 重复路径只算一个
    svc.mark_write(ws.0.join("b.md"));

    let msg = svc.create_auto_commit_message();
    assert!(msg.starts_with("定时记录 "), "{msg}");
    assert!(msg.ends_with(" · 2 个变更"), "{msg}");
}

#[test]
fn auto_commit_message_shape_when_empty() {
    let ws = TempWs::new("msg-empty");
    let msg = ws.svc().create_auto_commit_message();
    // 形如 `定时记录 08/28 14:51 · 1 个变更`
    assert!(msg.ends_with(" · 1 个变更"), "{msg}");
    let stamp = &msg["定时记录 ".len()..msg.len() - " · 1 个变更".len()];
    assert_eq!(
        stamp.len(),
        11,
        "时间戳格式应为 MM/DD HH:mm，实得 {stamp:?}"
    );
}

#[test]
fn pending_ops_stage_only_their_paths() {
    let ws = TempWs::new("pending-stage");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let tracked = ws.write("tracked.md", "yes");
    ws.write("untouched.md", "not in queue");

    svc.mark_write(&tracked);
    svc.commit("只提交队列里的", "manual").unwrap();

    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(tree.get_path(Path::new("tracked.md")).is_ok());
    assert!(
        tree.get_path(Path::new("untouched.md")).is_err(),
        "队列外的文件不该被暂存"
    );
}

#[test]
fn commit_clears_pending_queue() {
    let ws = TempWs::new("clear");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    svc.mark_write(ws.write("a.md", "x"));
    svc.commit("x", "manual").unwrap();
    assert_eq!(svc.pending_count(), 0);
}

#[test]
fn delete_op_removes_from_index() {
    let ws = TempWs::new("delete");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    let f = ws.write("gone.md", "bye");
    svc.mark_write(&f);
    svc.commit("加进去", "manual").unwrap();

    fs::remove_file(&f).unwrap();
    svc.mark_change(PendingVersionOperation::delete(&f));
    svc.commit("删掉", "delete").unwrap();

    let repo = Repository::open(paths::git_dir(&ws.0)).unwrap();
    let tree = repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .tree()
        .unwrap();
    assert!(
        tree.get_path(Path::new("gone.md")).is_err(),
        "删除没落到提交里"
    );
}

#[test]
fn history_is_newest_first_and_limited() {
    let ws = TempWs::new("history");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    for i in 0..3 {
        ws.write("n.md", &format!("v{i}"));
        svc.commit(&format!("第{i}次"), "manual").unwrap();
    }

    let all = svc.get_history(100).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].message, "manual: 第2次", "应新→旧");
    assert_eq!(svc.get_history(2).unwrap().len(), 2);
}

#[test]
fn zero_history_limit_means_unlimited_and_external_paths_are_rejected() {
    let ws = TempWs::new("history-unlimited");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    for i in 0..3 {
        ws.write("note.md", &format!("v{i}"));
        svc.commit(&format!("第{i}次"), "manual").unwrap();
    }

    assert_eq!(svc.get_history_filtered(0, None, None).unwrap().len(), 3);
    let external = ws.0.parent().unwrap().join("mapped-note.md");
    let error = svc
        .get_history_filtered(10, Some(&external.to_string_lossy()), None)
        .unwrap_err();
    assert!(error.to_string().contains("独立恢复快照"));
}

#[test]
fn history_on_empty_repo_is_empty_not_error() {
    let ws = TempWs::new("history-empty");
    let svc = ws.svc();
    svc.ensure_repository().unwrap();
    assert!(svc.get_history(10).unwrap().is_empty());
}

#[test]
fn legacy_dot_git_is_reused_instead_of_creating_mochi_git() {
    let ws = TempWs::new("legacy");
    Repository::init(&ws.0).unwrap();
    let svc = ws.svc();

    svc.ensure_repository().unwrap();

    assert!(svc.is_valid());
    assert!(
        !paths::git_dir(&ws.0).exists(),
        "已有 .git 时不该新建 .mochi/git"
    );
}
