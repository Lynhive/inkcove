//! Profile-wide receipt for the first explicitly created workspace.

use super::{file, SettingsService};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum Receipt {
    Creating { root: PathBuf },
    Pending { root: PathBuf },
    Installed,
}

/// Held across workspace creation and installation. Its separate lock permits
/// normal settings flushes while a workspace is being opened.
pub struct FirstWorkspaceManual {
    path: PathBuf,
    receipt: Option<Receipt>,
    _lock: file::Lock,
}

impl SettingsService {
    pub fn first_workspace_manual(&self) -> Result<FirstWorkspaceManual> {
        let path = file::suffix(self.file_path(), ".first-workspace-manual.json");
        let lock = file::Lock::acquire(&path)?;
        let receipt = match fs::read(&path) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).context("无法读取首次工作区记录")?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("无法读取首次工作区记录"),
        };
        Ok(FirstWorkspaceManual {
            path,
            receipt,
            _lock: lock,
        })
    }
}

impl FirstWorkspaceManual {
    /// Existing workspaces only qualify when retrying their own failed install.
    /// A genuinely missing pending root releases the claim for another creation.
    pub fn should_install(&self, root: &Path, newly_created: bool) -> Result<bool> {
        match &self.receipt {
            Some(Receipt::Installed) => Ok(false),
            Some(Receipt::Creating { root: creating }) => Ok(newly_created
                || crate::paths::paths_equal(
                    crate::paths::canonicalize_without_extended_prefix(root)?,
                    creating,
                )),
            Some(Receipt::Pending { root: pending }) => {
                let root = crate::paths::canonicalize_without_extended_prefix(root)?;
                if crate::paths::paths_equal(&root, pending) {
                    return Ok(true);
                }
                match fs::symlink_metadata(pending) {
                    Ok(_) => Ok(false),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(newly_created),
                    Err(error) => Err(error).context("无法检查首次工作区目录"),
                }
            }
            None => Ok(newly_created),
        }
    }

    /// Remember the attempted root before opening can partially initialize it.
    /// A failed open can be retried here or superseded by another new workspace.
    pub fn prepare_creation(&mut self, root: &Path) -> Result<()> {
        let root = crate::paths::canonicalize_without_extended_prefix(root)?;
        if matches!(&self.receipt, Some(Receipt::Pending { root: pending }) if crate::paths::paths_equal(&root, pending))
        {
            return Ok(());
        }
        self.write(Receipt::Creating { root })
    }

    /// Call only after opening the new workspace has succeeded. A failed open
    /// never consumes the first-creation opportunity; a failed install can retry.
    pub fn install(&mut self, root: &Path, install: impl FnOnce() -> Result<()>) -> Result<()> {
        self.write(Receipt::Pending {
            root: crate::paths::canonicalize_without_extended_prefix(root)?,
        })?;
        install()?;
        self.write(Receipt::Installed)
    }

    fn write(&mut self, receipt: Receipt) -> Result<()> {
        crate::fs_atomic::write_atomic(&self.path, &serde_json::to_vec(&receipt)?)
            .context("无法保存首次工作区记录")?;
        self.receipt = Some(receipt);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_install_retries_only_its_first_workspace_and_success_is_permanent() {
        let temp = crate::test_support::TempWorkspace::new("first-workspace-manual-");
        let settings = SettingsService::new(Some(temp.join("profile/settings.json")));
        let first = temp.join("first");
        let second = temp.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        {
            let mut receipt = settings.first_workspace_manual().unwrap();
            assert!(!receipt.should_install(&first, false).unwrap());
            assert!(receipt.should_install(&first, true).unwrap());
            assert!(receipt
                .install(&first, || anyhow::bail!("interrupted"))
                .is_err());
        }
        {
            let mut receipt = settings.first_workspace_manual().unwrap();
            assert!(receipt.should_install(&first, false).unwrap());
            assert!(!receipt.should_install(&second, true).unwrap());
            receipt.install(&first, || Ok(())).unwrap();
        }
        let receipt = settings.first_workspace_manual().unwrap();
        assert!(!receipt.should_install(&first, false).unwrap());
        assert!(!receipt.should_install(&first, true).unwrap());
        assert!(!receipt.should_install(&second, true).unwrap());
    }

    #[test]
    fn missing_pending_workspace_allows_next_creation() {
        let temp = crate::test_support::TempWorkspace::new("first-workspace-missing-");
        let settings = SettingsService::new(Some(temp.join("settings.json")));
        let missing = temp.join("missing");
        let next = temp.join("next");
        fs::create_dir(&next).unwrap();
        let mut receipt = settings.first_workspace_manual().unwrap();
        receipt.write(Receipt::Pending { root: missing }).unwrap();
        assert!(!receipt.should_install(&next, false).unwrap());
        assert!(receipt.should_install(&next, true).unwrap());
    }

    #[test]
    fn failed_open_can_retry_partial_workspace_or_choose_another_new_root() {
        let temp = crate::test_support::TempWorkspace::new("first-workspace-open-failed-");
        let settings = SettingsService::new(Some(temp.join("settings.json")));
        let partial = temp.join("partial");
        let next = temp.join("next");
        fs::create_dir(&partial).unwrap();
        fs::create_dir(&next).unwrap();
        {
            let mut receipt = settings.first_workspace_manual().unwrap();
            receipt.prepare_creation(&partial).unwrap();
            fs::create_dir(partial.join(".mochi")).unwrap();
        }
        let receipt = settings.first_workspace_manual().unwrap();
        assert!(receipt.should_install(&partial, false).unwrap());
        assert!(receipt.should_install(&next, true).unwrap());
        assert!(!receipt.should_install(&next, false).unwrap());
    }

    #[test]
    fn concurrent_creators_share_one_receipt_without_blocking_settings_flush() {
        let temp = crate::test_support::TempWorkspace::new("first-workspace-concurrent-");
        let path = temp.join("settings.json");
        let first = temp.join("first");
        let second = temp.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let settings = SettingsService::new(Some(path.clone()));
        let mut receipt = settings.first_workspace_manual().unwrap();
        settings.set("workspace.lastPath", &first.to_string_lossy());
        settings.flush().unwrap();
        let peer = std::thread::spawn(move || {
            let settings = SettingsService::new(Some(path));
            settings
                .first_workspace_manual()
                .unwrap()
                .should_install(&second, true)
                .unwrap()
        });
        receipt.install(&first, || Ok(())).unwrap();
        drop(receipt);
        assert!(!peer.join().unwrap());
    }
}
