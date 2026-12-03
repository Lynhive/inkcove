//! AI 中间产出的隔离草稿。它们保存在工作区 `.mochi` 元数据区，
//! 只有当前会话可读取、更新或丢弃；采用到正式工作区由 UI 创建审批提案。

use std::path::{Path, PathBuf};

const MAX_DRAFT_BYTES: usize = 1024 * 1024;
const MAX_DRAFT_RECORD_BYTES: usize = 6 * MAX_DRAFT_BYTES + 64 * 1024;
const DRAFT_DIRECTORY: &str = "ai-drafts";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemporaryDocument {
    pub id: String,
    pub title: String,
    pub content: String,
    pub updated_at: i64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftRecord {
    id: String,
    session_id: String,
    title: String,
    updated_at: i64,
    /// 完整的最后一次工具产出，用作投影写入中断时的恢复副本。
    content: String,
    /// true 表示 Markdown 投影正在更新或上次更新中断；此时读取以记录中的
    /// 完整内容为准，成功写完投影后再原子切换回编辑器文件为准。
    projection_pending: bool,
}

#[derive(Debug, Clone)]
pub struct TemporaryDocumentStore {
    workspace_root: PathBuf,
}

impl TemporaryDocumentStore {
    pub fn new(workspace_root: impl AsRef<Path>) -> Self {
        Self {
            workspace_root: workspace_root.as_ref().to_path_buf(),
        }
    }

    pub fn write(
        &self,
        session_id: &str,
        draft_id: Option<&str>,
        title: &str,
        content: &str,
    ) -> Result<TemporaryDocument, String> {
        validate_session(session_id)?;
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err("临时文档标题不能为空且不能超过 200 个字符".into());
        }
        if content.len() > MAX_DRAFT_BYTES {
            return Err("临时文档内容超过 1 MiB，请先拆分草稿".into());
        }

        let (id, markdown, metadata, previous_record) = match draft_id {
            Some(id) => {
                let (markdown, metadata) = self.paths(id)?;
                let existing = self.read_record(session_id, id, &metadata)?;
                (existing.id.clone(), markdown, metadata, Some(existing))
            }
            None => {
                let (id, markdown, metadata) = loop {
                    let id = crate::paths::random_base36(20);
                    let (markdown, metadata) = self.paths(&id)?;
                    if !markdown.exists() && !metadata.exists() {
                        break (id, markdown, metadata);
                    }
                };
                (id, markdown, metadata, None)
            }
        };
        let now = crate::jstime::now_millis();
        let record = DraftRecord {
            id: id.clone(),
            session_id: session_id.to_owned(),
            title: title.to_owned(),
            updated_at: now,
            content: content.to_owned(),
            projection_pending: true,
        };

        self.ensure_directory()?;
        reject_symlink(&markdown)?;
        reject_symlink(&metadata)?;
        let files = crate::files::FileService::new();
        write_record(&files, &metadata, &record)?;
        if let Err(error) = files.write_file_safe(&markdown, content) {
            if let Some(previous) = previous_record {
                let _ = write_record(&files, &metadata, &previous);
            } else {
                let _ = std::fs::remove_file(&metadata);
            }
            return Err(error.to_string());
        }
        let mut committed = record.clone();
        committed.projection_pending = false;
        write_record(&files, &metadata, &committed)?;

        Ok(TemporaryDocument {
            id,
            title: title.to_owned(),
            content: content.to_owned(),
            updated_at: now,
            path: markdown,
        })
    }

    pub fn read(&self, session_id: &str, draft_id: &str) -> Result<TemporaryDocument, String> {
        validate_session(session_id)?;
        let (markdown, metadata) = self.paths(draft_id)?;
        let record = self.read_record(session_id, draft_id, &metadata)?;
        let content = if record.projection_pending {
            record.content.clone()
        } else {
            check_file(&markdown, MAX_DRAFT_BYTES)?;
            std::fs::read_to_string(&markdown).map_err(|error| error.to_string())?
        };
        Ok(TemporaryDocument {
            id: record.id,
            title: record.title,
            content,
            updated_at: record.updated_at,
            path: markdown,
        })
    }

    /// 把崩溃恢复副本安全投影到编辑器打开的 `.mc` 文件。UI 仅在没有
    /// 对应 dirty/IME 缓冲时调用；提交标记失败时 pending 仍保留，之后可重试。
    pub fn restore_projection(&self, session_id: &str, draft_id: &str) -> Result<bool, String> {
        validate_session(session_id)?;
        let (markdown, metadata) = self.paths(draft_id)?;
        let mut record = self.read_record(session_id, draft_id, &metadata)?;
        let missing_projection = match std::fs::symlink_metadata(&markdown) {
            Ok(_) => false,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(error) => return Err(error.to_string()),
        };
        if !record.projection_pending && !missing_projection {
            return Ok(false);
        }
        reject_symlink(&markdown)?;
        crate::files::FileService::new()
            .write_file_safe(&markdown, &record.content)
            .map_err(|error| error.to_string())?;
        record.projection_pending = false;
        write_record(&crate::files::FileService::new(), &metadata, &record)?;
        Ok(true)
    }

    fn read_record(
        &self,
        session_id: &str,
        draft_id: &str,
        metadata: &Path,
    ) -> Result<DraftRecord, String> {
        check_file(metadata, MAX_DRAFT_RECORD_BYTES)?;
        let record: DraftRecord =
            serde_json::from_slice(&std::fs::read(metadata).map_err(|error| error.to_string())?)
                .map_err(|error| format!("临时文档索引损坏：{error}"))?;
        if record.id != draft_id || record.session_id != session_id {
            return Err("找不到属于当前会话的临时文档".into());
        }
        if record.content.len() > MAX_DRAFT_BYTES {
            return Err("临时文档恢复副本超过允许的大小".into());
        }
        Ok(record)
    }

    pub fn discard(&self, session_id: &str, draft_id: &str) -> Result<(), String> {
        let (markdown, metadata) = self.paths(draft_id)?;
        let _ = self.read_record(session_id, draft_id, &metadata)?;
        for path in [
            markdown.clone(),
            metadata.clone(),
            append_suffix(&markdown, ".backup"),
            append_suffix(&metadata, ".backup"),
        ] {
            reject_symlink(&path)?;
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(())
    }

    fn paths(&self, id: &str) -> Result<(PathBuf, PathBuf), String> {
        if id.len() < 8
            || id.len() > 64
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err("临时文档 ID 无效".into());
        }
        let directory = self.ensure_directory()?;
        // `.mc` is Markdown-compatible and stays stable when the editor saves a
        // document that would otherwise be auto-upgraded from `.md` to `.mc`.
        Ok((
            directory.join(format!("{id}.mc")),
            directory.join(format!("{id}.json")),
        ))
    }

    fn ensure_directory(&self) -> Result<PathBuf, String> {
        let root = self
            .workspace_root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let mochi = root.join(crate::paths::MOCHI_DIR_NAME);
        reject_symlink(&mochi)?;
        std::fs::create_dir_all(&mochi).map_err(|error| error.to_string())?;
        let directory = mochi.join(DRAFT_DIRECTORY);
        reject_symlink(&directory)?;
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let canonical = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !canonical.starts_with(&root) {
            return Err("临时文档目录超出当前工作区".into());
        }
        Ok(canonical)
    }
}

fn write_record(
    files: &crate::files::FileService,
    path: &Path,
    record: &DraftRecord,
) -> Result<(), String> {
    let serialized = serde_json::to_string(record).map_err(|error| error.to_string())?;
    files
        .write_file_safe(path, &serialized)
        .map_err(|error| error.to_string())
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn validate_session(session_id: &str) -> Result<(), String> {
    if session_id.trim().is_empty() || session_id.len() > 200 {
        Err("当前 AI 会话不可用，无法访问临时文档".into())
    } else {
        Ok(())
    }
}

fn reject_symlink(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err("临时文档路径不能是符号链接".into())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn check_file(path: &Path, max_bytes: usize) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err("临时文档不是普通文件".into());
    }
    if metadata.len() > max_bytes as u64 {
        return Err("临时文档超过允许的大小".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(crate::test_support::TempWorkspace);
    impl Fixture {
        fn new() -> Self {
            Self(crate::test_support::TempWorkspace::new("mochi-ai-drafts-"))
        }
    }

    #[test]
    fn drafts_can_be_updated_read_and_discarded_only_by_their_session() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        let created = store
            .write("session-a", None, "分析草稿", "第一版")
            .unwrap();
        assert_eq!(
            store.read("session-a", &created.id).unwrap().content,
            "第一版"
        );
        assert!(store.read("session-b", &created.id).is_err());

        let updated = store
            .write("session-a", Some(&created.id), "分析草稿 v2", "第二版")
            .unwrap();
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.title, "分析草稿 v2");
        assert_eq!(
            store.read("session-a", &created.id).unwrap().content,
            "第二版"
        );

        assert!(store.discard("session-b", &created.id).is_err());
        store.discard("session-a", &created.id).unwrap();
        assert!(store.read("session-a", &created.id).is_err());
    }

    #[test]
    fn interrupted_projection_keeps_the_complete_recovery_copy_readable() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        let draft = store
            .write("session-a", None, "恢复草稿", "旧版投影")
            .unwrap();
        let (markdown, metadata) = store.paths(&draft.id).unwrap();
        let mut record: DraftRecord =
            serde_json::from_slice(&std::fs::read(&metadata).unwrap()).unwrap();
        record.content = "完整的新草稿".into();
        record.projection_pending = true;
        write_record(&crate::files::FileService::new(), &metadata, &record).unwrap();
        std::fs::write(markdown, "旧版投影").unwrap();

        assert_eq!(
            store.read("session-a", &draft.id).unwrap().content,
            "完整的新草稿"
        );
    }

    #[test]
    fn interrupted_projection_can_be_restored_before_opening_in_the_editor() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        let draft = store
            .write("session-a", None, "编辑恢复稿", "旧投影")
            .unwrap();
        let (_, metadata) = store.paths(&draft.id).unwrap();
        let mut record: DraftRecord =
            serde_json::from_slice(&std::fs::read(&metadata).unwrap()).unwrap();
        record.content = "恢复后供编辑器打开的完整版本".into();
        record.projection_pending = true;
        write_record(&crate::files::FileService::new(), &metadata, &record).unwrap();

        assert!(store.restore_projection("session-a", &draft.id).unwrap());
        assert_eq!(
            std::fs::read_to_string(&draft.path).unwrap(),
            "恢复后供编辑器打开的完整版本"
        );
        assert_eq!(
            store.read("session-a", &draft.id).unwrap().content,
            "恢复后供编辑器打开的完整版本"
        );
        assert!(!store.restore_projection("session-a", &draft.id).unwrap());
    }

    #[test]
    fn editor_saved_projection_can_still_be_updated_read_and_discarded() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        let created = store.write("session-a", None, "编辑草稿", "初稿").unwrap();
        assert_eq!(
            created.path.extension().and_then(|ext| ext.to_str()),
            Some("mc")
        );

        // 模拟编辑器按 Ctrl+S：写入当前投影。`.mc` 不触发 md/txt 格式迁移。
        crate::files::FileService::new()
            .write_file_safe(&created.path, "编辑器保存的版本")
            .unwrap();
        assert_eq!(
            store.read("session-a", &created.id).unwrap().content,
            "编辑器保存的版本"
        );

        let updated = store
            .write("session-a", Some(&created.id), "编辑后续写", "AI 后续版本")
            .unwrap();
        assert_eq!(updated.path, created.path);
        assert_eq!(
            store.read("session-a", &created.id).unwrap().content,
            "AI 后续版本"
        );
        store.discard("session-a", &created.id).unwrap();
        assert!(!created.path.exists());
    }

    #[test]
    fn draft_paths_reject_traversal_and_oversized_content() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        assert!(store.read("session-a", "../../outside").is_err());
        assert!(store
            .write("session-a", None, "草稿", &"x".repeat(MAX_DRAFT_BYTES + 1))
            .is_err());
        assert!(!fixture.0.join("outside.md").exists());
    }

    #[test]
    fn escaped_recovery_record_can_roundtrip_a_maximum_size_draft() {
        let fixture = Fixture::new();
        let store = TemporaryDocumentStore::new(&fixture.0);
        // JSON expands each control byte to a six-byte `\\u0001` escape. The
        // user-visible content still sits exactly on the 1 MiB content limit.
        let content = "\u{1}".repeat(MAX_DRAFT_BYTES);
        let draft = store
            .write("session-a", None, "边界草稿", &content)
            .unwrap();
        assert_eq!(store.read("session-a", &draft.id).unwrap().content, content);
    }
}
