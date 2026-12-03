//! 独立的文本自动恢复快照机制；快照异常绝不会将失败的正式文件保存误标为已保存。
use super::*;
use mochi_core::recovery::{RecoveryReason, RecoveryService, RecoverySettings};

pub(super) fn megabytes(key: &str, default: f32) -> u64 {
    let value = crate::ui::settings_values::number(key, default);
    let value = if value.is_finite() {
        value.max(0.0)
    } else {
        default
    };
    (value * 1_048_576.0) as u64
}

pub(super) fn configured_settings() -> RecoverySettings {
    use crate::ui::settings_values::{boolean, number};
    RecoverySettings {
        enabled: boolean("recovery.enabled", true),
        retention_days: number("recovery.retentionDays", 30.0).clamp(1.0, 3650.0) as u32,
        max_snapshots_per_file: number("recovery.maxSnapshotsPerFile", 200.0).clamp(3.0, 10000.0)
            as usize,
        max_file_size_bytes: megabytes("recovery.maxFileSizeMB", 16.0),
        interval_seconds: number("recovery.intervalSeconds", 60.0).clamp(10.0, 3600.0) as u64,
    }
}

impl Shell {
    pub fn recovery(&self) -> Option<Arc<RecoveryService>> {
        self.workspace.as_ref()?.recovery.clone()
    }

    pub fn recovery_error(&self) -> String {
        self.workspace
            .as_ref()
            .map(|ws| ws.recovery_error.clone())
            .unwrap_or_default()
    }

    pub fn apply_recovery_settings(&mut self) {
        if let Some(service) = self.recovery() {
            if let Err(error) = service.set_settings(configured_settings()) {
                self.report_recovery_error(mochi_i18n::message(
                    "runtime.recovery.settings_failed",
                    &[("error", (error).to_string())],
                ));
            } else if let Some(ws) = &mut self.workspace {
                ws.recovery_error.clear();
            }
        }
    }

    fn report_recovery_error(&mut self, message: String) {
        if let Some(ws) = &mut self.workspace {
            ws.recovery_error = message.clone();
        }
        self.status = message;
    }

    pub(super) fn capture_recovery(
        &mut self,
        path: &Path,
        text: &str,
        reason: RecoveryReason,
    ) -> bool {
        let Some(service) = self.recovery() else {
            return false;
        };
        match service.capture(path, text, reason) {
            Ok(snapshot) => {
                if snapshot.is_some() {
                    if let Some(ws) = &mut self.workspace {
                        ws.recovery_error.clear();
                    }
                }
                snapshot.is_some()
            }
            Err(error) => {
                self.report_recovery_error(mochi_i18n::message(
                    "runtime.recovery.write_failed",
                    &[("error", (error).to_string())],
                ));
                false
            }
        }
    }

    pub(super) fn capture_disk_recovery(&mut self, path: &Path, reason: RecoveryReason) {
        let Some(service) = self.recovery() else {
            return;
        };
        let settings = service.settings();
        if !settings.enabled {
            return;
        }
        if let Ok(metadata) = std::fs::metadata(path) {
            if settings.max_file_size_bytes != 0 && metadata.len() > settings.max_file_size_bytes {
                return;
            }
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                self.capture_recovery(path, &text, reason);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.report_recovery_error(mochi_i18n::message(
                "runtime.recovery.before_read_failed",
                &[("error", (error).to_string())],
            )),
        }
    }

    pub fn capture_periodic_recovery(&mut self) -> usize {
        let Some(service) = self.recovery() else {
            return 0;
        };
        let settings = service.settings();
        if !settings.enabled {
            return 0;
        }
        let entries: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let buffer = tab.buffer()?;
                let path = tab.path()?;
                (buffer.dirty()
                    && buffer.composition().is_none()
                    && (settings.max_file_size_bytes == 0
                        || buffer.text().len() as u64 <= settings.max_file_size_bytes))
                    .then(|| (path.to_path_buf(), buffer.text().to_owned()))
            })
            .collect();
        entries
            .into_iter()
            .filter(|(path, text)| self.capture_recovery(path, text, RecoveryReason::Periodic))
            .count()
    }

    pub fn capture_recovery_now(&mut self, path: &Path) -> Result<bool> {
        anyhow::ensure!(
            self.tabs
                .iter()
                .filter(|t| t.path().is_some_and(|p| same_native_path(p, path)))
                .filter_map(OpenTab::buffer)
                .all(|b| b.composition().is_none()),
            mochi_i18n::text("runtime.recovery.composing_snapshot")
        );
        let service = self
            .recovery()
            .context(mochi_i18n::text("runtime.recovery.unavailable_panel"))?;
        anyhow::ensure!(
            service.settings().enabled,
            mochi_i18n::text("runtime.recovery.disabled")
        );
        let text = self.current_recovery_text(path)?;
        let max = service.settings().max_file_size_bytes;
        anyhow::ensure!(
            max == 0 || text.len() as u64 <= max,
            mochi_i18n::text("runtime.recovery.file_limit")
        );
        Ok(service
            .capture(path, &text, RecoveryReason::Manual)?
            .is_some())
    }

    pub fn current_recovery_text(&self, path: &Path) -> Result<String> {
        if let Some(buffer) = self
            .tabs
            .iter()
            .find(|tab| tab.path().is_some_and(|p| same_native_path(p, path)))
            .and_then(OpenTab::buffer)
        {
            return Ok(buffer.text().to_owned());
        }
        Ok(std::fs::read_to_string(path)?)
    }

    pub fn restore_recovery_snapshot(&mut self, path: &Path, id: i64) -> Result<()> {
        let service = self
            .recovery()
            .context(mochi_i18n::text("runtime.recovery.unavailable"))?;
        let snapshot = service
            .snapshot(id)?
            .context(mochi_i18n::text("runtime.recovery.expired"))?;
        anyhow::ensure!(
            service.snapshot_matches_path(snapshot.id, path)?,
            mochi_i18n::text("runtime.recovery.wrong_file")
        );
        let text = service.read_text(id)?;
        self.restore_history_text(path, &text)
    }

    pub fn restore_git_version(&mut self, path: &Path, oid: &str) -> Result<()> {
        let git = self
            .git()
            .context(mochi_i18n::text("runtime.recovery.no_git"))?;
        let text = git.file_at_commit(oid, &path.to_string_lossy())?;
        self.restore_history_text(path, &text)
    }

    fn restore_history_text(&mut self, path: &Path, text: &str) -> Result<()> {
        let service = self
            .recovery()
            .context(mochi_i18n::text("runtime.recovery.backup_unavailable"))?;
        let cap = service.settings().max_snapshots_per_file;
        anyhow::ensure!(
            cap == 0 || cap >= 3,
            mochi_i18n::text("runtime.recovery.backup_slots")
        );
        let buffers: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.path().is_some_and(|p| same_native_path(p, path)))
            .filter_map(OpenTab::buffer)
            .collect();
        anyhow::ensure!(
            buffers.iter().all(|b| b.composition().is_none()),
            mochi_i18n::text("runtime.recovery.composing_restore")
        );
        let disk = match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).context(mochi_i18n::text("runtime.recovery.current_unreadable"))
            }
        };
        let max = service.settings().max_file_size_bytes;
        let mut backups: Vec<&str> = disk.as_deref().into_iter().collect();
        backups.extend(buffers.iter().map(|b| b.text()));
        let mut seen = HashSet::new();
        backups.retain(|text| seen.insert(*text));
        anyhow::ensure!(
            cap == 0 || cap > backups.len(),
            mochi_i18n::text("runtime.recovery.multiple_edits")
        );
        anyhow::ensure!(
            backups.iter().all(|s| max == 0 || s.len() as u64 <= max),
            mochi_i18n::text("runtime.recovery.backup_too_large")
        );
        for backup in backups {
            service
                .capture(path, backup, RecoveryReason::BeforeRestore)
                .context(mochi_i18n::text("runtime.recovery.backup_failed"))?;
        }
        let current = match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).context(mochi_i18n::text("runtime.recovery.state_changed"))
            }
        };
        anyhow::ensure!(
            disk == current,
            mochi_i18n::text("runtime.recovery.external_change")
        );
        FileService::new().write_file_safe(path, text)?;
        self.accept_written_text(path, text);
        match service.capture(path, text, RecoveryReason::AfterSave) {
            Ok(_) => self.status = mochi_i18n::text("runtime.recovery.restored").into(),
            Err(error) => self.report_recovery_error(mochi_i18n::message(
                "runtime.recovery.restored_snapshot_failed",
                &[("error", (error).to_string())],
            )),
        }
        Ok(())
    }

    pub fn flush_git_history(&mut self) -> Option<String> {
        let git = self.git()?;
        if !git.settings().version_history_enabled {
            return None;
        }
        let warning = match git.flush_on_exit() {
            Err(error) => Some(mochi_i18n::message(
                "runtime.recovery.git_failed",
                &[("error", (error).to_string())],
            )),
            Ok(_) => git.last_error().map(|error| {
                mochi_i18n::message(
                    "runtime.recovery.git_partial",
                    &[("error", (error).to_string())],
                )
            }),
        };
        if let Some(warning) = &warning {
            self.status = warning.clone();
        }
        warning
    }
}
