//! Windows 资源管理器右键菜单（「通过墨池打开」）与系统「打开方式 / 默认应用」按用户注册表集成。
//!
//! 全部写入 `HKCU\Software\...`，无需管理员 UAC 提权，同时兼容安装包与便携版单文件 `.exe`。

use std::path::Path;

pub const PROG_ID: &str = "Inkcove.Document";
pub const SHELL_VERB_KEY_SUFFIX: &str = r"Classes\*\shell\Inkcove";

/// 在系统「打开方式」与「默认应用」中声明常用关联扩展名；
/// 同时 `Applications\<exe>` 不限制 `SupportedTypes`，使任意后缀文件均可手动选择墨池并设为默认。
pub const REGISTERED_EXTENSIONS: &[&str] = &[
    ".md",
    ".markdown",
    ".mc",
    ".txt",
    ".mcb",
    ".mcanvas",
    ".mm",
    ".exam",
    ".json",
    ".jsonc",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".csv",
    ".tsv",
    ".log",
    ".ini",
    ".cfg",
    ".conf",
    ".env",
    ".html",
    ".htm",
    ".css",
    ".scss",
    ".js",
    ".jsx",
    ".ts",
    ".tsx",
    ".py",
    ".rs",
    ".go",
    ".c",
    ".cpp",
    ".h",
    ".hpp",
    ".cs",
    ".java",
    ".kt",
    ".swift",
    ".rb",
    ".php",
    ".lua",
    ".sh",
    ".ps1",
    ".bat",
    ".cmd",
    ".sql",
    ".svg",
    ".pdf",
    ".png",
    ".jpg",
    ".jpeg",
    ".webp",
    ".gif",
    ".bmp",
];

pub fn open_command_for(executable: &Path) -> String {
    format!(
        "{} \"%1\"",
        super::autostart::quote_windows_argument(executable)
    )
}

pub fn icon_value_for(executable: &Path) -> String {
    format!("{},0", super::autostart::quote_windows_argument(executable))
}

fn exe_registration_name(executable: &Path) -> String {
    executable
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Inkcove.exe".to_owned())
}

/// 查询当前用户是否已启用「所有文件 (`*`) 右键菜单：通过墨池打开」。
pub fn is_context_menu_registered() -> bool {
    if cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some() {
        return false;
    }
    is_context_menu_registered_at_root("Software")
}

pub fn is_context_menu_registered_at_root(software_root: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
        let key = format!(r"{software_root}\{SHELL_VERB_KEY_SUFFIX}\command");
        let wide: Vec<u16> = mochi_platform::utf16::wide_null(&key);
        let mut size = 0u32;
        // SAFETY: `wide` 以 NUL 结尾且在调用期间存活，仅查询默认键值长度。
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        status.is_ok() && size > 2
    }
    #[cfg(not(windows))]
    {
        let _ = software_root;
        false
    }
}

/// 同步右键菜单与「打开方式 / 默认应用」注册项。
/// `context_menu` 控制 `HKCU\Software\Classes\*\shell\Inkcove`；
/// `default_apps` 控制 `Applications\<exe>`、`ProgID` 与 `RegisteredApplications`。
pub fn sync(context_menu: bool, default_apps: bool) -> anyhow::Result<bool> {
    if cfg!(test) || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some() {
        return Ok(false);
    }
    if mochi_core::distribution::is_store() {
        anyhow::bail!(mochi_i18n::text("settings.shell_integration.store_managed"));
    }
    let exe = std::env::current_exe()?;
    let changed = sync_at_root("Software", &exe, context_menu, default_apps)?;
    if changed {
        notify_shell_associations_changed();
    }
    Ok(changed)
}

/// 启动后台刷新：始终保持「打开方式 / 默认应用」指向当前 `.exe`，若用户开启了右键菜单则一并刷新命令路径。
pub fn refresh_on_startup(context_menu_enabled: bool) {
    if cfg!(test)
        || std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some()
        || mochi_core::distribution::is_store()
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let should_keep_menu = context_menu_enabled || is_context_menu_registered_at_root("Software");
    if let Ok(true) = sync_at_root("Software", &exe, should_keep_menu, true) {
        notify_shell_associations_changed();
    }
}

/// 确保「默认应用 / 打开方式」注册就绪，并拉起 Windows 系统默认应用设置页。
pub fn open_default_apps_settings(keep_context_menu: bool) -> anyhow::Result<()> {
    if !cfg!(test)
        && std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_none()
        && !mochi_core::distribution::is_store()
    {
        let exe = std::env::current_exe()?;
        if sync_at_root("Software", &exe, keep_context_menu, true)? {
            notify_shell_associations_changed();
        }
    }
    super::open_external("ms-settings:defaultapps");
    Ok(())
}

pub fn sync_at_root(
    software_root: &str,
    executable: &Path,
    context_menu: bool,
    default_apps: bool,
) -> anyhow::Result<bool> {
    #[cfg(windows)]
    {
        let mut changed = false;
        let cmd = open_command_for(executable);
        let icon = icon_value_for(executable);
        let menu_label = mochi_i18n::text("settings.shell_integration.menu_verb");
        let app_friendly = mochi_i18n::text("settings.shell_integration.app_friendly_name");
        let app_desc = mochi_i18n::text("settings.shell_integration.app_description");
        let doc_label = mochi_i18n::text("settings.shell_integration.document_type");

        let verb_key = format!(r"{software_root}\{SHELL_VERB_KEY_SUFFIX}");
        if context_menu {
            let verb_cmd_key = format!(r"{verb_key}\command");
            changed |= super::autostart::write_hkcu_sz_if_changed(&verb_key, None, menu_label)?;
            changed |=
                super::autostart::write_hkcu_sz_if_changed(&verb_key, Some("MUIVerb"), menu_label)?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&verb_key, Some("Icon"), &icon)?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&verb_cmd_key, None, &cmd)?;
        } else {
            changed |= delete_hkcu_tree(&verb_key);
        }

        let exe_name = exe_registration_name(executable);
        let app_key = format!(r"{software_root}\Classes\Applications\{exe_name}");
        let prog_key = format!(r"{software_root}\Classes\{PROG_ID}");
        let cap_root = format!(r"{software_root}\Inkcove");
        let cap_key = format!(r"{cap_root}\Capabilities");
        let reg_apps_key = format!(r"{software_root}\RegisteredApplications");

        if default_apps {
            let app_icon_key = format!(r"{app_key}\DefaultIcon");
            let app_open_key = format!(r"{app_key}\shell\open");
            let app_cmd_key = format!(r"{app_open_key}\command");
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &app_key,
                Some("FriendlyAppName"),
                app_friendly,
            )?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&app_icon_key, None, &icon)?;
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &app_open_key,
                Some("FriendlyAppName"),
                menu_label,
            )?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&app_cmd_key, None, &cmd)?;

            let prog_icon_key = format!(r"{prog_key}\DefaultIcon");
            let prog_cmd_key = format!(r"{prog_key}\shell\open\command");
            changed |= super::autostart::write_hkcu_sz_if_changed(&prog_key, None, doc_label)?;
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &prog_key,
                Some("FriendlyTypeName"),
                doc_label,
            )?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&prog_icon_key, None, &icon)?;
            changed |= super::autostart::write_hkcu_sz_if_changed(&prog_cmd_key, None, &cmd)?;

            let assoc_key = format!(r"{cap_key}\FileAssociations");
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &cap_key,
                Some("ApplicationName"),
                app_friendly,
            )?;
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &cap_key,
                Some("ApplicationDescription"),
                app_desc,
            )?;
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &cap_key,
                Some("ApplicationIcon"),
                &icon,
            )?;
            for ext in REGISTERED_EXTENSIONS {
                changed |=
                    super::autostart::write_hkcu_sz_if_changed(&assoc_key, Some(ext), PROG_ID)?;
                let open_with_key = format!(r"{software_root}\Classes\{ext}\OpenWithProgids");
                changed |=
                    super::autostart::write_hkcu_sz_if_changed(&open_with_key, Some(PROG_ID), "")?;
            }
            changed |= super::autostart::write_hkcu_sz_if_changed(
                &reg_apps_key,
                Some("Inkcove"),
                &cap_key,
            )?;
        } else {
            changed |= delete_hkcu_tree(&app_key);
            changed |= delete_hkcu_tree(&prog_key);
            changed |= delete_hkcu_tree(&cap_root);
            changed |= delete_hkcu_value(&reg_apps_key, "Inkcove");
            for ext in REGISTERED_EXTENSIONS {
                let open_with_key = format!(r"{software_root}\Classes\{ext}\OpenWithProgids");
                changed |= delete_hkcu_value(&open_with_key, PROG_ID);
            }
        }
        Ok(changed)
    }
    #[cfg(not(windows))]
    {
        let _ = (software_root, executable, context_menu, default_apps);
        Ok(false)
    }
}

#[cfg(windows)]
fn delete_hkcu_tree(subkey: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let wide: Vec<u16> = mochi_platform::utf16::wide_null(subkey);
    // SAFETY: `wide` 为 NUL 结尾的 `HKCU` 子键路径。
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr())).is_ok() }
}

#[cfg(windows)]
fn delete_hkcu_value(subkey: &str, value_name: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    };
    let subkey_wide: Vec<u16> = mochi_platform::utf16::wide_null(subkey);
    let value_wide: Vec<u16> = mochi_platform::utf16::wide_null(value_name);
    let mut key = HKEY::default();
    // SAFETY: `subkey_wide` 与 `value_wide` 均以 NUL 结尾；打开成功后立即删除单值并关闭句柄。
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let deleted = RegDeleteValueW(key, PCWSTR(value_wide.as_ptr())).is_ok();
        let _ = RegCloseKey(key);
        deleted
    }
}

pub fn notify_shell_associations_changed() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        // SAFETY: `SHCNE_ASSOCCHANGED | SHCNF_IDLIST` 允许两个项目指针均为空以广播全局文件关联刷新。
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};

    #[test]
    fn shell_integration_writes_idempotently_and_cleans_up_under_isolated_root() {
        let root = format!(
            r"Software\MochiShellTest_{}",
            mochi_core::paths::random_base36(10)
        );
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let wide: Vec<u16> = mochi_platform::utf16::wide_null(&self.0);
                // SAFETY: 仅删除当前测试在 `HKCU` 下创建的随机临时子树。
                unsafe {
                    let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()));
                }
            }
        }
        let _cleanup = Cleanup(root.clone());
        let exe = PathBuf::from(r"C:\Program Files\Inkcove\Inkcove.exe");

        assert!(!is_context_menu_registered_at_root(&root));
        assert!(sync_at_root(&root, &exe, true, true).unwrap());
        assert!(is_context_menu_registered_at_root(&root));
        assert!(
            !sync_at_root(&root, &exe, true, true).unwrap(),
            "identical second sync should perform zero writes"
        );

        assert!(sync_at_root(&root, &exe, false, true).unwrap());
        assert!(!is_context_menu_registered_at_root(&root));

        assert!(sync_at_root(&root, &exe, false, false).unwrap());
        assert!(!sync_at_root(&root, &exe, false, false).unwrap());
    }
}
