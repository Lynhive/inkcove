//! AI 替换既有文档前强制执行的持久化备份。
//!
//! 本模块均为同步操作，应在后台工作线程调用。快照拷贝、哈希计算、保留期裁剪与恢复均使用固定大小缓冲区，
//! 不额外派生线程或阻塞等待子线程；若备份失败则拒绝后续替换。此备份历史独立于 `FileService` 的临时备份文件。

use crate::paths::is_link_or_junction as is_link;

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const STORE: &str = "document-backups";
const BUFFER_BYTES: usize = 64 * 1024;
const MAX_METADATA_BYTES: u64 = 64 * 1024;
static GATE: Mutex<()> = Mutex::new(());
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Hard limits for the mandatory AI backup store. Zero is not unlimited.
#[derive(Debug, Clone, Copy)]
pub struct DocumentBackupLimits {
    pub max_versions_per_document: usize,
    pub max_total_snapshots: usize,
    /// Total raw snapshot bytes. Metadata is separately bounded by the count.
    pub max_total_bytes: u64,
}

impl Default for DocumentBackupLimits {
    fn default() -> Self {
        Self {
            max_versions_per_document: 30,
            max_total_snapshots: 10_000,
            max_total_bytes: 512 * 1024 * 1024,
        }
    }
}

/// One original version, stored as raw bytes plus a JSON metadata record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentBackupSnapshot {
    pub id: String,
    /// Workspace-relative original path; never used without validation.
    pub path: String,
    pub timestamp_ms: u64,
    pub source_mtime_ms: Option<u64>,
    pub bytes: u64,
    pub sha256: String,
    pub backup_path: PathBuf,
}

/// Shared disk protocol, so separate instances and processes serialize edits.
pub struct DocumentBackupService {
    root: PathBuf,
    limits: DocumentBackupLimits,
}

impl DocumentBackupService {
    pub fn new(workspace_root: impl AsRef<Path>) -> Result<Self> {
        Self::with_limits(workspace_root, DocumentBackupLimits::default())
    }

    pub fn with_limits(
        workspace_root: impl AsRef<Path>,
        limits: DocumentBackupLimits,
    ) -> Result<Self> {
        ensure!(
            limits.max_versions_per_document > 0
                && limits.max_total_snapshots > 0
                && limits.max_total_bytes > 0,
            "{}",
            mochi_i18n::pick(
                "文档备份限制必须大于零",
                "Document backup limits must be greater than zero"
            )
        );
        let root = workspace_root
            .as_ref()
            .canonicalize()
            .context(mochi_i18n::pick(
                "无法解析知识库路径",
                "Failed to resolve knowledge base path",
            ))?;
        ensure!(
            root.is_dir(),
            "{}",
            mochi_i18n::pick(
                "知识库路径必须是目录",
                "Knowledge base path must be a directory"
            )
        );
        Ok(Self { root, limits })
    }

    /// Persist an exact original version, without changing the document.
    ///
    /// A caller preparing an existing approval UI can run this on a worker.
    /// Before later committing, it must still compare the document with
    /// `expected_source`; this ticket does not authorize overwriting changes.
    pub fn backup(
        &self,
        path: impl AsRef<Path>,
        expected_source: &str,
    ) -> Result<DocumentBackupSnapshot> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        self.backup_locked(path.as_ref(), expected_source.as_bytes(), &store, None)
    }

    /// Back up the original durably, then atomically replace it if it matches.
    /// New files deliberately use the caller's existing creation operation.
    pub fn replace(
        &self,
        path: impl AsRef<Path>,
        expected_source: &str,
        new_content: &str,
    ) -> Result<Option<DocumentBackupSnapshot>> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let target = self.resolve_document(path.as_ref())?;
        self.check_source(&target, expected_source.as_bytes())?;
        if expected_source == new_content {
            return Ok(None);
        }
        let snapshot = self.backup_locked(&target, expected_source.as_bytes(), &store, None)?;
        self.commit(
            &target,
            expected_source.as_bytes(),
            Cursor::new(new_content.as_bytes()),
            None,
        )?;
        Ok(Some(snapshot))
    }

    /// Newest first. Incomplete or corrupt history is reported, never ignored.
    pub fn list(&self, path: impl AsRef<Path>) -> Result<Vec<DocumentBackupSnapshot>> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let target = self.resolve_document(path.as_ref())?;
        let identity = self.identity(&target)?;
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let (mut records, _) = self.scan(&store)?;
        records.retain(|record| record.path == identity);
        newest_first(&mut records);
        Ok(records)
    }

    /// List snapshots across the entire workspace from newest to oldest, truncated to `limit`.
    pub fn list_all(&self, limit: usize) -> Result<Vec<DocumentBackupSnapshot>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        if fs::symlink_metadata(self.root.join(".mochi").join(STORE)).is_err() {
            return Ok(Vec::new());
        }
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let (mut records, _) = self.scan(&store)?;
        newest_first(&mut records);
        records.truncate(limit);
        Ok(records)
    }

    /// List snapshots matching a workspace-relative or absolute path even if the target file
    /// has already been deleted from disk.
    pub fn list_for_rel_or_path(&self, path: &Path) -> Result<Vec<DocumentBackupSnapshot>> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let Some(rel_posix) = self.resolve_rel_even_if_missing(path)? else {
            return Ok(Vec::new());
        };
        if fs::symlink_metadata(self.root.join(".mochi").join(STORE)).is_err() {
            return Ok(Vec::new());
        }
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let (mut records, _) = self.scan(&store)?;
        records.retain(|record| rel_paths_match(&record.path, &rel_posix));
        newest_first(&mut records);
        Ok(records)
    }

    /// Read and SHA-256-verify a snapshot directly by `snapshot_id` without requiring
    /// the original document on disk to still exist.
    pub fn read_text_by_id(&self, snapshot_id: &str) -> Result<(DocumentBackupSnapshot, String)> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        ensure!(
            valid_id(snapshot_id),
            "{}",
            mochi_i18n::pick("无效的文档备份编号", "Invalid document backup ID")
        );
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let snapshot = self.read_record(&store, &store.join(format!("{snapshot_id}.json")))?;
        ensure!(
            snapshot.id == snapshot_id,
            "{}",
            mochi_i18n::pick(
                "备份编号与元数据不匹配",
                "Backup ID does not match metadata"
            )
        );
        ensure!(
            snapshot.bytes <= self.limits.max_total_bytes,
            "{}",
            mochi_i18n::pick("备份超过读取限制", "Backup exceeds read size limit")
        );
        let mut file = File::open(&snapshot.backup_path)?;
        let mut bytes = Vec::new();
        bytes.try_reserve(
            snapshot
                .bytes
                .try_into()
                .context(mochi_i18n::pick("备份过大", "Backup is too large"))?,
        )?;
        let (length, digest) = copy_hash(&mut file, &mut bytes, snapshot.bytes)?;
        ensure!(
            length == snapshot.bytes && digest == snapshot.sha256,
            "{}",
            mochi_i18n::pick(
                "文档备份校验失败，原文未修改",
                "Document backup integrity check failed; original file was not modified"
            )
        );
        let text = String::from_utf8(bytes).context(mochi_i18n::pick(
            "文档备份不是有效的 UTF-8 文本",
            "Document backup is not valid UTF-8 text",
        ))?;
        Ok((snapshot, text))
    }

    /// Remove a snapshot's metadata and raw backup payload by `snapshot_id`.
    pub fn remove_by_id(&self, snapshot_id: &str) -> Result<bool> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        ensure!(
            valid_id(snapshot_id),
            "{}",
            mochi_i18n::pick("无效的文档备份编号", "Invalid document backup ID")
        );
        if fs::symlink_metadata(self.root.join(".mochi").join(STORE)).is_err() {
            return Ok(false);
        }
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let manifest = store.join(format!("{snapshot_id}.json"));
        let raw = store.join(format!("{snapshot_id}.bin"));
        let mut removed = false;
        if fs::symlink_metadata(&manifest).is_ok() {
            validate_chain(&self.root, &manifest)?;
            fs::remove_file(&manifest).context(mochi_i18n::pick(
                "无法删除备份元数据",
                "Failed to remove backup metadata",
            ))?;
            removed = true;
        }
        if fs::symlink_metadata(&raw).is_ok() {
            validate_chain(&self.root, &raw)?;
            fs::remove_file(&raw).context(mochi_i18n::pick(
                "无法删除备份内容",
                "Failed to remove backup payload",
            ))?;
            removed = true;
        }
        if removed {
            sync_directory(&store)?;
        }
        Ok(removed)
    }

    fn resolve_rel_even_if_missing(&self, path: &Path) -> Result<Option<String>> {
        ensure!(
            !path
                .components()
                .any(|part| matches!(part, Component::ParentDir)),
            "{}",
            mochi_i18n::pick(
                "文档路径不能包含上级目录",
                "Document path cannot contain parent directory traversal"
            )
        );
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let mut ancestor = candidate.as_path();
        let mut missing = Vec::new();
        let resolved_base = loop {
            match fs::symlink_metadata(ancestor) {
                Ok(_) => break ancestor.canonicalize()?,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    let (Some(name), Some(parent)) = (ancestor.file_name(), ancestor.parent())
                    else {
                        return Ok(None);
                    };
                    missing.push(name.to_os_string());
                    ancestor = parent;
                }
                Err(err) => {
                    return Err(err).context(mochi_i18n::pick(
                        "无法解析文档路径",
                        "Failed to resolve document path",
                    ))
                }
            }
        };
        let mut resolved = resolved_base;
        for part in missing.into_iter().rev() {
            resolved.push(part);
        }
        let Ok(rel) = resolved.strip_prefix(&self.root) else {
            return Ok(None);
        };
        if rel.as_os_str().is_empty() || rel.starts_with(".mochi") {
            return Ok(None);
        }
        Ok(Some(crate::paths::forward_slash_path(rel)))
    }

    /// Read a verified UTF-8 version for an existing proposal workflow.
    /// This deliberately allocates the requested text; normal backup/restore
    /// never allocate a second document-sized buffer.
    pub fn read_text(&self, path: impl AsRef<Path>, snapshot_id: &str) -> Result<String> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let target = self.resolve_document(path.as_ref())?;
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let snapshot = self.bound_snapshot(&store, &target, snapshot_id)?;
        ensure!(
            snapshot.bytes <= self.limits.max_total_bytes,
            "{}",
            mochi_i18n::pick("备份超过读取限制", "Backup exceeds read size limit")
        );
        let mut file = File::open(&snapshot.backup_path)?;
        let mut bytes = Vec::new();
        bytes.try_reserve(
            snapshot
                .bytes
                .try_into()
                .context(mochi_i18n::pick("备份过大", "Backup is too large"))?,
        )?;
        let (length, digest) = copy_hash(&mut file, &mut bytes, snapshot.bytes)?;
        ensure!(
            length == snapshot.bytes && digest == snapshot.sha256,
            "{}",
            mochi_i18n::pick(
                "文档备份校验失败，原文未修改",
                "Document backup integrity check failed; original file was not modified"
            )
        );
        String::from_utf8(bytes).context(mochi_i18n::pick(
            "文档备份不是有效的 UTF-8 文本",
            "Document backup is not valid UTF-8 text",
        ))
    }

    /// Restore one version and return the durable backup of the current text.
    pub fn restore(
        &self,
        path: impl AsRef<Path>,
        snapshot_id: &str,
        expected_source: &str,
    ) -> Result<DocumentBackupSnapshot> {
        let _gate = GATE.lock().unwrap_or_else(|error| error.into_inner());
        let target = self.resolve_document(path.as_ref())?;
        let store = self.ensure_store()?;
        let _lock = self.lock_store(&store)?;
        self.validate_store(&store)?;
        let selected = self.bound_snapshot(&store, &target, snapshot_id)?;
        ensure!(
            selected.bytes <= self.limits.max_total_bytes,
            "{}",
            mochi_i18n::pick("备份超过恢复限制", "Backup exceeds restore size limit")
        );
        // The selected version cannot be pruned while backing up the current one.
        let current = self.backup_locked(
            &target,
            expected_source.as_bytes(),
            &store,
            Some(snapshot_id),
        )?;
        self.commit(
            &target,
            expected_source.as_bytes(),
            File::open(&selected.backup_path)?,
            Some((&selected.sha256, selected.bytes)),
        )?;
        Ok(current)
    }

    fn ensure_store(&self) -> Result<PathBuf> {
        let mochi = self.root.join(".mochi");
        ensure_directory(&mochi)?;
        let store = mochi.join(STORE);
        ensure_directory(&store)?;
        self.validate_store(&store)?;
        Ok(store)
    }

    fn validate_store(&self, store: &Path) -> Result<()> {
        validate_chain(&self.root, store)?;
        ensure!(
            store.canonicalize()? == self.root.join(".mochi").join(STORE),
            "{}",
            mochi_i18n::pick(
                "文档备份目录已改变",
                "Document backup directory changed unexpectedly"
            )
        );
        Ok(())
    }

    fn lock_store(&self, store: &Path) -> Result<crate::settings::file::Lock> {
        // Lock's stale-owner recovery opens owner.json; reject reparse points
        // before allowing it to inspect any pre-existing lock directories.
        for name in [".write.lock", ".write.lock.recovery"] {
            let path = store.join(name);
            match fs::symlink_metadata(&path) {
                Ok(metadata) => {
                    ensure!(
                        metadata.is_dir() && !is_link(&metadata),
                        "{}",
                        mochi_i18n::pick(
                            "备份锁目录不能是符号链接或重解析点",
                            "Backup lock directory cannot be a symlink or reparse point"
                        )
                    );
                    validate_chain(&self.root, &path)?;
                    let owner = path.join("owner.json");
                    if let Ok(metadata) = fs::symlink_metadata(&owner) {
                        ensure!(
                            metadata.is_file() && !is_link(&metadata),
                            "{}",
                            mochi_i18n::pick(
                                "备份锁信息不能是符号链接或重解析点",
                                "Backup lock metadata cannot be a symlink or reparse point"
                            )
                        );
                        validate_chain(&self.root, &owner)?;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).context(mochi_i18n::pick(
                        "无法检查备份锁目录",
                        "Failed to inspect backup lock directory",
                    ))
                }
            }
        }
        crate::settings::file::Lock::acquire(&store.join(".write"))
    }

    fn resolve_document(&self, path: &Path) -> Result<PathBuf> {
        ensure!(
            !path
                .components()
                .any(|part| matches!(part, Component::ParentDir)),
            "{}",
            mochi_i18n::pick(
                "文档路径不能包含上级目录",
                "Document path cannot contain parent directory traversal"
            )
        );
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let target = candidate.canonicalize().with_context(|| {
            if mochi_i18n::is_english() {
                format!("Failed to read document {}", path.display())
            } else {
                format!("无法读取文档 {}", path.display())
            }
        })?;
        ensure!(
            target.starts_with(&self.root),
            "{}",
            mochi_i18n::pick(
                "文档必须位于当前知识库中",
                "Document must reside inside the current knowledge base"
            )
        );
        // Inspect the requested chain too, not just its resolved destination:
        // a link pointing back inside the workspace is still rejected.
        validate_chain(&self.root, &candidate)?;
        validate_chain(&self.root, &target)?;
        let identity = target.strip_prefix(&self.root)?;
        ensure!(
            !identity.as_os_str().is_empty(),
            "{}",
            mochi_i18n::pick(
                "文档路径不能是知识库目录",
                "Document path cannot be the knowledge base root directory"
            )
        );
        ensure!(
            !identity.starts_with(".mochi"),
            "{}",
            mochi_i18n::pick(
                "不能编辑备份或知识库内部数据",
                "Cannot edit backups or internal knowledge base data"
            )
        );
        ensure!(
            fs::symlink_metadata(&target)?.is_file(),
            "{}",
            mochi_i18n::pick("文档必须是普通文件", "Document must be a regular file")
        );
        Ok(target)
    }

    fn identity(&self, target: &Path) -> Result<String> {
        Ok(target
            .strip_prefix(&self.root)?
            .to_str()
            .context(mochi_i18n::pick(
                "文档路径不是有效的 Unicode",
                "Document path is not valid Unicode",
            ))?
            .to_owned())
    }

    fn check_source(&self, target: &Path, expected: &[u8]) -> Result<()> {
        ensure!(
            self.resolve_document(target)? == target,
            "{}",
            mochi_i18n::pick("文档路径已改变", "Document path changed unexpectedly")
        );
        let (bytes, digest) = copy_hash(
            &mut File::open(target)?,
            &mut std::io::sink(),
            expected.len() as u64,
        )?;
        ensure!(
            bytes == expected.len() as u64 && digest == hash(expected),
            "{}",
            mochi_i18n::pick(
                "文档已被修改，请重新读取后再编辑；原文未覆盖",
                "Document was modified on disk; reload before editing (original preserved)"
            )
        );
        Ok(())
    }

    fn backup_locked(
        &self,
        path: &Path,
        expected: &[u8],
        store: &Path,
        protected_id: Option<&str>,
    ) -> Result<DocumentBackupSnapshot> {
        let target = self.resolve_document(path)?;
        let metadata = fs::metadata(&target)?;
        ensure!(
            metadata.len() == expected.len() as u64,
            "{}",
            mochi_i18n::pick(
                "文档已被修改，请重新读取后再编辑；原文未覆盖",
                "Document was modified on disk; reload before editing (original preserved)"
            )
        );
        ensure!(
            metadata.len() <= self.limits.max_total_bytes,
            "{}",
            if mochi_i18n::is_english() {
                format!("Document exceeds backup storage limit ({} bytes); original file was not modified", self.limits.max_total_bytes)
            } else {
                format!(
                    "文档超过备份空间上限（{} 字节），原文未修改",
                    self.limits.max_total_bytes
                )
            }
        );
        self.check_source(&target, expected)?;
        let identity = self.identity(&target)?;
        self.reserve_capacity(store, metadata.len(), &identity, protected_id)?;
        self.validate_store(store)?;
        let timestamp_ms = millis(SystemTime::now());
        let id = format!(
            "{timestamp_ms:013}-{:010}-{:020}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
            crate::paths::random_base36(12)
        );
        let raw = store.join(format!("{id}.bin"));
        let manifest = store.join(format!("{id}.json"));
        let pending_raw = store.join(format!("{id}.bin.pending"));
        let pending_manifest = store.join(format!("{id}.json.pending"));
        let mut raw_cleanup = CreatedFile::new(&pending_raw)?;
        let mut source = File::open(&target)?;
        let (bytes, sha256) = copy_hash(
            &mut source,
            raw_cleanup.file.as_mut().unwrap(),
            metadata.len(),
        )?;
        ensure!(
            bytes == expected.len() as u64 && sha256 == hash(expected),
            "{}",
            mochi_i18n::pick(
                "文档已被修改，备份取消；原文未覆盖",
                "Document was modified on disk; backup cancelled (original preserved)"
            )
        );
        raw_cleanup
            .file
            .as_ref()
            .unwrap()
            .sync_all()
            .context(mochi_i18n::pick(
                "无法持久保存文档备份",
                "Failed to persist document backup",
            ))?;
        let snapshot = DocumentBackupSnapshot {
            id,
            path: identity,
            timestamp_ms,
            source_mtime_ms: metadata.modified().ok().map(millis),
            bytes,
            sha256,
            backup_path: raw.clone(),
        };
        let mut manifest_cleanup = CreatedFile::new(&pending_manifest)?;
        let encoded = serde_json::to_vec_pretty(&snapshot)?;
        ensure!(
            encoded.len() as u64 <= MAX_METADATA_BYTES,
            "{}",
            mochi_i18n::pick("备份元数据过大", "Backup metadata exceeds size limit")
        );
        manifest_cleanup
            .file
            .as_mut()
            .unwrap()
            .write_all(&encoded)?;
        manifest_cleanup
            .file
            .as_ref()
            .unwrap()
            .sync_all()
            .context(mochi_i18n::pick(
                "无法持久保存备份元数据",
                "Failed to persist backup metadata",
            ))?;
        self.validate_store(store)?;
        raw_cleanup.rename_to(&raw)?;
        // If publishing metadata fails, the already-synced bytes remain for
        // recovery and count against the hard capacity limit as an orphan.
        manifest_cleanup.rename_to(&manifest)?;
        sync_directory(store)?;
        self.check_source(&target, expected)?;
        Ok(snapshot)
    }

    fn bound_snapshot(
        &self,
        store: &Path,
        target: &Path,
        id: &str,
    ) -> Result<DocumentBackupSnapshot> {
        ensure!(
            valid_id(id),
            "{}",
            mochi_i18n::pick("无效的文档备份编号", "Invalid document backup ID")
        );
        let snapshot = self.read_record(store, &store.join(format!("{id}.json")))?;
        ensure!(
            snapshot.id == id && snapshot.path == self.identity(target)?,
            "{}",
            mochi_i18n::pick(
                "该备份不属于目标文档",
                "This backup does not belong to the target document"
            )
        );
        Ok(snapshot)
    }

    fn read_record(&self, store: &Path, path: &Path) -> Result<DocumentBackupSnapshot> {
        validate_chain(&self.root, path)?;
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_METADATA_BYTES,
            "{}",
            mochi_i18n::pick("备份元数据无效", "Invalid backup metadata")
        );
        let mut raw = Vec::new();
        File::open(path)?
            .take(MAX_METADATA_BYTES + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            raw.len() as u64 <= MAX_METADATA_BYTES,
            "{}",
            mochi_i18n::pick("备份元数据过大", "Backup metadata exceeds size limit")
        );
        let mut record: DocumentBackupSnapshot = serde_json::from_slice(&raw).context(
            mochi_i18n::pick("备份元数据损坏", "Backup metadata is corrupted"),
        )?;
        ensure!(
            valid_id(&record.id) && path == store.join(format!("{}.json", record.id)),
            "{}",
            mochi_i18n::pick(
                "备份编号与元数据不匹配",
                "Backup ID does not match metadata"
            )
        );
        let relative = Path::new(&record.path);
        ensure!(
            !relative.as_os_str().is_empty()
                && !relative.is_absolute()
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                && !relative.starts_with(".mochi"),
            "{}",
            mochi_i18n::pick("备份原路径无效", "Backup original path is invalid")
        );
        ensure!(
            record.sha256.len() == 64 && record.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{}",
            mochi_i18n::pick("备份校验值无效", "Backup checksum is invalid")
        );
        // Do not trust an absolute path stored in JSON (workspace may move).
        record.backup_path = store.join(format!("{}.bin", record.id));
        validate_chain(&self.root, &record.backup_path)?;
        let raw_metadata = fs::symlink_metadata(&record.backup_path)?;
        ensure!(
            raw_metadata.is_file() && raw_metadata.len() == record.bytes,
            "{}",
            mochi_i18n::pick(
                "文档备份缺失或大小不匹配",
                "Document backup is missing or its size does not match"
            )
        );
        Ok(record)
    }

    fn scan(&self, store: &Path) -> Result<(Vec<DocumentBackupSnapshot>, u64)> {
        let mut records = Vec::new();
        let mut raw_bytes = 0u64;
        let mut entries = 0usize;
        for entry in fs::read_dir(store)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            if name == ".write.lock" {
                validate_chain(&self.root, &path)?;
                continue;
            }
            entries += 1;
            // Every committed record has two files. Pending/orphan files are
            // included, so interrupted writes cannot grow storage without bound.
            ensure!(
                entries
                    <= self
                        .limits
                        .max_total_snapshots
                        .saturating_mul(2)
                        .saturating_add(4),
                "{}",
                mochi_i18n::pick(
                    "备份目录文件数量超过限制，原文未修改",
                    "Backup directory file count exceeds limit; original file was not modified"
                )
            );
            validate_chain(&self.root, &path)?;
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(metadata.is_file(), "{}", mochi_i18n::pick("备份目录含有未知目录，原文未修改", "Backup directory contains unexpected subfolder; original file was not modified"));
            let name = name.to_str().context(mochi_i18n::pick(
                "备份文件名无效",
                "Invalid backup filename",
            ))?;
            if name.ends_with(".json") {
                records.push(self.read_record(store, &path)?);
            } else if name.ends_with(".bin") || name.ends_with(".bin.pending") {
                raw_bytes = raw_bytes
                    .checked_add(metadata.len())
                    .context(mochi_i18n::pick("备份大小溢出", "Backup size overflow"))?;
            } else if name.ends_with(".json.pending") {
                ensure!(
                    metadata.len() <= MAX_METADATA_BYTES,
                    "{}",
                    mochi_i18n::pick(
                        "未完成的备份元数据过大",
                        "Incomplete backup metadata exceeds size limit"
                    )
                );
            } else {
                bail!(
                    "{}",
                    if mochi_i18n::is_english() {
                        format!("Backup directory contains unexpected file {}; original file was not modified", path.display())
                    } else {
                        format!("备份目录含有未知文件 {}，原文未修改", path.display())
                    }
                );
            }
        }
        newest_first(&mut records);
        Ok((records, raw_bytes))
    }

    fn reserve_capacity(
        &self,
        store: &Path,
        incoming: u64,
        identity: &str,
        protected_id: Option<&str>,
    ) -> Result<()> {
        let (records, mut raw_bytes) = self.scan(store)?;
        let mut count = records.len();
        let mut per_path: HashMap<&str, usize> = HashMap::new();
        for record in &records {
            *per_path.entry(&record.path).or_default() += 1;
        }
        let mut newest: HashMap<&str, &str> = HashMap::new();
        for record in &records {
            newest.entry(&record.path).or_insert(&record.id);
        }
        for record in records.iter().rev() {
            let document_full = per_path.get(identity).copied().unwrap_or(0)
                >= self.limits.max_versions_per_document;
            let storage_full = count >= self.limits.max_total_snapshots
                || raw_bytes
                    .checked_add(incoming)
                    .is_none_or(|size| size > self.limits.max_total_bytes);
            if !document_full && !storage_full {
                break;
            }
            // Preserve every document's newest recovery point until a newer
            // durable version exists; never erase another document's last one.
            if newest.get(record.path.as_str()).copied() == Some(record.id.as_str())
                || protected_id == Some(record.id.as_str())
                || (!storage_full && record.path != identity)
            {
                continue;
            }
            self.validate_store(store)?;
            validate_chain(&self.root, &record.backup_path)?;
            let manifest = store.join(format!("{}.json", record.id));
            validate_chain(&self.root, &manifest)?;
            // Removing metadata first leaves a recoverable raw orphan if the
            // second operation fails. Such an error stops the attempted edit.
            fs::remove_file(&manifest).context(mochi_i18n::pick(
                "无法清理过期备份元数据",
                "Failed to clean up expired backup metadata",
            ))?;
            fs::remove_file(&record.backup_path).context(mochi_i18n::pick(
                "无法清理过期备份内容",
                "Failed to clean up expired backup payload",
            ))?;
            raw_bytes -= record.bytes;
            count -= 1;
            *per_path.get_mut(record.path.as_str()).unwrap() -= 1;
        }
        ensure!(
            count < self.limits.max_total_snapshots
                && per_path.get(identity).copied().unwrap_or(0)
                    < self.limits.max_versions_per_document
                && raw_bytes
                    .checked_add(incoming)
                    .is_some_and(|size| size <= self.limits.max_total_bytes),
            "{}",
            if mochi_i18n::is_english() {
                format!("Insufficient backup space (max {} bytes, {} versions per document); original file was not modified", self.limits.max_total_bytes, self.limits.max_versions_per_document)
            } else {
                format!(
                    "文档备份空间不足（最多 {} 字节、每文档 {} 版）；原文未修改",
                    self.limits.max_total_bytes, self.limits.max_versions_per_document
                )
            }
        );
        sync_directory(store)
    }

    fn commit(
        &self,
        target: &Path,
        expected: &[u8],
        mut input: impl Read,
        verified: Option<(&str, u64)>,
    ) -> Result<()> {
        let mut staged = crate::fs_atomic::StagedFile::new(target)?;
        let maximum = verified.map_or(u64::MAX, |(_, size)| size);
        let (bytes, digest) = copy_hash(&mut input, staged.file_mut(), maximum)?;
        if let Some((sha256, length)) = verified {
            ensure!(
                bytes == length && digest == sha256,
                "{}",
                mochi_i18n::pick(
                    "文档备份校验失败，原文未修改",
                    "Document backup integrity check failed; original file was not modified"
                )
            );
        }
        staged.file_mut().sync_all().context(mochi_i18n::pick(
            "无法保存替换内容，原文未修改",
            "Failed to save replacement content; original file was not modified",
        ))?;
        // Copies and new-file writes are already complete. Coordinate only
        // the final comparison and atomic replacement with FileService saves
        // for this path, so an intervening application save cannot be lost.
        let gate = crate::files::file_commit_gate(target)?;
        let _commit = gate.lock().unwrap_or_else(|error| error.into_inner());
        self.check_source(target, expected)?;
        staged
            .commit_with(|temporary| crate::fs_atomic::replace_existing_file(temporary, target))
            .context(mochi_i18n::pick(
                "文档替换失败，原文已保留",
                "Failed to replace document; original file was preserved",
            ))?;
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn rel_paths_match(stored: &str, query_posix: &str) -> bool {
    let normalized = crate::paths::to_forward_slashes(stored);
    #[cfg(windows)]
    {
        normalized.to_lowercase() == query_posix.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized == query_posix
    }
}

fn newest_first(records: &mut [DocumentBackupSnapshot]) {
    records.sort_by(|left, right| {
        right
            .timestamp_ms
            .cmp(&left.timestamp_ms)
            .then_with(|| right.id.cmp(&left.id))
    });
}

fn millis(time: SystemTime) -> u64 {
    crate::jstime::system_time_millis_u128(time)
        .unwrap_or_default()
        .min(u64::MAX as u128) as u64
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn copy_hash(
    input: &mut impl Read,
    output: &mut impl Write,
    maximum: u64,
) -> Result<(u64, String)> {
    let mut buffer = [0u8; BUFFER_BYTES];
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    loop {
        let length = input.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        total = total
            .checked_add(length as u64)
            .context(mochi_i18n::pick("文档大小溢出", "Document size overflow"))?;
        ensure!(
            total <= maximum,
            "{}",
            mochi_i18n::pick(
                "文档大小已变化或超过备份限制；原文未修改",
                "Document size changed or exceeds backup limit; original file was not modified"
            )
        );
        output.write_all(&buffer[..length])?;
        hasher.update(&buffer[..length]);
    }
    Ok((
        total,
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    ))
}

fn ensure_directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(error).context(mochi_i18n::pick(
                "无法创建文档备份目录，原文未修改",
                "Failed to create document backup directory; original file was not modified",
            ))
        }
    }
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir() && !is_link(&metadata),
        "{}",
        mochi_i18n::pick(
            "备份目录不能是符号链接或重解析点",
            "Backup directory cannot be a symlink or reparse point"
        )
    );
    Ok(())
}

fn validate_chain(root: &Path, path: &Path) -> Result<()> {
    let resolved = path.canonicalize()?;
    ensure!(
        resolved.starts_with(root),
        "{}",
        mochi_i18n::pick(
            "路径逃逸知识库，原文未修改",
            "Path escapes knowledge base; original file was not modified"
        )
    );
    for ancestor in path.ancestors() {
        if ancestor.canonicalize()? == root {
            return Ok(());
        }
        ensure!(
            !is_link(&fs::symlink_metadata(ancestor)?),
            "{}",
            mochi_i18n::pick(
                "路径不能包含符号链接或重解析点",
                "Path cannot contain symlinks or reparse points"
            )
        );
    }
    bail!(
        "{}",
        mochi_i18n::pick("路径不在知识库中", "Path is outside the knowledge base")
    )
}

struct CreatedFile {
    path: PathBuf,
    file: Option<File>,
    cleanup: bool,
}

impl CreatedFile {
    fn new(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            file: Some(file),
            cleanup: true,
        })
    }

    fn close(&mut self) {
        drop(self.file.take());
    }

    fn rename_to(&mut self, path: &Path) -> Result<()> {
        self.close();
        crate::fs_atomic::publish_new_file(&self.path, path)?;
        #[cfg(not(windows))]
        fs::remove_file(&self.path)?;
        self.disarm();
        Ok(())
    }

    fn disarm(&mut self) {
        self.cleanup = false;
    }
}

impl Drop for CreatedFile {
    fn drop(&mut self) {
        if self.cleanup {
            // Only remove the exact create_new file owned by this operation.
            self.close();
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(not(windows))]
fn sync_directory(path: &Path) -> Result<()> {
    File::open(path)?.sync_all().context(mochi_i18n::pick(
        "无法持久保存备份目录",
        "Failed to sync backup directory",
    ))
}

#[cfg(windows)]
fn sync_directory(_path: &Path) -> Result<()> {
    // Windows has no portable directory fsync. Both published files have
    // already completed FlushFileBuffers (File::sync_all) before replacement.
    Ok(())
}

#[cfg(test)]
mod tests;
