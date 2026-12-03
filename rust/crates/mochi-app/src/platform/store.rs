//! Microsoft Store 渠道操作不会回退到独立安装包逻辑。
pub fn check_update() -> Result<Option<mochi_core::updates::UpdateInfo>, String> {
    #[cfg(feature = "microsoft-store")]
    {
        let query = || -> windows::core::Result<bool> {
            let _apartment = mochi_platform::com::ComGuard::winrt_mta()?;
            let context = windows::Services::Store::StoreContext::GetDefault()?;
            let updates = context
                .GetAppAndOptionalStorePackageUpdatesAsync()?
                .join()?;
            Ok(updates.Size()? > 0)
        };
        query()
            .map(|available| {
                available.then(|| mochi_core::updates::UpdateInfo {
                    latest_version: "store".into(),
                    release_name: mochi_i18n::text("platform.store.update_name").into(),
                    notes: mochi_i18n::text("platform.store.update_notes").into(),
                    url: mochi_core::distribution::STORE_URI.into(),
                    published_at: None,
                    installer_name: String::new(),
                    installer_url: String::new(),
                    installer_size: 0,
                    installer_sha256: None,
                    installer_signature: None,
                })
            })
            .map_err(|e| {
                mochi_i18n::message(
                    "platform.store.update_check_failed",
                    &[("error", e.to_string())],
                )
            })
    }
    #[cfg(not(feature = "microsoft-store"))]
    Err(mochi_i18n::text("platform.store.component_missing").into())
}

pub fn open_store() -> bool {
    super::open_external(mochi_core::distribution::STORE_URI)
        || super::open_external(mochi_core::distribution::STORE_WEB_URL)
}

pub fn sync_startup(enabled: bool) -> anyhow::Result<super::autostart::SyncResult> {
    #[cfg(feature = "microsoft-store")]
    {
        use super::autostart::SyncResult;
        use windows::ApplicationModel::{StartupTask, StartupTaskState};
        // Store 升级期间由 Windows 维护稳定的启动项标识。
        let task = StartupTask::GetAsync(&windows::core::HSTRING::from("MochiStartup"))?.join()?;
        if !enabled {
            task.Disable()?;
            return Ok(SyncResult::Disabled);
        }
        match task.State()? {
            StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => {
                Ok(SyncResult::AlreadyEnabled)
            }
            StartupTaskState::DisabledByUser | StartupTaskState::DisabledByPolicy => {
                Ok(SyncResult::SkippedByWindows)
            }
            _ => match task.RequestEnableAsync()?.join()? {
                StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => {
                    Ok(SyncResult::Enabled)
                }
                _ => Ok(SyncResult::SkippedByWindows),
            },
        }
    }
    #[cfg(not(feature = "microsoft-store"))]
    {
        let _ = enabled;
        anyhow::bail!(mochi_i18n::text("platform.store.manage_startup_in_windows"))
    }
}
