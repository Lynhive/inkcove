//! Windows 登录启动项。
//!
//! 直接通过写入用户级注册表实现登录自启（无需提权与外部 shell 命令或安装器任务）：
//! HKCU\Run 绑定当前用户并指向实际运行的可执行文件，使便携版和安装版行为保持一致。

use std::path::Path;

/// 值名在安装版与便携版之间保持稳定，确保升级应用时原地替换同一条目而不会产生重复项。
pub const RUN_VALUE_NAME: &str = "Inkcove";
#[cfg(windows)]
const LEGACY_RUN_VALUE_NAME: &str = "Mochi";
pub const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const STARTUP_APPROVED_KEY_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub const AUTOSTART_ARGUMENT: &str = "--autostart";

/// 用户偏好与 Windows 同步的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncResult {
    /// Run 值现在指向当前可执行文件的命令行。
    Enabled,
    /// Run 值本来就是想要的命令行。
    AlreadyEnabled,
    /// Windows 的 StartupApproved 状态显示用户已停用该条目。
    /// 保留停用状态，必要时将旧名称迁移到当前名称。
    SkippedByWindows,
    /// Run 值已被删除。
    Disabled,
    /// 本来就没有要删的 Run 值。
    AlreadyDisabled,
}

/// 同步发布版应用的 HKCU 登录条目。
///
/// 调试与测试构建不修改当前用户的启动注册表。
/// 若某个仅调试用的 UI 调了这个设置，调用方仍可把这个错误
/// 呈现出来；发布构建走下面的真正实现。
pub fn sync(enabled: bool) -> anyhow::Result<SyncResult> {
    if cfg!(debug_assertions) || cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some()
    {
        anyhow::bail!(mochi_i18n::text(
            "platform.autostart.disabled_in_non_release"
        ))
    }

    #[cfg(windows)]
    {
        if mochi_core::distribution::is_store() {
            return super::store::sync_startup(enabled);
        }
        sync_windows(enabled)
    }

    #[cfg(not(windows))]
    {
        let _ = enabled;
        anyhow::bail!(mochi_i18n::text("platform.autostart.release_windows_only"))
    }
}

/// 为 Run 值构造带引号的命令行。保持纯函数，测试空格、引号和
/// 尾随反斜杠时才不用写用户的注册表。
pub fn command_line_for(executable: &Path) -> String {
    format!(
        "{} {AUTOSTART_ARGUMENT}",
        quote_windows_argument(executable)
    )
}

/// 解读 StartupApproved\Run 二进制值的第一个字节。
///
/// 资源管理器/任务管理器为用户停用的启动项写 `0x03`，
/// 启用的写 `0x02`。未知/过短的值保守地按停用处理，
/// 应用更新才不会把畸形或未来格式意外变成「开机自启」。
pub fn startup_approved_is_disabled(bytes: &[u8]) -> bool {
    bytes.first().copied() != Some(0x02)
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupApprovalState {
    Enabled,
    Disabled,
    Unrecognized,
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct StartupApprovalMigration<'a> {
    bytes_to_copy: Option<&'a [u8]>,
    state: StartupApprovalState,
}

/// 当前名称的 OS 选择优先；仅在它没有记录时继承旧名称的已知状态。
/// 未知格式保持原样，不迁移 Run 值，避免 Windows 将新名称视作已启用。
#[cfg(any(windows, test))]
fn startup_approval_migration<'a>(
    canonical: Option<&'a [u8]>,
    legacy: Option<&'a [u8]>,
) -> StartupApprovalMigration<'a> {
    let state = match canonical.or(legacy).map(|bytes| bytes.first().copied()) {
        None | Some(Some(0x02)) => StartupApprovalState::Enabled,
        Some(Some(0x03)) => StartupApprovalState::Disabled,
        _ => StartupApprovalState::Unrecognized,
    };
    StartupApprovalMigration {
        bytes_to_copy: if canonical.is_none() && state != StartupApprovalState::Unrecognized {
            legacy
        } else {
            None
        },
        state,
    }
}

/// 按 CommandLineToArgvW 的转义规则给一个 Windows 命令行参数加引号。
/// 路径里通常不会出现引号，但处理一下才能让这个助手
/// 在测试和非常规路径来源下也保持正确。
pub(super) fn quote_windows_argument(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut output = String::with_capacity(text.len() + 2);
    output.push('"');
    let mut backslashes = 0usize;
    for ch in text.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                output.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                output.push('"');
                backslashes = 0;
            }
            _ => {
                output.extend(std::iter::repeat_n('\\', backslashes));
                output.push(ch);
                backslashes = 0;
            }
        }
    }
    // 收尾引号前紧挨着的反斜杠必须翻倍。
    output.extend(std::iter::repeat_n('\\', backslashes * 2));
    output.push('"');
    output
}

#[cfg(windows)]
fn sync_windows(enabled: bool) -> anyhow::Result<SyncResult> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY,
    };

    use mochi_platform::utf16::wide_null as wide;

    fn registry_error(operation_key: &str, status: WIN32_ERROR) -> anyhow::Error {
        anyhow::anyhow!(
            "{}",
            mochi_i18n::message(
                "platform.autostart.registry_operation_failed",
                &[
                    ("operation", mochi_i18n::text(operation_key).to_string()),
                    ("code", status.0.to_string())
                ]
            )
        )
    }

    fn check(operation_key: &str, status: WIN32_ERROR) -> anyhow::Result<()> {
        status
            .is_ok()
            .then_some(())
            .ok_or_else(|| registry_error(operation_key, status))
    }

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: `self.0` 由 `RegOpenKeyExW` 成功打开且由 `Key` 独占持有，仅关闭一次。
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn open_key(
        path: &str,
        access: windows::Win32::System::Registry::REG_SAM_FLAGS,
    ) -> anyhow::Result<Option<Key>> {
        let path = wide(path);
        let mut key = HKEY::default();
        // SAFETY: `path` 已由 `wide()` 补齐末尾 NUL 且在调用期间有效，`key` 为栈上输出槽。
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                Some(0),
                access,
                &mut key,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            Ok(None)
        } else {
            check("platform.autostart.open_registry_key", status)?;
            Ok(Some(Key(key)))
        }
    }

    fn read_startup_approval(key: &Key, value_name: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let value = wide(value_name);
        let mut value_type = REG_BINARY;
        let mut size = 0u32;
        // SAFETY: `key.0` 有效，`value` 以 NUL 结尾；首次传入空缓冲区仅查询二进制值长度 `size`。
        let status = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR::null(),
                PCWSTR(value.as_ptr()),
                windows::Win32::System::Registry::RRF_RT_REG_BINARY,
                Some(&mut value_type),
                None,
                Some(&mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check("platform.autostart.read_startup_state", status)?;
        if size == 0 {
            // 空标记仍是已存在的未知状态，不能用没有记录的默认启用状态替代。
            return Ok(Some(Vec::new()));
        }
        let mut bytes = vec![0u8; size as usize];
        // SAFETY: `bytes` 已按首次查询的 `size` 分配并传入可变长度 `size`，防止越界写入。
        let status = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR::null(),
                PCWSTR(value.as_ptr()),
                windows::Win32::System::Registry::RRF_RT_REG_BINARY,
                Some(&mut value_type),
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check("platform.autostart.read_startup_state", status)?;
        bytes.truncate(size as usize);
        Ok(Some(bytes))
    }

    fn migrate_startup_approval() -> anyhow::Result<StartupApprovalState> {
        let Some(key) = open_key(STARTUP_APPROVED_KEY_PATH, KEY_QUERY_VALUE)? else {
            return Ok(StartupApprovalState::Enabled);
        };
        let canonical = read_startup_approval(&key, RUN_VALUE_NAME)?;
        let legacy = if canonical.is_none() {
            read_startup_approval(&key, LEGACY_RUN_VALUE_NAME)?
        } else {
            None
        };
        let migration = startup_approval_migration(canonical.as_deref(), legacy.as_deref());
        if migration.bytes_to_copy.is_none() {
            return Ok(migration.state);
        }
        drop(key);

        // 仅继承旧记录时需要写权限。重新读取，保留两次打开之间 OS 对当前名称的选择。
        let key = open_key(STARTUP_APPROVED_KEY_PATH, KEY_QUERY_VALUE | KEY_SET_VALUE)?
            .ok_or_else(|| {
                registry_error("platform.autostart.open_registry_key", ERROR_FILE_NOT_FOUND)
            })?;
        let canonical = read_startup_approval(&key, RUN_VALUE_NAME)?;
        let legacy = if canonical.is_none() {
            read_startup_approval(&key, LEGACY_RUN_VALUE_NAME)?
        } else {
            None
        };
        let migration = startup_approval_migration(canonical.as_deref(), legacy.as_deref());
        if let Some(bytes) = migration.bytes_to_copy {
            let value = wide(RUN_VALUE_NAME);
            // SAFETY: `key.0` 具有写权限，`value` 以 NUL 结尾，`bytes` 在调用期间有效。
            let status = unsafe {
                RegSetValueExW(
                    key.0,
                    PCWSTR(value.as_ptr()),
                    Some(0),
                    REG_BINARY,
                    Some(bytes),
                )
            };
            check("platform.autostart.write_run_entry", status)?;
        }
        Ok(migration.state)
    }

    fn remove_run_value(key: &Key, value_name: &str) -> anyhow::Result<bool> {
        let value_name = wide(value_name);
        // SAFETY: `key.0` 具有 `KEY_SET_VALUE` 权限，`value_name` 以 NUL 结尾。
        let status = unsafe { RegDeleteValueW(key.0, PCWSTR(value_name.as_ptr())) };
        if status == ERROR_FILE_NOT_FOUND {
            Ok(false)
        } else {
            check("platform.autostart.remove_run_entry", status)?;
            Ok(true)
        }
    }

    if !enabled {
        let Some(key) = open_key(RUN_KEY_PATH, KEY_SET_VALUE)? else {
            return Ok(SyncResult::AlreadyDisabled);
        };
        let canonical_removed = remove_run_value(&key, RUN_VALUE_NAME)?;
        let legacy_removed = remove_run_value(&key, LEGACY_RUN_VALUE_NAME)?;
        return Ok(if canonical_removed || legacy_removed {
            SyncResult::Disabled
        } else {
            SyncResult::AlreadyDisabled
        });
    }

    // 先继承 StartupApproved，再创建新名称，防止将 OS 停用的旧条目重新启用。
    let approval = migrate_startup_approval()?;
    if approval == StartupApprovalState::Unrecognized {
        // 不能确定 Windows 如何解读未知格式，保留旧名称及所有值，不创建可能启用的新条目。
        return Ok(SyncResult::SkippedByWindows);
    }
    let command = command_line_for(&std::env::current_exe()?);
    let written = write_hkcu_sz_if_changed(RUN_KEY_PATH, Some(RUN_VALUE_NAME), &command)?;
    // 只有新名称和状态均已就绪才移除旧 Run 值。旧 StartupApproved 记录保留。
    let legacy_removed = if let Some(key) = open_key(RUN_KEY_PATH, KEY_SET_VALUE)? {
        remove_run_value(&key, LEGACY_RUN_VALUE_NAME)?
    } else {
        false
    };
    Ok(if approval == StartupApprovalState::Disabled {
        SyncResult::SkippedByWindows
    } else if written || legacy_removed {
        SyncResult::Enabled
    } else {
        SyncResult::AlreadyEnabled
    })
}

/// 在当前进程内直接用 Win32 注册表 API 幂等写入 `HKCU\<subkey>` 的 `REG_SZ` 值
///（`value_name == None` 表示默认无名键值），值未变化时跳过写入并返回 `Ok(false)`，
/// 避免拉起 `reg.exe` 子进程。
#[cfg(windows)]
pub(super) fn write_hkcu_sz_if_changed(
    subkey: &str,
    value_name: Option<&str>,
    desired: &str,
) -> anyhow::Result<bool> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
        RRF_RT_REG_SZ,
    };

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: `self.0` 由 `RegCreateKeyW` 成功打开且仅在此处关闭一次。
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    let key_wide: Vec<u16> = mochi_platform::utf16::wide_null(subkey);
    let mut raw_key = HKEY::default();
    // SAFETY: `key_wide` 以 NUL 结尾，`raw_key` 为栈上输出槽。
    let status =
        unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(key_wide.as_ptr()), &mut raw_key) };
    if status.is_err() {
        anyhow::bail!(
            "{}",
            mochi_i18n::message(
                "platform.autostart.registry_operation_failed",
                &[
                    (
                        "operation",
                        mochi_i18n::text("platform.autostart.create_run_entry").to_string()
                    ),
                    ("code", status.0.to_string())
                ]
            )
        );
    }
    let key = Key(raw_key);

    let name_wide = value_name.map(mochi_platform::utf16::wide_null);
    let name_ptr = name_wide
        .as_ref()
        .map_or(PCWSTR::null(), |buf| PCWSTR(buf.as_ptr()));
    let desired_wide: Vec<u16> = mochi_platform::utf16::wide_null(desired);

    let mut value_type = REG_SZ;
    let mut old_size = 0u32;
    // SAFETY: `name_ptr` 要么为空指针（默认键值），要么指向存活的 NUL 结尾 `name_wide`；此调用仅探测旧值长度。
    let current = unsafe {
        RegGetValueW(
            key.0,
            PCWSTR::null(),
            name_ptr,
            RRF_RT_REG_SZ,
            Some(&mut value_type),
            None,
            Some(&mut old_size),
        )
    };
    let expected_bytes = (desired_wide.len() * std::mem::size_of::<u16>()) as u32;
    // SAFETY: `u16` 切片已初始化且按精确字节长度 `expected_bytes` 重新解释为只读 `&[u8]`，无对齐问题。
    let bytes = unsafe {
        std::slice::from_raw_parts(desired_wide.as_ptr().cast::<u8>(), expected_bytes as usize)
    };
    if current.is_ok() && old_size > 0 && old_size <= expected_bytes + 4 {
        let mut old_bytes = vec![0u8; old_size as usize];
        let mut read_size = old_size;
        // SAFETY: `old_bytes` 容量等于 `read_size`，`RegGetValueW` 不会超出 `read_size` 写入。
        let second = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR::null(),
                name_ptr,
                RRF_RT_REG_SZ,
                Some(&mut value_type),
                Some(old_bytes.as_mut_ptr().cast()),
                Some(&mut read_size),
            )
        };
        if second.is_ok()
            && read_size == expected_bytes
            && &old_bytes[..read_size as usize] == bytes
        {
            return Ok(false);
        }
    }

    // SAFETY: `key.0` 有效，`bytes` 包含末尾 `0u16` 对应的双零字节，满足 `REG_SZ` 规范。
    let status = unsafe { RegSetValueExW(key.0, name_ptr, Some(0), REG_SZ, Some(bytes)) };
    if status.is_err() {
        anyhow::bail!(
            "{}",
            mochi_i18n::message(
                "platform.autostart.registry_operation_failed",
                &[
                    (
                        "operation",
                        mochi_i18n::text("platform.autostart.write_run_entry").to_string()
                    ),
                    ("code", status.0.to_string())
                ]
            )
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn command_line_quotes_spaces_and_keeps_autostart_argument() {
        assert_eq!(
            command_line_for(Path::new(r"C:\Program Files\Inkcove\Inkcove.exe")),
            r#""C:\Program Files\Inkcove\Inkcove.exe" --autostart"#
        );
    }

    #[test]
    fn command_line_doubles_trailing_backslashes_before_quote() {
        let command = command_line_for(Path::new(r"C:\Inkcove\"));
        assert!(command.starts_with(r#""C:\Inkcove\\"#));
        assert!(command.ends_with("\" --autostart"));
    }

    #[test]
    fn startup_approved_only_recognises_the_known_disabled_marker() {
        assert!(startup_approved_is_disabled(&[0x03, 0, 0, 0]));
        assert!(!startup_approved_is_disabled(&[0x02, 0, 0, 0]));
        assert!(startup_approved_is_disabled(&[]));
        assert!(startup_approved_is_disabled(&[0xff]));
    }

    #[test]
    fn startup_migration_copies_the_complete_legacy_disabled_state() {
        let legacy = [
            0x03, 0, 0, 0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
        ];
        assert_eq!(
            startup_approval_migration(None, Some(&legacy)),
            StartupApprovalMigration {
                bytes_to_copy: Some(legacy.as_slice()),
                state: StartupApprovalState::Disabled,
            }
        );
    }

    #[test]
    fn startup_migration_canonical_enabled_state_overrides_legacy_disabled_state() {
        let canonical = [0x02, 0, 0, 0];
        let legacy = [0x03, 0, 0, 0];
        assert_eq!(
            startup_approval_migration(Some(&canonical), Some(&legacy)),
            StartupApprovalMigration {
                bytes_to_copy: None,
                state: StartupApprovalState::Enabled,
            }
        );
    }

    #[test]
    fn startup_migration_canonical_disabled_state_overrides_legacy_enabled_state() {
        let canonical = [0x03, 0, 0, 0];
        let legacy = [0x02, 0, 0, 0];
        assert_eq!(
            startup_approval_migration(Some(&canonical), Some(&legacy)),
            StartupApprovalMigration {
                bytes_to_copy: None,
                state: StartupApprovalState::Disabled,
            }
        );
    }

    #[test]
    fn startup_migration_skips_empty_and_unknown_legacy_states() {
        for legacy in [&[][..], &[0xff][..]] {
            assert_eq!(
                startup_approval_migration(None, Some(legacy)),
                StartupApprovalMigration {
                    bytes_to_copy: None,
                    state: StartupApprovalState::Unrecognized,
                }
            );
        }
    }

    #[test]
    fn startup_migration_skips_unrecognized_canonical_state_before_legacy_state() {
        let legacy = [0x02, 0, 0, 0];
        for canonical in [&[][..], &[0xff][..]] {
            assert_eq!(
                startup_approval_migration(Some(canonical), Some(&legacy)),
                StartupApprovalMigration {
                    bytes_to_copy: None,
                    state: StartupApprovalState::Unrecognized,
                }
            );
        }
    }

    #[test]
    fn startup_migration_retains_legacy_enabled_state_and_allows_unrecorded_entries() {
        let legacy = [0x02, 0, 0, 0];
        assert_eq!(
            startup_approval_migration(None, Some(&legacy)),
            StartupApprovalMigration {
                bytes_to_copy: Some(legacy.as_slice()),
                state: StartupApprovalState::Enabled,
            }
        );
        assert_eq!(
            startup_approval_migration(None, None),
            StartupApprovalMigration {
                bytes_to_copy: None,
                state: StartupApprovalState::Enabled,
            }
        );
    }

    #[test]
    fn tests_do_not_touch_the_real_startup_registry() {
        // `sync` 在调试/测试构建中刻意不可用。这条断言守住构建闸门，
        // 且不触发任何注册表 API。
        const {
            assert!(cfg!(debug_assertions) || cfg!(test));
        }
        assert!(sync(true).is_err());
        assert!(sync(false).is_err());
        let _ = PathBuf::from(RUN_KEY_PATH);
    }
}
