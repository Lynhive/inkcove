//! 代码插件的本机信任。
//!
//! 工作区可能经 Git 或云同步来自他人，因此 `.mochi/plugins` 里出现的代码插件
//! 不会自动执行：只有本机用户确认过、且内容指纹未变化的插件才会运行。
//! 信任记录保存在本机应用设置中（不随工作区同步），且不是已登记的设置描述项，
//! 因此 `settings_update` 等工具无法改写，插件不能给自己授信。
use mochi_core::settings::SettingsService;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const TRUST_KEY: &str = "app.plugins.trustedCode";
pub const DEV_PATHS_KEY: &str = "app.plugins.developmentPaths";
/// 用户撤销的插件权限（本机、按工作区与插件 id）。同样不是已登记的设置项，插件改不了。
pub const REVOKED_KEY: &str = "app.plugins.revokedPermissions";

fn trust_map(settings: &SettingsService) -> Map<String, Value> {
    settings
        .get(TRUST_KEY)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn trust_key(workspace: &Path, id: &str) -> String {
    format!(
        "{}::{id}",
        mochi_core::paths::to_forward_slashes(&workspace.to_string_lossy())
    )
}

/// 信任记录：旧格式为指纹字符串，新格式为 `{ fingerprint, permissions }`。
fn entry_fingerprint(entry: &Value) -> Option<&str> {
    entry
        .as_str()
        .or_else(|| entry.get("fingerprint").and_then(Value::as_str))
}

pub fn is_trusted(
    settings: &SettingsService,
    workspace: &Path,
    id: &str,
    fingerprint: &str,
) -> bool {
    trust_map(settings)
        .get(&trust_key(workspace, id))
        .and_then(entry_fingerprint)
        == Some(fingerprint)
}

pub fn trust(settings: &SettingsService, workspace: &Path, id: &str, fingerprint: &str) {
    trust_with_permissions(settings, workspace, id, fingerprint, &[]);
}

/// 信任插件当前内容，并记下用户同意时插件声明的权限，供更新后比较权限变化。
pub fn trust_with_permissions(
    settings: &SettingsService,
    workspace: &Path,
    id: &str,
    fingerprint: &str,
    permissions: &[String],
) {
    let mut map = trust_map(settings);
    map.insert(
        trust_key(workspace, id),
        serde_json::json!({ "fingerprint": fingerprint, "permissions": permissions }),
    );
    settings.set(TRUST_KEY, &Value::Object(map).to_string());
    let _ = settings.flush();
}

/// 用户上一次确认信任时插件声明的权限（从未信任或旧记录为 `None`）。
pub fn granted_permissions(
    settings: &SettingsService,
    workspace: &Path,
    id: &str,
) -> Option<Vec<String>> {
    trust_map(settings)
        .get(&trust_key(workspace, id))
        .and_then(|e| e.get("permissions"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

/// 与上一次确认相比新增的权限。插件更新后内容指纹变化需要重新信任，设置页据此提示用户。
pub fn permission_changes(
    settings: &SettingsService,
    workspace: &Path,
    id: &str,
    permissions: &[String],
) -> Vec<String> {
    match granted_permissions(settings, workspace, id) {
        Some(granted) => permissions
            .iter()
            .filter(|p| !granted.contains(p))
            .cloned()
            .collect(),
        None => Vec::new(),
    }
}

fn revoked_map(settings: &SettingsService) -> Map<String, Value> {
    settings
        .get(REVOKED_KEY)
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// 用户在本机撤销的权限。
pub fn revoked_permissions(settings: &SettingsService, workspace: &Path, id: &str) -> Vec<String> {
    revoked_map(settings)
        .get(&trust_key(workspace, id))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_revoked_permissions(
    settings: &SettingsService,
    workspace: &Path,
    id: &str,
    revoked: &[String],
) {
    let mut map = revoked_map(settings);
    let key = trust_key(workspace, id);
    if revoked.is_empty() {
        map.remove(&key);
    } else {
        map.insert(key, serde_json::json!(revoked));
    }
    settings.set(REVOKED_KEY, &Value::Object(map).to_string());
    let _ = settings.flush();
}

pub fn revoke(settings: &SettingsService, workspace: &Path, id: &str) {
    let mut map = trust_map(settings);
    if map.remove(&trust_key(workspace, id)).is_some() {
        settings.set(TRUST_KEY, &Value::Object(map).to_string());
        let _ = settings.flush();
    }
    if !revoked_permissions(settings, workspace, id).is_empty() {
        set_revoked_permissions(settings, workspace, id, &[]);
    }
}

/// 开发者模式目录：直接从这些绝对路径加载插件，视为本机信任，文件变化后自动重载。
pub fn development_paths(settings: &SettingsService) -> Vec<PathBuf> {
    settings
        .get(DEV_PATHS_KEY)
        .and_then(|raw| serde_json::from_str::<Vec<PathBuf>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.is_absolute())
        .collect()
}

pub fn set_development_paths(settings: &SettingsService, paths: &[PathBuf]) {
    settings.set(
        DEV_PATHS_KEY,
        &serde_json::to_string(paths).unwrap_or_else(|_| "[]".into()),
    );
    let _ = settings.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_bound_to_workspace_id_and_fingerprint() {
        let _dir_directory = tempfile::tempdir().unwrap();
        let dir = _dir_directory.path().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        let settings = SettingsService::new(Some(dir.join("settings.json")));
        let ws = dir.join("ws");
        assert!(!is_trusted(&settings, &ws, "a", "f1"));
        trust(&settings, &ws, "a", "f1");
        assert!(is_trusted(&settings, &ws, "a", "f1"));
        assert!(!is_trusted(&settings, &ws, "a", "f2"));
        assert!(!is_trusted(&settings, &dir.join("other"), "a", "f1"));
        revoke(&settings, &ws, "a");
        assert!(!is_trusted(&settings, &ws, "a", "f1"));
        let perms = vec!["workspace-read".to_owned()];
        trust_with_permissions(&settings, &ws, "a", "f3", &perms);
        assert!(is_trusted(&settings, &ws, "a", "f3"));
        let grown = vec!["workspace-read".to_owned(), "network".to_owned()];
        assert_eq!(
            permission_changes(&settings, &ws, "a", &grown),
            vec!["network".to_owned()]
        );
        set_revoked_permissions(&settings, &ws, "a", &perms);
        assert_eq!(revoked_permissions(&settings, &ws, "a"), perms);
        assert!(mochi_core::app_settings::descriptor("plugins.revokedPermissions").is_none());
        revoke(&settings, &ws, "a");
        assert!(revoked_permissions(&settings, &ws, "a").is_empty());
        assert!(mochi_core::app_settings::descriptor("plugins.trustedCode").is_none());
    }
}
