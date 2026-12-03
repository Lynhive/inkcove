use super::*;
use std::sync::Arc;

struct Workspace(crate::test_support::TempWorkspace);
impl Workspace {
    fn new() -> Self {
        let root = crate::test_support::TempWorkspace::new("mochi-document-backup-test-");
        Self(root.canonicalized())
    }
    fn seed(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, source).unwrap();
        path
    }
    fn service(&self) -> DocumentBackupService {
        DocumentBackupService::new(&self.0).unwrap()
    }
}

#[test]
fn continuous_edits_keep_original_versions_and_restore_backs_up_current() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "第一版\r\n");
    let service = workspace.service();
    let first = service
        .replace(&target, "第一版\r\n", "第二版")
        .unwrap()
        .unwrap();
    let second = service
        .replace(&target, "第二版", "第三版")
        .unwrap()
        .unwrap();
    assert_eq!(
        fs::read(&first.backup_path).unwrap(),
        "第一版\r\n".as_bytes()
    );
    assert_eq!(fs::read(&second.backup_path).unwrap(), "第二版".as_bytes());
    assert_eq!(service.read_text(&target, &first.id).unwrap(), "第一版\r\n");
    let before_restore = service.restore(&target, &first.id, "第三版").unwrap();
    assert_eq!(fs::read_to_string(target).unwrap(), "第一版\r\n");
    assert_eq!(
        fs::read_to_string(before_restore.backup_path).unwrap(),
        "第三版"
    );
    assert_eq!(service.list("note.md").unwrap().len(), 3);
}

#[test]
fn backup_only_does_not_change_document_and_noop_does_not_create_history() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "original");
    let service = workspace.service();
    assert!(service
        .replace(&target, "original", "original")
        .unwrap()
        .is_none());
    assert!(service.list(&target).unwrap().is_empty());
    let snapshot = service.backup(&target, "original").unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "original");
    assert_eq!(
        fs::read_to_string(snapshot.backup_path).unwrap(),
        "original"
    );
}

#[test]
fn failed_backup_or_stale_source_never_changes_original() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "original");
    fs::write(workspace.0.join(".mochi"), "not a directory").unwrap();
    assert!(workspace
        .service()
        .replace(&target, "original", "replacement")
        .is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "original");
    fs::remove_file(workspace.0.join(".mochi")).unwrap();
    assert!(workspace
        .service()
        .replace(&target, "outdated", "replacement")
        .is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "original");
}

#[test]
fn parallel_instances_allow_only_one_commit_from_the_same_source() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "original");
    let root = Arc::new(workspace.0.clone());
    let handles: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|replacement| {
            let root = Arc::clone(&root);
            let target = target.clone();
            std::thread::spawn(move || {
                DocumentBackupService::new(root.as_ref())
                    .unwrap()
                    .replace(target, "original", replacement)
                    .is_ok()
            })
        })
        .collect();
    assert_eq!(
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|succeeded| *succeeded)
            .count(),
        1
    );
    assert_eq!(workspace.service().list(target).unwrap().len(), 1);
}

#[test]
fn application_save_during_preparation_is_kept_and_ai_commit_is_rejected() {
    use std::sync::mpsc;
    use std::time::Duration;
    struct PausedReplacement {
        source: Cursor<Vec<u8>>,
        prepared: Option<mpsc::Sender<()>>,
        resume: mpsc::Receiver<()>,
    }
    impl Read for PausedReplacement {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let length = self.source.read(buffer)?;
            if length == 0 {
                if let Some(prepared) = self.prepared.take() {
                    prepared.send(()).unwrap();
                    self.resume.recv().unwrap();
                }
            }
            Ok(length)
        }
    }
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "original");
    let other = workspace.seed("other.md", "other");
    let service = workspace.service();
    let original_backup = service.backup(&target, "original").unwrap();
    let gate = crate::files::file_commit_gate(&target).unwrap();
    let same_gate = crate::files::file_commit_gate(&workspace.0.join(".").join("note.md")).unwrap();
    assert!(Arc::ptr_eq(&gate, &same_gate));
    assert!(!Arc::ptr_eq(
        &gate,
        &crate::files::file_commit_gate(&other).unwrap()
    ));
    let (prepared_tx, prepared_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let worker_target = target.clone();
    let worker = std::thread::spawn(move || {
        service.commit(
            &worker_target,
            b"original",
            PausedReplacement {
                source: Cursor::new(b"AI replacement".to_vec()),
                prepared: Some(prepared_tx),
                resume: resume_rx,
            },
            None,
        )
    });
    prepared_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    crate::files::FileService::new()
        .write_file_safe(&target, "useredit")
        .unwrap();
    resume_tx.send(()).unwrap();
    let error = worker.join().unwrap().unwrap_err();
    assert!(error.to_string().contains("已被修改"), "{error}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "useredit");
    assert_eq!(
        fs::read_to_string(original_backup.backup_path).unwrap(),
        "original"
    );
    assert!(!fs::read_dir(&workspace.0).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".ai-edit-")
    }));
}

#[test]
fn versions_and_disk_budget_are_bounded_without_skipping_backup() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "0000");
    let service = DocumentBackupService::with_limits(
        &workspace.0,
        DocumentBackupLimits {
            max_versions_per_document: 2,
            max_total_snapshots: 10,
            max_total_bytes: 8,
        },
    )
    .unwrap();
    service.replace(&target, "0000", "1111").unwrap();
    service.replace(&target, "1111", "2222").unwrap();
    service.replace(&target, "2222", "3333").unwrap();
    let records = service.list(&target).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records.iter().map(|record| record.bytes).sum::<u64>(), 8);
    assert!(records
        .iter()
        .any(|record| fs::read_to_string(&record.backup_path).unwrap() == "2222"));
    let other = workspace.seed("other.md", "xxxx");
    // Older history can go, but each document's newest backup is protected.
    service.replace(&other, "xxxx", "yyyy").unwrap();
    assert!(service.replace(&target, "3333", "4444").is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "3333");
}

#[test]
fn large_documents_are_streamed_and_oversized_documents_are_rejected() {
    struct LimitedChunks {
        left: u64,
        largest_request: usize,
    }
    impl Read for LimitedChunks {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.largest_request = self.largest_request.max(buffer.len());
            let bytes = self.left.min(buffer.len() as u64) as usize;
            buffer[..bytes].fill(b'x');
            self.left -= bytes as u64;
            Ok(bytes)
        }
    }
    let mut input = LimitedChunks {
        left: 32 * 1024 * 1024,
        largest_request: 0,
    };
    let (size, _) = copy_hash(&mut input, &mut std::io::sink(), 32 * 1024 * 1024).unwrap();
    assert_eq!(size, 32 * 1024 * 1024);
    assert_eq!(input.largest_request, BUFFER_BYTES);
    let workspace = Workspace::new();
    let source = "x".repeat(1024 * 1024);
    let target = workspace.seed("large.md", &source);
    let service = DocumentBackupService::with_limits(
        &workspace.0,
        DocumentBackupLimits {
            max_total_bytes: 32,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(service.replace(&target, &source, "short").is_err());
    assert_eq!(fs::metadata(target).unwrap().len(), source.len() as u64);
}

#[test]
fn restore_rejects_wrong_document_and_tampered_bytes() {
    let workspace = Workspace::new();
    let target = workspace.seed("note.md", "old");
    let other = workspace.seed("other.md", "other");
    let service = workspace.service();
    let snapshot = service.replace(&target, "old", "new").unwrap().unwrap();
    assert!(service.restore(&other, &snapshot.id, "other").is_err());
    assert!(service.read_text(&other, &snapshot.id).is_err());
    fs::write(&snapshot.backup_path, "bad").unwrap();
    assert!(service.read_text(&target, &snapshot.id).is_err());
    assert!(service.restore(&target, &snapshot.id, "new").is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "new");
}

#[test]
fn paths_outside_workspace_and_parent_traversal_are_rejected() {
    let workspace = Workspace::new();
    let outside = Workspace::new();
    let target = outside.seed("outside.md", "original");
    let service = workspace.service();
    assert!(service.replace(&target, "original", "replacement").is_err());
    assert!(service
        .replace("../outside.md", "original", "replacement")
        .is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "original");
}

#[cfg(unix)]
#[test]
fn symlink_document_and_backup_directory_are_rejected() {
    let workspace = Workspace::new();
    let outside = Workspace::new();
    let target = outside.seed("outside.md", "original");
    std::os::unix::fs::symlink(&target, workspace.0.join("linked.md")).unwrap();
    assert!(workspace
        .service()
        .replace("linked.md", "original", "replacement")
        .is_err());
    fs::create_dir(workspace.0.join(".mochi")).unwrap();
    std::os::unix::fs::symlink(&outside.0, workspace.0.join(".mochi").join(STORE)).unwrap();
    let local = workspace.seed("local.md", "original");
    assert!(workspace
        .service()
        .replace(local, "original", "replacement")
        .is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "original");
}
