//! gitdir 使用 .mochi/git，沿用 isomorphic-git 的仓库。保存操作入队合并提交，不逐次提交。

use crate::paths::path_key;
use crate::paths::same_path;
use crate::paths::strip_verbatim_prefix as strip_unc_prefix;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::Local;
use git2::{ConfigLevel, Repository, RepositoryInitOptions, Signature, Status, StatusOptions};

use crate::paths;

pub const DEFAULT_AUTHOR_NAME: &str = "Inkcove User";
pub const DEFAULT_AUTHOR_EMAIL: &str = "user@inkcove.local";
pub const DEFAULT_BRANCH: &str = "main";
pub const MAX_PENDING_OPERATIONS: usize = 50;

const KNOWN_PREFIXES: &[&str] = &[
    "auto",
    "ai-before",
    "ai-after",
    "manual",
    "restore",
    "rename",
    "delete",
    "import",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOpType {
    Write,
    Rename,
    Delete,
    Mkdir,
    Copy,
    Restore,
}

/// 待版本化操作（对应旧版 `PendingVersionOperation`，队列上限 50）。
#[derive(Debug, Clone)]
pub struct PendingVersionOperation {
    pub kind: VersionOpType,
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
}

impl PendingVersionOperation {
    pub fn write(path: impl Into<PathBuf>) -> Self {
        Self {
            kind: VersionOpType::Write,
            path: path.into(),
            old_path: None,
        }
    }
    pub fn rename(old_path: impl Into<PathBuf>, path: impl Into<PathBuf>) -> Self {
        Self {
            kind: VersionOpType::Rename,
            path: path.into(),
            old_path: Some(old_path.into()),
        }
    }
    pub fn delete(path: impl Into<PathBuf>) -> Self {
        Self {
            kind: VersionOpType::Delete,
            path: path.into(),
            old_path: None,
        }
    }
}

/// 提交历史条目。
#[derive(Debug, Clone)]
pub struct GitCommitInfo {
    pub oid: String,
    pub short_oid: String,
    pub message: String,
    pub kind: String,
    pub is_key_node: bool,
    pub author_name: String,
    pub timestamp_ms: i64,
}

/// 消息格式化：`${type}: ${message}`；`other` 类型不加前缀（与旧版一致）。
pub fn format_commit_message(message: &str, kind: &str) -> String {
    let clean = message.trim();
    if kind == "other" {
        clean.to_owned()
    } else {
        format!("{kind}: {clean}")
    }
}

/// 从消息前缀解析提交类型（无已知前缀 → `other`）。
pub fn get_commit_type(message: &str) -> String {
    match message.find(':') {
        Some(i) if i > 0 => {
            let prefix = message[..i].to_lowercase();
            if KNOWN_PREFIXES.contains(&prefix.as_str()) {
                prefix
            } else {
                "other".into()
            }
        }
        _ => "other".into(),
    }
}

/// 关键节点（版本浏览 UI 高亮）：manual/ai-before/ai-after/restore/rename。
pub fn is_key_node(kind: &str) -> bool {
    matches!(
        kind,
        "manual" | "ai-before" | "ai-after" | "restore" | "rename"
    )
}

#[derive(Debug, Clone)]
pub struct GitSettings {
    pub version_history_enabled: bool,
    pub auto_commit_enabled: bool,
    pub auto_commit_interval_minutes: u64,
    /// Files larger than this are left out of new snapshots. Zero means unlimited.
    pub max_file_size_bytes: u64,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            version_history_enabled: true,
            auto_commit_enabled: true,
            auto_commit_interval_minutes: 10,
            max_file_size_bytes: 10 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
struct QueuedOperation {
    sequence: u64,
    operation: PendingVersionOperation,
}

#[derive(Debug, Default)]
struct PendingQueue {
    operations: Vec<QueuedOperation>,
    next_sequence: u64,
    /// An overflow means the next commit must scan the whole worktree, since an
    /// operation was evicted from the bounded queue.
    full_scan_sequence: Option<u64>,
}

#[derive(Debug, Clone)]
struct PendingSnapshot {
    operations: Vec<PendingVersionOperation>,
    through_sequence: u64,
    full_scan: bool,
}

impl PendingQueue {
    fn push(&mut self, operation: PendingVersionOperation) {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        self.operations.push(QueuedOperation {
            sequence,
            operation,
        });
        if self.operations.len() > MAX_PENDING_OPERATIONS {
            let excess = self.operations.len() - MAX_PENDING_OPERATIONS;
            self.operations.drain(0..excess);
            self.full_scan_sequence = Some(sequence);
        }
    }

    fn snapshot(&self) -> PendingSnapshot {
        PendingSnapshot {
            operations: self
                .operations
                .iter()
                .map(|entry| entry.operation.clone())
                .collect(),
            through_sequence: self.next_sequence,
            full_scan: self
                .full_scan_sequence
                .is_some_and(|sequence| sequence < self.next_sequence),
        }
    }

    fn consume(&mut self, snapshot: &PendingSnapshot) {
        self.operations
            .retain(|entry| entry.sequence >= snapshot.through_sequence);
        if self
            .full_scan_sequence
            .is_some_and(|sequence| sequence < snapshot.through_sequence)
        {
            self.full_scan_sequence = None;
        }
    }
}

#[derive(Default)]
struct StageReport {
    issues: Vec<String>,
    omitted_issues: usize,
}

impl StageReport {
    fn issue(&mut self, message: impl Into<String>) {
        if self.issues.len() < 5 {
            self.issues.push(message.into());
        } else {
            self.omitted_issues += 1;
        }
    }

    fn status_message(self) -> Option<String> {
        if self.issues.is_empty() {
            return None;
        }
        let mut message = format!("部分文件未纳入版本历史：{}", self.issues.join("；"));
        if self.omitted_issues > 0 {
            message.push_str(&format!("；另有 {} 个问题", self.omitted_issues));
        }
        Some(message)
    }
}

pub struct GitService {
    workspace_root: PathBuf,
    git_dir: PathBuf,
    pending: Mutex<PendingQueue>,
    commit_lock: Mutex<()>,
    settings: Mutex<GitSettings>,
    author: Mutex<(String, String)>,
    auto_commit: Mutex<Option<Sender<()>>>,
    last_error: Mutex<Option<String>>,
}

impl GitService {
    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        let workspace_root = workspace_root
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.as_ref().to_path_buf());
        let workspace_root = strip_unc_prefix(workspace_root);
        let git_dir = paths::git_dir(&workspace_root);
        Self {
            workspace_root,
            git_dir,
            pending: Mutex::new(PendingQueue::default()),
            commit_lock: Mutex::new(()),
            settings: Mutex::new(GitSettings::default()),
            author: Mutex::new((DEFAULT_AUTHOR_NAME.into(), DEFAULT_AUTHOR_EMAIL.into())),
            auto_commit: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    pub fn git_dir_path(&self) -> &Path {
        &self.git_dir
    }

    pub fn set_settings(&self, s: GitSettings) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
    pub fn set_author(&self, name: &str, email: &str) {
        let name = if name.trim().is_empty() {
            DEFAULT_AUTHOR_NAME
        } else {
            name.trim()
        };
        let email = if email.trim().is_empty() {
            DEFAULT_AUTHOR_EMAIL
        } else {
            email.trim()
        };
        *self.author.lock().unwrap_or_else(|e| e.into_inner()) = (name.into(), email.into());
    }

    pub fn settings(&self) -> GitSettings {
        self.settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Most recent background/partial-staging error, suitable for showing in
    /// the version-history UI. A clean commit attempt clears the previous one.
    pub fn last_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_last_error(&self, error: Option<String>) {
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = error;
    }

    // ---------- 仓库初始化 ----------

    /// 是否存在可用的 gitdir（`.mochi/git` 或传统 `.git`）。
    pub fn is_valid(&self) -> bool {
        Repository::open(&self.git_dir).is_ok() || self.legacy_repo().is_some()
    }

    /// 工作区根存在传统 `.git` 仓库则返回之（旧版回退规则）。
    fn legacy_repo(&self) -> Option<Repository> {
        let repo = Repository::open(&self.workspace_root).ok()?;
        // Also accept linked worktrees, where `.git` is a file. Repository::open
        // can discover a parent repository too, so only reuse a repository whose
        // worktree is exactly this workspace.
        let workdir = repo.workdir()?.canonicalize().ok().map(strip_unc_prefix)?;
        if same_path(&workdir, &self.workspace_root) {
            Some(repo)
        } else {
            None
        }
    }

    /// 确保仓库存在。旧版回退规则：工作区根存在传统 `.git` 仓库则沿用之（不新建 `.mochi/git`）。
    pub fn ensure_repository(&self) -> Result<()> {
        let result = self.ensure_repository_inner();
        if let Err(error) = &result {
            self.set_last_error(Some(format!("{error:#}")));
        }
        result
    }

    fn ensure_repository_inner(&self) -> Result<()> {
        let use_legacy = self.legacy_repo().is_some();

        if !use_legacy && Repository::open(&self.git_dir).is_err() {
            // 必须用分离式 init：`.mochi/git` 本身即为 gitdir，内部直接包含
            // `HEAD config objects refs …`，不再嵌套 `.git/` 目录。
            // 真实工作区（isomorphic-git 建的）就是这个形状；套一层的话
            // Electron 版去找 `.mochi/git/HEAD` 会扑空，等于两版读不了同一个仓库。
            //
            // 注意 `Repository::init(path)` 会生成嵌套的 `path/.git/` 目录，
            // 与扁平 `.mochi/git/` 仓库布局不兼容，因此这里必须按裸目录布局初始化。
            let gitlink = self.workspace_root.join(".git");
            let gitlink_existed_before = match std::fs::symlink_metadata(&gitlink) {
                Ok(_) => true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("检查工作区 Git 链接失败：{}", gitlink.display()))
                }
            };
            if gitlink_existed_before {
                anyhow::bail!(
                    "工作区已有 .git，但不是可用的本地仓库；为保护现有文件，已跳过初始化: {}",
                    gitlink.display()
                );
            }
            if let Some(parent) = self.git_dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut opts = RepositoryInitOptions::new();
            // `workdir_path` 是必需的：libgit2 对「非裸 + gitdir 不叫 .git」的组合
            // 会直接拒绝（cannot pick working directory…）。
            opts.bare(false)
                .no_dotgit_dir(true)
                .mkpath(true)
                .workdir_path(&self.workspace_root);
            Repository::init_opts(&self.git_dir, &opts)
                .with_context(|| format!("git init 失败: {}", self.git_dir.display()))?;

            // libgit2 会在工作区根目录留一个指向 gitdir 的 `.git` gitlink 文件，
            // 而真实工作区（isomorphic-git 创建）并无此文件。删除它以保持两版目录结构一致：
            // 仓库直接通过 gitdir 路径打开，工作树归属由 `core.worktree` 指定，无需 gitlink。
            if !gitlink_existed_before
                && gitlink_points_to_git_dir(&gitlink, &self.workspace_root, &self.git_dir)
            {
                std::fs::remove_file(&gitlink)
                    .with_context(|| format!("清理 gitlink 失败: {}", gitlink.display()))?;
            }
        }

        let repo = self.open_repository()?;
        let mut config = repo.config()?;

        if !use_legacy {
            let want = self.workspace_root.to_string_lossy().into_owned();
            let current = config.get_string("core.worktree").ok();
            let matches = current.as_deref().is_some_and(|c| {
                c.trim_end_matches(['/', '\\'])
                    .eq_ignore_ascii_case(want.trim_end_matches(std::path::MAIN_SEPARATOR))
            });
            if !matches {
                config.set_str("core.worktree", &want)?;
            }
        }

        // isomorphic-git init 用 defaultBranch:'main'；对尚未有提交的 HEAD 直接改指向
        // （首次提交即落在 main 上）
        if repo.head().is_err() {
            let target = format!("refs/heads/{DEFAULT_BRANCH}");
            let current = repo
                .find_reference("HEAD")
                .ok()
                .and_then(|r| r.symbolic_target().ok().flatten().map(str::to_owned));
            if current.as_deref() != Some(target.as_str()) {
                repo.reference_symbolic("HEAD", &target, true, "set default branch")?;
            }
        }

        // 本地作者配置（只查 Local 级；全局 user.name 存在时仍要写入）。
        // 先算完再写，避免闭包对 config 的不可变借用与 set_str 的可变借用打架。
        let name_missing = config
            .open_level(ConfigLevel::Local)
            .and_then(|c| c.get_string("user.name"))
            .is_err();
        let email_missing = config
            .open_level(ConfigLevel::Local)
            .and_then(|c| c.get_string("user.email"))
            .is_err();
        if name_missing {
            config.set_str("user.name", DEFAULT_AUTHOR_NAME)?;
        }
        if email_missing {
            config.set_str("user.email", DEFAULT_AUTHOR_EMAIL)?;
        }
        Ok(())
    }

    // ---------- 操作入队 ----------

    /// 记录一次文件变更（保存/改名/删除后调用）。
    pub fn mark_change(&self, op: PendingVersionOperation) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.push(op);
    }

    pub fn mark_write(&self, path: impl Into<PathBuf>) {
        self.mark_change(PendingVersionOperation::write(path));
    }

    pub fn pending_count(&self) -> usize {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .operations
            .len()
    }

    // ---------- 提交 ----------

    /// 手动提交。返回 oid；无可提交内容时返回 `None`。
    pub fn commit(&self, message: &str, kind: &str) -> Result<Option<String>> {
        let _commit_guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let result = self.commit_inner(message, kind);
        if let Err(error) = &result {
            self.set_last_error(Some(format!("{error:#}")));
        }
        result
    }

    fn commit_inner(&self, message: &str, kind: &str) -> Result<Option<String>> {
        // 与保留的 Electron 服务行为一致：关闭历史的同时也拦下
        // 手动/AI/退出提交；但用户明确要求的还原仍会记录。
        if !self.settings().version_history_enabled && kind != "restore" {
            return Ok(None);
        }
        let repo = self.open_repository()?;
        let snapshot = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot();
        let mut report = self.stage_pending_or_all(&repo, &snapshot)?;
        self.enforce_staged_index_filters(&repo, &mut report)?;

        let mut index = repo.index()?;
        index.write()?;
        let tree_id = index.write_tree()?;
        let tree = repo.find_tree(tree_id)?;

        // 空提交守卫：索引相对 HEAD 无差异则不提交
        let head_commit = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let head_tree = head_commit.as_ref().and_then(|c| c.tree().ok());
        let diff = repo.diff_tree_to_index(head_tree.as_ref(), Some(&index), None)?;
        if diff.deltas().len() == 0 {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .consume(&snapshot);
            self.set_last_error(report.status_message());
            return Ok(None);
        }

        let auto_message;
        let final_message = format_commit_message(
            if message.trim().is_empty() {
                auto_message = self.create_auto_commit_message();
                &auto_message
            } else {
                message
            },
            kind,
        );
        let author = self
            .author
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let sig = Signature::now(&author.0, &author.1)?;
        let parents: Vec<&git2::Commit> = head_commit.iter().collect();
        let oid = repo.commit(Some("HEAD"), &sig, &sig, &final_message, &tree, &parents)?;

        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .consume(&snapshot);
        self.set_last_error(report.status_message());
        Ok(Some(oid.to_string()))
    }

    /// `定时记录 MM/DD HH:mm · N 个变更`
    pub fn create_auto_commit_message(&self) -> String {
        let pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let timestamp = Local::now().format("%m/%d %H:%M");
        let distinct: HashSet<String> = pending
            .operations
            .iter()
            .map(|entry| {
                let path = &entry.operation.path;
                if cfg!(windows) {
                    path.to_string_lossy().to_lowercase()
                } else {
                    path.to_string_lossy().into_owned()
                }
            })
            .collect();
        let count = if distinct.is_empty() {
            pending.operations.len().max(1)
        } else {
            distinct.len()
        };
        format!("定时记录 {timestamp} · {count} 个变更")
    }

    /// 有变更才提交；后台失败保存在 `last_error()` 中，不能让工作线程崩溃。
    fn try_auto_commit(&self) {
        let s = self.settings();
        if !s.version_history_enabled || !s.auto_commit_enabled {
            return;
        }
        if !self.is_valid() {
            if let Err(error) = self.ensure_repository() {
                self.set_last_error(Some(format!("{error:#}")));
                return;
            }
        }
        match self.has_anything_to_commit() {
            Ok(true) => {}
            Ok(false) => {
                self.set_last_error(None);
                return;
            }
            Err(error) => {
                self.set_last_error(Some(format!("{error:#}")));
                return;
            }
        }
        let _ = self.commit(&self.create_auto_commit_message(), "auto");
    }

    /// 应用退出前的兜底提交（`auto: 退出前自动记录`）。
    pub fn flush_on_exit(&self) -> Result<Option<String>> {
        self.commit("退出前自动记录", "auto")
    }

    fn has_anything_to_commit(&self) -> Result<bool> {
        if self.pending_count() > 0 {
            return Ok(true);
        }
        let repo = self.open_repository()?;
        has_worktree_changes(&repo)
    }

    /// 启动定时自动提交循环（间隔分钟数，最小 1）。
    pub fn start_auto_commit(self: &Arc<Self>) {
        self.stop_auto_commit();
        let s = self.settings();
        if !s.version_history_enabled || !s.auto_commit_enabled {
            return;
        }
        let interval = Duration::from_secs(60 * s.auto_commit_interval_minutes.max(1));

        let (tx, rx) = mpsc::channel::<()>();

        // 线程不能强持有服务，否则服务的 Drop 永远不会运行，旧工作区持续自动提交。
        let this = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("mochi-git-autocommit".into())
            .spawn(move || {
                // 收到停止信号或通道关闭即退出；超时即到点，执行一次。
                while let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(interval) {
                    let Some(service) = this.upgrade() else { break };
                    service.try_auto_commit();
                }
            });
        match spawned {
            Ok(_) => {
                *self.auto_commit.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
            }
            Err(error) => self.set_last_error(Some(format!("启动自动提交失败：{error}"))),
        }
    }

    pub fn stop_auto_commit(&self) {
        if let Some(tx) = self
            .auto_commit
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send(());
        }
    }

    // ---------- 历史 ----------

    /// 最近提交（新→旧）。
    pub fn get_history(&self, limit: usize) -> Result<Vec<GitCommitInfo>> {
        self.get_history_filtered(limit, None, None)
    }

    /// 带过滤的历史：只看动过某个文件的提交、只看某个作者。
    ///
    /// `filepath` 支持绝对路径或工作区相对路径。按文件过滤时逐个提交与其父提交
    /// 比较整棵树差异；笔记工作区规模有限，此方式比维护额外索引更简单可靠。
    pub fn get_history_filtered(
        &self,
        limit: usize,
        filepath: Option<&str>,
        author: Option<&str>,
    ) -> Result<Vec<GitCommitInfo>> {
        let repo = self.open_repository()?;
        if repo.head().is_err() {
            return Ok(Vec::new());
        }
        let rel = filepath
            .map(|path| {
                self.to_rel_path(Path::new(path)).ok_or_else(|| {
                    anyhow::anyhow!(
                        "Git 版本历史只支持工作区内文件；工作区外文件请查看独立恢复快照"
                    )
                })
            })
            .transpose()?;
        let author_needle = author
            .map(|a| a.trim().to_lowercase())
            .filter(|a| !a.is_empty());

        let mut walk = repo.revwalk()?;
        walk.push_head()?;

        let mut out = Vec::new();
        for oid in walk {
            if limit > 0 && out.len() >= limit {
                break;
            }
            let commit = repo.find_commit(oid?)?;

            if let Some(needle) = &author_needle {
                let name = commit.author().name().unwrap_or_default().to_lowercase();
                if !name.contains(needle) {
                    continue;
                }
            }
            if let Some(rel) = &rel {
                if !commit_touches(&repo, &commit, rel)? {
                    continue;
                }
            }

            let message = commit.message().unwrap_or_default().trim_end_matches('\n');
            let kind = get_commit_type(message);
            let sha = commit.id().to_string();
            out.push(GitCommitInfo {
                short_oid: sha[..8.min(sha.len())].to_owned(),
                oid: sha,
                message: message.to_owned(),
                is_key_node: is_key_node(&kind),
                kind,
                author_name: commit.author().name().unwrap_or_default().to_owned(),
                timestamp_ms: commit.author().when().seconds() * 1000,
            });
        }
        Ok(out)
    }

    /// 读取某次提交中指定文件的内容。若文件在该提交中不存在则返回空串
    /// （差异比对的某一侧本来就可能处于“文件尚不存在”的状态）。
    pub fn file_at_commit_or_empty(&self, oid: &str, filepath: &str) -> Result<String> {
        Ok(self.file_at_commit(oid, filepath).unwrap_or_default())
    }

    pub fn file_at_commit(&self, oid: &str, filepath: &str) -> Result<String> {
        let repo = self.open_repository()?;
        let rel = self
            .to_rel_path(Path::new(filepath))
            .ok_or_else(|| anyhow::anyhow!("路径不在工作区内: {filepath}"))?;
        let commit = repo.find_commit(git2::Oid::from_str(oid)?)?;
        let entry = commit.tree()?.get_path(Path::new(&rel))?;
        let blob = repo.find_blob(entry.id())?;
        Ok(String::from_utf8_lossy(blob.content()).into_owned())
    }

    /// 两次提交之间某文件的新旧内容。差异渲染交给上层。
    pub fn file_diff(
        &self,
        filepath: &str,
        old_oid: &str,
        new_oid: &str,
    ) -> Result<(String, String)> {
        Ok((
            self.file_at_commit_or_empty(old_oid, filepath)?,
            self.file_at_commit_or_empty(new_oid, filepath)?,
        ))
    }

    /// 把某次提交里的文件恢复出来。返回落盘路径。
    ///
    /// - `copy`（默认）：写到 `<名>-restored-<时间戳><扩展名>`，不动原文件
    /// - `overwrite`：覆盖原文件。因覆盖恢复属于破坏性操作，覆盖前先自动提交一次快照以便回退。
    pub fn restore_file(&self, filepath: &str, oid: &str, mode: &str) -> Result<PathBuf> {
        let rel = self
            .to_rel_path(Path::new(filepath))
            .ok_or_else(|| anyhow::anyhow!("路径不在工作区内: {filepath}"))?;
        let content = self.file_at_commit(oid, filepath)?;

        if mode == "overwrite" {
            self.commit(&format!("恢复前快照 {rel}"), "manual")?;
            let absolute = self.workspace_root.join(&rel);
            std::fs::write(&absolute, content.as_bytes())?;
            self.mark_change(PendingVersionOperation {
                kind: VersionOpType::Restore,
                path: absolute.clone(),
                old_path: None,
            });
            let short = &oid[..8.min(oid.len())];
            self.commit(&format!("{rel} from {short}"), "restore")?;
            return Ok(absolute);
        }

        // 与 TS 一致：ISO 时间戳里的 : 和 . 换成 -，避免出现非法文件名
        let stamp = jstime_stamp();
        let path = Path::new(&rel);
        let ext = path
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let base = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let restored_rel = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(dir) => dir.join(format!("{base}-restored-{stamp}{ext}")),
            None => PathBuf::from(format!("{base}-restored-{stamp}{ext}")),
        };
        let absolute = self.workspace_root.join(restored_rel);
        if let Some(parent) = absolute.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&absolute, content.as_bytes())?;
        Ok(absolute)
    }

    // ---------- 内部 ----------

    fn open_repository(&self) -> Result<Repository> {
        if let Some(repo) = self.legacy_repo() {
            return Ok(repo);
        }
        Repository::open(&self.git_dir)
            .with_context(|| format!("打开仓库失败: {}", self.git_dir.display()))
    }

    /// With a normal queue, stage only its paths. If the bounded queue overflowed,
    /// stage the whole worktree so evicted operations cannot lose history.
    fn stage_pending_or_all(
        &self,
        repo: &Repository,
        snapshot: &PendingSnapshot,
    ) -> Result<StageReport> {
        if snapshot.full_scan || snapshot.operations.is_empty() {
            return self.stage_whole_worktree(repo);
        }

        let mut report = StageReport::default();
        let mut index = repo.index()?;

        // Process removals before adds (old paths in rename and explicit deletes).
        for op in &snapshot.operations {
            let removal = match op.kind {
                VersionOpType::Delete => Some(&op.path),
                VersionOpType::Rename => op.old_path.as_ref(),
                _ => None,
            };
            if let Some(target) = removal {
                self.remove_index_path(&mut index, target, &mut report);
            }
        }

        let mut touched: HashSet<String> = HashSet::new();
        for op in &snapshot.operations {
            for path in [op.old_path.as_ref(), Some(&op.path)].into_iter().flatten() {
                let Some(rel) = self.to_rel_path(path) else {
                    continue;
                };
                if !touched.insert(path_key(&rel)) {
                    continue;
                }
                if op.kind == VersionOpType::Delete
                    || (op.kind == VersionOpType::Rename && Some(path) == op.old_path.as_ref())
                {
                    continue;
                }
                self.stage_add_or_update(repo, &mut index, path, &mut report);
            }
        }
        index.write()?;
        Ok(report)
    }

    fn stage_add_or_update(
        &self,
        repo: &Repository,
        index: &mut git2::Index,
        absolute: &Path,
        report: &mut StageReport,
    ) {
        if !self.should_track_path(absolute) {
            return;
        }
        let Some(rel) = self.to_rel_path(absolute) else {
            return;
        };
        let rel_path = Path::new(&rel);
        let full_path = self.workspace_root.join(rel_path);
        if index.get_path(rel_path, 0).is_none() {
            match repo.is_path_ignored(rel_path) {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => {
                    report.issue(format!("检查 {rel} 的忽略规则失败：{error}"));
                    return;
                }
            }
        }
        let metadata = match std::fs::metadata(&full_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.remove_index_rel_path(index, rel_path, report);
                return;
            }
            Err(error) => {
                report.issue(format!("读取 {rel} 失败：{error}"));
                return;
            }
        };
        if !metadata.is_file() {
            self.remove_index_rel_path(index, rel_path, report);
            return;
        }

        let maximum = self.settings().max_file_size_bytes;
        if maximum > 0 && metadata.len() > maximum {
            report.issue(format!(
                "跳过 {rel}（{} 字节，限制 {} 字节）",
                metadata.len(),
                maximum
            ));
            // In particular, do not remove a previously tracked entry here:
            // it represents the last snapshot that fit within the configured cap.
            return;
        }

        if let Err(error) = index.add_path(rel_path) {
            report.issue(format!("暂存 {rel} 失败：{error}"));
        }
    }

    fn remove_index_path(
        &self,
        index: &mut git2::Index,
        absolute: &Path,
        report: &mut StageReport,
    ) {
        if let Some(rel) = self.to_rel_path(absolute) {
            self.remove_index_rel_path(index, Path::new(&rel), report);
        }
    }

    fn remove_index_rel_path(&self, index: &mut git2::Index, rel: &Path, report: &mut StageReport) {
        if index.get_path(rel, 0).is_none() {
            return;
        }
        if let Err(error) = index.remove_path(rel) {
            report.issue(format!("移除 {} 失败：{error}", rel.display()));
        }
    }

    fn stage_whole_worktree(&self, repo: &Repository) -> Result<StageReport> {
        let mut report = StageReport::default();
        let mut index = repo.index()?;
        let mut opts = status_options();
        for entry in repo.statuses(Some(&mut opts))?.iter() {
            let Ok(rel) = entry.path() else { continue };
            let full = self.workspace_root.join(rel);
            let status = entry.status();

            if status.intersects(Status::WT_NEW | Status::WT_MODIFIED) {
                if self.should_track_path(&full) {
                    self.stage_add_or_update(repo, &mut index, &full, &mut report);
                }
            } else if status.contains(Status::WT_DELETED) {
                // 已删除路径若曾被跟踪则从索引移除（不受当前过滤规则影响，因其可能早在历史中存在）
                self.remove_index_rel_path(&mut index, Path::new(rel), &mut report);
            }
        }
        index.write()?;
        Ok(report)
    }

    /// Apply the file-size and path-scope policy to every staged addition or
    /// modification, including entries staged outside this service. Measuring
    /// the Git blob is important: the working tree can already be clean while
    /// the index still contains an oversized staged version.
    fn enforce_staged_index_filters(
        &self,
        repo: &Repository,
        report: &mut StageReport,
    ) -> Result<()> {
        let settings = self.settings();
        let head_commit = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
        let head_tree = head_commit.as_ref().and_then(|commit| commit.tree().ok());
        let index = repo.index()?;
        let diff = repo.diff_tree_to_index(head_tree.as_ref(), Some(&index), None)?;
        let mut filtered = Vec::new();
        let mut filtered_paths = HashSet::new();

        for delta in diff.deltas() {
            let Some(path) = delta.new_file().path() else {
                continue;
            };
            let Some(entry) = index.get_path(path, 0) else {
                continue;
            };
            // A gitlink points at a commit object rather than a file blob.
            if entry.mode & 0o170000 == 0o160000 {
                continue;
            }

            let head_tracks_path = head_tree
                .as_ref()
                .is_some_and(|tree| tree.get_path(path).is_ok());
            let absolute = self.workspace_root.join(path);
            let reason = if !self.should_track_path(&absolute) {
                Some(format!("跳过工作区内部或越界路径 {}", path.display()))
            } else if !head_tracks_path {
                match repo.is_path_ignored(path) {
                    Ok(true) => Some(format!("跳过被 Git 忽略的文件 {}", path.display())),
                    Ok(false) => None,
                    Err(error) => Some(format!(
                        "检查 {} 的 Git 忽略规则失败，已跳过暂存项：{error}",
                        path.display()
                    )),
                }
            } else {
                None
            };

            // Validate each staged file object independently, even when the
            // configured size limit is unlimited. One missing/corrupt object
            // must not make write_tree fail for unrelated valid files.
            let reason = match (reason, repo.find_blob(entry.id)) {
                (Some(reason), _) => Some(reason),
                (None, Ok(blob)) if settings.max_file_size_bytes > 0 => {
                    let size = blob.size() as u64;
                    (size > settings.max_file_size_bytes).then(|| {
                        format!(
                            "跳过 {}（Git 索引内容 {} 字节，限制 {} 字节）",
                            path.display(),
                            size,
                            settings.max_file_size_bytes
                        )
                    })
                }
                (None, Ok(_)) => None,
                (None, Err(error)) => Some(format!(
                    "读取 {} 的 Git 暂存对象失败，已跳过暂存项：{error}",
                    path.display()
                )),
            };

            if let Some(reason) = reason {
                let path = path.to_path_buf();
                if filtered_paths.insert(path.clone()) {
                    filtered.push((path, reason));
                }
            }
        }
        drop(diff);
        drop(index);

        if filtered.is_empty() {
            return Ok(());
        }

        // reset_default uses glob pathspecs. Notebook names often contain [];
        // restoring entries by exact path must not unstage a different small file.
        let mut head_index = git2::Index::new()?;
        if let Some(tree) = head_tree.as_ref() {
            head_index.read_tree(tree)?;
        }
        let mut index = repo.index()?;
        for (path, reason) in filtered {
            let restore = if let Some(entry) = head_index.get_path(&path, 0) {
                index.add(&entry)
            } else if index.get_path(&path, 0).is_some() {
                index.remove_path(&path)
            } else {
                Ok(())
            };
            if let Err(error) = restore {
                report.issue(format!("{reason}；恢复暂存项失败：{error}"));
                // If HEAD's entry could not be restored, remove the bad staged
                // object as a last resort. Its prior version remains in Git
                // history, and this lets unrelated entries still be committed.
                if index.get_path(&path, 0).is_some() {
                    match index.remove_path(&path) {
                        Ok(()) => report.issue(format!(
                            "无法恢复 {} 的 HEAD 索引项，已移除损坏暂存项",
                            path.display()
                        )),
                        Err(remove_error) => report.issue(format!(
                            "移除 {} 的损坏暂存项失败：{remove_error}",
                            path.display()
                        )),
                    }
                }
            } else {
                report.issue(reason);
            }
        }
        index.write()?;
        Ok(())
    }

    /// 跟踪范围：排除 `.git/`、`.mochi/`、`*.backup`；其余交给 `.gitignore` 规则。
    fn should_track_path(&self, absolute: &Path) -> bool {
        match self.to_rel_path(absolute) {
            None => false,
            Some(rel) => {
                let path = Path::new(&rel);
                let has_internal_dir = path.components().any(|component| {
                    let component = component.as_os_str().to_string_lossy();
                    if cfg!(windows) {
                        component.eq_ignore_ascii_case(".git")
                            || component.eq_ignore_ascii_case(".mochi")
                    } else {
                        component == ".git" || component == ".mochi"
                    }
                });
                let backup = if cfg!(windows) {
                    rel.to_lowercase().ends_with(".backup")
                } else {
                    rel.ends_with(".backup")
                };
                !has_internal_dir && !backup
            }
        }
    }

    /// Absolute or workspace-relative path → forward-slash workspace path.
    /// Missing paths are supported for delete events, but unresolved `..` paths
    /// are rejected so they cannot escape the workspace lexically.
    fn to_rel_path(&self, path: &Path) -> Option<String> {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        };
        let full = match full.canonicalize() {
            Ok(path) => strip_unc_prefix(path),
            Err(_) => {
                if path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir)
                {
                    return None;
                }
                let mut suffix = Vec::new();
                let mut ancestor = full.as_path();
                while !ancestor.exists() {
                    suffix.push(ancestor.file_name()?.to_os_string());
                    ancestor = ancestor.parent()?;
                }
                let mut resolved = strip_unc_prefix(ancestor.canonicalize().ok()?);
                for component in suffix.iter().rev() {
                    resolved.push(component);
                }
                resolved
            }
        };
        let rel = full.strip_prefix(&self.workspace_root).ok()?;
        if rel.as_os_str().is_empty() {
            return None;
        }
        Some(paths::to_forward_slashes(&rel.to_string_lossy()))
    }
}

impl Drop for GitService {
    fn drop(&mut self) {
        self.stop_auto_commit();
    }
}

/// 检查此提交是否改动了该文件：与首个父提交比较整棵树；根提交则检查树中是否包含该路径。
fn commit_touches(repo: &Repository, commit: &git2::Commit, rel: &str) -> Result<bool> {
    let tree = commit.tree()?;
    let parent_tree = commit.parent(0).ok().and_then(|p| p.tree().ok());
    let diff = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None)?;
    let target = Path::new(rel);
    Ok(diff
        .deltas()
        .any(|d| d.new_file().path() == Some(target) || d.old_file().path() == Some(target)))
}

/// 文件名安全的时间戳：ISO 串里的 : 和 . 换成 -（Windows 不允许冒号）。
fn jstime_stamp() -> String {
    crate::jstime::now().replace([':', '.'], "-")
}

fn status_options() -> StatusOptions {
    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false);
    opts
}

pub fn has_worktree_changes(repo: &Repository) -> Result<bool> {
    let mut opts = status_options();
    Ok(repo
        .statuses(Some(&mut opts))?
        .iter()
        .any(|e| !e.status().contains(Status::IGNORED)))
}

fn gitlink_points_to_git_dir(gitlink: &Path, worktree: &Path, git_dir: &Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(gitlink) else {
        return false;
    };
    if !metadata.file_type().is_file() {
        return false;
    }
    let Ok(contents) = std::fs::read_to_string(gitlink) else {
        return false;
    };
    let Some(target) = contents
        .trim()
        .strip_prefix("gitdir:")
        .map(str::trim)
        .filter(|target| !target.is_empty())
    else {
        return false;
    };
    let target = Path::new(target);
    let target = if target.is_absolute() {
        target.to_path_buf()
    } else {
        worktree.join(target)
    };
    let Ok(target) = target.canonicalize() else {
        return false;
    };
    let Ok(git_dir) = git_dir.canonicalize() else {
        return false;
    };
    same_path(strip_unc_prefix(target), strip_unc_prefix(git_dir))
}

#[cfg(test)]
mod tests;
