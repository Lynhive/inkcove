//! index.db 可删除重建；单连接串行访问，保持 better-sqlite3 的同步语义。

use crate::paths::strip_verbatim_prefix as strip_unc_prefix;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::note_parser::{self, MAX_INDEXABLE_FILE_SIZE};

mod quick_open;
pub use quick_open::QuickOpenFile;
mod file_events;

/// 与旧版 `IGNORED_DIRS` 一致（`.git`/`.mochi` 等点目录另由前缀规则覆盖）。
const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    ".mochi",
    "dist",
    "dist-electron",
    "release",
    "build",
    "out",
    ".next",
    ".cache",
    "target",
    "vendor",
    "coverage",
];

// 解析语义变化时递增，让旧笔记重建一次索引，后续扫描继续按 mtime 和大小跳过未改文件。
const NOTE_PARSER_REVISION: &str = "6";

/// 三个版本共用 `index.db`。修改表结构时需兼容已有数据库和其他版本的读取方式。
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS notes (
  id INTEGER PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  rel_path TEXT NOT NULL,
  title TEXT NOT NULL,
  extension TEXT NOT NULL,
  size INTEGER NOT NULL,
  mtime_ms INTEGER NOT NULL,
  indexed_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_notes_rel ON notes(rel_path);
CREATE INDEX IF NOT EXISTS idx_notes_title ON notes(title);

CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
  title,
  body,
  tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE IF NOT EXISTS links (
  source_id INTEGER NOT NULL,
  target_raw TEXT NOT NULL,
  target_key TEXT NOT NULL,
  target_id INTEGER,
  kind TEXT NOT NULL,
  heading TEXT,
  block_id TEXT,
  alias TEXT,
  line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_links_source ON links(source_id);
CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_id);
CREATE INDEX IF NOT EXISTS idx_links_key ON links(target_key);

CREATE TABLE IF NOT EXISTS tags (
  note_id INTEGER NOT NULL,
  tag TEXT NOT NULL,
  tag_lower TEXT NOT NULL,
  source TEXT NOT NULL,
  line INTEGER
);
CREATE INDEX IF NOT EXISTS idx_tags_note ON tags(note_id);
CREATE INDEX IF NOT EXISTS idx_tags_lower ON tags(tag_lower);

CREATE TABLE IF NOT EXISTS properties (
  note_id INTEGER NOT NULL,
  key TEXT NOT NULL,
  value TEXT NOT NULL,
  value_type TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_props_note ON properties(note_id);
CREATE INDEX IF NOT EXISTS idx_props_key ON properties(key);

CREATE TABLE IF NOT EXISTS headings (
  note_id INTEGER NOT NULL,
  level INTEGER NOT NULL,
  text TEXT NOT NULL,
  line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_headings_note ON headings(note_id);

CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

#[derive(Debug, Clone, PartialEq)]
pub struct FtsCandidate {
    pub path: String,
    pub title: String,
    pub rel_path: String,
    pub mtime_ms: i64,
    pub rank: f64,
}

/// 一条已索引的笔记链接。字段与 Electron `NoteLink` 保持一致，供反向链接面板复用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteLink {
    pub source_path: PathBuf,
    pub source_title: String,
    pub target_raw: String,
    pub target_path: Option<PathBuf>,
    pub kind: String,
    pub heading: Option<String>,
    pub block_id: Option<String>,
    pub alias: Option<String>,
    pub line: usize,
    pub context: String,
}

/// 正文提到了目标标题、但没有建立链接的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlinkedMention {
    pub source_path: PathBuf,
    pub source_title: String,
    pub line: usize,
    pub context: String,
}

pub struct MetadataIndexService {
    workspace_path: PathBuf,
    conn: Mutex<Option<Connection>>,
    full_index_cancelled: AtomicBool,
}

/// 后台全量索引的进度快照。`processed` 是已扫描的候选文件数，`indexed` 是本轮
/// 实际写入 SQLite 的文件数；未变化的文件同样会计入 `processed`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullIndexProgress {
    pub processed: usize,
    pub total: usize,
    pub indexed: usize,
}

impl MetadataIndexService {
    pub fn new(workspace_path: impl AsRef<Path>) -> Self {
        let workspace_path = workspace_path
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| workspace_path.as_ref().to_path_buf());
        Self {
            workspace_path: strip_unc_prefix(workspace_path),
            conn: Mutex::new(None),
            full_index_cancelled: AtomicBool::new(false),
        }
    }

    pub fn workspace_path(&self) -> &Path {
        &self.workspace_path
    }

    // ---------- 生命周期 ----------

    pub fn open(&self) -> Result<()> {
        let mut slot = self.lock();
        if slot.is_some() {
            return Ok(());
        }
        let mochi_dir = self.workspace_path.join(".mochi");
        std::fs::create_dir_all(&mochi_dir)?;

        let conn = Connection::open(mochi_dir.join("index.db"))
            .with_context(|| format!("打开索引失败: {}", mochi_dir.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)
            .context("建表失败（FTS5 可用？）")?;

        *slot = Some(conn);
        self.full_index_cancelled.store(false, Ordering::Release);
        Ok(())
    }

    /// Stop old workspace scans without waiting for the database mutex.
    /// Opening a new connection makes this service available for indexing again.
    pub fn cancel_full_index(&self) {
        self.full_index_cancelled.store(true, Ordering::Release);
    }

    pub fn close(&self) {
        self.cancel_full_index();
        *self.lock() = None;
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- 索引写入 ----------

    /// 全量索引（幂等，mtime+size 未变的跳过）。返回实际更新的文件数。
    pub fn run_full_index(&self) -> Result<usize> {
        self.run_full_index_with_progress(|_| {})
    }

    /// 带进度回调的全量索引。回调在调用方线程执行，适合后台任务将进度投递给 UI；
    /// 不在 UI 线程中调用这个方法。
    pub fn run_full_index_with_progress(
        &self,
        mut on_progress: impl FnMut(FullIndexProgress),
    ) -> Result<usize> {
        let cancellation = Some(&self.full_index_cancelled);
        check_index_cancellation(cancellation)?;
        let mut slot = self.lock();
        check_index_cancellation(cancellation)?;
        let conn = slot.as_mut().context("索引未打开：先调用 open()")?;
        // WAL 索引库可被多个进程同时打开；先读再升级写事务可能直接 SQLITE_BUSY，
        // 预先取得写锁才能让 busy_timeout 等待其他进程提交。
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_index_cancellation(cancellation)?;

        let parser_revision: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key = 'note_parser_revision'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let parser_changed = parser_revision.as_deref() != Some(NOTE_PARSER_REVISION);

        let mut known: HashMap<String, (i64, i64, i64)> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT id, path, mtime_ms, size FROM notes")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    (
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ),
                ))
            })?;
            for row in rows {
                check_index_cancellation(cancellation)?;
                let (path, entry) = row?;
                known.insert(path, entry);
            }
        }

        let files =
            file_events::collect_indexable_files(&self.workspace_path, &self.full_index_cancelled)?;
        let total = files.len();
        let mut count = 0usize;
        let mut seen: HashSet<String> = HashSet::new();
        on_progress(FullIndexProgress {
            processed: 0,
            total,
            indexed: 0,
        });
        for (offset, file_path) in files.into_iter().enumerate() {
            check_index_cancellation(cancellation)?;
            let key = file_path.to_string_lossy().into_owned();
            seen.insert(key.to_lowercase());

            if let Ok(meta) = std::fs::metadata(&file_path) {
                if meta.len() > MAX_INDEXABLE_FILE_SIZE {
                    remove_note_in(&tx, &file_path)?;
                } else {
                    let mtime_ms = mtime_millis(&meta);
                    let unchanged = !parser_changed
                        && known.get(&key).is_some_and(|(_, prev_mtime, prev_size)| {
                            *prev_mtime == mtime_ms && *prev_size == meta.len() as i64
                        });
                    if !unchanged {
                        if let Ok(content) = std::fs::read_to_string(&file_path) {
                            self.write_note(
                                &tx,
                                &file_path,
                                &content,
                                meta.len() as i64,
                                mtime_ms,
                            )?;
                            count += 1;
                        }
                    }
                }
            }

            let processed = offset + 1;
            if processed == total || processed % 20 == 0 {
                on_progress(FullIndexProgress {
                    processed,
                    total,
                    indexed: count,
                });
            }
        }

        for (path, (id, _, _)) in &known {
            check_index_cancellation(cancellation)?;
            if seen.contains(&path.to_lowercase()) {
                continue;
            }
            clear_note_relations(&tx, *id)?;
            tx.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        }

        resolve_links_in_cancellable(&tx, cancellation)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('indexed_at', ?1)",
            [crate::jstime::now_millis().to_string()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('note_parser_revision', ?1)",
            [NOTE_PARSER_REVISION],
        )?;
        check_index_cancellation(cancellation)?;
        tx.commit()?;
        on_progress(FullIndexProgress {
            processed: total,
            total,
            indexed: count,
        });
        Ok(count)
    }

    /// 增量索引单文件（watcher 回调）。文件不存在时转为移除。
    pub fn index_single_file(&self, file_path: impl AsRef<Path>) -> Result<bool> {
        Ok(self.index_files(std::iter::once(file_path.as_ref()))? > 0)
    }

    /// watcher 的每批改动共享一个事务、一次链接解析。文件缺失就清掉过期条目；
    /// 偶发的读取失败则保留原样。
    pub fn index_files<I, P>(&self, paths: I) -> Result<usize>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .map(|p| self.resolve_query_path(p.as_ref()))
            .filter(|p| {
                note_parser::indexable_extensions().contains(extension_of(p).as_str())
                    && self.is_inside_workspace(p)
            })
            .collect();
        file_events::apply_index_mutations(self, paths, Vec::new(), Vec::new(), Vec::new())
    }

    pub fn remove_from_index(&self, file_path: impl AsRef<Path>) -> Result<bool> {
        let path = self.resolve_query_path(file_path.as_ref());
        let mut slot = self.lock();
        let conn = slot.as_mut().context("索引未打开：先调用 open()")?;
        remove_from_index_in(conn, &path)
    }

    fn write_note(
        &self,
        conn: &Connection,
        file_path: &Path,
        content: &str,
        size: i64,
        mtime_ms: i64,
    ) -> Result<()> {
        let path_str = file_path.to_string_lossy().into_owned();
        let rel_path = crate::paths::to_forward_slashes(
            &file_path
                .strip_prefix(&self.workspace_path)
                .unwrap_or(file_path)
                .to_string_lossy(),
        );
        let extension = extension_of(file_path);
        let parsed = note_parser::parse_note(&path_str, content);
        let now = crate::jstime::now_millis();

        let existing: Option<i64> = conn
            .query_row("SELECT id FROM notes WHERE path = ?1", [&path_str], |r| {
                r.get(0)
            })
            .optional()?;

        let note_id = match existing {
            Some(id) => {
                conn.execute(
                    "UPDATE notes SET rel_path = ?1, title = ?2, extension = ?3,
                                      size = ?4, mtime_ms = ?5, indexed_at = ?6
                     WHERE id = ?7",
                    rusqlite::params![rel_path, parsed.title, extension, size, mtime_ms, now, id],
                )?;
                clear_note_relations(conn, id)?;
                id
            }
            None => {
                conn.execute(
                    "INSERT INTO notes (path, rel_path, title, extension, size, mtime_ms, indexed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    rusqlite::params![
                        path_str, rel_path, parsed.title, extension, size, mtime_ms, now
                    ],
                )?;
                conn.last_insert_rowid()
            }
        };

        let search_body = if note_parser::note_extensions().contains(extension.as_str()) {
            crate::documents::markdown_scan::mask_html_comments(&parsed.body)
        } else {
            parsed.body.clone()
        };
        conn.execute(
            "INSERT INTO notes_fts (rowid, title, body) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                note_id,
                note_parser::segment_cjk(&parsed.title),
                note_parser::segment_cjk(&search_body)
            ],
        )?;

        for link in &parsed.links {
            conn.execute(
                "INSERT INTO links (source_id, target_raw, target_key, target_id, kind, heading, block_id, alias, line)
                 VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    note_id, link.target_raw, link.target_key, link.kind,
                    link.heading, link.block_id, link.alias, link.line
                ],
            )?;
        }

        let mut seen_tags: HashSet<String> = HashSet::new();
        for tag in &parsed.tags {
            let lower = tag.tag.to_lowercase();
            let dedupe_key = format!(
                "{lower}:{}",
                tag.line
                    .map(|l| l.to_string())
                    .unwrap_or_else(|| "fm".into())
            );
            if !seen_tags.insert(dedupe_key) {
                continue;
            }
            conn.execute(
                "INSERT INTO tags (note_id, tag, tag_lower, source, line) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![note_id, tag.tag, lower, tag.source, tag.line],
            )?;
        }

        for property in &parsed.properties {
            conn.execute(
                "INSERT INTO properties (note_id, key, value, value_type) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![note_id, property.key, property.value, property.value_type],
            )?;
        }

        for heading in &parsed.headings {
            conn.execute(
                "INSERT INTO headings (note_id, level, text, line) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![note_id, heading.level, heading.text, heading.line],
            )?;
        }
        Ok(())
    }

    /// `links.target_id` 补齐：完整相对路径 → 去扩展名 → 文件名 → 标题 逐级回退。
    pub fn resolve_links(&self) -> Result<()> {
        let mut slot = self.lock();
        let conn = slot.as_mut().context("索引未打开：先调用 open()")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        resolve_links_in(&tx)?;
        tx.commit()?;
        Ok(())
    }

    // ---------- 笔记关系查询 ----------

    /// 其他笔记中指向 `target_path` 的链接；同一篇笔记内的自链接不计入。
    pub fn get_backlinks(&self, target_path: impl AsRef<Path>) -> Result<Vec<NoteLink>> {
        self.query_links_to(target_path.as_ref(), false)
    }

    /// 返回所有指向 `target_path` 的链接，包括目标笔记自身的自引用。
    ///
    /// 普通反向链接面板仍使用 [`Self::get_backlinks`] 排除自链；文件改名时
    /// 则必须同时改写自身正文中的链接，因此提供这个单独的查询契约。
    pub fn get_links_to(&self, target_path: impl AsRef<Path>) -> Result<Vec<NoteLink>> {
        self.query_links_to(target_path.as_ref(), true)
    }

    /// 返回移动或重命名 `target_path`（单文件或整个文件夹）时需要参与路径重算的全部候选链接：
    /// 1. 指向目标文件（或目标文件夹内任意文档）的反向链接与自引用；
    /// 2. 被移动文件（或被移动文件夹内文档）自身的出链（跨目录移动时需重算其相对路径）；
    /// 3. `target_key` 含目标文件名/目录名的未解析资源链接（图片、PDF、`inkcove://` 或同名兄弟笔记）。
    pub fn get_links_for_rename(&self, target_path: impl AsRef<Path>) -> Result<Vec<NoteLink>> {
        let raw_target = target_path.as_ref();
        let is_dir = raw_target.is_dir();
        let resolved = self.resolve_query_path(raw_target);
        let dir_name_lower = resolved
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem_lower = resolved
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        let slot = self.lock();
        let conn = slot.as_ref().context("索引未打开：先调用 open()")?;
        let mut stmt = conn.prepare(
            "SELECT n.path, n.title, l.target_raw, l.target_key, l.kind, l.heading, l.block_id, l.alias, l.line, t.path
             FROM links l
             JOIN notes n ON n.id = l.source_id
             LEFT JOIN notes t ON t.id = l.target_id
             ORDER BY n.rel_path, l.line",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                PathBuf::from(r.get::<_, String>(0)?),
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, i64>(8)?.max(0) as usize,
                r.get::<_, Option<String>>(9)?.map(PathBuf::from),
            ))
        })?;

        let mut out = Vec::new();
        for row in rows {
            let (
                source_path,
                source_title,
                target_raw,
                target_key,
                kind,
                heading,
                block_id,
                alias,
                line,
                resolved_target,
            ) = row?;
            let matched = if is_dir {
                resolved_target
                    .as_deref()
                    .is_some_and(|tp| crate::paths::path_is_within(&resolved, tp))
                    || crate::paths::path_is_within(&resolved, &source_path)
                    || (!dir_name_lower.is_empty() && target_key.contains(&dir_name_lower))
            } else {
                resolved_target
                    .as_deref()
                    .is_some_and(|tp| crate::paths::paths_equal(tp, &resolved))
                    || crate::paths::paths_equal(&source_path, &resolved)
                    || (!stem_lower.is_empty() && target_key.contains(&stem_lower))
                    || (!dir_name_lower.is_empty() && target_key.contains(&dir_name_lower))
            };
            if matched {
                out.push(NoteLink {
                    source_path,
                    source_title,
                    target_raw,
                    target_path: resolved_target,
                    kind,
                    heading,
                    block_id,
                    alias,
                    line,
                    context: String::new(),
                });
            }
        }
        Ok(out)
    }

    fn query_links_to(&self, target_path: &Path, include_self: bool) -> Result<Vec<NoteLink>> {
        let resolved = self.resolve_query_path(target_path);
        let resolved_text = resolved.to_string_lossy().into_owned();
        let rows = {
            let slot = self.lock();
            let conn = slot.as_ref().context("索引未打开：先调用 open()")?;
            let Some(target_id) = conn
                .query_row(
                    "SELECT id FROM notes WHERE path = ?1",
                    [&resolved_text],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            else {
                return Ok(Vec::new());
            };

            let sql = if include_self {
                "SELECT n.path, n.title, l.target_raw, l.kind, l.heading, l.block_id, l.alias, l.line
                 FROM links l
                 JOIN notes n ON n.id = l.source_id
                 WHERE l.target_id = ?1
                 ORDER BY n.rel_path, l.line"
            } else {
                "SELECT n.path, n.title, l.target_raw, l.kind, l.heading, l.block_id, l.alias, l.line
                 FROM links l
                 JOIN notes n ON n.id = l.source_id
                 WHERE l.target_id = ?1 AND l.source_id != ?1
                 ORDER BY n.rel_path, l.line"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt
                .query_map([target_id], |r| {
                    Ok(NoteLink {
                        source_path: PathBuf::from(r.get::<_, String>(0)?),
                        source_title: r.get(1)?,
                        target_raw: r.get(2)?,
                        target_path: Some(resolved.clone()),
                        kind: r.get(3)?,
                        heading: r.get(4)?,
                        block_id: r.get(5)?,
                        alias: r.get(6)?,
                        line: r.get::<_, i64>(7)?.max(0) as usize,
                        context: String::new(),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };

        Ok(rows
            .into_iter()
            .map(|mut link| {
                link.context = read_context(&link.source_path, link.line);
                link
            })
            .collect())
    }

    /// `source_path` 中的全部链接，包括目标尚未创建的悬空链接。
    pub fn get_outgoing_links(&self, source_path: impl AsRef<Path>) -> Result<Vec<NoteLink>> {
        let resolved = self.resolve_query_path(source_path.as_ref());
        let resolved_text = resolved.to_string_lossy().into_owned();
        let slot = self.lock();
        let conn = slot.as_ref().context("索引未打开：先调用 open()")?;
        let Some((source_id, source_title)) = conn
            .query_row(
                "SELECT id, title FROM notes WHERE path = ?1",
                [&resolved_text],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            return Ok(Vec::new());
        };

        let mut stmt = conn.prepare(
            "SELECT l.target_raw, l.kind, l.heading, l.block_id, l.alias, l.line, t.path
             FROM links l
             LEFT JOIN notes t ON t.id = l.target_id
             WHERE l.source_id = ?1
             ORDER BY l.line",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok(NoteLink {
                    source_path: resolved.clone(),
                    source_title: source_title.clone(),
                    target_raw: r.get(0)?,
                    target_path: r.get::<_, Option<String>>(6)?.map(PathBuf::from),
                    kind: r.get(1)?,
                    heading: r.get(2)?,
                    block_id: r.get(3)?,
                    alias: r.get(4)?,
                    line: r.get::<_, i64>(5)?.max(0) as usize,
                    context: String::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// 正文里出现了目标笔记标题、但没有建立链接的位置。每篇来源笔记最多返回一条。
    pub fn get_unlinked_mentions(
        &self,
        target_path: impl AsRef<Path>,
    ) -> Result<Vec<UnlinkedMention>> {
        let resolved = self.resolve_query_path(target_path.as_ref());
        let resolved_text = resolved.to_string_lossy().into_owned();
        let (target_id, target_title, linked_sources, candidates) = {
            let slot = self.lock();
            let conn = slot.as_ref().context("索引未打开：先调用 open()")?;
            let Some((target_id, target_title)) = conn
                .query_row(
                    "SELECT id, title FROM notes WHERE path = ?1",
                    [&resolved_text],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
            else {
                return Ok(Vec::new());
            };
            if target_title.encode_utf16().count() < 2 {
                return Ok(Vec::new());
            }

            let linked_sources = {
                let mut stmt =
                    conn.prepare("SELECT DISTINCT source_id FROM links WHERE target_id = ?1")?;
                let sources = stmt
                    .query_map([target_id], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<HashSet<_>>>()?;
                sources
            };
            let fts_query = note_parser::build_fts_query_from_terms([target_title.as_str()]);
            if fts_query.is_empty() {
                return Ok(Vec::new());
            }
            let candidates = {
                let mut stmt = conn.prepare(
                    "SELECT n.id, n.path, n.title
                     FROM notes_fts
                     JOIN notes n ON n.id = notes_fts.rowid
                     WHERE notes_fts MATCH ?1
                     LIMIT 200",
                )?;
                let rows = stmt
                    .query_map([fts_query], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            PathBuf::from(r.get::<_, String>(1)?),
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            (target_id, target_title, linked_sources, candidates)
        };

        let needle = target_title.to_lowercase();
        let wiki_prefix = format!("[[{target_title}");
        let mut mentions = Vec::new();
        for (candidate_id, source_path, source_title) in candidates {
            if candidate_id == target_id || linked_sources.contains(&candidate_id) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&source_path) else {
                continue;
            };
            if let Some((index, line)) = content.lines().enumerate().find(|(_, line)| {
                line.to_lowercase().contains(&needle)
                    && !line.contains(&wiki_prefix)
                    && !line.contains("](")
            }) {
                mentions.push(UnlinkedMention {
                    source_path,
                    source_title,
                    line: index + 1,
                    context: trim_to_chars(line, 240),
                });
            }
        }
        Ok(mentions)
    }

    // ---------- FTS 候选查询 ----------

    /// 用 FTS 缩小候选集并带出 bm25。返回 `None` 表示索引不可用或查询无法转为
    /// FTS 表达式，此时由调用方回退全量扫描。
    pub fn find_fts_candidates(&self, terms: &[String], limit: usize) -> Option<Vec<FtsCandidate>> {
        let slot = self.lock();
        let conn = slot.as_ref()?;
        let fts_query = note_parser::build_fts_query_from_terms(terms.iter().map(String::as_str));
        if fts_query.is_empty() {
            return None;
        }
        let candidate_limit = (limit * 6).max(200);

        let mut stmt = conn
            .prepare(
                "SELECT n.path, n.title, n.rel_path, n.mtime_ms, bm25(notes_fts, 4.0, 1.0)
                 FROM notes_fts
                 JOIN notes n ON n.id = notes_fts.rowid
                 WHERE notes_fts MATCH ?1
                 ORDER BY rank
                 LIMIT ?2",
            )
            .ok()?;
        let rows = stmt
            .query_map(rusqlite::params![fts_query, candidate_limit as i64], |r| {
                Ok(FtsCandidate {
                    path: r.get(0)?,
                    title: r.get(1)?,
                    rel_path: r.get(2)?,
                    mtime_ms: r.get(3)?,
                    rank: r.get(4)?,
                })
            })
            // 查询语法异常 → 调用方回退全量扫描
            .ok()?;
        rows.collect::<rusqlite::Result<Vec<_>>>().ok()
    }

    /// 状态栏只需要计数，不必克隆整库路径、标题及元数据。
    pub fn indexed_file_count(&self) -> usize {
        let slot = self.lock();
        slot.as_ref()
            .and_then(|conn| {
                conn.query_row("SELECT count(*) FROM notes", [], |r| r.get::<_, i64>(0))
                    .ok()
            })
            .unwrap_or(0)
            .max(0) as usize
    }

    /// 全部已索引文件（FTS 不可用时全量扫描的清单）。
    pub fn search_notes_by_title(&self, query: &str, limit: usize) -> Vec<FtsCandidate> {
        let slot = self.lock();
        let Some(conn) = slot.as_ref() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare("SELECT path,title,rel_path,mtime_ms FROM notes WHERE extension IN ('.md','.markdown','.mdx') AND instr(lower(title),lower(?1)) > 0 ORDER BY lower(title)=lower(?1) DESC, mtime_ms DESC, rel_path LIMIT ?2") else { return Vec::new() };
        let rows = stmt.query_map(rusqlite::params![query.trim(), limit.min(50) as i64], |r| {
            Ok(FtsCandidate {
                path: r.get(0)?,
                title: r.get(1)?,
                rel_path: r.get(2)?,
                mtime_ms: r.get(3)?,
                rank: 0.0,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(std::result::Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// 全部已索引文件（FTS 不可用时全量扫描的清单）。
    pub fn list_indexed_files(&self) -> Vec<FtsCandidate> {
        let slot = self.lock();
        let Some(conn) = slot.as_ref() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare("SELECT path, title, rel_path, mtime_ms FROM notes") else {
            return Vec::new();
        };
        let rows = stmt.query_map([], |r| {
            Ok(FtsCandidate {
                path: r.get(0)?,
                title: r.get(1)?,
                rel_path: r.get(2)?,
                mtime_ms: r.get(3)?,
                rank: 0.0,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(std::result::Result::ok).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn is_inside_workspace(&self, file_path: &Path) -> bool {
        let full = file_path
            .canonicalize()
            .map(strip_unc_prefix)
            .unwrap_or_else(|_| file_path.to_path_buf());
        full.starts_with(&self.workspace_path)
    }

    fn resolve_query_path(&self, file_path: &Path) -> PathBuf {
        let full = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            self.workspace_path.join(file_path)
        };
        full.canonicalize()
            .map(strip_unc_prefix)
            .unwrap_or_else(|_| full.components().collect())
    }
}

// ---------- 自由函数 ----------

fn remove_from_index_in(conn: &mut Connection, file_path: &Path) -> Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let removed = remove_note_in(&tx, file_path)?;
    tx.commit()?;
    Ok(removed)
}

fn remove_note_in(conn: &Connection, file_path: &Path) -> Result<bool> {
    let path_str = file_path.to_string_lossy().into_owned();
    let id: Option<i64> = conn
        .query_row("SELECT id FROM notes WHERE path = ?1", [&path_str], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(id) = id else { return Ok(false) };

    clear_note_relations(conn, id)?;
    conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
    conn.execute(
        "UPDATE links SET target_id = NULL WHERE target_id = ?1",
        [id],
    )?;
    Ok(true)
}

fn clear_note_relations(conn: &Connection, note_id: i64) -> Result<()> {
    for sql in [
        "DELETE FROM links WHERE source_id = ?1",
        "DELETE FROM tags WHERE note_id = ?1",
        "DELETE FROM properties WHERE note_id = ?1",
        "DELETE FROM headings WHERE note_id = ?1",
        "DELETE FROM notes_fts WHERE rowid = ?1",
    ] {
        conn.execute(sql, [note_id])?;
    }
    Ok(())
}

fn check_index_cancellation(cancelled: Option<&AtomicBool>) -> Result<()> {
    if cancelled.is_some_and(|cancelled| cancelled.load(Ordering::Acquire)) {
        return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
    }
    Ok(())
}

fn resolve_links_in(conn: &Connection) -> Result<()> {
    resolve_links_in_cancellable(conn, None)
}

fn resolve_links_in_cancellable(conn: &Connection, cancelled: Option<&AtomicBool>) -> Result<()> {
    check_index_cancellation(cancelled)?;
    let mut by_key: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, rel_path, title FROM notes")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            check_index_cancellation(cancelled)?;
            let (id, rel, title) = row?;
            let rel_lower = rel.to_lowercase();
            let base_name = file_name_of(&rel_lower);
            // 先到先得：与 C# 的 TryAdd 语义一致，不覆盖已有键
            for key in [
                rel_lower.clone(),
                remove_extension(&rel_lower),
                base_name,
                title.to_lowercase(),
            ] {
                by_key.entry(key).or_insert(id);
            }
        }
    }

    let updates: Vec<(i64, String, Option<i64>)> = {
        let mut stmt =
            conn.prepare("SELECT rowid, target_raw, target_key, target_id FROM links")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            check_index_cancellation(cancelled)?;
            let (row_id, raw, key, previous) = row?;
            // 旧版索引库将完整 Mochi URL 存入 target_key。
            // 从 target_raw 推导可迁移的文件系统键，使增量索引与重命名流程
            // 可按需修正这些记录，无需全量重建。
            let effective_key =
                crate::note_parser::object_link_target_key(&raw).unwrap_or_else(|| key.clone());
            let resolved = by_key
                .get(&effective_key)
                .or_else(|| by_key.get(&remove_extension(&effective_key)))
                .or_else(|| by_key.get(&file_name_of(&effective_key)))
                .or_else(|| by_key.get(&remove_extension(&file_name_of(&effective_key))))
                .copied();
            if key != effective_key || previous != resolved {
                out.push((row_id, effective_key, resolved));
            }
        }
        out
    };

    let mut stmt =
        conn.prepare("UPDATE links SET target_key = ?1, target_id = ?2 WHERE rowid = ?3")?;
    for (row_id, key, target) in updates {
        check_index_cancellation(cancelled)?;
        stmt.execute(rusqlite::params![key, target, row_id])?;
    }
    Ok(())
}

fn read_context(file_path: &Path, line: usize) -> String {
    if line == 0 {
        return String::new();
    }
    std::fs::read_to_string(file_path)
        .ok()
        .and_then(|content| {
            content
                .lines()
                .nth(line - 1)
                .map(|line| trim_to_chars(line, 240))
        })
        .unwrap_or_default()
}

fn trim_to_chars(value: &str, max_chars: usize) -> String {
    // Electron slice(0, 240) 的单位为 UTF-16；Rust 字符串不能保留半个代理对。
    let mut units = 0;
    value
        .trim()
        .chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= max_chars
        })
        .collect()
}

/// 去除扩展名，仅在最后一个 `/` 之后查找 `.`，避免将 `dir.v2/note` 误截成 `dir`。
fn remove_extension(path: &str) -> String {
    let slash = path.rfind('/').map(|i| i as isize).unwrap_or(-1);
    match path.rfind('.') {
        Some(dot) if (dot as isize) > slash + 1 => path[..dot].to_owned(),
        _ => path.to_owned(),
    }
}

fn file_name_of(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[i + 1..].to_owned(),
        None => path.to_owned(),
    }
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

fn mtime_millis(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 供外部（如 `SearchService`）复用的忽略清单判定。
pub fn is_ignored_dir_name(name: &str) -> bool {
    IGNORED_DIRS.contains(&name) || name.starts_with('.')
}

#[cfg(test)]
mod tests;
