//! 跨平台共用的文件命名与路径校验规则（`DESIGN.md` §3.2）。
//!
//! 同步层不存储操作系统原生路径：条目仅记录经校验的单个名称与父节点 ID；
//! 工作区相对路径统一使用 `/` 分隔并做 NFC 规范化，任何落盘操作前均逐段重新校验。
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use unicode_normalization::UnicodeNormalization;

pub const MAX_NAME_BYTES: usize = 255;
pub const MAX_DEPTH: usize = 64;

const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// OS metadata files that are never synchronized.
/// Never synchronized anywhere in the tree: OS metadata files, and Git
/// repositories (syncing `.git` internals between devices corrupts them; the
/// owner chose to keep Git and cloud sync separate).
const IGNORED_NAMES: &[&str] = &[
    "thumbs.db",
    "desktop.ini",
    ".ds_store",
    "ehthumbs.db",
    ".git",
];

/// Normalizes and validates one name. Names valid on every supported platform
/// are accepted unchanged apart from NFC normalization.
pub fn validate_name(raw: &str) -> Result<String> {
    let name: String = raw.nfc().collect();
    ensure!(!name.is_empty(), "empty name");
    ensure!(
        name != "." && name != "..",
        "relative path components are not allowed"
    );
    ensure!(
        name.len() <= MAX_NAME_BYTES,
        "name is longer than 255 bytes"
    );
    if let Some(bad) = name.chars().find(|c| {
        c.is_control() || matches!(c, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
    }) {
        bail!("name contains a character that is not portable: {bad:?}");
    }
    ensure!(
        !name.ends_with(' ') && !name.ends_with('.'),
        "names ending with a space or dot are not portable"
    );
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    ensure!(
        !RESERVED_WINDOWS_NAMES
            .iter()
            .any(|reserved| reserved.eq_ignore_ascii_case(stem)),
        "reserved device name"
    );
    Ok(name)
}

/// Key used to detect names that collide on case-insensitive file systems.
pub fn collision_key(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).collect()
}

/// Names that are never synchronized regardless of selection.
pub fn is_ignored_name(name: &str) -> bool {
    IGNORED_NAMES.contains(&collision_key(name).as_str())
}

/// A validated workspace-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(Vec<String>);

impl RelPath {
    pub fn root() -> Self {
        Self(Vec::new())
    }

    pub fn parse(text: &str) -> Result<Self> {
        ensure!(!text.starts_with('/'), "absolute paths are not allowed");
        let mut parts = Vec::new();
        for part in text.split('/').filter(|part| !part.is_empty()) {
            parts.push(validate_name(part)?);
        }
        ensure!(parts.len() <= MAX_DEPTH, "path is nested too deeply");
        Ok(Self(parts))
    }

    /// Converts a path on disk to a relative path, refusing anything that
    /// escapes `root` (prefixes, `..`, symlinks are handled by the scanner).
    pub fn from_disk(root: &Path, path: &Path) -> Result<Self> {
        let relative = path
            .strip_prefix(root)
            .context("path is outside the workspace")?;
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) => {
                    let part = part.to_str().context("path is not valid Unicode")?;
                    parts.push(validate_name(part)?);
                }
                _ => bail!("path contains a non-normal component"),
            }
        }
        ensure!(parts.len() <= MAX_DEPTH, "path is nested too deeply");
        Ok(Self(parts))
    }

    pub fn components(&self) -> &[String] {
        &self.0
    }

    pub fn name(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }

    pub fn parent(&self) -> Option<Self> {
        (!self.0.is_empty()).then(|| Self(self.0[..self.0.len() - 1].to_vec()))
    }

    pub fn join(&self, name: &str) -> Result<Self> {
        let mut parts = self.0.clone();
        parts.push(validate_name(name)?);
        ensure!(parts.len() <= MAX_DEPTH, "path is nested too deeply");
        Ok(Self(parts))
    }

    pub fn starts_with(&self, prefix: &Self) -> bool {
        self.0.len() >= prefix.0.len()
            && self
                .0
                .iter()
                .zip(&prefix.0)
                .all(|(a, b)| collision_key(a) == collision_key(b))
    }

    /// Never-synced internal locations: `.mochi` at the workspace root.
    pub fn is_internal(&self) -> bool {
        self.0
            .first()
            .is_some_and(|first| collision_key(first) == ".mochi")
            || self.0.iter().any(|part| is_ignored_name(part))
    }

    pub fn to_disk(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        for part in &self.0 {
            path.push(part);
        }
        path
    }

    pub fn as_string(&self) -> String {
        self.0.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_normalized_and_unsafe_names_rejected() {
        // NFD "é" becomes NFC.
        assert_eq!(validate_name("cafe\u{301}.md").unwrap(), "café.md");
        for bad in [
            "", ".", "..", "a/b", "a\\b", "a:b", "nul", "CON.txt", "com1.md", "a\u{0}b", "end.",
            "end ", "x?.md",
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_name(&"a".repeat(256)).is_err());
        assert!(validate_name("笔记 v2.md").is_ok());
        assert!(
            validate_name("console.md").is_ok(),
            "only exact device names are reserved"
        );
    }

    #[test]
    fn relative_paths_reject_traversal_and_internal_state() {
        assert!(RelPath::parse("/etc/passwd").is_err());
        assert!(RelPath::parse("a/../b").is_err());
        let path = RelPath::parse("知识库//笔记.md").unwrap();
        assert_eq!(path.as_string(), "知识库/笔记.md");
        assert!(RelPath::parse(".mochi/git/config").unwrap().is_internal());
        assert!(RelPath::parse("A/Thumbs.db").unwrap().is_internal());
        assert!(RelPath::parse("project/.git/HEAD").unwrap().is_internal());
        assert!(!RelPath::parse("A/.mochi-notes.md").unwrap().is_internal());
        assert!(path.starts_with(&RelPath::parse("知识库").unwrap()));
        assert!(!path.starts_with(&RelPath::parse("知识").unwrap()));
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("mochi-sync-root");
        assert_eq!(
            RelPath::from_disk(&root, &path.to_disk(&root)).unwrap(),
            path
        );
        assert!(RelPath::from_disk(&root, &directory.path().join("other")).is_err());
        assert!(RelPath::parse(&vec!["d"; MAX_DEPTH + 1].join("/")).is_err());
    }

    #[test]
    fn collisions_ignore_case_and_normalization() {
        assert_eq!(collision_key("README.md"), collision_key("readme.MD"));
        assert_eq!(collision_key("cafe\u{301}"), collision_key("CAFÉ"));
    }
}
