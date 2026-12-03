//! 收藏保存工作区相对 POSIX 路径；缺失文件不移除索引。
//! 首次导入 Electron pin 后不做双向同步；写入通过 `fs_atomic` 同目录临时文件刷盘后原子替换。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{Map, Value};

use crate::{fs_atomic, paths};

const FAVORITES_FILE_NAME: &str = "favorites.json";
const FORMAT_VERSION: u64 = 1;

/// 一个工作区的收藏索引。
#[derive(Debug, Clone)]
pub struct Favorites {
    root: PathBuf,
    entries: Vec<String>,
}

impl Favorites {
    /// 从 `root/.mochi/favorites.json` 加载收藏。
    ///
    /// 文件不存在表示该工作区还没有收藏，返回空索引；文件存在但 JSON 损坏、
    /// 版本不支持或包含越出工作区的路径时返回错误，绝不用空索引覆盖原文件。
    pub fn load(root: &Path) -> Result<Self> {
        let settings_path = shared_settings_path();
        Self::load_with_settings(root, settings_path.as_deref())
    }

    fn load_with_settings(root: &Path, settings_path: Option<&Path>) -> Result<Self> {
        let root = canonical_workspace_root(root)?;
        let mut favorites = Self {
            root,
            entries: Vec::new(),
        };
        let path = favorites.store_path();

        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                favorites.import_electron_pins(settings_path);
                if !favorites.entries.is_empty() {
                    favorites.save()?;
                }
                return Ok(favorites);
            }
            Err(error) => {
                return Err(error).with_context(|| format!("读取收藏文件失败: {}", path.display()))
            }
        };

        let raw_paths = decode_paths(&text)
            .with_context(|| format!("收藏文件损坏，原文件已保留: {}", path.display()))?;

        for (index, raw_path) in raw_paths.into_iter().enumerate() {
            let relative = favorites
                .normalize_stored_path(&raw_path)
                .with_context(|| {
                    format!("收藏文件中的路径无效 (第 {} 项): {raw_path}", index + 1)
                })?;

            if favorites.absolute_for_relative(&relative).is_dir() {
                bail!("收藏文件中的路径是目录 (第 {} 项): {}", index + 1, raw_path);
            }
            favorites.push_unique(relative);
        }

        Ok(favorites)
    }

    /// 判断 `path` 是否已收藏。非法或越出当前工作区的路径返回 `false`。
    pub fn contains(&self, path: &Path) -> bool {
        let Ok(relative) = self.normalize_target(path) else {
            return false;
        };
        self.index_of(&relative).is_some()
    }

    /// 返回收藏的绝对路径，顺序与收藏文件中的顺序一致。
    pub fn paths(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .map(|entry| self.absolute_for_relative(entry))
            .collect()
    }

    /// 仅对既有条目重排序，不增删条目。
    pub fn reorder(&mut self, paths: &[PathBuf]) -> Result<()> {
        anyhow::ensure!(
            paths.len() == self.entries.len(),
            "收藏排序必须包含全部已有条目"
        );
        let next = paths
            .iter()
            .map(|p| self.normalize_target(p))
            .collect::<Result<Vec<_>>>()?;
        for (i, p) in next.iter().enumerate() {
            anyhow::ensure!(
                self.index_of(p).is_some() && !next[..i].iter().any(|e| same_rel(e, p)),
                "收藏排序包含未知或重复条目"
            );
        }
        let previous = std::mem::replace(&mut self.entries, next);
        if let Err(error) = self.save() {
            self.entries = previous;
            return Err(error);
        }
        Ok(())
    }

    /// 切换一个文件的收藏状态，返回切换后的状态。
    pub fn toggle(&mut self, path: &Path) -> Result<bool> {
        let relative = self.normalize_target(path)?;
        if let Some(index) = self.index_of(&relative) {
            let previous = self.entries.remove(index);
            if let Err(error) = self.save() {
                self.entries.insert(index, previous);
                return Err(error);
            }
            return Ok(false);
        }

        let absolute = self.absolute_for_relative(&relative);
        let metadata = fs::metadata(&absolute)
            .with_context(|| format!("收藏目标不存在或无法读取: {}", path.display()))?;
        if !metadata.is_file() {
            bail!("目录不能加入收藏: {}", path.display());
        }

        self.entries.push(relative);
        if let Err(error) = self.save() {
            self.entries.pop();
            return Err(error);
        }
        Ok(true)
    }

    /// 将一个路径（包括目录下的所有收藏）映射到新路径。
    pub fn remap_path(&mut self, old: &Path, new: &Path) -> Result<()> {
        let Ok(old_relative) = self.normalize_target(old) else {
            return Ok(());
        };
        if old_relative.is_empty() {
            return Ok(());
        }

        let affected = self
            .entries
            .iter()
            .any(|entry| same_rel(entry, &old_relative) || is_under(entry, &old_relative));
        if !affected {
            return Ok(());
        }

        let new_relative = self.normalize_target(new)?;
        if old_relative == new_relative {
            let (Ok(old_lexical), Ok(new_lexical)) = (
                self.normalize_lexical_target(old),
                self.normalize_lexical_target(new),
            ) else {
                return Ok(());
            };
            if old_lexical == new_lexical || !same_rel(&old_lexical, &new_lexical) {
                return Ok(());
            }
            let before = self.entries.clone();
            self.remap_entries(&old_lexical, &new_lexical);
            if let Err(error) = self.save() {
                self.entries = before;
                return Err(error);
            }
            return Ok(());
        }

        let moving_directory = self.absolute_for_relative(&old_relative).is_dir()
            || self
                .entries
                .iter()
                .any(|entry| is_under(entry, &old_relative));
        let new_is_directory = self.absolute_for_relative(&new_relative).is_dir();
        if new_is_directory && !moving_directory {
            bail!("目录不能成为收藏: {}", new.display());
        }
        let before = self.entries.clone();
        self.remap_entries(&old_relative, &new_relative);

        if self.entries != before {
            if let Err(error) = self.save() {
                self.entries = before;
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn remove_under(&mut self, path: &Path) -> Result<()> {
        let Ok(relative) = self.normalize_target(path) else {
            return Ok(());
        };
        let before = self.entries.clone();
        self.entries
            .retain(|entry| !(same_rel(entry, &relative) || is_under(entry, &relative)));
        if self.entries == before {
            return Ok(());
        }
        if let Err(error) = self.save() {
            self.entries = before;
            return Err(error);
        }
        Ok(())
    }

    fn store_path(&self) -> PathBuf {
        paths::mochi_dir(&self.root).join(FAVORITES_FILE_NAME)
    }

    fn index_of(&self, relative: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| same_rel(entry, relative))
    }

    fn push_unique(&mut self, relative: String) {
        if self.index_of(&relative).is_none() {
            self.entries.push(relative);
        }
    }

    fn absolute_for_relative(&self, relative: &str) -> PathBuf {
        paths::normalize_native_path(&self.root.join(relative))
    }

    fn normalize_target(&self, path: &Path) -> Result<String> {
        let candidate = self.absolute_candidate(path)?;
        let _ = self.relative_from_absolute(&candidate)?;
        let canonical = canonicalize_with_missing(&candidate)?;
        self.relative_from_absolute(&canonical)
    }

    fn normalize_lexical_target(&self, path: &Path) -> Result<String> {
        let candidate = self.absolute_candidate(path)?;
        self.relative_from_absolute(&candidate)
    }

    fn remap_entries(&mut self, old: &str, new: &str) {
        let mut mapped = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            if same_rel(entry, old) {
                mapped.push(new.to_owned());
            } else if is_under(entry, old) {
                let suffix = path_suffix(entry, old).expect("is_under 已确认路径有旧路径前缀");
                mapped.push(join_relative(new, suffix));
            } else {
                mapped.push(entry.clone());
            }
        }
        self.entries.clear();
        for entry in mapped {
            self.push_unique(entry);
        }
    }

    fn absolute_candidate(&self, path: &Path) -> Result<PathBuf> {
        let input = path.to_string_lossy();
        if input.contains('\0') {
            bail!("路径不能包含 NUL 字符");
        }
        if is_absolute_text(&input) {
            let absolute = normalize_absolute_text(&input)?;
            Ok(paths::normalize_native_path(Path::new(&absolute)))
        } else {
            let relative = normalize_relative_text(&input)?;
            Ok(if relative.is_empty() {
                self.root.clone()
            } else {
                paths::normalize_native_path(&self.root.join(relative))
            })
        }
    }

    fn relative_from_absolute(&self, absolute: &Path) -> Result<String> {
        let absolute = normalize_absolute_text(&absolute.to_string_lossy())?;
        let root = normalize_absolute_text(&self.root.to_string_lossy())?;
        if same_rel(&absolute, &root) {
            return Ok(String::new());
        }

        let prefix = if root.ends_with('/') {
            root
        } else {
            format!("{root}/")
        };
        if !starts_with_ci(&absolute, &prefix) {
            bail!("路径越出工作区: {absolute}");
        }

        let relative = crate::paths::to_forward_slashes(
            absolute
                .get(prefix.len()..)
                .ok_or_else(|| anyhow::anyhow!("无法解析收藏路径: {absolute}"))?,
        );
        let relative = normalize_relative_text(&relative)?;
        if relative.is_empty() {
            bail!("路径不是文件: {absolute}");
        }
        Ok(relative)
    }

    fn normalize_stored_path(&self, raw: &str) -> Result<String> {
        if is_absolute_text(raw) {
            bail!("收藏路径必须是工作区相对路径: {raw}");
        }
        let relative = normalize_relative_text(raw)?;
        if relative.is_empty() {
            bail!("收藏路径不能为空");
        }
        let absolute = self.absolute_for_relative(&relative);
        let canonical = canonicalize_with_missing(&absolute)?;
        let resolved = self.relative_from_absolute(&canonical)?;
        if resolved.is_empty() {
            bail!("收藏路径不是文件: {raw}");
        }
        Ok(resolved)
    }

    fn save(&self) -> Result<()> {
        let path = self.store_path();
        let mut object = Map::new();
        object.insert("version".into(), Value::from(FORMAT_VERSION));
        object.insert(
            "paths".into(),
            Value::Array(self.entries.iter().cloned().map(Value::String).collect()),
        );
        let mut bytes =
            serde_json::to_vec_pretty(&Value::Object(object)).context("序列化收藏失败")?;
        bytes.push(b'\n');
        fs_atomic::write_atomic(&path, &bytes)
            .with_context(|| format!("替换收藏文件失败: {}", path.display()))
            .context("收藏保存失败，内存中的修改已保留")
    }

    fn import_electron_pins(&mut self, settings_path: Option<&Path>) {
        let Some(text) = settings_path.and_then(|p| fs::read_to_string(p).ok()) else {
            return;
        };
        let Ok(document) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        else {
            return;
        };
        let Some(bucket) = document
            .get("workspace-storage")
            .and_then(Value::as_str)
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        else {
            return;
        };
        let Some(state) = bucket.get("state").and_then(Value::as_object) else {
            return;
        };
        let Some(workspace_path) = state.get("workspacePath").and_then(Value::as_str) else {
            return;
        };
        if !is_absolute_text(workspace_path)
            || self
                .normalize_target(Path::new(workspace_path))
                .ok()
                .as_deref()
                != Some("")
        {
            return;
        }
        let Some(entries) = state.get("pinnedEntries").and_then(Value::as_array) else {
            return;
        };

        for entry in entries.iter().filter_map(Value::as_object) {
            if entry.get("type").and_then(Value::as_str) == Some("directory") {
                continue;
            }
            let Some(raw_path) = entry.get("path").and_then(Value::as_str) else {
                continue;
            };
            let Ok(relative) = self.normalize_target(Path::new(raw_path)) else {
                continue;
            };
            if !relative.is_empty() && !self.absolute_for_relative(&relative).is_dir() {
                self.push_unique(relative);
            }
        }
    }
}

fn canonical_workspace_root(root: &Path) -> Result<PathBuf> {
    let root =
        fs::canonicalize(root).with_context(|| format!("工作区根目录无效: {}", root.display()))?;
    if !root.is_dir() {
        bail!("工作区根目录不是目录: {}", root.display());
    }
    Ok(paths::normalize_native_path(&root))
}

fn decode_paths(text: &str) -> Result<Vec<String>> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    match value {
        Value::Array(paths) => paths
            .into_iter()
            .map(|p| {
                p.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow::anyhow!("paths 必须全是字符串"))
            })
            .collect(),
        Value::Object(object) => {
            if let Some(version) = object.get("version") {
                let supported = version.as_u64() == Some(FORMAT_VERSION)
                    || matches!(version.as_str(), Some("1") | Some("1.0"));
                if !supported {
                    bail!("不支持的收藏文件版本: {version}");
                }
            }
            object
                .get("paths")
                .or_else(|| object.get("favorites"))
                .ok_or_else(|| anyhow::anyhow!("收藏文件缺少 paths 字段"))?
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("收藏文件的 paths 必须是数组"))?
                .iter()
                .map(|p| {
                    p.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| anyhow::anyhow!("paths 必须全是字符串"))
                })
                .collect()
        }
        _ => bail!("收藏文件顶层必须是对象或路径数组"),
    }
}

fn canonicalize_with_missing(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return fs::canonicalize(path)
            .with_context(|| format!("解析收藏路径失败: {}", path.display()));
    }
    let mut probe = path.to_path_buf();
    let mut missing = Vec::new();
    while !probe.exists() {
        if fs::symlink_metadata(&probe)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            bail!("收藏路径包含无法解析的符号链接: {}", probe.display());
        }
        let component = probe
            .file_name()
            .map(|name| name.to_os_string())
            .ok_or_else(|| anyhow::anyhow!("无法解析收藏路径: {}", path.display()))?;
        missing.push(component);
        if !probe.pop() {
            bail!("无法解析收藏路径: {}", path.display());
        }
    }
    let mut resolved = fs::canonicalize(&probe)
        .with_context(|| format!("解析收藏路径失败: {}", path.display()))?;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

fn normalize_relative_text(raw: &str) -> Result<String> {
    if raw.contains('\0') {
        bail!("路径不能包含 NUL 字符");
    }
    let raw = crate::paths::to_forward_slashes(raw);
    if is_absolute_text(&raw) {
        bail!("路径必须是工作区相对路径: {raw}");
    }
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        bail!("路径不能使用驱动器相对格式: {raw}");
    }
    let mut components = Vec::new();
    for component in raw.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if components.pop().is_none() {
                    bail!("路径越出工作区: {raw}");
                }
            }
            component => components.push(component),
        }
    }
    Ok(components.join("/"))
}

fn normalize_absolute_text(raw: &str) -> Result<String> {
    if raw.contains('\0') {
        bail!("路径不能包含 NUL 字符");
    }
    let raw = crate::paths::to_forward_slashes(&paths::strip_verbatim_str(raw));
    let (prefix, rest) = if let Some(rest) = raw.strip_prefix("//") {
        ("//".to_owned(), rest)
    } else if let Some(rest) = raw.strip_prefix('/') {
        ("/".to_owned(), rest)
    } else if raw.len() >= 3 && raw.as_bytes()[1] == b':' && raw.as_bytes()[2] == b'/' {
        (raw[..2].to_owned(), &raw[3..])
    } else {
        bail!("路径不是绝对路径: {raw}");
    };

    let mut components = Vec::new();
    for component in rest.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if components.pop().is_none() {
                    bail!("路径越出文件系统根目录: {raw}");
                }
            }
            component => components.push(component),
        }
    }

    let normalized = match prefix.as_str() {
        "/" => format!("/{}", components.join("/")),
        "//" => format!("//{}", components.join("/")),
        _ if components.is_empty() => format!("{prefix}/"),
        _ => format!("{prefix}/{}", components.join("/")),
    };
    if normalized == "/" || (prefix != "//" && prefix != "/" && components.is_empty()) {
        Ok(normalized)
    } else {
        Ok(normalized.trim_end_matches('/').to_owned())
    }
}

fn is_absolute_text(raw: &str) -> bool {
    let raw = crate::paths::to_forward_slashes(&paths::strip_verbatim_str(raw));
    raw.starts_with('/')
        || (raw.len() >= 3 && raw.as_bytes()[1] == b':' && raw.as_bytes()[2] == b'/')
}

fn same_rel(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.to_lowercase() == right.to_lowercase()
    } else {
        left == right
    }
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    if cfg!(windows) {
        text.to_lowercase().starts_with(&prefix.to_lowercase())
    } else {
        text.starts_with(prefix)
    }
}

fn is_under(path: &str, directory: &str) -> bool {
    if same_rel(path, directory) {
        return false;
    }
    let prefix = if directory.is_empty() {
        String::new()
    } else {
        format!("{directory}/")
    };
    starts_with_ci(path, &prefix)
}

fn path_suffix<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    if same_rel(path, directory) {
        return Some("");
    }
    if directory.is_empty() {
        return Some(path);
    }
    let prefix = format!("{directory}/");
    if !starts_with_ci(path, &prefix) {
        return None;
    }
    path.get(prefix.len()..)
}

fn join_relative(prefix: &str, suffix: &str) -> String {
    if prefix.is_empty() {
        suffix.to_owned()
    } else if suffix.is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix}/{suffix}")
    }
}

fn shared_settings_path() -> Option<PathBuf> {
    if crate::distribution::is_store() && crate::settings::settings_file_override().is_none() {
        return Some(crate::distribution::store_data_dir().join("settings.json"));
    }
    crate::settings::settings_file_override().or_else(|| {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| Some(std::env::temp_dir()))
            .map(|base| base.join("mochi").join("settings.json"))
    })
}

#[cfg(test)]
mod tests;
