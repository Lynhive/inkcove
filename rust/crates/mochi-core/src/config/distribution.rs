//! 分发渠道标识属于构建与运行期固有属性，不可由用户偏好修改。
use std::path::{Path, PathBuf};

pub const PACKAGE_NAME: &str = "Lynhive.104762103A918";
pub const PACKAGE_FAMILY: &str = "Lynhive.104762103A918_rwz006jx148qj";
pub const STORE_ID: &str = "9NRB36S144CG";
pub const STORE_URI: &str = "ms-windows-store://pdp/?ProductId=9NRB36S144CG";
pub const STORE_WEB_URL: &str = "https://apps.microsoft.com/detail/9NRB36S144CG";

pub fn is_store() -> bool {
    cfg!(feature = "microsoft-store") || package_family().is_some()
}

pub fn require_standalone_updater() -> Result<(), String> {
    if is_store() {
        Err("商店版由 Microsoft Store 更新，不能下载或运行普通版安装器".into())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn package_string(path: bool) -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentPackageFamilyName(length: *mut u32, value: *mut u16) -> i32;
        fn GetCurrentPackagePath(length: *mut u32, value: *mut u16) -> i32;
    }
    let mut size = 0;
    let query = if path {
        GetCurrentPackagePath
    } else {
        GetCurrentPackageFamilyName
    };
    // SAFETY: 传入空输出缓冲区与有效的 `&mut size`，仅查询所需 UTF-16 单元长度（预期返回 `ERROR_INSUFFICIENT_BUFFER` = 122）。
    let probe = unsafe { query(&mut size, std::ptr::null_mut()) };
    if probe != 122 || size == 0 || size > 32768 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize];
    // SAFETY: `buffer` 已按首次探测返回的 `size` 分配可写 `u16` 空间，`&mut size` 与缓冲区容量一致。
    let status = unsafe { query(&mut size, buffer.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}

pub fn package_family() -> Option<String> {
    #[cfg(windows)]
    {
        package_string(false)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn package_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        package_string(true).map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn store_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Packages")
        .join(package_family().as_deref().unwrap_or(PACKAGE_FAMILY))
        .join("LocalState")
}

pub fn validate_workspace(path: &Path) -> anyhow::Result<()> {
    if !is_store() {
        return Ok(());
    }
    let candidate = path.canonicalize()?;
    for protected in [
        package_root(),
        Some(store_data_dir().parent().unwrap().to_path_buf()),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(protected) = protected.canonicalize() {
            anyhow::ensure!(
                !candidate.starts_with(protected),
                "请选择应用安装目录和应用私有数据目录之外的工作区，避免更新或卸载影响笔记"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_identity_has_no_pasted_whitespace() {
        assert_eq!(PACKAGE_NAME.trim(), PACKAGE_NAME);
        assert!(PACKAGE_FAMILY.starts_with(PACKAGE_NAME));
        assert!(STORE_URI.ends_with(STORE_ID));
    }
    #[test]
    fn store_build_cannot_use_standalone_updater() {
        if cfg!(feature = "microsoft-store") {
            assert!(is_store());
            assert!(require_standalone_updater().is_err());
        }
    }
}
