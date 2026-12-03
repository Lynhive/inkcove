//! 工作区文档的已读状态，与通知历史、文档内容相互独立。
use anyhow::Result;
use rusqlite::{params, Connection, OpenFlags};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub fn key(path: &Path) -> String {
    let text = crate::paths::forward_slash_path(path);
    let text = text
        .strip_prefix("//?/")
        .unwrap_or(&text)
        .trim_end_matches('/');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_owned()
    }
}

fn within(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|tail| tail.starts_with('/'))
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub documents: HashMap<String, String>,
    ancestors: HashSet<String>,
}

/// 轻量级数据库变更指纹：在不打开 SQLite 连接的情况下检测 `.mochi/document-unread.sqlite3` 是否发生变化。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    change_counter: u32,
    len: u64,
    modified: Option<SystemTime>,
    wal_len: u64,
    wal_modified: Option<SystemTime>,
}

impl Snapshot {
    pub fn has(&self, path: &Path) -> bool {
        self.ancestors.contains(&key(path))
    }
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }
    fn insert(&mut self, path: String, token: String) {
        for ancestor in Path::new(&path).ancestors() {
            self.ancestors.insert(key(ancestor));
        }
        self.documents.insert(path, token);
    }
}

pub struct Store {
    root: PathBuf,
    path: PathBuf,
}
impl Store {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            path: root.join(".mochi/document-unread.sqlite3"),
        }
    }

    /// 读取数据库文件头中的 SQLite change counter 及文件元数据；文件不存在时返回 `None`。
    pub fn file_stamp(&self) -> Option<FileStamp> {
        let meta = std::fs::metadata(&self.path).ok()?;
        let mut header = [0u8; 28];
        let change_counter = std::fs::File::open(&self.path)
            .ok()
            .and_then(|mut file| file.read_exact(&mut header).ok())
            .map(|()| u32::from_be_bytes([header[24], header[25], header[26], header[27]]))
            .unwrap_or(0);
        let mut wal_os = self.path.as_os_str().to_os_string();
        wal_os.push("-wal");
        let wal_meta = std::fs::metadata(PathBuf::from(wal_os)).ok();
        Some(FileStamp {
            change_counter,
            len: meta.len(),
            modified: meta.modified().ok(),
            wal_len: wal_meta.as_ref().map(|m| m.len()).unwrap_or(0),
            wal_modified: wal_meta.and_then(|m| m.modified().ok()),
        })
    }
    fn connect(&self) -> Result<Connection> {
        std::fs::create_dir_all(self.path.parent().unwrap())?;
        let db = Connection::open(&self.path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS unread_documents(path TEXT PRIMARY KEY, token TEXT NOT NULL)")?;
        Ok(db)
    }
    /// 仅标记工作区内已存在的文件，排除 `.mochi` 下的内部文件。
    pub fn mark(&self, paths: &[PathBuf]) -> Result<usize> {
        let root = self.root.canonicalize()?;
        let internal = key(&root.join(".mochi"));
        let eligible: HashSet<_> = paths
            .iter()
            .filter_map(|path| {
                let path = if path.is_absolute() {
                    path.clone()
                } else {
                    self.root.join(path)
                };
                let path = path.canonicalize().ok()?;
                let identity = key(&path);
                (path.is_file() && within(&identity, &key(&root)) && !within(&identity, &internal))
                    .then_some(identity)
            })
            .collect();
        if eligible.is_empty() {
            return Ok(0);
        }
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        for path in &eligible {
            tx.execute("INSERT INTO unread_documents(path,token) VALUES (?1,lower(hex(randomblob(16)))) ON CONFLICT(path) DO UPDATE SET token=excluded.token", [path])?;
        }
        tx.commit()?;
        Ok(eligible.len())
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        if !self.path.exists() {
            return Ok(Snapshot::default());
        }
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_millis(100))?;
        let mut query = db.prepare("SELECT path,token FROM unread_documents")?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut result = Snapshot::default();
        for row in rows {
            let (path, token) = row?;
            if Path::new(&path).is_file() {
                result.insert(path, token);
            }
        }
        Ok(result)
    }
    /// 对旧版本的确认操作不能弄丢并发的 workflow 更新。
    pub fn read(&self, path: &Path, token: &str) -> Result<bool> {
        if !self.path.exists() {
            return Ok(false);
        }
        Ok(self.connect()?.execute(
            "DELETE FROM unread_documents WHERE path=?1 AND token=?2",
            params![key(path), token],
        )? > 0)
    }
    pub fn relocate(&self, from: &Path, to: &Path) -> Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let rows = tx
            .prepare("SELECT path,token FROM unread_documents")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let from = key(from);
        let to = key(to);
        for (path, token) in rows.into_iter().filter(|(path, _)| within(path, &from)) {
            tx.execute("DELETE FROM unread_documents WHERE path=?1", [&path])?;
            tx.execute(
                "INSERT OR IGNORE INTO unread_documents(path,token) VALUES (?1,?2)",
                params![format!("{to}{}", &path[from.len()..]), token],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn remove_tree(&self, path: &Path) -> Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let rows = tx
            .prepare("SELECT path FROM unread_documents")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let parent = key(path);
        for row in rows.into_iter().filter(|p| within(p, &parent)) {
            tx.execute("DELETE FROM unread_documents WHERE path=?1", [row])?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(crate::test_support::TempWorkspace);
    impl Temp {
        fn new() -> Self {
            Self(crate::test_support::TempWorkspace::new("mochi-unread-"))
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    #[test]
    fn persistent_read_state_propagates_and_preserves_concurrent_updates() {
        let tmp = Temp::new();
        let root = tmp.path();
        let folder = root.join("知识库/行业");
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("a.md");
        let b = folder.join("b.md");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let store = Store::new(root);
        assert_eq!(store.mark(&[a.clone(), b.clone()]).unwrap(), 2);
        let state = Store::new(root).snapshot().unwrap();
        assert!(state.has(&folder));
        assert!(state.has(&root.join("知识库")));
        assert!(!state.has(&root.join("知识")));
        store.mark(&[a.clone()]).unwrap();
        assert!(!store.read(&a, &state.documents[&key(&a)]).unwrap());
        assert!(store.read(&b, &state.documents[&key(&b)]).unwrap());
        let state = store.snapshot().unwrap();
        assert!(state.has(&folder));
        assert!(store.read(&a, &state.documents[&key(&a)]).unwrap());
        assert!(store.snapshot().unwrap().is_empty());
    }
    #[test]
    fn caches_missing_files_and_other_workspaces_do_not_create_badges() {
        let tmp = Temp::new();
        let outside = Temp::new();
        std::fs::create_dir(tmp.path().join(".mochi")).unwrap();
        let cache = tmp.path().join(".mochi/cache.md");
        let foreign = outside.path().join("a.md");
        std::fs::write(&cache, "c").unwrap();
        std::fs::write(&foreign, "c").unwrap();
        assert_eq!(
            Store::new(tmp.path())
                .mark(&[
                    cache,
                    foreign,
                    tmp.path().join("missing.md"),
                    tmp.path().to_owned()
                ])
                .unwrap(),
            0
        );
    }
    #[test]
    fn folder_rename_and_delete_preserve_correct_ancestors() {
        let tmp = Temp::new();
        let root = tmp.path();
        let old = root.join("old");
        let new = root.join("new");
        std::fs::create_dir(&old).unwrap();
        let file = old.join("a.md");
        std::fs::write(&file, "a").unwrap();
        let store = Store::new(root);
        store.mark(&[file]).unwrap();
        std::fs::rename(&old, &new).unwrap();
        store.relocate(&old, &new).unwrap();
        let state = store.snapshot().unwrap();
        assert!(!state.has(&old));
        assert!(state.has(&new));
        store.remove_tree(&new).unwrap();
        assert!(store.snapshot().unwrap().is_empty());
    }

    #[test]
    fn file_stamp_tracks_db_absence_and_writes_without_opening_sqlite() {
        let tmp = Temp::new();
        let root = tmp.path();
        let file = root.join("note.md");
        std::fs::write(&file, "hello").unwrap();
        let store = Store::new(root);
        assert!(store.file_stamp().is_none());
        store.mark(&[file.clone()]).unwrap();
        let first = store.file_stamp().expect("stamp after first mark");
        assert_eq!(store.file_stamp(), Some(first));
        let token = store.snapshot().unwrap().documents[&key(&file)].clone();
        store.read(&file, &token).unwrap();
        let second = store.file_stamp().expect("stamp after read");
        assert_ne!(first, second);
    }
}
