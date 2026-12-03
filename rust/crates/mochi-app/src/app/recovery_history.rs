//! 四合一时光机原生对比视图状态构建、交互分发与安全恢复动作。

use super::*;
use crate::ui::overlay_scrollbar::Axis;
use crate::ui::time_machine_diff::{self, DiffMode, Hit as DiffHit};
use anyhow::Context;
use mochi_core::recovery::RecoveryReason;
use mochi_core::time_machine::{EntryLocator, TimelineEntry, TimelineSource};
use std::collections::HashSet;
use windows::Win32::UI::WindowsAndMessaging::{LoadCursorW, HCURSOR, IDC_ARROW, IDC_HAND};

impl App {
    pub(super) fn has_time_machine_diff(&self) -> bool {
        self.panels.version.diff_view.is_some()
    }

    pub(super) fn close_time_machine_diff(&mut self) -> bool {
        if self.panels.version.diff_view.take().is_some() {
            self.panels.version.diff_layout = Default::default();
            self.invalidate_main();
            true
        } else {
            false
        }
    }

    pub(super) fn paint_time_machine_diff(&mut self, area: Rect, p: &Palette) {
        let Some(state) = self.panels.version.diff_view.as_mut() else {
            self.panels.version.diff_layout = Default::default();
            return;
        };
        let mut lay = time_machine_diff::layout(state, area);
        let clamped = state.scroll.clamp(0.0, lay.max_scroll());
        if (clamped - state.scroll).abs() > 0.01 {
            state.scroll = clamped;
            lay = time_machine_diff::layout(state, area);
        }
        time_machine_diff::paint(&mut self.list, area, state, &lay, p);
        self.panels.version.diff_layout = lay;
    }

    pub(super) fn time_machine_diff_click(&mut self, x: f32, y: f32) -> bool {
        if !self.has_time_machine_diff() {
            return false;
        }
        let area = self.panels.version.diff_layout.area;
        if area.is_empty() || !area.contains(x, y) {
            return false;
        }

        // Scrollbar track/thumb click & drag start (keep dragging until mouse-up)
        if let Some(bar) = self.panels.version.diff_layout.scrollbar {
            let bars = [(Axis::Vertical, bar)];
            if let Some(state) = self.panels.version.diff_view.as_mut() {
                if let Some((_, next_scroll)) = state.scrollbar.begin(&bars, x, y) {
                    state.scroll = next_scroll.clamp(0.0, bar.max);
                    self.drag = Some(Drag {
                        target: DragTarget::ScheduleBlock,
                        grab_offset: 0.0,
                    });
                    self.invalidate_main();
                    return true;
                }
            }
        }

        let Some(hit) = self.panels.version.diff_layout.hit(x, y) else {
            return true;
        };

        match hit {
            DiffHit::ModeSideBySide => {
                if let Some(state) = self.panels.version.diff_view.as_mut() {
                    state.mode = DiffMode::SideBySide;
                    state.mode_overridden = true;
                    state.scroll = 0.0;
                }
                self.invalidate_main();
            }
            DiffHit::ModeInline => {
                if let Some(state) = self.panels.version.diff_view.as_mut() {
                    state.mode = DiffMode::Inline;
                    state.mode_overridden = true;
                    state.scroll = 0.0;
                }
                self.invalidate_main();
            }
            DiffHit::ContextChanges => {
                let changed = self
                    .panels
                    .version
                    .diff_view
                    .as_ref()
                    .is_some_and(|s| s.full_file);
                if changed {
                    if let Some(state) = self.panels.version.diff_view.as_mut() {
                        state.full_file = false;
                        state.scroll = 0.0;
                    }
                    self.rebuild_time_machine_diff();
                }
            }
            DiffHit::ContextFull => {
                let changed = self
                    .panels
                    .version
                    .diff_view
                    .as_ref()
                    .is_some_and(|s| !s.full_file);
                if changed {
                    if let Some(state) = self.panels.version.diff_view.as_mut() {
                        state.full_file = true;
                        state.scroll = 0.0;
                    }
                    self.rebuild_time_machine_diff();
                }
            }
            DiffHit::TargetCurrent => {
                let changed = self
                    .panels
                    .version
                    .diff_view
                    .as_ref()
                    .is_some_and(|s| s.vs_previous);
                if changed {
                    if let Some(state) = self.panels.version.diff_view.as_mut() {
                        state.vs_previous = false;
                        state.scroll = 0.0;
                    }
                    self.rebuild_time_machine_diff();
                }
            }
            DiffHit::TargetPrevious => {
                let can_switch = self
                    .panels
                    .version
                    .diff_view
                    .as_ref()
                    .is_some_and(|s| s.has_previous && !s.vs_previous);
                if can_switch {
                    if let Some(state) = self.panels.version.diff_view.as_mut() {
                        state.vs_previous = true;
                        state.scroll = 0.0;
                    }
                    self.rebuild_time_machine_diff();
                }
            }
            DiffHit::Restore => {
                if let Some((path, locator, source)) = self
                    .panels
                    .version
                    .diff_view
                    .as_ref()
                    .map(|s| (s.target_path.clone(), s.locator.clone(), s.source))
                {
                    self.prompt_restore_time_machine_target(path, locator, source);
                }
            }
            DiffHit::Close => {
                self.close_time_machine_diff();
            }
        }
        true
    }

    pub(super) fn time_machine_diff_hover(&mut self, x: f32, y: f32) -> bool {
        let Some(state) = self.panels.version.diff_view.as_mut() else {
            return false;
        };
        let lay = &self.panels.version.diff_layout;
        let next_hover = if !lay.area.is_empty() && lay.area.contains(x, y) {
            lay.hit(x, y)
        } else {
            None
        };
        let hover_changed = state.hover != next_hover;
        state.hover = next_hover;

        let bars: Vec<(Axis, crate::ui::overlay_scrollbar::Bar)> = lay
            .scrollbar
            .into_iter()
            .map(|b| (Axis::Vertical, b))
            .collect();
        let sb_changed = state.scrollbar.pointer(&bars, x, y);
        let mut drag_changed = false;
        if let Some((_, next_scroll)) = state.scrollbar.drag_to(&bars, x, y) {
            let max_s = lay.max_scroll();
            let clamped = next_scroll.clamp(0.0, max_s);
            if (clamped - state.scroll).abs() > 0.01 {
                state.scroll = clamped;
                drag_changed = true;
            }
        }
        if drag_changed {
            self.invalidate_main();
        }
        hover_changed || sb_changed || drag_changed
    }

    pub(super) fn end_time_machine_diff_scrollbar_drag(&mut self) -> bool {
        let ended = self
            .panels
            .version
            .diff_view
            .as_mut()
            .is_some_and(|state| state.scrollbar.end());
        if ended {
            self.invalidate_main();
        }
        ended
    }

    pub(super) fn time_machine_diff_wheel(&mut self, x: f32, y: f32, delta: f32) -> bool {
        if !self.has_time_machine_diff() {
            return false;
        }
        let area = self.panels.version.diff_layout.area;
        if area.is_empty() || !area.contains(x, y) {
            return false;
        }
        let max_scroll = self.panels.version.diff_layout.max_scroll();
        if let Some(state) = self.panels.version.diff_view.as_mut() {
            let next = (state.scroll - delta).clamp(0.0, max_scroll);
            if (next - state.scroll).abs() > 0.01 {
                state.scroll = next;
                self.invalidate_main();
            }
        }
        true
    }

    pub(super) fn time_machine_diff_cursor(&self, x: f32, y: f32) -> Option<HCURSOR> {
        if !self.has_time_machine_diff() {
            return None;
        }
        let lay = &self.panels.version.diff_layout;
        if lay.area.is_empty() || !lay.area.contains(x, y) {
            return None;
        }
        let clickable =
            lay.hit(x, y).is_some() || lay.scrollbar.is_some_and(|bar| bar.hotzone.contains(x, y));
        // SAFETY: 传入 None 实例加载系统预定义光标资源，不释放返回的共享句柄。
        unsafe { LoadCursorW(None, if clickable { IDC_HAND } else { IDC_ARROW }).ok() }
    }

    pub(super) fn open_time_machine_diff(&mut self, index: usize, full_file: bool) {
        if !self.commit_table_cell() {
            return;
        }
        let Some(entry) = self.panels.version.entries.get(index).cloned() else {
            self.panels.version.error =
                mochi_i18n::text("app.recovery_history.snapshot_updated").to_owned();
            return;
        };

        let (prev_mode, prev_overridden, prev_vs_prev) = self
            .panels
            .version
            .diff_view
            .as_ref()
            .map(|d| (d.mode, d.mode_overridden, d.vs_previous))
            .unwrap_or((DiffMode::SideBySide, false, false));

        match self.build_diff_state_for_entry(
            index,
            &entry,
            prev_mode,
            prev_overridden,
            full_file,
            prev_vs_prev,
        ) {
            Ok(state) => {
                self.panels.version.diff_view = Some(state);
                self.panels.version.error.clear();
                self.invalidate_main();
            }
            Err(error) => {
                self.panels.version.error = error;
                self.invalidate_main();
            }
        }
    }

    pub(super) fn rebuild_time_machine_diff(&mut self) {
        let Some(existing) = self.panels.version.diff_view.clone() else {
            return;
        };
        let resolved_idx = self
            .panels
            .version
            .entries
            .iter()
            .position(|e| e.uid == existing.entry_uid)
            .unwrap_or(existing.entry_index);
        let entry = self
            .panels
            .version
            .entries
            .get(resolved_idx)
            .cloned()
            .unwrap_or(TimelineEntry {
                uid: existing.entry_uid.clone(),
                source: existing.source,
                badge: existing.badge_label.clone(),
                title: existing.title.clone(),
                subtitle: existing.subtitle.clone(),
                target_path: existing.target_path.clone(),
                rel_path: existing.subtitle.clone(),
                timestamp_ms: 0,
                bytes: None,
                is_key_node: false,
                locator: existing.locator.clone(),
            });

        match self.build_diff_state_for_entry(
            resolved_idx,
            &entry,
            existing.mode,
            existing.mode_overridden,
            existing.full_file,
            existing.vs_previous,
        ) {
            Ok(mut rebuilt) => {
                rebuilt.created_at = if entry.timestamp_ms > 0 {
                    rebuilt.created_at
                } else {
                    existing.created_at
                };
                self.panels.version.diff_view = Some(rebuilt);
                self.panels.version.error.clear();
                self.invalidate_main();
            }
            Err(error) => {
                self.panels.version.error = error;
                self.invalidate_main();
            }
        }
    }

    fn build_diff_state_for_entry(
        &self,
        index: usize,
        entry: &TimelineEntry,
        mode: DiffMode,
        mode_overridden: bool,
        full_file: bool,
        want_vs_previous: bool,
    ) -> std::result::Result<time_machine_diff::State, String> {
        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());
        let recovery_settings = self
            .shell
            .recovery()
            .map(|svc| svc.settings())
            .unwrap_or_default();

        let historical_text =
            mochi_core::time_machine::read_entry_text(ws_root.as_deref(), recovery_settings, entry)
                .map_err(|e| e.to_string())?;

        let previous_entry = self
            .panels
            .version
            .entries
            .get((index + 1)..)
            .and_then(|slice| {
                slice.iter().find(|candidate| {
                    !self.panels.version.is_entry_hidden(candidate)
                        && mochi_core::paths::paths_equal(
                            &candidate.target_path,
                            &entry.target_path,
                        )
                })
            });
        let has_previous = previous_entry.is_some();
        let vs_previous = want_vs_previous && has_previous;

        let entry_time = crate::ui::panels::format_time(entry.timestamp_ms);
        let entry_label = format!("{} · {}", entry.badge, entry_time);

        let (left_label, right_label, left_text, right_text) = if vs_previous {
            let prev = previous_entry.expect("checked has_previous");
            let prev_text = mochi_core::time_machine::read_entry_text(
                ws_root.as_deref(),
                recovery_settings,
                prev,
            )
            .map_err(|e| e.to_string())?;
            let prev_label = format!(
                "{} · {}",
                prev.badge,
                crate::ui::panels::format_time(prev.timestamp_ms)
            );
            (prev_label, entry_label, prev_text, historical_text)
        } else {
            let current_text = match self.shell.current_recovery_text(&entry.target_path) {
                Ok(text) => text,
                Err(_) if !entry.target_path.exists() => String::new(),
                Err(error) => {
                    return Err(mochi_i18n::message(
                        "app.recovery_history.read_current_failed",
                        &[("error", error.to_string())],
                    ));
                }
            };
            (
                entry_label,
                mochi_i18n::text("ui.time_machine.target_current").to_owned(),
                historical_text,
                current_text,
            )
        };

        let diff = mochi_core::text_diff::compute_text_diff(&left_text, &right_text, full_file);
        let raw_title = version::clean_message(&entry.title);
        let title = if raw_title.is_empty() {
            entry.rel_path.clone()
        } else {
            raw_title
        };
        let subtitle = if !entry.rel_path.is_empty() {
            entry.rel_path.clone()
        } else {
            entry.subtitle.clone()
        };

        Ok(time_machine_diff::State {
            entry_uid: entry.uid.clone(),
            entry_index: index,
            target_path: entry.target_path.clone(),
            locator: entry.locator.clone(),
            source: entry.source,
            badge_label: entry.badge.clone(),
            title,
            subtitle,
            created_at: entry_time,
            mode,
            mode_overridden,
            full_file,
            vs_previous,
            has_previous,
            left_label,
            right_label,
            left_text,
            right_text,
            diff,
            scroll: 0.0,
            hover: None,
            scrollbar: Default::default(),
        })
    }

    pub(super) fn prompt_restore_time_machine_target(
        &mut self,
        path: PathBuf,
        locator: EntryLocator,
        source: TimelineSource,
    ) {
        if !self.commit_title() || !self.commit_table_cell() {
            return;
        }
        let (title_key, desc_key, confirm_key) = if source == TimelineSource::Git {
            (
                "app.version.rollback_title",
                "app.version.rollback_description",
                "app.version.rollback",
            )
        } else {
            (
                "app.version.restore_snapshot_title",
                "app.version.restore_snapshot_description",
                "app.version.restore",
            )
        };
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text(title_key).into(),
            description: mochi_i18n::text(desc_key).into(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text(confirm_key).into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::RestoreTimeMachineEntry { path, locator },
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
        self.invalidate_main();
    }

    pub(super) fn restore_time_machine_entry(&mut self, path: PathBuf, locator: EntryLocator) {
        if !self.commit_table_cell() {
            return;
        }
        if let Err(error) = self.try_restore_time_machine_entry(&path, &locator) {
            let msg = error.to_string();
            self.panels.version.error = msg.clone();
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message("app.file.restore_failed", &[("error", msg)]),
            );
            self.invalidate_main();
            return;
        }

        self.panels.version.error.clear();
        self.panels.version.diff_view = None;
        self.panels.version.diff_layout = Default::default();
        self.state.status_text = mochi_i18n::text("runtime.recovery.restored").into();

        let reload_source = if self.panels.version.workspace_scope {
            self.panels.version.source.clone()
        } else {
            Some(path)
        };
        self.load_version_history(reload_source);
        self.doc.invalidate();
        self.source.invalidate();
        self.invalidate_workspace_panes();
        self.invalidate_main();
        self.sync_state();
    }

    fn try_restore_time_machine_entry(
        &mut self,
        path: &Path,
        locator: &EntryLocator,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.shell
                .tabs()
                .iter()
                .filter(|t| t
                    .path()
                    .is_some_and(|p| mochi_core::paths::paths_equal(p, path)))
                .filter_map(|t| t.buffer())
                .all(|b| b.composition().is_none()),
            mochi_i18n::text("runtime.recovery.composing_restore")
        );

        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());
        let recovery_settings = self
            .shell
            .recovery()
            .map(|svc| svc.settings())
            .unwrap_or_default();

        let lookup_entry = TimelineEntry {
            uid: String::new(),
            source: TimelineSource::Recovery,
            badge: String::new(),
            title: String::new(),
            subtitle: String::new(),
            target_path: path.to_path_buf(),
            rel_path: String::new(),
            timestamp_ms: 0,
            bytes: None,
            is_key_node: false,
            locator: locator.clone(),
        };
        let target_text = mochi_core::time_machine::read_entry_text(
            ws_root.as_deref(),
            recovery_settings,
            &lookup_entry,
        )?;

        if let Some(service) = self.shell.recovery() {
            let disk = match std::fs::read_to_string(path) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(error)
                        .context(mochi_i18n::text("runtime.recovery.current_unreadable"))
                }
            };
            let max = service.settings().max_file_size_bytes;
            let mut backups: Vec<String> = disk.into_iter().collect();
            for tab in self.shell.tabs() {
                if tab
                    .path()
                    .is_some_and(|p| mochi_core::paths::paths_equal(p, path))
                {
                    if let Some(buf) = tab.buffer() {
                        backups.push(buf.text().to_owned());
                    }
                }
            }
            let mut seen = HashSet::new();
            backups.retain(|text| seen.insert(text.clone()));
            for backup in backups {
                if max == 0 || backup.len() as u64 <= max {
                    let _ = service.capture(path, &backup, RecoveryReason::BeforeRestore);
                }
            }
        }

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        mochi_core::files::FileService::new().write_file_safe(path, &target_text)?;

        let already_open = self.shell.tabs().iter().any(|t| {
            t.path()
                .is_some_and(|p| mochi_core::paths::paths_equal(p, path))
        });
        self.shell.accept_written_text(path, &target_text);
        if !already_open {
            let _ = self.shell.open_file(path);
        }

        if let Some(service) = self.shell.recovery() {
            let _ = service.capture(path, &target_text, RecoveryReason::AfterSave);
        }
        if let Some(git) = self.shell.git() {
            git.mark_write(path.to_path_buf());
        }
        self.shell.refresh_tree();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_diff_toggles_modes_and_never_creates_preview_temp_files() {
        let dir_path_dir = tempfile::tempdir().unwrap();
        let dir_path = dir_path_dir.path().to_path_buf();
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), dir_path.clone(), false);

        let note = dir_path.join("note.mc");
        std::fs::write(&note, "line 1\nold value\nline 3\n").unwrap();
        assert!(app.shell.open_file(&note));

        let buf = app.shell.active_buffer_mut().unwrap();
        let len = buf.text().len();
        buf.replace_range(0..len, "line 1\nnew value\nline 3\n");

        let store = app.shell.recovery().unwrap();
        let snap = store
            .capture(&note, "line 1\nold value\nline 3\n", RecoveryReason::Manual)
            .unwrap()
            .unwrap_or_else(|| store.history(&note, 1).unwrap().remove(0));

        app.panels.version.source = Some(note.clone());
        app.panels.version.entries = vec![TimelineEntry {
            uid: format!("rec:{}", snap.id),
            source: TimelineSource::Recovery,
            badge: "手动快照".into(),
            title: "note.mc".into(),
            subtitle: "note.mc".into(),
            target_path: note.clone(),
            rel_path: "note.mc".into(),
            timestamp_ms: snap.timestamp_ms,
            bytes: Some(snap.bytes),
            is_key_node: true,
            locator: EntryLocator::Recovery { id: snap.id },
        }];

        app.open_time_machine_diff(0, false);
        assert!(app.has_time_machine_diff());
        assert!(!dir_path.join(".mochi/history-previews").exists());

        let area = Rect::from_size(0.0, 0.0, 960.0, 620.0);
        app.paint_time_machine_diff(area, &theme::configured_palette(false));

        let inline_rect = app
            .panels
            .version
            .diff_layout
            .rect_of(DiffHit::ModeInline)
            .unwrap();
        assert!(app.time_machine_diff_click(
            (inline_rect.left + inline_rect.right) * 0.5,
            (inline_rect.top + inline_rect.bottom) * 0.5,
        ));
        assert_eq!(
            app.panels.version.diff_view.as_ref().unwrap().mode,
            DiffMode::Inline
        );

        assert!(app.close_time_machine_diff());
        assert!(!app.has_time_machine_diff());
        drop(app);
    }

    #[test]
    fn diff_scrollbar_thumb_stays_dragging_until_mouse_up() {
        let dir_path_dir = tempfile::tempdir().unwrap();
        let dir_path = dir_path_dir.path().to_path_buf();
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let _ = app.open_workspace(HWND::default(), dir_path.clone(), false);

        let note = dir_path.join("long.mc");
        let old_text: String = (0..80).map(|i| format!("old line {i}\n")).collect();
        let new_text: String = (0..80).map(|i| format!("new line {i}\n")).collect();
        std::fs::write(&note, &new_text).unwrap();
        assert!(app.shell.open_file(&note));

        let store = app.shell.recovery().unwrap();
        let snap = store
            .capture(&note, &old_text, RecoveryReason::Manual)
            .unwrap()
            .unwrap();
        app.panels.version.source = Some(note.clone());
        app.panels.version.entries = vec![TimelineEntry {
            uid: format!("rec:{}", snap.id),
            source: TimelineSource::Recovery,
            badge: "手动快照".into(),
            title: "long.mc".into(),
            subtitle: "long.mc".into(),
            target_path: note.clone(),
            rel_path: "long.mc".into(),
            timestamp_ms: snap.timestamp_ms,
            bytes: Some(snap.bytes),
            is_key_node: true,
            locator: EntryLocator::Recovery { id: snap.id },
        }];
        app.open_time_machine_diff(0, true);
        let area = Rect::from_size(0.0, 0.0, 800.0, 320.0);
        app.paint_time_machine_diff(area, &theme::configured_palette(false));

        let bar = app
            .panels
            .version
            .diff_layout
            .scrollbar
            .expect("overflowing diff scrollbar");
        let tx = (bar.thumb.left + bar.thumb.right) * 0.5;
        let ty = bar.thumb.top + 4.0;
        assert!(app.time_machine_diff_click(tx, ty));
        assert!(
            app.panels
                .version
                .diff_view
                .as_ref()
                .unwrap()
                .scrollbar
                .dragging(),
            "mouse-down on diff scrollbar must NOT end drag immediately"
        );
        assert!(app.time_machine_diff_hover(tx, bar.track.bottom - 4.0));
        assert!(app.panels.version.diff_view.as_ref().unwrap().scroll > 100.0);

        assert!(app.on_schedule_pointer_up());
        assert!(!app
            .panels
            .version
            .diff_view
            .as_ref()
            .unwrap()
            .scrollbar
            .dragging());

        drop(app);
    }
}
