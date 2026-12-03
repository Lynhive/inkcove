//! 存储在 `<workspace>/.mochi/sync/state.sqlite3` 中的设备本地同步状态（`DESIGN.md` §4.6），不参与跨设备同步。
//!
//! - `meta`：同步配置（服务端地址、设备信息、保险库标识、游标检查点与偏好项）。
//! - `entries`：当前设备已知各文件的最近一次同步基线版本及当时的本地指纹。
//! - `remote`：已从远端拉取但尚未应用到本地的较新修订。
//! - `conflicts`：引擎通过保留双方版本解决的冲突记录日志。
//!
//! 游标检查点与拉取到的远端修订在 `synchronous=FULL` 下通过同一事务原子提交，确保异常中断后不会漏掉远端变更。
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::merge::MAX_TEXT_MERGE_BYTES;
use crate::objects::{FileId, RevisionData};

const SCHEMA_VERSION: i64 = 2;
const CLEAR_ALL_SQL: &str = "DELETE FROM entries; DELETE FROM remote; DELETE FROM bases;
                           DELETE FROM meta; DELETE FROM conflicts;";

pub fn state_dir(workspace: &Path) -> PathBuf {
    workspace.join(".mochi").join("sync")
}

/// Fingerprint of a local file used to skip hashing unchanged files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    pub mtime_ns: i64,
}

/// Last-synced state of one file or folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub file_id: FileId,
    pub rev: [u8; 32],
    pub data: RevisionData,
    /// Workspace-relative path of the local copy, if this device has one.
    pub path: Option<String>,
    pub fingerprint: Option<Fingerprint>,
    /// Stable OS filesystem object identifier for rename/move detection.
    pub fs_id: Option<String>,
}

/// A pulled remote head that is newer than the entry's base.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub file_id: FileId,
    pub rev: [u8; 32],
    pub data: RevisionData,
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub id: i64,
    pub created_ms: i64,
    pub path: String,
    pub copy_path: String,
    pub reason: String,
}

pub struct State {
    conn: Connection,
}

/// Exclusive right to sync one workspace, so two app windows or processes
/// never run the engine on the same folder at once. Held as an exclusive
/// SQLite transaction on a separate file; the OS releases it if the process dies.
pub struct RunLock {
    _conn: Connection,
}

impl RunLock {
    /// Returns `Ok(None)` if another process or window holds the lock.
    pub fn try_acquire(workspace: &Path) -> Result<Option<Self>> {
        let dir = state_dir(workspace);
        std::fs::create_dir_all(&dir)?;
        let conn = Connection::open(dir.join("run.lock"))?;
        conn.busy_timeout(std::time::Duration::ZERO)?;
        // The default rollback journal makes BEGIN EXCLUSIVE an OS-level file lock.
        match conn.execute_batch("BEGIN EXCLUSIVE") {
            Ok(()) => Ok(Some(Self { _conn: conn })),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

impl State {
    pub fn open(workspace: &Path) -> Result<Self> {
        let dir = state_dir(workspace);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        Self::open_file(&dir.join("state.sqlite3"))
    }

    pub fn open_file(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("cannot open sync state {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        anyhow::ensure!(
            version <= SCHEMA_VERSION,
            "the sync state was written by a newer version of Mochi"
        );
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE IF NOT EXISTS entries(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     data TEXT NOT NULL,
                     path TEXT,
                     size INTEGER,
                     mtime_ns INTEGER,
                     fs_id TEXT);
                 CREATE INDEX IF NOT EXISTS entries_path ON entries(path);
                 CREATE TABLE IF NOT EXISTS remote(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     data TEXT NOT NULL,
                     seq INTEGER NOT NULL);
                 CREATE TABLE IF NOT EXISTS bases(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     zblob BLOB NOT NULL);
                 CREATE TABLE IF NOT EXISTS conflicts(
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     created_ms INTEGER NOT NULL,
                     path TEXT NOT NULL,
                     copy_path TEXT NOT NULL,
                     reason TEXT NOT NULL);
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        } else if version == 1 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE entries ADD COLUMN fs_id TEXT;
                 CREATE TABLE IF NOT EXISTS bases(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     zblob BLOB NOT NULL);
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        Ok(Self { conn })
    }

    // ---- meta ----

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Creates a pending identity without replacing one saved by another connection.
    pub(crate) fn get_or_insert(&mut self, key: &str, value: &str) -> Result<String> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO NOTHING",
            params![key, value],
        )?;
        let saved = tx.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get(0)
        })?;
        tx.commit()?;
        Ok(saved)
    }

    /// Switches accounts and removes pending identities in one durable commit.
    /// A failed commit leaves the previous account and sync progress intact.
    pub(crate) fn finish_enrollment(
        &mut self,
        server_url: &str,
        device_id: &str,
        account_id: &str,
        device_name: &str,
        device_secret: &str,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(CLEAR_ALL_SQL)?;
        for (key, value) in [
            ("server_url", server_url),
            ("device_id", device_id),
            ("account_id", account_id),
            ("device_name", device_name),
            ("device_secret", device_secret),
        ] {
            tx.execute("INSERT INTO meta(key, value) VALUES(?1, ?2)", [key, value])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn get_parsed<T: std::str::FromStr>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.get(key)?.and_then(|value| value.parse().ok()))
    }

    pub fn checkpoint(&self) -> Result<i64> {
        Ok(self.get_parsed("checkpoint")?.unwrap_or(0))
    }

    /// Forgets the vault binding and all per-file state. Local files are not touched.
    pub fn reset_vault(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM entries; DELETE FROM remote; DELETE FROM bases;
             DELETE FROM meta WHERE key IN ('vault_id', 'checkpoint');",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets what was synced (bases, pending remote changes, checkpoint) but
    /// keeps the device and vault. The next run re-reads the whole vault and
    /// treats every local file as new: identical files are adopted, different
    /// ones are kept as conflict copies. Used after a server rollback.
    pub fn reset_progress(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM entries; DELETE FROM remote; DELETE FROM bases;
             DELETE FROM meta WHERE key = 'checkpoint';",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets everything, including the device identity.
    pub fn reset_all(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(CLEAR_ALL_SQL)?;
        tx.commit()?;
        Ok(())
    }

    // ---- entries ----

    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut stmt = self
            .conn
            .prepare("SELECT file_id, rev, data, path, size, mtime_ns, fs_id FROM entries")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, rev, data, path, size, mtime, fs_id) = row?;
            out.push(Entry {
                file_id: parse_file_id(&id)?,
                rev: crate::crypto::from_hex(&rev)?,
                data: serde_json::from_str(&data).context("corrupt sync state entry")?,
                path,
                fingerprint: size.zip(mtime).map(|(size, mtime_ns)| Fingerprint {
                    size: size as u64,
                    mtime_ns,
                }),
                fs_id,
            });
        }
        Ok(out)
    }

    pub fn put_entry(&self, entry: &Entry) -> Result<()> {
        put_entry(&self.conn, entry)
    }

    /// Records a pushed or applied revision and drops any remote row it supersedes.
    pub fn settle(&mut self, entries: &[Entry]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for entry in entries {
            put_entry(&tx, entry)?;
            let id_hex = entry.file_id.hex();
            tx.execute(
                "DELETE FROM remote WHERE file_id = ?1 AND rev = ?2",
                params![id_hex, crate::crypto::hex(&entry.rev)],
            )?;
            if entry.data.deleted || entry.path.is_none() {
                tx.execute("DELETE FROM bases WHERE file_id = ?1", params![id_hex])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ---- compressed merge bases ----

    pub fn put_base(&self, file_id: FileId, rev: &[u8; 32], plain: &[u8]) -> Result<()> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(plain)?;
        let zblob = encoder.finish()?;
        self.conn.execute(
            "INSERT INTO bases(file_id, rev, zblob) VALUES(?1, ?2, ?3)
             ON CONFLICT(file_id) DO UPDATE SET rev = excluded.rev, zblob = excluded.zblob",
            params![file_id.hex(), crate::crypto::hex(rev), zblob],
        )?;
        Ok(())
    }

    pub fn get_base(&self, file_id: FileId, expected_rev: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        let row: Option<(String, Vec<u8>)> = self
            .conn
            .query_row(
                "SELECT rev, zblob FROM bases WHERE file_id = ?1",
                [file_id.hex()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((rev_hex, zblob)) = row else {
            return Ok(None);
        };
        if rev_hex != crate::crypto::hex(expected_rev) {
            return Ok(None);
        }
        let mut out = Vec::new();
        DeflateDecoder::new(zblob.as_slice())
            .take(MAX_TEXT_MERGE_BYTES as u64 + 1)
            .read_to_end(&mut out)
            .context("corrupt compressed merge base")?;
        if out.len() > MAX_TEXT_MERGE_BYTES {
            return Ok(None);
        }
        Ok(Some(out))
    }

    pub fn remove_base(&self, file_id: FileId) -> Result<()> {
        self.conn
            .execute("DELETE FROM bases WHERE file_id = ?1", [file_id.hex()])?;
        Ok(())
    }

    // ---- remote ----

    pub fn remotes(&self) -> Result<Vec<Remote>> {
        let mut stmt = self
            .conn
            .prepare("SELECT file_id, rev, data, seq FROM remote ORDER BY seq")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, rev, data, seq) = row?;
            out.push(Remote {
                file_id: parse_file_id(&id)?,
                rev: crate::crypto::from_hex(&rev)?,
                data: serde_json::from_str(&data).context("corrupt sync state remote")?,
                seq,
            });
        }
        Ok(out)
    }

    /// Stores one pulled page and advances the checkpoint atomically.
    /// Revisions that equal the entry's base (our own commits) are skipped.
    pub fn store_page(&mut self, page: &[Remote], next: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut stored = 0;
        for remote in page {
            let base: Option<String> = tx
                .query_row(
                    "SELECT rev FROM entries WHERE file_id = ?1",
                    [remote.file_id.hex()],
                    |row| row.get(0),
                )
                .optional()?;
            if base.as_deref() == Some(crate::crypto::hex(&remote.rev).as_str()) {
                tx.execute(
                    "DELETE FROM remote WHERE file_id = ?1",
                    [remote.file_id.hex()],
                )?;
                continue;
            }
            tx.execute(
                "INSERT INTO remote(file_id, rev, data, seq) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(file_id) DO UPDATE SET rev = excluded.rev,
                     data = excluded.data, seq = excluded.seq",
                params![
                    remote.file_id.hex(),
                    crate::crypto::hex(&remote.rev),
                    serde_json::to_string(&remote.data)?,
                    remote.seq
                ],
            )?;
            stored += 1;
        }
        tx.execute(
            "INSERT INTO meta(key, value) VALUES('checkpoint', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [next.to_string()],
        )?;
        tx.commit()?;
        Ok(stored)
    }

    // ---- conflicts ----

    pub fn add_conflict(
        &self,
        created_ms: i64,
        path: &str,
        copy_path: &str,
        reason: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO conflicts(created_ms, path, copy_path, reason) VALUES(?1, ?2, ?3, ?4)",
            params![created_ms, path, copy_path, reason],
        )?;
        Ok(())
    }

    pub fn conflicts(&self, limit: usize) -> Result<Vec<Conflict>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, created_ms, path, copy_path, reason FROM conflicts ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok(Conflict {
                id: row.get(0)?,
                created_ms: row.get(1)?,
                path: row.get(2)?,
                copy_path: row.get(3)?,
                reason: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn conflict_by_id(&self, id: i64) -> Result<Option<Conflict>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, created_ms, path, copy_path, reason FROM conflicts WHERE id = ?1",
                [id],
                |row| {
                    Ok(Conflict {
                        id: row.get(0)?,
                        created_ms: row.get(1)?,
                        path: row.get(2)?,
                        copy_path: row.get(3)?,
                        reason: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn dismiss_conflict(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM conflicts WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn put_entry(conn: &Connection, entry: &Entry) -> Result<()> {
    conn.execute(
        "INSERT INTO entries(file_id, rev, data, path, size, mtime_ns, fs_id) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(file_id) DO UPDATE SET rev = excluded.rev, data = excluded.data,
             path = excluded.path, size = excluded.size, mtime_ns = excluded.mtime_ns, fs_id = excluded.fs_id",
        params![
            entry.file_id.hex(),
            crate::crypto::hex(&entry.rev),
            serde_json::to_string(&entry.data)?,
            entry.path,
            entry.fingerprint.map(|f| f.size as i64),
            entry.fingerprint.map(|f| f.mtime_ns),
            entry.fs_id,
        ],
    )?;
    Ok(())
}

fn parse_file_id(text: &str) -> Result<FileId> {
    Ok(FileId(crate::crypto::from_hex(text)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_identity_is_not_replaced() {
        let mut state = State::open_file(Path::new(":memory:")).unwrap();
        let key = "pending_enrollment:token-digest";
        assert_eq!(
            state.get_or_insert(key, "first-identity").unwrap(),
            "first-identity"
        );
        assert_eq!(
            state.get_or_insert(key, "second-identity").unwrap(),
            "first-identity"
        );
        assert_eq!(state.get(key).unwrap().as_deref(), Some("first-identity"));
    }

    #[test]
    fn enrollment_replacement_rolls_back_and_can_be_retried() {
        let mut state = State::open_file(Path::new(":memory:")).unwrap();
        let old_meta = [
            ("server_url", "https://old.example.com"),
            ("device_id", "old-device"),
            ("account_id", "old-account"),
            ("device_name", "Old device"),
            ("device_secret", "old-secret"),
            ("vault_id", "old-vault"),
            ("checkpoint", "7"),
            ("pending_enrollment:token-digest", "pending-secret"),
        ];
        for (key, value) in old_meta {
            state.set(key, value).unwrap();
        }
        let data: RevisionData = serde_json::from_value(serde_json::json!({
            "format": 1, "fileId": "11111111111111111111111111111111",
            "parentId": "00000000000000000000000000000000", "name": "a.md",
            "kind": "file", "authorDevice": "d", "createdMs": 1
        }))
        .unwrap();
        let entry = Entry {
            file_id: data.file_id,
            rev: [1; 32],
            data: data.clone(),
            path: Some("a.md".into()),
            fingerprint: None,
            fs_id: None,
        };
        state.put_entry(&entry).unwrap();
        let remote = Remote {
            file_id: data.file_id,
            rev: [2; 32],
            data,
            seq: 7,
        };
        state.store_page(&[remote.clone()], 7).unwrap();
        state
            .put_base(entry.file_id, &entry.rev, b"old base")
            .unwrap();
        state
            .add_conflict(1, "a.md", "a.conflict.md", "old conflict")
            .unwrap();
        let conflicts = state.conflicts(50).unwrap();
        state
            .conn
            .execute_batch(
                "CREATE TRIGGER reject_device_secret BEFORE INSERT ON meta
             WHEN NEW.key = 'device_secret'
             BEGIN SELECT RAISE(ABORT, 'test enrollment write failure'); END;",
            )
            .unwrap();

        let error = state
            .finish_enrollment(
                "https://new.example.com",
                "new-device",
                "new-account",
                "New device",
                "new-secret",
            )
            .unwrap_err();
        assert!(error.to_string().contains("test enrollment write failure"));
        for (key, value) in old_meta {
            assert_eq!(state.get(key).unwrap().as_deref(), Some(value));
        }
        assert_eq!(state.entries().unwrap(), vec![entry.clone()]);
        assert_eq!(state.remotes().unwrap(), vec![remote]);
        assert_eq!(
            state
                .get_base(entry.file_id, &entry.rev)
                .unwrap()
                .as_deref(),
            Some(&b"old base"[..])
        );
        assert_eq!(state.conflicts(50).unwrap(), conflicts);

        state
            .conn
            .execute_batch("DROP TRIGGER reject_device_secret")
            .unwrap();
        state
            .finish_enrollment(
                "https://new.example.com",
                "new-device",
                "new-account",
                "New device",
                "new-secret",
            )
            .unwrap();
        for (key, value) in [
            ("server_url", "https://new.example.com"),
            ("device_id", "new-device"),
            ("account_id", "new-account"),
            ("device_name", "New device"),
            ("device_secret", "new-secret"),
        ] {
            assert_eq!(state.get(key).unwrap().as_deref(), Some(value));
        }
        let meta_count: i64 = state
            .conn
            .query_row("SELECT COUNT(*) FROM meta", [], |row| row.get(0))
            .unwrap();
        assert_eq!(meta_count, 5);
        assert!(state
            .get("pending_enrollment:token-digest")
            .unwrap()
            .is_none());
        assert!(state.get("vault_id").unwrap().is_none());
        assert_eq!(state.checkpoint().unwrap(), 0);
        assert!(state.entries().unwrap().is_empty());
        assert!(state.remotes().unwrap().is_empty());
        assert!(state.get_base(entry.file_id, &entry.rev).unwrap().is_none());
        assert!(state.conflicts(50).unwrap().is_empty());
    }

    #[test]
    fn only_one_holder_of_the_run_lock() {
        let dir = tempfile::tempdir().unwrap();
        let first = RunLock::try_acquire(dir.path()).unwrap();
        assert!(first.is_some());
        assert!(RunLock::try_acquire(dir.path()).unwrap().is_none());
        drop(first);
        assert!(RunLock::try_acquire(dir.path()).unwrap().is_some());
    }

    #[test]
    fn pages_skip_own_revisions_and_advance_the_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::open(dir.path()).unwrap();
        let data: RevisionData = serde_json::from_value(serde_json::json!({
            "format": 1, "fileId": "11111111111111111111111111111111",
            "parentId": "00000000000000000000000000000000", "name": "a.md",
            "kind": "file", "authorDevice": "d", "createdMs": 1
        }))
        .unwrap();
        let entry = Entry {
            file_id: data.file_id,
            rev: [1; 32],
            data: data.clone(),
            path: Some("a.md".into()),
            fingerprint: None,
            fs_id: None,
        };
        state.put_entry(&entry).unwrap();
        let own = Remote {
            file_id: data.file_id,
            rev: [1; 32],
            data: data.clone(),
            seq: 3,
        };
        assert_eq!(state.store_page(&[own], 3).unwrap(), 0);
        let newer = Remote {
            file_id: data.file_id,
            rev: [2; 32],
            data,
            seq: 4,
        };
        assert_eq!(state.store_page(&[newer], 4).unwrap(), 1);
        assert_eq!(state.checkpoint().unwrap(), 4);
        assert_eq!(state.remotes().unwrap().len(), 1);
        state.reset_progress().unwrap();
        assert_eq!(state.checkpoint().unwrap(), 0);
        assert!(state.entries().unwrap().is_empty() && state.remotes().unwrap().is_empty());
    }

    #[test]
    fn v1_databases_migrate_to_v2_and_store_compressed_bases() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("state.sqlite3");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE entries(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     data TEXT NOT NULL,
                     path TEXT,
                     size INTEGER,
                     mtime_ns INTEGER);
                 CREATE TABLE remote(
                     file_id TEXT PRIMARY KEY,
                     rev TEXT NOT NULL,
                     data TEXT NOT NULL,
                     seq INTEGER NOT NULL);
                 CREATE TABLE conflicts(
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     created_ms INTEGER NOT NULL,
                     path TEXT NOT NULL,
                     copy_path TEXT NOT NULL,
                     reason TEXT NOT NULL);
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let state = State::open_file(&db_path).unwrap();
        let id = FileId::random();
        let rev = [9u8; 32];
        state.put_base(id, &rev, b"# Markdown\nbody\n").unwrap();
        assert_eq!(
            state.get_base(id, &rev).unwrap().as_deref(),
            Some(&b"# Markdown\nbody\n"[..])
        );
        assert!(state.get_base(id, &[8u8; 32]).unwrap().is_none());
        state.remove_base(id).unwrap();
        assert!(state.get_base(id, &rev).unwrap().is_none());
    }
}
