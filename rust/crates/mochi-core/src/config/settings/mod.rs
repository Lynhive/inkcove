//! Electron 开发版、发布版与 Rust 共用的应用设置。
//! `%APPDATA%/mochi/settings.json` 保留 Electron 的设置桶；原生键经映射读写同一值。
//! 文件事务使用跨进程锁、字段增量合并与原子替换，API Key 使用 CurrentUser DPAPI。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use anyhow::Result;
use sha2::Digest;

pub(crate) mod file;
mod first_workspace_manual;
mod projection;

pub use first_workspace_manual::FirstWorkspaceManual;

const DPAPI_PREFIX: &str = "dpapi:";

pub fn settings_file_override() -> Option<PathBuf> {
    [
        "INKCOVE_SETTINGS_FILE",
        "INKCOVE_SETTINGS_PATH",
        "MOCHI_SETTINGS_FILE",
        "MOCHI_SETTINGS_PATH",
    ]
    .iter()
    .find_map(std::env::var_os)
    .map(PathBuf::from)
}

pub struct SettingsService {
    file_path: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    values: BTreeMap<String, String>,
    pending: Vec<projection::Change>,
    stamp: Option<file::Stamp>,
    revision: u64,
    needs_initialization: bool,
    checked_at: Option<std::time::Instant>,
    projected: BTreeMap<String, Option<String>>,
}

impl SettingsService {
    /// 显式路径（包括环境覆盖）保持完全隔离，不读取用户旧配置。
    pub fn new(file_path: Option<PathBuf>) -> Self {
        let migrate_default = file_path.is_none()
            && settings_file_override().is_none()
            && !crate::distribution::is_store();
        let file_path = file_path.unwrap_or_else(default_settings_path);
        let svc = Self {
            file_path,
            state: Mutex::new(State::default()),
        };
        if migrate_default && !svc.file_path.exists() {
            // 避免覆盖已有的旧版开发配置；迁移失败时保留源数据不变，延迟至 flush 时返回错误。
            svc.lock().needs_initialization = initialize_shared_profile(&svc.file_path).is_err();
        }
        let _ = svc.reload();
        if svc.has_migratable_background_image() {
            let _ = svc.flush();
        }
        svc
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// 将背景图原子写入设置文件旁的独立文件，并返回可直接用于图片 URL 的引用。
    pub fn store_background_image(&self, source: &Path) -> Result<String> {
        let metadata = std::fs::metadata(source)?;
        anyhow::ensure!(metadata.len() <= 16 * 1024 * 1024, "背景图不能超过 16 MB");
        let bytes = std::fs::read(source)?;
        anyhow::ensure!(bytes.len() <= 16 * 1024 * 1024, "背景图不能超过 16 MB");
        let (_, extension) = background_image_format(&bytes)?;
        let path = self.store_background_bytes(&bytes, extension)?;
        background_file_url(&path)
    }

    /// 旧设置中的 data URL 仍可读取；新设置直接引用同目录下的独立图片文件。
    pub fn background_image_path(&self) -> Result<Option<PathBuf>> {
        let Some(value) = self.get("background.imagePath") else {
            return Ok(None);
        };
        if let Some(encoded) = value.strip_prefix("data:") {
            let (bytes, extension) = decode_background_image_data_url(encoded)?;
            return Ok(Some(self.store_background_bytes(&bytes, extension)?));
        }
        if value.starts_with("file:") {
            let url = url::Url::parse(&value)?;
            return url
                .to_file_path()
                .map(Some)
                .map_err(|_| anyhow::anyhow!("背景图文件引用无效"));
        }
        Ok(Some(PathBuf::from(value)))
    }

    fn store_background_bytes(&self, bytes: &[u8], extension: &str) -> Result<PathBuf> {
        let digest = sha2::Sha256::digest(bytes);
        let name = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let directory = self.background_asset_directory()?;
        let path = directory.join(format!("{name}.{extension}"));
        file::write_bytes_atomic(&path, bytes)?;
        Ok(path)
    }

    fn background_asset_directory(&self) -> Result<PathBuf> {
        Ok(self
            .file_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("background-images"))
    }

    fn externalize_background_image(&self, values: &mut file::Values) -> Result<()> {
        let Some(value) = projection::get(values, "background.imagePath")? else {
            return Ok(());
        };
        let Some(encoded) = value.strip_prefix("data:") else {
            return Ok(());
        };
        let Ok((bytes, extension)) = decode_background_image_data_url(encoded) else {
            return Ok(());
        };
        let Ok(path) = self.store_background_bytes(&bytes, extension) else {
            return Ok(());
        };
        let Ok(reference) = background_file_url(&path) else {
            return Ok(());
        };
        if reference != value {
            projection::apply(
                values,
                &projection::Change {
                    key: "background.imagePath".into(),
                    before: Some(value),
                    after: Some(reference),
                },
            )?;
        }
        Ok(())
    }

    fn has_migratable_background_image(&self) -> bool {
        let state = self.lock();
        projection::get(&state.values, "background.imagePath")
            .ok()
            .flatten()
            .and_then(|value| {
                value
                    .strip_prefix("data:")
                    .map(is_background_image_candidate)
            })
            .unwrap_or(false)
    }

    fn relocate_background_image_reference(&self, values: &mut file::Values) -> Result<()> {
        let Some(value) = projection::get(values, "background.imagePath")? else {
            return Ok(());
        };
        if value.starts_with("data:") {
            return self.externalize_background_image(values);
        }
        let path = if value.starts_with("file:") {
            let url = url::Url::parse(&value)?;
            url.to_file_path()
                .map_err(|_| anyhow::anyhow!("背景图文件引用无效"))?
        } else {
            let path = PathBuf::from(value.as_str());
            if !path.is_absolute() {
                return Ok(());
            }
            path
        };
        if !path.is_file() {
            return Ok(());
        }
        let asset_directory = self.background_asset_directory()?;
        let same_directory = path
            .parent()
            .and_then(|parent| std::fs::canonicalize(parent).ok())
            .zip(std::fs::canonicalize(asset_directory).ok())
            .is_some_and(|(parent, assets)| parent == assets);
        if same_directory {
            return Ok(());
        }
        let bytes = std::fs::read(&path)?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Ok(());
        }
        let Ok((_, extension)) = background_image_format(&bytes) else {
            return Ok(());
        };
        let path = self.store_background_bytes(&bytes, extension)?;
        let reference = background_file_url(&path)?;
        projection::apply(
            values,
            &projection::Change {
                key: "background.imagePath".into(),
                before: Some(value),
                after: Some(reference),
            },
        )?;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- 读写 ----------

    pub fn get(&self, key: &str) -> Option<String> {
        let mut state = self.lock();
        let _ = self.refresh_locked(&mut state, false);
        if let Some(value) = state.projected.get(key) {
            return value.clone();
        }
        let value = projection::get(&state.values, key)
            .ok()
            .flatten()
            .or_else(|| {
                state
                    .pending
                    .iter()
                    .rev()
                    .find(|change| change.key == key)
                    .and_then(|change| change.after.clone())
            });
        state.projected.insert(key.to_owned(), value.clone());
        value
    }

    pub fn set(&self, key: &str, value: &str) {
        self.change(key, Some(value.to_owned()));
    }

    pub fn remove(&self, key: &str) {
        self.change(key, None);
    }

    fn change(&self, key: &str, after: Option<String>) {
        let mut state = self.lock();
        // 与调用方看到的快照比较。基线先取好再刷新，
        // 否则别人的修改会被算到当前写入方头上。
        let before = projection::get(&state.values, key).ok().flatten();
        if before == after {
            return;
        }
        let _ = self.refresh_locked(&mut state, true);
        let change = projection::Change {
            key: key.into(),
            before,
            after,
        };
        let mut next = state.values.clone();
        if projection::apply(&mut next, &change).is_ok() {
            state.values = next;
        }
        state.pending.push(change);
        state.projected.clear();
        state.revision = state.revision.wrapping_add(1);
    }

    pub fn keys(&self) -> Vec<String> {
        let mut state = self.lock();
        let _ = self.refresh_locked(&mut state, false);
        projection::keys(&state.values)
    }

    /// 标记某键为敏感：落盘时 DPAPI 加密（前缀 `dpapi:`）。
    pub fn mark_sensitive(&self, key: &str) {
        if let Some(plain) = self.get(key) {
            if !is_encrypted(&plain) {
                let _ = self.set_secret(key, &plain);
            }
        }
    }

    /// 读取时自动解密；非敏感或未加密的原样返回。解密失败返回 `None`
    /// （换机器/换用户后 DPAPI 密文不可解，此时当作没配过）。
    pub fn get_secret(&self, key: &str) -> Option<String> {
        let raw = self.get(key)?;
        if !is_encrypted(&raw) {
            return Some(raw);
        }
        unprotect(&raw).ok()
    }

    pub fn set_secret(&self, key: &str, value: &str) -> Result<()> {
        if let Some(existing) = self.get(key) {
            // 空表单分不清「DPAPI 密钥不可用」和「用户主动清空」。
            // 密文读不出来就先保留，直到被新值替换。
            if value.is_empty() && is_encrypted(&existing) && unprotect(&existing).is_err() {
                return Ok(());
            }
            if is_encrypted(&existing) && unprotect(&existing).ok().as_deref() == Some(value) {
                return Ok(());
            }
            if value.is_empty() && existing.is_empty() {
                return Ok(());
            }
        }
        let encrypted = protect(value)?;
        self.set(key, &encrypted);
        Ok(())
    }

    /// 是否有未落盘的改动。上层的 400ms 防抖只需据此决定要不要调 `flush`。
    pub fn is_dirty(&self) -> bool {
        !self.lock().pending.is_empty()
    }

    /// 窗口聚焦处理依据 revision 刷新 UI 快照，即使此前的 get()
    /// 已感知过外部文件变化也不跳过。
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    // ---------- 持久化 ----------

    pub fn flush(&self) -> Result<()> {
        let mut state = self.lock();
        if state.needs_initialization {
            initialize_shared_profile(&self.file_path)?;
            state.needs_initialization = false;
        }
        let _guard = file::Lock::acquire(&self.file_path)?;
        let original = file::read(&self.file_path)?;
        let mut latest = if !original.contains_key(projection::VERSION_KEY) {
            projection::migrate_native(&original)?
        } else {
            original.clone()
        };
        for change in &state.pending {
            projection::apply(&mut latest, change)?;
        }
        projection::normalize_providers(&mut latest)?;
        self.externalize_background_image(&mut latest)?;
        if latest != original || !self.file_path.is_file() {
            file::write_atomic(&self.file_path, &latest)?;
        }
        // 只有完整跑完的原子事务才消费本地修改。
        state.values = latest;
        state.projected.clear();
        state.pending.clear();
        state.stamp = file::stamp(&self.file_path)?;
        state.revision = state.revision.wrapping_add(1);
        Ok(())
    }

    pub fn reload(&self) -> Result<bool> {
        self.refresh_locked(&mut self.lock(), true)
    }

    fn refresh_locked(&self, state: &mut State, force: bool) -> Result<bool> {
        // 普通读取的探测频率封顶 5 Hz；显式重载立即检查文件戳，但相同戳会跳过 JSON 解析。
        if !force
            && state
                .checked_at
                .is_some_and(|checked| checked.elapsed() < std::time::Duration::from_millis(200))
        {
            return Ok(false);
        }
        // 先打戳再读：并发替换最多让用户多读一次，
        // 绝不会把旧字节标成新写入的 revision。
        let stamp = file::stamp(&self.file_path)?;
        state.checked_at = Some(std::time::Instant::now());
        if stamp == state.stamp {
            return Ok(false);
        }
        let mut latest = file::read(&self.file_path)?;
        for change in &state.pending {
            projection::apply(&mut latest, change)?;
        }
        let changed = latest != state.values;
        if changed {
            state.values = latest;
            state.projected.clear();
            state.revision = state.revision.wrapping_add(1);
        }
        state.stamp = stamp;
        Ok(changed)
    }
}

impl Drop for SettingsService {
    fn drop(&mut self) {
        if self
            .state
            .get_mut()
            .map(|state| !state.pending.is_empty())
            .unwrap_or(false)
        {
            let _ = self.flush();
        }
    }
}

fn default_settings_path() -> PathBuf {
    if let Some(path) = settings_file_override() {
        return path;
    }
    if crate::distribution::is_store() {
        return crate::distribution::store_data_dir().join("settings.json");
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("mochi").join("settings.json")
}

/// A read-only offer; calling this never opens or alters a workspace.
pub fn store_import_candidate() -> Option<PathBuf> {
    if !crate::distribution::is_store() || settings_file_override().is_some() {
        return None;
    }
    let target = default_settings_path();
    if target.exists() {
        return None;
    }
    let legacy = PathBuf::from(std::env::var_os("APPDATA")?).join("mochi/settings.json");
    legacy.is_file().then_some(legacy)
}

pub fn finish_store_import(source: &Path, accept: bool) -> Result<()> {
    anyhow::ensure!(crate::distribution::is_store(), "仅商店版可以导入此配置");
    import_profile_once(source, &default_settings_path(), accept)
}

fn import_profile_once(source: &Path, target: &Path, accept: bool) -> Result<()> {
    let _lock = file::Lock::acquire(target)?;
    if target.exists() {
        return Ok(());
    }
    let mut values = if accept {
        anyhow::ensure!(source.is_file(), "旧设置已不存在；未创建导入配置");
        file::read(source)?
    } else {
        BTreeMap::new()
    };
    prepare_background_assets(target, &mut values)?;
    values.insert(
        "store.importDecision".into(),
        if accept { "imported" } else { "declined" }.into(),
    );
    // Keep DPAPI ciphertext unchanged; only this Windows user can decrypt it.
    file::write_atomic(target, &values)
}

#[cfg(test)]
mod store_import_tests {
    use super::*;
    fn fixture() -> crate::test_support::TempWorkspace {
        crate::test_support::TempWorkspace::new("store-import-")
    }
    #[test]
    fn store_import_copies_without_modifying_source_or_overwriting_target() {
        let root = fixture();
        let source = root.join("legacy.json");
        let target = root.join("store.json");
        let original =
            r#"{"workspace.lastPath":"D:\\notes","apiKey":"dpapi:opaque-test-ciphertext"}"#;
        std::fs::write(&source, original).unwrap();
        import_profile_once(&source, &target, true).unwrap();
        assert_eq!(std::fs::read_to_string(&source).unwrap(), original);
        let values = file::read(&target).unwrap();
        assert_eq!(values["apiKey"], "dpapi:opaque-test-ciphertext");
        assert_eq!(values["workspace.lastPath"], "D:\\notes");
        let imported = std::fs::read(&target).unwrap();
        import_profile_once(&source, &target, false).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), imported);
    }
    #[test]
    fn store_import_decline_does_not_read_invalid_source() {
        let root = fixture();
        let source = root.join("legacy.json");
        let target = root.join("store.json");
        std::fs::write(&source, "invalid JSON").unwrap();
        assert!(import_profile_once(&source, &target, true).is_err());
        assert!(!target.exists());
        import_profile_once(&source, &target, false).unwrap();
        let values = file::read(&target).unwrap();
        assert_eq!(values["store.importDecision"], "declined");
        assert!(!values.contains_key("workspace.lastPath"));
        assert_eq!(std::fs::read_to_string(source).unwrap(), "invalid JSON");
    }
}

/// 显式、无副作用的转换入口，给迁移测试和其他宿主用。
pub fn migrate_native_values(
    native: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    projection::migrate_native(native)
}

pub fn background_image_data_url(path: &Path) -> Result<String> {
    use base64::Engine;
    anyhow::ensure!(
        std::fs::metadata(path)?.len() <= 16 * 1024 * 1024,
        "背景图不能超过 16 MB"
    );
    let bytes = std::fs::read(path)?;
    let (mime, _) = background_image_format(&bytes)?;
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn background_image_format(bytes: &[u8]) -> Result<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(("image/png", "png"))
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        Ok(("image/jpeg", "jpg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Ok(("image/gif", "gif"))
    } else if bytes.starts_with(b"BM") {
        Ok(("image/bmp", "bmp"))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Ok(("image/webp", "webp"))
    } else {
        anyhow::bail!("背景图格式不受支持")
    }
}

fn decode_background_image_data_url(encoded: &str) -> Result<(Vec<u8>, &'static str)> {
    use base64::Engine;
    let (header, encoded) = encoded
        .split_once(',')
        .ok_or_else(|| anyhow::anyhow!("背景图数据无效"))?;
    anyhow::ensure!(
        header.starts_with("image/") && header.ends_with(";base64"),
        "背景图格式不受支持"
    );
    anyhow::ensure!(encoded.len() <= 24 * 1024 * 1024, "背景图不能超过 16 MB");
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    anyhow::ensure!(bytes.len() <= 16 * 1024 * 1024, "背景图不能超过 16 MB");
    let (_, extension) = background_image_format(&bytes)?;
    Ok((bytes, extension))
}

fn is_background_image_candidate(encoded: &str) -> bool {
    let Some((header, encoded)) = encoded.split_once(',') else {
        return false;
    };
    header.starts_with("image/") && header.ends_with(";base64") && encoded.len() <= 24 * 1024 * 1024
}

fn background_file_url(path: &Path) -> Result<String> {
    let path = std::fs::canonicalize(path)?;
    url::Url::from_file_path(path)
        .map(|url| url.to_string())
        .map_err(|_| anyhow::anyhow!("背景图文件引用无效"))
}

fn initialize_shared_profile(target: &Path) -> Result<()> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    initialize_shared_profile_at(target, &base)
}

fn initialize_shared_profile_at(target: &Path, base: &Path) -> Result<()> {
    let _guard = file::Lock::acquire(target)?;
    if target.exists() {
        return Ok(());
    }
    let legacy_native = base.join("mochi-native/settings.json");
    let sources = [
        (
            base.join("mochi-dev/mochi-dev-settings.json"),
            "electron-dev",
        ),
        (
            base.join("mochi-desktop/mochi-settings.json"),
            "electron-release",
        ),
        (base.join("mochi/mochi-settings.json"), "electron-legacy"),
    ];
    let selected = sources.into_iter().find(|(path, _)| path.is_file());
    let (mut values, source, selected_path) = if let Some((path, source)) = selected {
        let mut values = file::read(&path)?;
        if legacy_native.is_file() {
            let native = file::read(&legacy_native)?;
            for (key, value) in native {
                if !projection::is_alias(&key) {
                    values.entry(key).or_insert(value);
                }
            }
        }
        (values, source, Some(path))
    } else if legacy_native.is_file() {
        (
            projection::migrate_native(&file::read(&legacy_native)?)?,
            "rust",
            Some(legacy_native),
        )
    } else {
        (BTreeMap::new(), "new", None)
    };
    for performance_path in [
        base.join("mochi-dev/mochi-performance.json"),
        base.join("mochi-desktop/mochi-performance.json"),
    ] {
        if !performance_path.exists() {
            continue;
        }
        let performance: serde_json::Value = serde_json::from_str(
            std::fs::read_to_string(&performance_path)?.trim_start_matches('\u{feff}'),
        )?;
        if performance.is_object() {
            values.insert("electron.performance".into(), performance.to_string());
        }
        break;
    }
    projection::normalize_providers(&mut values)?;
    prepare_background_assets(target, &mut values)?;
    let timestamp = crate::jstime::now();
    if let Some(selected_path) = selected_path {
        let directory = target
            .parent()
            .ok_or_else(|| anyhow::anyhow!("共享设置目录无效"))?
            .join("settings-backups");
        std::fs::create_dir_all(&directory)?;
        let prefix = timestamp.replace([':', '.'], "-");
        std::fs::copy(
            selected_path,
            directory.join(format!("{prefix}-{source}.json")),
        )?;
    }
    values.insert(projection::VERSION_KEY.into(), "1".into());
    values.insert(projection::SOURCE_KEY.into(), source.into());
    values.insert("__mochi_shared_settings_migrated_at".into(), timestamp);
    file::write_atomic(target, &values)
}

fn prepare_background_assets(settings_file: &Path, values: &mut file::Values) -> Result<()> {
    let service = SettingsService {
        file_path: settings_file.to_path_buf(),
        state: Mutex::new(State::default()),
    };
    service.externalize_background_image(values)?;
    service.relocate_background_image_reference(values)
}

#[cfg(test)]
mod settings_shared;

fn is_encrypted(value: &str) -> bool {
    value.starts_with(DPAPI_PREFIX)
}

// ---------- DPAPI ----------

#[cfg(windows)]
mod dpapi {
    use anyhow::{bail, Result};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    /// 取出输出 blob 的字节并释放其内存。
    ///
    /// # Safety
    /// `out` 必须由成功的 `CryptProtectData` 或 `CryptUnprotectData` 调用填充，`pbData` 为 `LocalAlloc` 分配且长度为 `cbData` 的有效缓冲区，且仅可释放一次。
    unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: 调用方保证 `out.pbData` 在 `out.cbData` 字节范围内有效且已初始化；当 `cbData == 0` 时若指针为空则直接返回空切片。
        let bytes = if out.cbData == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec()
        };
        // SAFETY: `out.pbData` 由 DPAPI 通过 `LocalAlloc` 分配，拷贝完成后立即交由 `LocalFree` 释放（允许空指针）。
        unsafe { LocalFree(out.pbData as *mut _) };
        bytes
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
        let input = blob(plain);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: `input` 指向存活期覆盖本次调用的只读切片 `plain`，`out` 为栈上有效可写结构体指针。
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut out,
            )
        };
        if ok == 0 {
            bail!("CryptProtectData 失败");
        }
        // SAFETY: `ok != 0` 表示 `CryptProtectData` 成功填充了 `out`，且此处唯一一次移交所有权并释放。
        let protected = unsafe { take(out) };
        Ok(protected)
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>> {
        let input = blob(cipher);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: `input` 指向存活期覆盖本次调用的只读切片 `cipher`，`out` 为栈上有效可写结构体指针。
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                &mut out,
            )
        };
        if ok == 0 {
            bail!("CryptUnprotectData 失败（换用户或换机器后密文不可解）");
        }
        // SAFETY: `ok != 0` 表示 `CryptUnprotectData` 成功填充了 `out`，且此处唯一一次移交所有权并释放。
        let plain = unsafe { take(out) };
        Ok(plain)
    }
}

/// 非 Windows 平台无 DPAPI 支持。此处直接显式报错拒绝假加密，
/// 避免调用方误以为密钥已受到加密保护。
#[cfg(not(windows))]
mod dpapi {
    use anyhow::{bail, Result};
    pub fn protect(_: &[u8]) -> Result<Vec<u8>> {
        bail!("当前平台无 DPAPI，拒绝以明文冒充加密")
    }
    pub fn unprotect(_: &[u8]) -> Result<Vec<u8>> {
        bail!("当前平台无 DPAPI")
    }
}

/// 用当前 Windows 用户的 DPAPI 保护任意密钥字节（云同步设备私钥等）。
/// 非 Windows 平台直接报错，不会以明文冒充加密。
pub fn protect_secret(plain: &[u8]) -> Result<Vec<u8>> {
    dpapi::protect(plain)
}

pub fn unprotect_secret(cipher: &[u8]) -> Result<Vec<u8>> {
    dpapi::unprotect(cipher)
}

fn protect(plain: &str) -> Result<String> {
    let cipher = dpapi::protect(plain.as_bytes())?;
    Ok(format!("{DPAPI_PREFIX}{}", base64_encode(&cipher)))
}

fn unprotect(stored: &str) -> Result<String> {
    let cipher = base64_decode(&stored[DPAPI_PREFIX.len()..])?;
    Ok(String::from_utf8(dpapi::unprotect(&cipher)?)?)
}

// ---------- base64（标准字母表带填充，与 Convert.ToBase64String 一致）----------

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(text: &str) -> Result<Vec<u8>> {
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for ch in text.bytes() {
        if ch == b'=' || ch == b'\n' || ch == b'\r' {
            continue;
        }
        let Some(v) = B64.iter().position(|c| *c == ch) else {
            anyhow::bail!("非法 base64 字符: {}", ch as char);
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(tag: &str) -> crate::test_support::TempWorkspace {
        crate::test_support::TempWorkspace::file(tag, "settings.json")
    }

    #[test]
    fn set_get_remove() {
        let path = temp_file("crud");
        let svc = SettingsService::new(Some(path.clone()));
        assert_eq!(svc.get("theme"), None);
        svc.set("theme", "dark");
        assert_eq!(svc.get("theme").as_deref(), Some("dark"));
        svc.remove("theme");
        assert_eq!(svc.get("theme"), None);
    }

    #[test]
    fn survives_flush_and_reload() {
        let path = temp_file("reload");
        {
            let svc = SettingsService::new(Some(path.clone()));
            svc.set("workspace.lastPath", "D:\\mochi");
            svc.set("theme", "dark");
            svc.flush().unwrap();
        }
        let svc = SettingsService::new(Some(path.clone()));
        assert_eq!(svc.get("workspace.lastPath").as_deref(), Some("D:\\mochi"));
        assert_eq!(svc.get("theme").as_deref(), Some("dark"));
    }

    #[test]
    fn file_is_lf_utf8_without_bom() {
        let path = temp_file("lf");
        let svc = SettingsService::new(Some(path.clone()));
        svc.set("名称", "墨池");
        svc.flush().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.contains(&b'\r'), "写出了 CRLF");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("\"墨池\""), "中文被转义了: {text}");
    }

    #[test]
    fn corrupt_file_starts_empty_instead_of_failing() {
        let path = temp_file("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();

        let svc = SettingsService::new(Some(path.clone()));
        assert!(svc.keys().is_empty(), "损坏文件应当作空配置，而不是崩");
    }

    #[test]
    fn dirty_flag_tracks_unsaved_changes() {
        let path = temp_file("dirty");
        let svc = SettingsService::new(Some(path.clone()));
        assert!(!svc.is_dirty());
        svc.set("a", "1");
        assert!(svc.is_dirty());
        svc.flush().unwrap();
        assert!(!svc.is_dirty());
    }

    #[test]
    fn base64_roundtrip_matches_standard_alphabet() {
        for case in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"abcd",
            &[0u8, 255, 128, 7][..],
        ] {
            let encoded = base64_encode(case);
            assert_eq!(base64_decode(&encoded).unwrap(), case, "编码: {encoded}");
        }
        // 与 .NET Convert.ToBase64String / JS btoa 一致的填充
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_encode(b"abc"), "YWJj");
    }

    #[cfg(windows)]
    #[test]
    fn secrets_are_encrypted_at_rest_and_decrypt_on_read() {
        let path = temp_file("secret");
        let svc = SettingsService::new(Some(path.clone()));
        svc.set_secret("ai.apiKey", "sk-super-secret-12345")
            .unwrap();
        svc.flush().unwrap();

        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(!on_disk.contains("sk-super-secret"), "密钥以明文落盘了！");
        assert!(on_disk.contains("dpapi:"), "缺少加密前缀: {on_disk}");

        assert_eq!(
            svc.get_secret("ai.apiKey").as_deref(),
            Some("sk-super-secret-12345")
        );
    }

    #[cfg(windows)]
    #[test]
    fn secrets_survive_reload() {
        let path = temp_file("secret-reload");
        {
            let svc = SettingsService::new(Some(path.clone()));
            svc.set_secret("k", "值").unwrap();
            svc.flush().unwrap();
        }
        let svc = SettingsService::new(Some(path.clone()));
        assert_eq!(svc.get_secret("k").as_deref(), Some("值"));
    }

    #[cfg(windows)]
    #[test]
    fn mark_sensitive_encrypts_existing_plaintext() {
        let path = temp_file("mark");
        let svc = SettingsService::new(Some(path.clone()));
        svc.set("token", "plain-value");
        svc.mark_sensitive("token");
        svc.flush().unwrap();

        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(!on_disk.contains("plain-value"), "标记后仍是明文");
        assert_eq!(svc.get_secret("token").as_deref(), Some("plain-value"));
    }

    #[cfg(windows)]
    #[test]
    fn get_secret_passes_through_unencrypted_values() {
        let path = temp_file("passthrough");
        let svc = SettingsService::new(Some(path.clone()));
        svc.set("theme", "dark");
        assert_eq!(svc.get_secret("theme").as_deref(), Some("dark"));
    }

    #[cfg(windows)]
    #[test]
    fn undecryptable_secret_reads_as_none_not_garbage() {
        let path = temp_file("baddec");
        let svc = SettingsService::new(Some(path.clone()));
        svc.set("k", "dpapi:bm90LXJlYWxseS1lbmNyeXB0ZWQ=");
        assert_eq!(svc.get_secret("k"), None, "解不开应返回 None 而不是乱码");
    }
}
