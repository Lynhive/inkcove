use super::*;
use mochi_core::foundation::work_pool;

impl App {
    pub(in crate::app) fn cancel_document_approval_backup(&mut self) {
        self.commands.approval_generation = self.commands.approval_generation.wrapping_add(1);
        self.commands.approval_backup_job = None;
        self.commands.approval_backup_ticket = None;
        self.commands.approval_backup_suppress_review = false;
        self.commands.approval_bulk = None;
    }

    pub(super) fn approval_backup_context(&self) -> Option<commands::ApprovalBackupContext> {
        let review = self.commands.review.as_ref()?;
        let entries = review.file.clone().map(|first| {
            if review.files.is_empty() {
                vec![first]
            } else {
                review.files.clone()
            }
        })?;
        let root = self.shell.workspace()?.root.clone();
        Some(commands::ApprovalBackupContext {
            generation: self.commands.approval_generation,
            root,
            request_id: review.request.id.clone(),
            request_source: review.request.source.clone(),
            review_text: review.field.text().to_owned(),
            entries,
            base_text: review.base_text.clone(),
            base_disk: review.base_disk.clone(),
            proposed_text: review.proposed_text.clone(),
        })
    }

    pub(super) fn approval_backup_context_matches(
        &self,
        expected: &commands::ApprovalBackupContext,
    ) -> bool {
        self.approval_backup_context()
            .is_some_and(|current| current == *expected)
    }

    pub(super) fn backup_source_for_review(
        review: &crate::ui::command_review::State,
    ) -> std::result::Result<Option<(PathBuf, String)>, String> {
        let entries = review
            .file
            .as_ref()
            .map(|first| {
                if review.files.is_empty() {
                    vec![first]
                } else {
                    review.files.iter().collect()
                }
            })
            .unwrap_or_default();
        if !entries
            .iter()
            .any(|entry| matches!(entry.kind(), "write" | "overwrite" | "block-edit"))
        {
            return Ok(None);
        }
        let Some(disk) = review.base_disk.as_ref() else {
            // A new document has no original version to preserve.
            return Ok(None);
        };
        let source = String::from_utf8(disk.clone()).map_err(|_| {
            format!(
                "{}: 文档原文不是有效的 UTF-8，无法建立安全备份",
                mochi_i18n::text("runtime.recovery.backup_failed")
            )
        })?;
        let path = entries
            .first()
            .map(|entry| PathBuf::from(entry.path()))
            .ok_or_else(|| mochi_i18n::text("app.file_approval.content_missing").to_owned())?;
        Ok(Some((path, source)))
    }

    pub(super) fn start_approval_backup(&mut self) {
        let (Some(context), Some(review)) = (
            self.approval_backup_context(),
            self.commands.review.as_ref(),
        ) else {
            return;
        };
        let (path, source) = match Self::backup_source_for_review(review) {
            Ok(Some(input)) => input,
            Ok(None) => return,
            Err(error) => {
                self.report_approval_backup_failure(&error);
                return;
            }
        };
        if self
            .commands
            .approval_backup_job
            .as_ref()
            .is_some_and(|job| job.context == context)
        {
            // Repeated approval clicks while this exact snapshot is in flight
            // cannot enqueue another write or another backup.
            return;
        }
        self.commands.approval_backup_job = None;
        self.commands.approval_backup_ticket = None;

        let (tx, rx) = std::sync::mpsc::channel();
        let root = context.root.clone();
        let hwnd_raw = self.hwnd_raw;
        let worker = work_pool::interactive().spawn(move || {
            let result = mochi_core::document_backup::DocumentBackupService::new(&root)
                .and_then(|service| service.backup(&path, &source))
                .map_err(|error| error.to_string());
            if tx.send(result).is_ok() && hwnd_raw != 0 {
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(windows::Win32::Foundation::HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_FILES_CHANGED,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                }
            }
        });
        match worker {
            Ok(_) => {
                let suspended_review = if self.commands.approval_backup_suppress_review {
                    self.commands.review.take()
                } else {
                    None
                };
                self.commands.approval_backup_job = Some(commands::ApprovalBackupJob {
                    context,
                    suspended_review,
                    rx,
                });
            }
            Err(error) => self.report_approval_backup_failure(&error.to_string()),
        }
    }

    pub(super) fn validate_approval_backup_snapshot(
        context: &commands::ApprovalBackupContext,
        snapshot: &mochi_core::document_backup::DocumentBackupSnapshot,
    ) -> std::result::Result<(), String> {
        let root = context
            .root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let expected_store = root.join(".mochi").join("document-backups");
        let store_metadata = std::fs::symlink_metadata(&expected_store)
            .map_err(|error| format!("无法验证备份目录：{error}"))?;
        if !store_metadata.file_type().is_dir()
            || expected_store
                .canonicalize()
                .map_err(|error| error.to_string())?
                != expected_store
        {
            return Err("文档备份目录已改变".into());
        }
        if snapshot.backup_path.parent() != Some(expected_store.as_path())
            || snapshot
                .backup_path
                .file_stem()
                .and_then(|stem| stem.to_str())
                != Some(snapshot.id.as_str())
        {
            return Err("备份路径不在知识库文档备份目录内".into());
        }
        let source = context
            .entries
            .first()
            .ok_or_else(|| "审批内容已失效".to_owned())?;
        let source_path = Path::new(source.path())
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let source_identity = source_path
            .strip_prefix(&root)
            .map_err(|error| error.to_string())?
            .to_str()
            .ok_or_else(|| "文档路径不是有效的 Unicode".to_owned())?;
        if snapshot.path != source_identity {
            return Err("备份对应的文档与当前审批不一致".into());
        }

        let raw_metadata = std::fs::symlink_metadata(&snapshot.backup_path)
            .map_err(|error| format!("无法验证备份内容：{error}"))?;
        if !raw_metadata.file_type().is_file() || raw_metadata.len() != snapshot.bytes {
            return Err("备份内容缺失或长度不匹配".into());
        }
        let manifest_path = snapshot.backup_path.with_extension("json");
        let manifest_metadata = std::fs::symlink_metadata(&manifest_path)
            .map_err(|error| format!("无法验证备份元数据：{error}"))?;
        if !manifest_metadata.file_type().is_file() || manifest_metadata.len() > 64 * 1024 {
            return Err("备份元数据缺失或无效".into());
        }
        let encoded = std::fs::read(&manifest_path)
            .map_err(|error| format!("无法读取备份元数据：{error}"))?;
        let recorded: mochi_core::document_backup::DocumentBackupSnapshot =
            serde_json::from_slice(&encoded).map_err(|error| format!("备份元数据无效：{error}"))?;
        if recorded != *snapshot {
            return Err("备份元数据与本次备份凭据不一致".into());
        }
        Ok(())
    }

    pub(super) fn report_approval_backup_failure(&mut self, error: &str) {
        let message = format!(
            "{}：{error}",
            mochi_i18n::text("runtime.recovery.backup_failed")
        );
        self.state.status_text = message.clone();
        self.show_global_error_in(crate::ui::notifications::Category::Assistant, message);
    }

    pub(in crate::app) fn poll_document_approval_backup(&mut self) {
        let Some(job) = self.commands.approval_backup_job.as_ref() else {
            return;
        };
        let event = match job.rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("备份工作线程未返回结果".into()))
            }
        };
        let Some(result) = event else {
            return;
        };
        let Some(mut job) = self.commands.approval_backup_job.take() else {
            return;
        };
        let restored_suspended_review = if let Some(review) = job.suspended_review.take() {
            if self.commands.review.is_none() {
                self.commands.review = Some(review);
                true
            } else {
                false
            }
        } else {
            false
        };
        if !self.approval_backup_context_matches(&job.context) {
            // Review closed/replaced, or workspace changed while copying.
            if restored_suspended_review {
                self.commands.review = None;
            }
            self.commands.approval_bulk = None;
            return;
        }
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if restored_suspended_review {
                    self.commands.review = None;
                }
                self.fail_bulk_approval_if_active(&error);
                self.report_approval_backup_failure(&error);
                return;
            }
        };
        if let Err(error) = Self::validate_approval_backup_snapshot(&job.context, &snapshot) {
            if restored_suspended_review {
                self.commands.review = None;
            }
            self.fail_bulk_approval_if_active(&error);
            self.report_approval_backup_failure(&error);
            return;
        }
        self.commands.approval_backup_ticket = Some(commands::ApprovalBackupTicket {
            context: job.context,
            snapshot,
        });
        self.apply_reviewed_file();
        if self.commands.approval_bulk.is_some() {
            if self.commands.review.is_none() {
                if let Some(bulk) = self.commands.approval_bulk.as_mut() {
                    bulk.applied += bulk.current_group_count;
                    bulk.current_group_count = 0;
                }
                self.advance_bulk_document_approvals();
            } else {
                let error = self.state.status_text.clone();
                self.fail_bulk_approval_if_active(&error);
            }
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn drain_document_approval_backup_for_tests(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (self.commands.approval_backup_job.is_some() || self.commands.approval_bulk.is_some())
            && std::time::Instant::now() < deadline
        {
            self.poll_document_approval_backup();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.poll_document_approval_backup();
        assert!(
            self.commands.approval_backup_job.is_none(),
            "文档审批备份未在测试期限内完成"
        );
        assert!(
            self.commands.approval_bulk.is_none(),
            "批量文档审批队列未在测试期限内完成"
        );
    }
}
