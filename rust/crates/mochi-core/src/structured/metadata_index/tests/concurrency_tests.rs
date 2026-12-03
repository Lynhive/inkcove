use std::fmt::Debug;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;

use rusqlite::Connection;

use super::{MetadataIndexService, TempWs};
use crate::watcher::{WatchChangeType, WatchEvent};

/// Hold the real index.db write lock on another connection. The operation must remain pending
/// while the lock is held, then finish successfully once this connection commits.
fn waits_for_writer<T>(
    ws: &TempWs,
    service: MetadataIndexService,
    operation: impl FnOnce(Arc<MetadataIndexService>) -> anyhow::Result<T> + Send + 'static,
) -> T
where
    T: Debug + Send + 'static,
{
    let service = Arc::new(service);
    let database = ws.0.join(".mochi").join("index.db");
    let blocker = Connection::open(database).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE;").unwrap();

    let (started_tx, started_rx) = mpsc::sync_channel(0);
    let (result_tx, result_rx) = mpsc::sync_channel(1);
    let worker_service = Arc::clone(&service);
    let worker = thread::spawn(move || {
        let _ = started_tx.send(());
        let _ = result_tx.send(operation(worker_service));
    });

    started_rx.recv().unwrap();
    let completed_while_locked = result_rx.recv_timeout(Duration::from_millis(150)).ok();
    let returned_while_locked = completed_while_locked.is_some();

    blocker.execute_batch("COMMIT;").unwrap();
    let result = completed_while_locked
        .or_else(|| result_rx.recv_timeout(Duration::from_secs(5)).ok())
        .expect("index operation worker ended without a result");
    worker.join().unwrap();
    assert!(
        !returned_while_locked,
        "operation returned while an independent connection held the SQLite write lock: {result:?}"
    );
    result.expect("operation should succeed after the independent writer commits")
}

fn assert_database_is_healthy(ws: &TempWs) {
    let database = ws.0.join(".mochi").join("index.db");
    let conn = Connection::open(database).unwrap();
    let result: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(result, "ok");
}

#[test]
fn closing_index_cancels_an_inflight_scan_before_releasing_database_handles() {
    let ws = TempWs::new("close-active-index");
    ws.write("note.md", "pending index body");
    let service = Arc::new(ws.svc());
    let (entered, entered_rx) = mpsc::sync_channel(0);
    let (release, release_rx) = mpsc::sync_channel(0);
    let worker_service = Arc::clone(&service);
    let worker = thread::spawn(move || {
        worker_service.run_full_index_with_progress(|progress| {
            if progress.processed == 0 {
                entered.send(()).unwrap();
                release_rx.recv().unwrap();
            }
        })
    });
    entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    service.cancel_full_index();
    release.send(()).unwrap();
    service.close();
    let error = worker.join().unwrap().unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(service.quick_open_files().is_err());
    assert_database_is_healthy(&ws);
}

#[test]
fn watcher_upsert_and_delete_wait_for_another_writer() {
    let ws = TempWs::new("concurrent-watcher");
    let removed = ws.write("remove.md", "stale watcher entry");
    let target = ws.write("target.md", "# Target");
    let service = ws.svc();
    service.run_full_index().unwrap();

    let upserted = ws.write("upsert.md", "# Fresh entry\n[[target]]");
    let events = [
        WatchEvent::new(WatchChangeType::Add, upserted.clone()),
        WatchEvent::new(WatchChangeType::Unlink, removed.clone()),
    ];
    let changed = waits_for_writer(&ws, service, move |service| {
        service.apply_file_events(&events)
    });

    assert_eq!(changed, 2);
    let service = ws.svc();
    let mut files: Vec<String> = service
        .list_indexed_files()
        .into_iter()
        .map(|candidate| candidate.rel_path)
        .collect();
    files.sort();
    assert_eq!(files, ["target.md", "upsert.md"]);
    let backlinks = service.get_backlinks(target).unwrap();
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].source_path, upserted);
    assert_database_is_healthy(&ws);
}

#[test]
fn full_index_waits_for_another_writer_and_commits_updated_content() {
    let ws = TempWs::new("concurrent-full-index");
    let changed = ws.write("changed.md", "old full-index text");
    let service = ws.svc();
    service.run_full_index().unwrap();

    std::fs::write(&changed, "fresh full-index text").unwrap();
    let added = ws.write("added.md", "added full-index entry");
    let indexed = waits_for_writer(&ws, service, |service| service.run_full_index());

    assert_eq!(indexed, 2);
    let service = ws.svc();
    assert!(service
        .find_fts_candidates(&["old".into()], 10)
        .unwrap()
        .is_empty());
    assert_eq!(
        service
            .find_fts_candidates(&["fresh".into()], 10)
            .unwrap()
            .len(),
        1
    );
    assert!(service
        .list_indexed_files()
        .iter()
        .any(|candidate| candidate.rel_path == "added.md"));
    assert!(added.exists());
    assert_database_is_healthy(&ws);
}

#[test]
fn remove_from_index_waits_for_another_writer_and_clears_inbound_links() {
    let ws = TempWs::new("concurrent-remove");
    let target = ws.write("target.md", "target body");
    ws.write("source.md", "[[target]]");
    let service = ws.svc();
    service.run_full_index().unwrap();

    let removed = waits_for_writer(&ws, service, move |service| {
        service.remove_from_index(target)
    });

    assert!(removed);
    let service = ws.svc();
    assert!(service
        .list_indexed_files()
        .iter()
        .all(|candidate| { candidate.rel_path != "target.md" }));
    assert_eq!(service.get_outgoing_links("source.md").unwrap().len(), 1);
    assert!(service.get_outgoing_links("source.md").unwrap()[0]
        .target_path
        .is_none());
    assert_database_is_healthy(&ws);
}

#[test]
fn resolve_links_waits_for_another_writer_and_restores_the_relation() {
    let ws = TempWs::new("concurrent-resolve-links");
    let target = ws.write("target.md", "# Target");
    ws.write("source.md", "[[target]]");
    let service = ws.svc();
    service.run_full_index().unwrap();
    {
        let slot = service.lock();
        slot.as_ref()
            .unwrap()
            .execute("UPDATE links SET target_id = NULL", [])
            .unwrap();
    }

    waits_for_writer(&ws, service, |service| service.resolve_links());

    let service = ws.svc();
    let backlinks = service.get_backlinks(target).unwrap();
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].source_path, ws.0.join("source.md"));
    assert_database_is_healthy(&ws);
}

#[test]
fn watcher_change_reindexes_mcb_content_after_waiting_for_another_writer() {
    let ws = TempWs::new("concurrent-watcher-mcb");
    let base = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/base-v1.mcb"
    ));
    let path = ws.write("table.mcb", base);
    let service = ws.svc();
    service.run_full_index().unwrap();

    let changed_content = base.replace("\"name\": \"Alpha\"", "\"name\": \"Gamma\"");
    assert_ne!(
        changed_content, base,
        "fixture should contain the Alpha record"
    );
    std::fs::write(&path, changed_content).unwrap();
    let event = WatchEvent::new(WatchChangeType::Change, path);
    let changed = waits_for_writer(&ws, service, move |service| {
        service.apply_file_events(&[event])
    });

    assert_eq!(changed, 1);
    let service = ws.svc();
    assert_eq!(
        service
            .find_fts_candidates(&["Gamma".into()], 10)
            .unwrap()
            .len(),
        1
    );
    assert_database_is_healthy(&ws);
}
