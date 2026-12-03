//! 面向文本文件的本地内容寻址恢复快照。
//!
//! 快照存储在 `.mochi/recovery.sqlite3` 中：按 SHA-256 摘要存储压缩后的数据块，
//! 并在独立表中记录路径、时间与触发原因元数据。路径在此仅作为标识键使用，恢复快照时从不直接打开数据库内记录的路径。

use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, ensure, Context, Result};
use flate2::read::GzDecoder;
use flate2::{Compression, GzBuilder};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use sha2::{Digest, Sha256};

const DATABASE_DIRECTORY: &str = ".mochi";
const DATABASE_FILE: &str = "recovery.sqlite3";
const SCHEMA_VERSION: i64 = 1;
const MILLIS_PER_DAY: u64 = 24 * 60 * 60 * 1_000;

/// Runtime and persisted retention limits for recovery snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySettings {
    /// Whether normal snapshots are enabled. Before-restore backups remain
    /// available while disabled because they protect an explicit recovery.
    pub enabled: bool,
    /// Number of days to retain history, in addition to the newest snapshot
    /// for each file.
    pub retention_days: u32,
    /// Maximum snapshots retained for one path. Zero means unlimited.
    pub max_snapshots_per_file: usize,
    /// Maximum UTF-8 bytes in one snapshot. Zero means unlimited.
    pub max_file_size_bytes: u64,
    /// Minimum spacing between periodic snapshots for one path.
    pub interval_seconds: u64,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            retention_days: 30,
            max_snapshots_per_file: 200,
            max_file_size_bytes: 16 * 1024 * 1024,
            interval_seconds: 60,
        }
    }
}

/// Why a snapshot was created. Non-periodic reasons bypass the interval
/// limit; all reasons still avoid storing an identical latest version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryReason {
    Periodic,
    BeforeSave,
    AfterSave,
    SaveFailed,
    BeforeRestore,
    Baseline,
    Manual,
}

impl RecoveryReason {
    fn code(self) -> &'static str {
        match self {
            Self::Periodic => "periodic",
            Self::BeforeSave => "before_save",
            Self::AfterSave => "after_save",
            Self::SaveFailed => "save_failed",
            Self::BeforeRestore => "before_restore",
            Self::Baseline => "baseline",
            Self::Manual => "manual",
        }
    }

    fn from_code(code: &str) -> Result<Self> {
        match code {
            "periodic" => Ok(Self::Periodic),
            "before_save" => Ok(Self::BeforeSave),
            "after_save" => Ok(Self::AfterSave),
            "save_failed" => Ok(Self::SaveFailed),
            "before_restore" => Ok(Self::BeforeRestore),
            "baseline" => Ok(Self::Baseline),
            "manual" => Ok(Self::Manual),
            _ => bail!("unknown recovery reason in database: {code}"),
        }
    }

    /// Short user-facing reason label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Periodic => mochi_i18n::text("core.recovery.reason.periodic"),
            Self::BeforeSave => mochi_i18n::text("core.recovery.reason.before_save"),
            Self::AfterSave => mochi_i18n::text("core.recovery.reason.after_save"),
            Self::SaveFailed => mochi_i18n::text("core.recovery.reason.save_failed"),
            Self::BeforeRestore => mochi_i18n::text("core.recovery.reason.before_restore"),
            Self::Baseline => mochi_i18n::text("core.recovery.reason.baseline"),
            Self::Manual => mochi_i18n::text("core.recovery.reason.manual"),
        }
    }
}

impl std::fmt::Display for RecoveryReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

/// Metadata for one saved version. `path` is workspace-relative for files
/// inside the workspace and absolute for externally mapped files.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySnapshot {
    pub id: i64,
    pub path: String,
    pub timestamp_ms: i64,
    pub reason: RecoveryReason,
    pub bytes: u64,
    pub content_hash: String,
}

/// Counts returned by the public retention cleanup operation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCleanupReport {
    pub expired_removed: u64,
    pub excess_removed: u64,
    pub blobs_removed: u64,
}

/// Synchronous SQLite-backed recovery store. The connection is protected by a
/// mutex so a service can be shared between UI and background readers.
pub struct RecoveryService {
    root: PathBuf,
    database_path: PathBuf,
    connection: Mutex<Connection>,
    settings: RwLock<RecoverySettings>,
}

impl RecoveryService {
    /// Open or create the recovery database under `root/.mochi`.
    ///
    /// This initializes storage only. The caller decides when to capture an
    /// opened-file baseline so it can use the exact text loaded by the editor.
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        fs::create_dir_all(root)
            .with_context(|| format!("create workspace directory {}", root.display()))?;
        let root = root
            .canonicalize()
            .with_context(|| format!("resolve workspace directory {}", root.display()))?;
        let database_directory = root.join(DATABASE_DIRECTORY);
        fs::create_dir_all(&database_directory).with_context(|| {
            format!(
                "create recovery database directory {}",
                database_directory.display()
            )
        })?;
        let database_path = database_directory.join(DATABASE_FILE);
        let mut connection = Connection::open(&database_path)
            .with_context(|| format!("open recovery database {}", database_path.display()))?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        initialize_schema(&mut connection)
            .with_context(|| format!("initialize recovery database {}", database_path.display()))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let settings = load_settings(&connection)?;

        Ok(Self {
            root,
            database_path,
            connection: Mutex::new(connection),
            settings: RwLock::new(settings),
        })
    }

    /// Path to the SQLite database, useful for diagnostics and backup tools.
    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    /// Current runtime settings.
    pub fn settings(&self) -> RecoverySettings {
        *self
            .settings
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Persist settings and apply retention cleanup atomically.
    pub fn set_settings(&self, settings: RecoverySettings) -> Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        persist_settings(&tx, settings)?;
        cleanup_in_transaction(&tx, settings)?;
        tx.commit()?;
        self.update_settings_cache(settings);
        Ok(())
    }

    /// Capture text for a path. Periodic captures obey `interval_seconds`;
    /// the other reasons are immediate, subject to enablement, size, and
    /// identical-content deduplication. `Ok(None)` means a configured policy
    /// skipped this capture.
    pub fn capture(
        &self,
        path: impl AsRef<Path>,
        text: &str,
        reason: RecoveryReason,
    ) -> Result<Option<RecoverySnapshot>> {
        let identity = path_identity(&self.root, path.as_ref())?;
        let text_size = text.len() as u64;
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let settings = load_settings(&tx)?;
        self.update_settings_cache(settings);
        if !settings.enabled && reason != RecoveryReason::BeforeRestore {
            return Ok(None);
        }
        if settings.max_file_size_bytes > 0 && text_size > settings.max_file_size_bytes {
            if reason == RecoveryReason::BeforeRestore {
                bail!(
                    "recovery-before-restore text exceeds the configured size limit ({} > {})",
                    text_size,
                    settings.max_file_size_bytes
                );
            }
            return Ok(None);
        }
        let timestamp_ms = utc_timestamp_ms()?;
        let content_hash = sha256_hex(text.as_bytes());
        let raw_size =
            i64::try_from(text.len()).context("recovery text is too large for SQLite")?;

        let latest = latest_snapshot_for_key(&tx, &identity.key)?;
        // Unsaved-buffer snapshots can sit after the last disk baseline. Repeated
        // failed saves must not alternate identical disk/buffer rows and evict
        // useful older history. Compare BeforeSave with the last observed disk
        // state as well as the latest snapshot; successful saves establish a new
        // disk baseline so a real A -> B -> A sequence is still recorded.
        let disk_baseline = if reason == RecoveryReason::BeforeSave {
            tx.query_row(
                "SELECT id, path, timestamp_ms, reason, raw_size, content_hash
                 FROM recovery_snapshots WHERE path_key = ?1
                 AND reason IN ('before_save', 'after_save', 'baseline')
                 ORDER BY timestamp_ms DESC, id DESC LIMIT 1",
                [&identity.key],
                snapshot_from_row,
            )
            .optional()?
            .map(validate_snapshot_row)
            .transpose()?
        } else {
            None
        };
        if let Some(latest) = latest
            .as_ref()
            .filter(|snapshot| snapshot.content_hash == content_hash)
            .or_else(|| {
                disk_baseline
                    .as_ref()
                    .filter(|snapshot| snapshot.content_hash == content_hash)
            })
        {
            let (compressed, stored_size): (Vec<u8>, i64) = tx.query_row(
                "SELECT compressed, raw_size FROM recovery_blobs WHERE content_hash = ?1",
                [&content_hash],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            ensure!(
                u64::try_from(stored_size).ok() == Some(latest.bytes),
                "recovery blob size does not match its snapshot metadata"
            );
            decode_and_validate(&compressed, stored_size, &content_hash)
                .context("validate duplicate recovery snapshot")?;
            // Restoring can insert several backups and prune old rows between
            // them. Give every safety backup a fresh timestamp even when its
            // blob already exists, so an expired duplicate cannot disappear.
            // Likewise refresh a disk baseline nearing expiry before a save
            // overwrites it. Ordinary unchanged saves still deduplicate.
            let baseline_needs_refresh = reason == RecoveryReason::BeforeSave
                && timestamp_ms.saturating_sub(latest.timestamp_ms).max(0) as u64
                    >= u64::from(settings.retention_days).saturating_mul(MILLIS_PER_DAY) / 2;
            if reason != RecoveryReason::BeforeRestore && !baseline_needs_refresh {
                return Ok(None);
            }
        }
        if reason == RecoveryReason::Periodic {
            if let Some(latest) = latest {
                let interval_ms = settings.interval_seconds.saturating_mul(1_000);
                let elapsed = timestamp_ms.saturating_sub(latest.timestamp_ms).max(0) as u64;
                if elapsed < interval_ms {
                    return Ok(None);
                }
            }
        }

        let compressed = compress(text.as_bytes())?;
        tx.execute(
            "INSERT OR IGNORE INTO recovery_blobs(content_hash, compressed, raw_size) VALUES (?1, ?2, ?3)",
            params![content_hash, compressed, raw_size],
        )?;
        let (stored_compressed, stored_size): (Vec<u8>, i64) = tx.query_row(
            "SELECT compressed, raw_size FROM recovery_blobs WHERE content_hash = ?1",
            [&content_hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            stored_size == raw_size,
            "recovery blob size does not match its content hash"
        );
        decode_and_validate(&stored_compressed, stored_size, &content_hash)
            .context("validate existing recovery blob")?;
        tx.execute(
            "INSERT INTO recovery_snapshots(path_key, path, timestamp_ms, reason, raw_size, content_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                identity.key,
                identity.display,
                timestamp_ms,
                reason.code(),
                raw_size,
                content_hash
            ],
        )?;
        let snapshot = RecoverySnapshot {
            id: tx.last_insert_rowid(),
            path: identity.display,
            timestamp_ms,
            reason,
            bytes: text_size,
            content_hash,
        };
        cleanup_path_in_transaction(&tx, &identity.key, settings)?;
        tx.commit()?;
        Ok(Some(snapshot))
    }

    /// List a path's snapshots from newest to oldest.
    pub fn history(&self, path: impl AsRef<Path>, limit: usize) -> Result<Vec<RecoverySnapshot>> {
        let identity = path_identity(&self.root, path.as_ref())?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let connection = self.connection()?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = connection.prepare(
            "SELECT id, path, timestamp_ms, reason, raw_size, content_hash
             FROM recovery_snapshots WHERE path_key = ?1
             ORDER BY timestamp_ms DESC, id DESC LIMIT ?2",
        )?;
        let snapshots = statement
            .query_map(params![identity.key, limit], snapshot_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        snapshots.into_iter().map(validate_snapshot_row).collect()
    }

    /// List snapshots across all documents from newest to oldest.
    pub fn list_all(&self, limit: usize) -> Result<Vec<RecoverySnapshot>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let connection = self.connection()?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = connection.prepare(
            "SELECT id, path, timestamp_ms, reason, raw_size, content_hash
             FROM recovery_snapshots
             ORDER BY timestamp_ms DESC, id DESC LIMIT ?1",
        )?;
        let snapshots = statement
            .query_map([limit], snapshot_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        snapshots.into_iter().map(validate_snapshot_row).collect()
    }

    /// Resolve a stored snapshot path (`"workspace:<rel>"`, `"external:<abs>"`, or display path)
    /// back into a concrete filesystem path.
    pub fn resolve_snapshot_path(&self, stored_path: &str) -> Option<PathBuf> {
        let trimmed = stored_path.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(rel) = trimmed.strip_prefix("workspace:") {
            let rel = rel.trim_start_matches('/');
            if rel.is_empty() || rel == "." {
                return Some(self.root.clone());
            }
            let rel_path = Path::new(rel);
            if rel_path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                return None;
            }
            return Some(self.root.join(rel_path));
        }
        if let Some(abs) = trimmed.strip_prefix("external:") {
            if abs.is_empty() {
                return None;
            }
            let abs_path = PathBuf::from(abs);
            if abs_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return None;
            }
            return Some(abs_path);
        }
        if trimmed == "." {
            return Some(self.root.clone());
        }
        let candidate = PathBuf::from(trimmed);
        if candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return None;
        }
        if candidate.is_absolute() {
            Some(candidate)
        } else {
            Some(self.root.join(candidate))
        }
    }

    /// Find snapshot metadata by id, for validating a history selection.
    pub fn snapshot(&self, id: i64) -> Result<Option<RecoverySnapshot>> {
        let connection = self.connection()?;
        let snapshot = connection
            .query_row(
                "SELECT id, path, timestamp_ms, reason, raw_size, content_hash
                 FROM recovery_snapshots WHERE id = ?1",
                [id],
                snapshot_from_row,
            )
            .optional()?;
        snapshot.map(validate_snapshot_row).transpose()
    }

    /// Check whether a snapshot id belongs to the given native path, using
    /// this service's workspace-relative and external-path identity rules.
    pub fn snapshot_matches_path(&self, id: i64, path: impl AsRef<Path>) -> Result<bool> {
        let identity = path_identity(&self.root, path.as_ref())?;
        let connection = self.connection()?;
        let stored_key = connection
            .query_row(
                "SELECT path_key FROM recovery_snapshots WHERE id = ?1",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(stored_key.as_deref() == Some(identity.key.as_str()))
    }

    /// Read and validate a snapshot's decompressed text and content hash.
    pub fn read_text(&self, id: i64) -> Result<String> {
        let connection = self.connection()?;
        let (compressed, raw_size, content_hash): (Vec<u8>, i64, String) = connection
            .query_row(
                "SELECT b.compressed, s.raw_size, s.content_hash
                 FROM recovery_snapshots s
                 JOIN recovery_blobs b ON b.content_hash = s.content_hash
                 WHERE s.id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| anyhow!("recovery snapshot {id} does not exist or has no blob"))?;
        decode_and_validate(&compressed, raw_size, &content_hash)
            .with_context(|| format!("read recovery snapshot {id}"))
    }

    /// Remove one snapshot and collect its blob if no snapshot references it.
    pub fn remove(&self, id: i64) -> Result<bool> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = tx.execute("DELETE FROM recovery_snapshots WHERE id = ?1", [id])? > 0;
        collect_orphan_blobs(&tx)?;
        tx.commit()?;
        Ok(removed)
    }

    /// Move all history for `old_path` to `new_path`, for example after a
    /// rename. If the destination already has history, both histories merge.
    pub fn remap_path(&self, old_path: impl AsRef<Path>, new_path: impl AsRef<Path>) -> Result<()> {
        let old = path_identity(&self.root, old_path.as_ref())?;
        let new = path_identity(&self.root, new_path.as_ref())?;
        if old.key == new.key {
            let old_lexical = lexical_path_identity(&self.root, old_path.as_ref())?;
            let new_lexical = lexical_path_identity(&self.root, new_path.as_ref())?;
            if old_lexical.key != old.key
                || new_lexical.key != new.key
                || old_lexical.display == new_lexical.display
            {
                return Ok(());
            }

            // A case-only rename has the same identity key on Windows. Keep
            // every snapshot and blob in place; only refresh the display path
            // so history shows the spelling reported by the rename event.
            let mut connection = self.connection()?;
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing_paths = {
                let mut statement =
                    tx.prepare("SELECT DISTINCT path_key, path FROM recovery_snapshots")?;
                let rows = statement.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (path_key, display_path) in existing_paths {
                if relative_key_suffix(&old.key, &path_key).is_none() {
                    continue;
                }
                let Some(display_suffix) =
                    relative_display_suffix(&old_lexical.display, &display_path)
                else {
                    continue;
                };
                let remapped_display = join_display_suffix(&new_lexical.display, &display_suffix);
                if remapped_display != display_path {
                    tx.execute(
                        "UPDATE recovery_snapshots SET path = ?1 WHERE path_key = ?2 AND path = ?3",
                        params![remapped_display, path_key, display_path],
                    )?;
                }
            }
            tx.commit()?;
            return Ok(());
        }
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let settings = load_settings(&tx)?;
        self.update_settings_cache(settings);
        let existing_paths = {
            let mut statement =
                tx.prepare("SELECT DISTINCT path_key, path FROM recovery_snapshots")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (path_key, display_path) in existing_paths {
            let Some(key_suffix) = relative_key_suffix(&old.key, &path_key) else {
                continue;
            };
            let Some(display_suffix) = relative_display_suffix(&old.display, &display_path) else {
                bail!("cannot remap recovery path metadata {display_path:?}");
            };
            let remapped_key = join_key_suffix(&new.key, &key_suffix);
            let remapped_display = join_display_suffix(&new.display, &display_suffix);
            tx.execute(
                "UPDATE recovery_snapshots SET path_key = ?1, path = ?2 WHERE path_key = ?3 AND path = ?4",
                params![remapped_key, remapped_display, path_key, display_path],
            )?;
        }
        cleanup_in_transaction(&tx, settings)?;
        tx.commit()?;
        Ok(())
    }

    /// Apply retention and remove unreferenced compressed blobs.
    pub fn cleanup(&self) -> Result<RecoveryCleanupReport> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let settings = load_settings(&tx)?;
        self.update_settings_cache(settings);
        let report = cleanup_in_transaction(&tx, settings)?;
        tx.commit()?;
        Ok(report)
    }

    fn update_settings_cache(&self, settings: RecoverySettings) {
        *self
            .settings
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = settings;
    }

    fn connection(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| anyhow!("recovery database lock is poisoned"))
    }
}

#[derive(Debug)]
struct PathIdentity {
    key: String,
    display: String,
}

fn path_identity(root: &Path, path: &Path) -> Result<PathIdentity> {
    ensure!(!path.as_os_str().is_empty(), "recovery path is empty");
    if !path.is_absolute() {
        validate_relative_path(path)?;
    }

    let absolute = if path.is_absolute() {
        lexical_absolute(path)
    } else {
        lexical_absolute(&root.join(path))
    };
    let absolute = resolve_existing_ancestor(&absolute)?;

    let root_components = path_components(root);
    let absolute_components = path_components(&absolute);
    let root_key = root_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();
    let absolute_key = absolute_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();

    if absolute_key.starts_with(&root_key) {
        let relative = &absolute_components[root_components.len()..];
        let display = if relative.is_empty() {
            ".".to_owned()
        } else {
            relative.join("/")
        };
        let key_path = relative
            .iter()
            .map(|component| comparison_component(component))
            .collect::<Vec<_>>()
            .join("/");
        Ok(PathIdentity {
            key: format!("workspace:{key_path}"),
            display,
        })
    } else {
        let display = path_to_string(&absolute);
        let key = comparison_component(&display);
        Ok(PathIdentity {
            key: format!("external:{key}"),
            display,
        })
    }
}

/// Keep the caller's lexical spelling while deriving an identity key. Rename
/// events use this only to update display paths when canonical identity stays
/// equal (for example, a case-only rename on Windows).
fn lexical_path_identity(root: &Path, path: &Path) -> Result<PathIdentity> {
    ensure!(!path.as_os_str().is_empty(), "recovery path is empty");
    if !path.is_absolute() {
        validate_relative_path(path)?;
    }
    let absolute = if path.is_absolute() {
        lexical_absolute(path)
    } else {
        lexical_absolute(&root.join(path))
    };

    let root_components = path_components(root);
    let absolute_components = path_components(&absolute);
    let root_key = root_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();
    let absolute_key = absolute_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();

    if absolute_key.starts_with(&root_key) {
        let relative = &absolute_components[root_components.len()..];
        let display = if relative.is_empty() {
            ".".to_owned()
        } else {
            relative.join("/")
        };
        let key_path = relative
            .iter()
            .map(|component| comparison_component(component))
            .collect::<Vec<_>>()
            .join("/");
        Ok(PathIdentity {
            key: format!("workspace:{key_path}"),
            display,
        })
    } else {
        let display = path_to_string(&absolute);
        let key = comparison_component(&display);
        Ok(PathIdentity {
            key: format!("external:{key}"),
            display,
        })
    }
}

fn validate_relative_path(path: &Path) -> Result<()> {
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => {
                ensure!(depth > 0, "relative recovery path escapes the workspace");
                depth -= 1;
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => {
                bail!("invalid absolute component in relative recovery path")
            }
        }
    }
    Ok(())
}

fn lexical_absolute(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

// A renamed/deleted file must retain the same identity as when it existed.
// Resolving the nearest existing ancestor also preserves mapped-directory
// identities and Windows verbatim prefixes for paths that no longer exist.
fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf> {
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(mut resolved) => {
                for name in missing.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match (ancestor.file_name(), ancestor.parent()) {
                    (Some(name), Some(parent)) => {
                        missing.push(name.to_os_string());
                        ancestor = parent;
                    }
                    _ => return Ok(path.to_path_buf()),
                }
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("resolve recovery path {}", path.display()));
            }
        }
    }
}

fn path_components(path: &Path) -> Vec<String> {
    #[cfg(windows)]
    let normalized = PathBuf::from(path_to_string(path));
    #[cfg(windows)]
    let path = normalized.as_path();
    path.components()
        .map(|component| {
            let value = component.as_os_str().to_string_lossy().into_owned();
            #[cfg(windows)]
            {
                crate::paths::to_forward_slashes(&value)
            }
            #[cfg(not(windows))]
            {
                value
            }
        })
        .collect()
}

fn path_to_string(path: &Path) -> String {
    let value = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        let value = crate::paths::to_forward_slashes(&value);
        if let Some(unc) = value.strip_prefix("//?/UNC/") {
            format!("//{unc}")
        } else {
            value.strip_prefix("//?/").unwrap_or(&value).to_owned()
        }
    }
    #[cfg(not(windows))]
    {
        value
    }
}

fn comparison_component(value: &str) -> String {
    #[cfg(windows)]
    {
        value.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        value.to_owned()
    }
}

fn relative_key_suffix(old_key: &str, current_key: &str) -> Option<Vec<String>> {
    if current_key == old_key {
        return Some(Vec::new());
    }
    if old_key == "workspace:" {
        return current_key
            .strip_prefix(old_key)
            .map(|suffix| suffix.trim_start_matches('/'))
            .filter(|suffix| !suffix.is_empty())
            .map(|suffix| suffix.split('/').map(str::to_owned).collect());
    }
    let prefix = if old_key.ends_with('/') {
        old_key.to_owned()
    } else {
        format!("{old_key}/")
    };
    current_key
        .strip_prefix(&prefix)
        .map(|suffix| suffix.split('/').map(str::to_owned).collect())
}

fn relative_display_suffix(old_path: &str, current_path: &str) -> Option<Vec<String>> {
    if old_path == current_path {
        return Some(Vec::new());
    }
    if old_path == "." {
        return Some(path_components(Path::new(current_path)));
    }
    let old_components = path_components(Path::new(old_path));
    let current_components = path_components(Path::new(current_path));
    let old_key = old_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();
    let current_key = current_components
        .iter()
        .map(|component| comparison_component(component))
        .collect::<Vec<_>>();
    current_key
        .starts_with(&old_key)
        .then(|| current_components[old_components.len()..].to_vec())
}

fn join_key_suffix(base: &str, suffix: &[String]) -> String {
    if suffix.is_empty() {
        base.to_owned()
    } else if base.ends_with(':') || base.ends_with('/') {
        format!("{base}{}", suffix.join("/"))
    } else {
        format!("{base}/{}", suffix.join("/"))
    }
}

fn join_display_suffix(base: &str, suffix: &[String]) -> String {
    if suffix.is_empty() {
        return base.to_owned();
    }
    if base.is_empty() || base == "." {
        return suffix.join("/");
    }
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        format!("/{}", suffix.join("/"))
    } else {
        format!("{base}/{}", suffix.join("/"))
    }
}

fn initialize_schema(connection: &mut Connection) -> Result<()> {
    let schema_version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    ensure!(
        schema_version <= SCHEMA_VERSION,
        "recovery database schema version {schema_version} is newer than supported version {SCHEMA_VERSION}"
    );
    if schema_version == 0 {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS recovery_blobs (
                 content_hash TEXT PRIMARY KEY NOT NULL,
                 compressed BLOB NOT NULL,
                 raw_size INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS recovery_snapshots (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 path_key TEXT NOT NULL,
                 path TEXT NOT NULL,
                 timestamp_ms INTEGER NOT NULL,
                 reason TEXT NOT NULL,
                 raw_size INTEGER NOT NULL,
                 content_hash TEXT NOT NULL,
                 FOREIGN KEY(content_hash) REFERENCES recovery_blobs(content_hash)
             );
             CREATE INDEX IF NOT EXISTS recovery_snapshots_by_path_time
                 ON recovery_snapshots(path_key, timestamp_ms DESC, id DESC);
             CREATE INDEX IF NOT EXISTS recovery_snapshots_by_hash
                 ON recovery_snapshots(content_hash);
             CREATE TABLE IF NOT EXISTS recovery_settings (
                 setting_key TEXT PRIMARY KEY NOT NULL,
                 setting_value TEXT NOT NULL
             );
             PRAGMA user_version = 1;",
        )?;
        tx.commit()?;
    } else {
        // Validate existing schemas without attempting to repair or replace a
        // database whose contents may be recoverable by the user.
        connection.prepare(
            "SELECT id, path_key, path, timestamp_ms, reason, raw_size, content_hash
             FROM recovery_snapshots LIMIT 0",
        )?;
        connection
            .prepare("SELECT content_hash, compressed, raw_size FROM recovery_blobs LIMIT 0")?;
        connection.prepare("SELECT setting_key, setting_value FROM recovery_settings LIMIT 0")?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS recovery_snapshots_by_hash
                 ON recovery_snapshots(content_hash);",
        )?;
        tx.commit()?;
    }
    Ok(())
}

fn load_settings(connection: &Connection) -> Result<RecoverySettings> {
    let mut settings = RecoverySettings::default();
    let mut statement =
        connection.prepare("SELECT setting_key, setting_value FROM recovery_settings")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (key, value) = row?;
        match key.as_str() {
            "enabled" => settings.enabled = parse_setting(&key, &value)?,
            "retention_days" => settings.retention_days = parse_setting(&key, &value)?,
            "max_snapshots_per_file" => {
                settings.max_snapshots_per_file = parse_setting(&key, &value)?
            }
            "max_file_size_bytes" => settings.max_file_size_bytes = parse_setting(&key, &value)?,
            "interval_seconds" => settings.interval_seconds = parse_setting(&key, &value)?,
            _ => {}
        }
    }
    Ok(settings)
}

fn parse_setting<T: std::str::FromStr>(key: &str, value: &str) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    value
        .parse::<T>()
        .map_err(|error| anyhow!("invalid recovery setting {key}: {error}"))
}

fn persist_settings(tx: &Transaction<'_>, settings: RecoverySettings) -> Result<()> {
    let values = [
        ("enabled", settings.enabled.to_string()),
        ("retention_days", settings.retention_days.to_string()),
        (
            "max_snapshots_per_file",
            settings.max_snapshots_per_file.to_string(),
        ),
        (
            "max_file_size_bytes",
            settings.max_file_size_bytes.to_string(),
        ),
        ("interval_seconds", settings.interval_seconds.to_string()),
    ];
    for (key, value) in values {
        tx.execute(
            "INSERT INTO recovery_settings(setting_key, setting_value) VALUES (?1, ?2)
             ON CONFLICT(setting_key) DO UPDATE SET setting_value = excluded.setting_value",
            params![key, value],
        )?;
    }
    Ok(())
}

fn snapshot_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RecoverySnapshot> {
    let reason_code: String = row.get(3)?;
    let reason = RecoveryReason::from_code(&reason_code).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                error.to_string(),
            )),
        )
    })?;
    let raw_size: i64 = row.get(4)?;
    Ok(RecoverySnapshot {
        id: row.get(0)?,
        path: row.get(1)?,
        timestamp_ms: row.get(2)?,
        reason,
        bytes: u64::try_from(raw_size).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        content_hash: row.get(5)?,
    })
}

fn validate_snapshot_row(snapshot: RecoverySnapshot) -> Result<RecoverySnapshot> {
    ensure!(
        snapshot.timestamp_ms >= 0,
        "invalid recovery snapshot timestamp"
    );
    ensure!(
        snapshot.content_hash.len() == 64,
        "invalid recovery content hash"
    );
    Ok(snapshot)
}

fn latest_snapshot_for_key(
    connection: &Connection,
    path_key: &str,
) -> Result<Option<RecoverySnapshot>> {
    let snapshot = connection
        .query_row(
            "SELECT id, path, timestamp_ms, reason, raw_size, content_hash
             FROM recovery_snapshots WHERE path_key = ?1
             ORDER BY timestamp_ms DESC, id DESC LIMIT 1",
            [path_key],
            snapshot_from_row,
        )
        .optional()?;
    snapshot.map(validate_snapshot_row).transpose()
}

fn cleanup_in_transaction(
    tx: &Transaction<'_>,
    settings: RecoverySettings,
) -> Result<RecoveryCleanupReport> {
    let cutoff = retention_cutoff(settings)?;
    let path_keys = {
        let mut statement = tx.prepare("SELECT DISTINCT path_key FROM recovery_snapshots")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut report = RecoveryCleanupReport::default();
    for path_key in path_keys {
        let (path_report, _) = prune_path(tx, &path_key, settings, cutoff)?;
        report.expired_removed += path_report.expired_removed;
        report.excess_removed += path_report.excess_removed;
    }
    report.blobs_removed = collect_orphan_blobs(tx)? as u64;
    Ok(report)
}

fn cleanup_path_in_transaction(
    tx: &Transaction<'_>,
    path_key: &str,
    settings: RecoverySettings,
) -> Result<RecoveryCleanupReport> {
    let cutoff = retention_cutoff(settings)?;
    let (mut report, deleted_hashes) = prune_path(tx, path_key, settings, cutoff)?;
    for content_hash in deleted_hashes {
        let orphaned: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM recovery_snapshots WHERE content_hash = ?1)",
            [&content_hash],
            |row| row.get(0),
        )?;
        if orphaned {
            report.blobs_removed += tx.execute(
                "DELETE FROM recovery_blobs WHERE content_hash = ?1",
                [&content_hash],
            )? as u64;
        }
    }
    Ok(report)
}

fn retention_cutoff(settings: RecoverySettings) -> Result<i64> {
    let now = utc_timestamp_ms()?.max(0) as u64;
    let retention_ms = u64::from(settings.retention_days).saturating_mul(MILLIS_PER_DAY);
    Ok(now.saturating_sub(retention_ms).min(i64::MAX as u64) as i64)
}

fn prune_path(
    tx: &Transaction<'_>,
    path_key: &str,
    settings: RecoverySettings,
    cutoff: i64,
) -> Result<(RecoveryCleanupReport, HashSet<String>)> {
    let snapshots = {
        let mut statement = tx.prepare(
            "SELECT id, timestamp_ms, content_hash FROM recovery_snapshots WHERE path_key = ?1
             ORDER BY timestamp_ms DESC, id DESC",
        )?;
        let rows = statement.query_map([path_key], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut report = RecoveryCleanupReport::default();
    let mut deleted_hashes = HashSet::new();
    for (index, (id, timestamp_ms, content_hash)) in snapshots.into_iter().enumerate().skip(1) {
        let expired = timestamp_ms < cutoff;
        let over_count =
            settings.max_snapshots_per_file > 0 && index >= settings.max_snapshots_per_file;
        if expired || over_count {
            tx.execute("DELETE FROM recovery_snapshots WHERE id = ?1", [id])?;
            deleted_hashes.insert(content_hash);
            if expired {
                report.expired_removed += 1;
            } else {
                report.excess_removed += 1;
            }
        }
    }
    Ok((report, deleted_hashes))
}

fn collect_orphan_blobs(tx: &Transaction<'_>) -> Result<usize> {
    Ok(tx.execute(
        "DELETE FROM recovery_blobs
         WHERE content_hash NOT IN (SELECT DISTINCT content_hash FROM recovery_snapshots)",
        [],
    )?)
}

fn utc_timestamp_ms() -> Result<i64> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?;
    i64::try_from(duration.as_millis()).context("system timestamp does not fit SQLite integer")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::default());
    encoder
        .write_all(bytes)
        .context("compress recovery snapshot")?;
    encoder
        .finish()
        .context("finish recovery snapshot compression")
}

fn decode_and_validate(compressed: &[u8], raw_size: i64, content_hash: &str) -> Result<String> {
    ensure!(raw_size >= 0, "negative recovery snapshot size");
    let expected_size = u64::try_from(raw_size)?;
    let read_limit = expected_size
        .checked_add(1)
        .ok_or_else(|| anyhow!("recovery snapshot size is too large"))?;
    let decoder = GzDecoder::new(Cursor::new(compressed));
    let mut decoded = Vec::new();
    decoder
        .take(read_limit)
        .read_to_end(&mut decoded)
        .context("decompress recovery snapshot")?;
    ensure!(
        decoded.len() as u64 == expected_size,
        "recovery snapshot size does not match its metadata"
    );
    ensure!(
        sha256_hex(&decoded) == content_hash,
        "recovery snapshot content hash does not match"
    );
    String::from_utf8(decoded).context("recovery snapshot is not valid UTF-8")
}

#[cfg(test)]
mod tests;
