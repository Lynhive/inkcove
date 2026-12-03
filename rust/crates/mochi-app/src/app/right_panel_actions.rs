//! 处理右侧栏中的版本、批注和番茄钟操作。
use super::*;

impl App {
    pub(super) fn on_version_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.panels.version_layout.hit(x, y) else {
            if self.focus == Focus::VersionMessage {
                self.focus = Focus::Main;
            }
            return;
        };
        match hit {
            version::Hit::Close => {
                self.state.ai_panel_open = false;
                self.invalidate_main();
            }
            version::Hit::ScopeDoc => {
                if self.panels.version.workspace_scope {
                    self.panels.version.workspace_scope = false;
                    self.panels.version.error.clear();
                    self.panels.version.scroll = 0.0;
                    let source = self.right_panel_file_path();
                    self.load_version_history(source);
                    self.invalidate_main();
                }
            }
            version::Hit::ScopeWorkspace => {
                if !self.panels.version.workspace_scope {
                    self.panels.version.workspace_scope = true;
                    self.panels.version.error.clear();
                    self.panels.version.scroll = 0.0;
                    let source = self.panels.version.source.clone();
                    self.load_version_history(source);
                    self.invalidate_main();
                }
            }
            version::Hit::Filter(filter) => {
                if self.panels.version.filter != filter {
                    self.panels.version.filter = filter;
                    self.panels.version.error.clear();
                    self.panels.version.scroll = 0.0;
                    if self.focus == Focus::VersionMessage
                        && !self.panels.version.is_git_capture_mode()
                    {
                        self.focus = Focus::Main;
                    }
                    self.invalidate_main();
                }
            }
            version::Hit::Message => {
                self.focus = Focus::VersionMessage;
                if let Some(r) = self.panels.version_layout.rect_of(version::Hit::Message) {
                    self.panels
                        .version
                        .message
                        .click(x - (r.left + 12.0), false);
                }
            }
            version::Hit::Refresh => {
                let src = self.panels.version.source.clone();
                self.load_version_history(src);
            }
            version::Hit::Record => {
                if !self.commit_title() || !self.commit_table_cell() {
                    return;
                }
                if !self.panels.version.can_record_now() {
                    return;
                }
                let Some(src) = self.panels.version.source.clone() else {
                    return;
                };
                if self.panels.version.is_git_capture_mode() {
                    let Some(git) = self.shell.git() else { return };
                    if self
                        .active_file_path()
                        .as_deref()
                        .is_none_or(|active| !mochi_core::paths::paths_equal(active, &src))
                    {
                        self.panels.version.error =
                            mochi_i18n::text("app.version.switch_to_source_before_record")
                                .to_owned();
                        return;
                    }
                    // Git commits record disk contents, so first persist this active editor buffer.
                    if !self.save_active() {
                        self.panels.version.error = self.shell.status().into();
                        return;
                    }
                    let src = self.active_file_path().unwrap_or(src);
                    git.mark_write(src.clone());
                    let msg = self.panels.version.message.text().trim().to_owned();
                    let msg = if msg.is_empty() {
                        mochi_i18n::text("app.version.manual_commit_message").to_owned()
                    } else {
                        msg
                    };
                    match git.commit(&msg, "manual") {
                        Ok(Some(_)) => {
                            self.panels.version.message.clear();
                            self.panels.version.error.clear();
                        }
                        Ok(None) => {
                            self.panels.version.error = git.last_error().unwrap_or_else(|| {
                                mochi_i18n::text("app.version.no_changes").to_owned()
                            })
                        }
                        Err(e) => self.panels.version.error = e.to_string(),
                    }
                    self.load_version_history(Some(src));
                } else {
                    match self.shell.capture_recovery_now(&src) {
                        Ok(saved) => {
                            self.panels.version.error.clear();
                            self.state.status_text = mochi_i18n::text(if saved {
                                "app.version.recovery_saved"
                            } else {
                                "app.version.recovery_no_change"
                            })
                            .to_owned();
                        }
                        Err(error) => self.panels.version.error = error.to_string(),
                    }
                    self.load_version_history(Some(src));
                }
            }
            version::Hit::Compare(i) => self.open_time_machine_diff(i, false),
            version::Hit::View(i) => self.open_time_machine_diff(i, true),
            version::Hit::Restore(i) => {
                let Some(entry) = self.panels.version.entries.get(i).cloned() else {
                    return;
                };
                if !self.panels.version.workspace_scope
                    && entry.target_path.exists()
                    && !self.prepare_history_restore(&entry.target_path)
                {
                    return;
                }
                self.prompt_restore_time_machine_target(
                    entry.target_path,
                    entry.locator,
                    entry.source,
                );
            }
            version::Hit::Delete(i) => {
                let Some(entry) = self.panels.version.entries.get(i).cloned() else {
                    return;
                };
                match &entry.locator {
                    mochi_core::time_machine::EntryLocator::Git { oid, .. } => {
                        self.panels.version.deleted.insert(oid.clone());
                        self.panels.version.deleted.insert(entry.uid.clone());
                        let list: Vec<&String> = self.panels.version.deleted.iter().collect();
                        let serialized = serde_json::to_string(&list).unwrap_or_default();
                        self.settings
                            .set(&deleted_versions_key(&entry.target_path), &serialized);
                        if let Some(src) = &self.panels.version.source {
                            if !mochi_core::paths::paths_equal(src, &entry.target_path) {
                                self.settings.set(&deleted_versions_key(src), &serialized);
                            }
                        }
                        if self.panels.version.workspace_scope {
                            if let Some(ws) = self.shell.workspace() {
                                self.settings
                                    .set(&deleted_versions_key(&ws.root), &serialized);
                            }
                        }
                        if self
                            .panels
                            .version
                            .diff_view
                            .as_ref()
                            .is_some_and(|d| d.entry_uid == entry.uid)
                        {
                            self.close_time_machine_diff();
                        }
                        let src = self.panels.version.source.clone();
                        self.load_version_history(src);
                    }
                    _ => {
                        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());
                        let recovery_settings = self
                            .shell
                            .recovery()
                            .map(|svc| svc.settings())
                            .unwrap_or_default();
                        match mochi_core::time_machine::delete_entry(
                            ws_root.as_deref(),
                            recovery_settings,
                            &entry,
                        ) {
                            Ok(_) => {
                                self.panels.version.error.clear();
                                if matches!(
                                    entry.locator,
                                    mochi_core::time_machine::EntryLocator::ConflictCopy { .. }
                                ) {
                                    self.shell.refresh_tree();
                                }
                                if self
                                    .panels
                                    .version
                                    .diff_view
                                    .as_ref()
                                    .is_some_and(|d| d.entry_uid == entry.uid)
                                {
                                    self.close_time_machine_diff();
                                }
                                let src = self.panels.version.source.clone();
                                self.load_version_history(src);
                            }
                            Err(error) => {
                                self.panels.version.error = error.to_string();
                            }
                        }
                    }
                }
                self.invalidate_main();
            }
        }
    }

    fn prepare_history_restore(&mut self, source: &Path) -> bool {
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let active = self.active_file_path();
        let is_preview = active
            .as_ref()
            .zip(self.panels.version.preview_path.as_ref())
            .is_some_and(|(active, preview)| mochi_core::paths::paths_equal(active, preview));
        if !is_preview
            && active
                .as_deref()
                .is_none_or(|active| !mochi_core::paths::paths_equal(active, source))
        {
            self.load_version_history(active);
            return false;
        }
        true
    }

    pub(super) fn on_comments_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.panels.comments_layout.hit(x, y) else {
            if self.focus == Focus::CommentCompose {
                self.focus = Focus::Main;
            }
            return;
        };
        match hit {
            comments::Hit::Compose => {
                self.panels.comments.start_compose(None, String::new());
                self.focus = Focus::CommentCompose;
            }
            comments::Hit::Reply(i) => {
                let Some((idx, _, _)) = self.panels.comments_layout.rows.get(i) else {
                    return;
                };
                let parent = self.panels.comments.comments[*idx].id.clone();
                let quote = self.panels.comments.comments[*idx]
                    .anchor
                    .as_ref()
                    .map(|a| a.selected_text.clone())
                    .unwrap_or_default();
                self.panels.comments.start_compose(Some(parent), quote);
                self.focus = Focus::CommentCompose;
            }
            comments::Hit::Delete(i) => {
                let Some((idx, _, _)) = self.panels.comments_layout.rows.get(i) else {
                    return;
                };
                let id = self.panels.comments.comments[*idx].id.clone();
                self.panels.comments.delete_thread(&id);
                self.save_comments();
            }
            comments::Hit::ComposeField => {
                self.focus = Focus::CommentCompose;
                if let (Some(p), Some(r)) = (
                    self.panels.comments.pending.as_mut(),
                    self.panels
                        .comments_layout
                        .rect_of(comments::Hit::ComposeField),
                ) {
                    p.field.multiline_click(r, x, y);
                }
            }
            comments::Hit::Cancel => {
                self.panels.comments.pending = None;
                self.focus = Focus::Main;
            }
            comments::Hit::Send => self.submit_comment(),
        }
    }

    pub(super) fn submit_comment(&mut self) {
        let Some(pending) = self.panels.comments.pending.take() else {
            return;
        };
        let content = pending.field.text().trim().to_owned();
        if content.is_empty() {
            self.panels.comments.pending = Some(pending);
            return;
        }
        let parent_id = pending.parent_id.clone();
        let anchor = pending.anchor.or_else(|| {
            parent_id.is_none().then(|| sidecars::CommentAnchor {
                kind: "document".into(),
                selected_text: String::new(),
                block_text: String::new(),
                block_type: "doc".into(),
                block_index: 0,
                start_offset: 0,
                end_offset: 0,
                prefix: String::new(),
                suffix: String::new(),
            })
        });
        let comment = sidecars::DocumentComment {
            resolved: false,
            id: uuid_v4(),
            target_type: if parent_id.is_some() {
                "comment".into()
            } else if anchor.as_ref().is_some_and(|a| a.kind != "document") {
                "text".into()
            } else {
                "document".into()
            },
            parent_id,
            author: self.panels.comments.author.clone(),
            content,
            created_at: mochi_core::jstime::now(),
            updated_at: None,
            anchor,
            attachments: Vec::new(),
        };
        self.panels.comments.comments.push(comment);
        self.save_comments();
        self.focus = Focus::Main;
    }

    pub(super) fn save_comments(&mut self) {
        let Some(src) = self.panels.comments.source.clone() else {
            return;
        };
        if let Err(error) = sidecars::save_comments(
            &src.to_string_lossy(),
            self.panels.comments.comments.clone(),
        ) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.comments.save_failed", &[("error", error.to_string())]),
            );
            return;
        }
        self.refresh_right_panel();
    }

    /// 插件切换仅暂停当前会话，保留时长、任务绑定和既有专注记录。
    pub(super) fn pomodoro_pack_changed(&mut self, installed: bool) {
        if !installed {
            self.panels.pomodoro.pause();
            self.panels.pomodoro_timer_armed = false;
            self.panels.pomodoro_layout.clear();
            if self.state.right_panel == RightPanel::Pomodoro {
                self.state.right_panel = RightPanel::Outline;
            }
        }
        self.home.invalidate_layout();
        if self.has_desktop_cards() {
            self.desktop_sync_windows();
            self.desktop_mark_stale();
        }
    }

    /// 番茄钟计时器到点。专注结束时自动累加绑定任务的 `actual_minutes` 并切换到休息阶段。
    pub(super) fn on_pomodoro_tick(&mut self) {
        self.panels.pomodoro_timer_armed = false;
        if !self.has_pomodoro() {
            self.panels.pomodoro.pause();
            return;
        }
        if self.panels.pomodoro.tick() {
            match self.panels.pomodoro.phase {
                pomodoro::Phase::Focus => {
                    let minutes = self.panels.pomodoro.focus_minutes.max(1);
                    let bound_id = self.panels.pomodoro.bound_id.clone();
                    let bound_title = self.panels.pomodoro.bound_title.clone();
                    if let Some(ref key) = bound_id {
                        self.record_pomodoro_focus_minutes(key, minutes);
                    }
                    let body = if let Some(title) = bound_title.filter(|t| !t.trim().is_empty()) {
                        mochi_i18n::message(
                            "app.pomodoro.finished_task_body",
                            &[("title", title), ("minutes", minutes.to_string())],
                        )
                    } else {
                        mochi_i18n::text("app.pomodoro.finished_body").to_owned()
                    };
                    self.publish_notification(
                        crate::ui::notifications::Category::Schedule,
                        mochi_i18n::text("app.pomodoro.finished_title"),
                        &body,
                    );
                    self.record_home_activity(mochi_core::analytics::events::ActivityInput {
                        kind: Some(mochi_core::analytics::events::ActivityEventType::FocusSession),
                        duration_minutes: Some(minutes as f64),
                        ..Default::default()
                    });
                    self.panels.pomodoro.switch_phase(pomodoro::Phase::Break);
                }
                pomodoro::Phase::Break => {
                    self.publish_notification(
                        crate::ui::notifications::Category::Schedule,
                        mochi_i18n::text("app.pomodoro.break_finished_title"),
                        mochi_i18n::text("app.pomodoro.break_finished_body"),
                    );
                    self.panels.pomodoro.switch_phase(pomodoro::Phase::Focus);
                }
            }
            self.desktop_sync_windows();
            self.invalidate_main();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn pomodoro_is_independent_of_builtin_agenda_and_other_plugins() {
        use mochi_core::official_packs::INSTALLED_PACKS_KEY;
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        settings.set(INSTALLED_PACKS_KEY, "[]");
        let mut app = App::with_settings(settings).unwrap();
        assert!(app.has_agenda());
        assert!(app.has_mochi_ai());
        assert!(!app.has_pomodoro());
        app.start_agenda_focus("task-1".into(), "阅读".into());
        app.run_command_action_unhooked(CommandAction::GoPomodoro);
        assert!(!app.panels.pomodoro.running);
        assert!(app.panels.pomodoro.bound_id.is_none());
        assert_ne!(app.state.right_panel, RightPanel::Pomodoro);

        app.settings.set(INSTALLED_PACKS_KEY, r#"["pomodoro"]"#);
        crate::ui::settings_values::set_installed_packs(app.installed_packs());
        assert!(app.has_pomodoro());
        assert!(!app.has_desktop_cards());
        assert!(!app.has_automations());
        app.start_agenda_focus("task-1".into(), "阅读".into());
        assert!(app.panels.pomodoro.running);
        assert_eq!(app.state.right_panel, RightPanel::Pomodoro);
        assert!(app
            .take_timer_requests()
            .iter()
            .any(|(id, _)| *id == platform::TIMER_POMODORO));
        crate::ui::settings_values::reset();
    }

    #[test]
    fn disabling_pomodoro_pauses_without_resetting_the_session_or_recording_completion() {
        use mochi_core::official_packs::INSTALLED_PACKS_KEY;
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        settings.set(INSTALLED_PACKS_KEY, r#"["pomodoro"]"#);
        let mut app = App::with_settings(settings).unwrap();
        app.panels.pomodoro.set_preset(50, 10);
        app.panels
            .pomodoro
            .bind_task("task-1".into(), "阅读".into());
        app.panels.pomodoro.remaining = 321;
        app.panels.pomodoro.start();
        app.panels.pomodoro_timer_armed = true;
        app.state.right_panel = RightPanel::Pomodoro;
        app.settings.set(INSTALLED_PACKS_KEY, "[]");
        app.pomodoro_pack_changed(false);
        assert!(!app.panels.pomodoro.running);
        assert!(!app.panels.pomodoro_timer_armed);
        assert!(app.panels.pomodoro.end_at.is_none());
        assert_eq!(app.panels.pomodoro.remaining, 321);
        assert_eq!(app.panels.pomodoro.focus_minutes, 50);
        assert_eq!(app.panels.pomodoro.break_minutes, 10);
        assert_eq!(app.panels.pomodoro.bound_id.as_deref(), Some("task-1"));
        assert_eq!(app.state.right_panel, RightPanel::Outline);
        assert!(app
            .take_timer_requests()
            .iter()
            .all(|(id, _)| *id != platform::TIMER_POMODORO));

        // An already posted tick after uninstall must never complete a focus session.
        app.panels.pomodoro.start();
        app.panels.pomodoro.end_at = Some(Instant::now() - Duration::from_secs(1));
        app.on_pomodoro_tick();
        assert!(!app.panels.pomodoro.running);
        assert_eq!(app.panels.pomodoro.phase, pomodoro::Phase::Focus);
        assert_eq!(app.panels.pomodoro.focus_minutes, 50);
        app.settings.set(INSTALLED_PACKS_KEY, r#"["pomodoro"]"#);
        app.pomodoro_pack_changed(true);
        assert_eq!(app.panels.pomodoro.bound_title.as_deref(), Some("阅读"));
        crate::ui::settings_values::reset();
    }

    #[test]
    fn manual_recovery_snapshot_distinguishes_saved_from_unchanged() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        let note = dir.join("doc.md");
        std::fs::write(&note, "initial content\n").unwrap();

        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), dir.clone(), false);
        assert!(app.shell.open_file(&note));

        app.shell
            .active_buffer_mut()
            .unwrap()
            .insert("manual snapshot\n");
        assert!(app.shell.capture_recovery_now(&note).unwrap());
        assert!(!app.shell.capture_recovery_now(&note).unwrap());

        drop(app);
    }
}
