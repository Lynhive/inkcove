//! Owned temporary paths for tests. Keep the owner alive until services have dropped.
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) struct TempWorkspace {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl TempWorkspace {
    pub(crate) fn new(tag: &str) -> Self {
        let prefix: String = tag
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .take(80)
            .collect();
        let directory = tempfile::Builder::new().prefix(&prefix).tempdir().unwrap();
        let path = directory.path().to_path_buf();
        Self {
            path,
            _directory: directory,
        }
    }

    pub(crate) fn tagged(prefix: &str, tag: &str) -> Self {
        Self::new(&format!("{prefix}-{tag}-"))
    }

    pub(crate) fn file(tag: &str, name: &str) -> Self {
        let mut workspace = Self::new(tag);
        workspace.path.push(name);
        workspace
    }

    pub(crate) fn canonicalized(mut self) -> Self {
        self.path = self.path.canonicalize().unwrap();
        self
    }

    pub(crate) fn with_path(mut self, path: PathBuf) -> Self {
        self.path = path;
        self
    }
}

impl std::ops::Deref for TempWorkspace {
    type Target = PathBuf;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl AsRef<Path> for TempWorkspace {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}
