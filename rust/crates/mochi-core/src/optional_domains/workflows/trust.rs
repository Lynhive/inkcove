//! 工作流脚本节点的本机信任存储。
//!
//! 工作区 `.mochi/workflows/workflows.sqlite3` 可能来自他人共享、Git 克隆或云同步，
//! 不能仅凭工作区 SQLite 里的 `approved_hash` / `enabled` 就自动执行操作系统脚本。
//! 本模块把“本机用户已批准的脚本工作流指纹”保存在本机应用数据目录中（不随工作区同步），
//! 按规范化工作区路径 + 工作流 ID 绑定其可执行定义指纹。

use super::{Result, Workflow};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

static TRUST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// 工作流是否包含可执行 OS 脚本的节点。
pub fn has_script_nodes(flow: &Workflow) -> bool {
    flow.nodes.iter().any(|n| n.kind == "script")
}

/// 本机工作流信任文件的默认路径（位于本机应用数据目录，不随工作区同步）。
pub fn default_trust_file() -> PathBuf {
    if let Some(path) = std::env::var_os("INKCOVE_WORKFLOW_TRUST_FILE") {
        return PathBuf::from(path);
    }
    if let Some(settings_override) = crate::settings::settings_file_override() {
        if let Some(parent) = settings_override.parent() {
            return parent.join("workflow-trust.json");
        }
    }
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!(
            "mochi-workflow-trust-test-{}.json",
            std::process::id()
        ))
    }
    #[cfg(not(test))]
    {
        if crate::distribution::is_store() {
            return crate::distribution::store_data_dir().join("workflow-trust.json");
        }
        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share"))
            })
            .unwrap_or_else(std::env::temp_dir);
        base.join("mochi").join("workflow-trust.json")
    }
}

pub(super) fn canonical_workspace(root: &Path) -> PathBuf {
    let resolved = root
        .canonicalize()
        .or_else(|_| std::path::absolute(root))
        .unwrap_or_else(|_| root.to_path_buf());
    crate::paths::strip_verbatim_prefix(resolved)
}

fn entry_key(workspace: &Path, workflow_id: &str) -> String {
    let ws = crate::paths::forward_slash_path(workspace);
    let ws = ws.trim_end_matches('/');
    #[cfg(windows)]
    let ws = ws.to_lowercase();
    format!("{ws}::{workflow_id}")
}

fn read_map(trust_file: &Path) -> BTreeMap<String, String> {
    let Ok(raw) = std::fs::read_to_string(trust_file) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(raw.trim_start_matches('\u{feff}'))
        .unwrap_or_default()
}

fn write_map(trust_file: &Path, map: &BTreeMap<String, String>) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(map).map_err(|e| e.to_string())?;
    mochi_platform::fs_atomic::write_atomic(trust_file, &bytes).map_err(|e| e.to_string())
}

pub fn is_trusted(trust_file: &Path, workspace: &Path, workflow_id: &str, hash: &str) -> bool {
    let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let key = entry_key(workspace, workflow_id);
    read_map(trust_file).get(&key).map(String::as_str) == Some(hash)
}

pub fn trust(trust_file: &Path, workspace: &Path, workflow_id: &str, hash: &str) -> Result<()> {
    let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = read_map(trust_file);
    let key = entry_key(workspace, workflow_id);
    if map.get(&key).map(String::as_str) == Some(hash) {
        return Ok(());
    }
    map.insert(key, hash.to_owned());
    write_map(trust_file, &map)
}

pub fn revoke(trust_file: &Path, workspace: &Path, workflow_id: &str) {
    let _guard = TRUST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = read_map(trust_file);
    if map.remove(&entry_key(workspace, workflow_id)).is_some() {
        let _ = write_map(trust_file, &map);
    }
}
