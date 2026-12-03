//! 日程总结按钮与已有报告选择菜单，独立于对话输入框运行。
use super::*;
use crate::agenda_report_runtime::{self, ReportEvent, ReportJob};
use mochi_core::agenda::reports::{self, ReportPeriod, ReportRange};

#[derive(Default)]
pub(super) struct State {
    pub(super) jobs: Vec<ReportJob>,
}

impl App {
    pub(super) fn agenda_request_report(&mut self, period: ReportPeriod) {
        let date = self.sched.view.date;
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let range = ReportRange::for_period(period, date);
        if self
            .sched
            .reports
            .jobs
            .iter()
            .any(|job| job.root == root && job.range == range)
        {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::text("agenda.report.already_running"),
            );
            return;
        }
        match reports::existing_report(&root, &range) {
            Ok(Some(path)) => {
                self.overlays.dialog = Some(Dialog {
                    title: mochi_i18n::text("agenda.report.existing_title").into(),
                    description: mochi_i18n::message(
                        "agenda.report.existing_description",
                        &[
                            ("period", period.label().into()),
                            ("start", range.start.to_string()),
                            ("end", range.end.to_string()),
                        ],
                    ),
                    field: None,
                    fields: Vec::new(),
                    active_field: 0,
                    error: String::new(),
                    note: Some(path.to_string_lossy().into_owned().into()),
                    buttons: vec![
                        DialogButton {
                            label: mochi_i18n::text("app.common.cancel").into(),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::Dismiss,
                        },
                        DialogButton {
                            label: mochi_i18n::text("agenda.report.open_existing").into(),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::AgendaReportOpen { path },
                        },
                        DialogButton {
                            label: mochi_i18n::text("agenda.report.regenerate").into(),
                            kind: ButtonKind::Primary,
                            action: DialogAction::AgendaReportRegenerate { period, date },
                        },
                    ],
                    dismiss: DialogAction::Dismiss,
                    hover: None,
                });
                self.focus = Focus::Dialog;
            }
            Ok(None) => self.agenda_generate_report(period, date),
            Err(error) => self.agenda_report_error(format!("{error:#}")),
        }
    }

    pub(super) fn agenda_generate_report(&mut self, period: ReportPeriod, date: chrono::NaiveDate) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let range = ReportRange::for_period(period, date);
        if self
            .sched
            .reports
            .jobs
            .iter()
            .any(|job| job.root == root && job.range == range)
        {
            return;
        }
        let Some(provider) = crate::ai_runtime::load_provider(&self.settings) else {
            self.agenda_report_error(mochi_i18n::text("agenda.report.provider_missing").into());
            return;
        };
        let hwnd_raw = self.hwnd_raw;
        let selected = self
            .ai
            .panel
            .selected_agent_id
            .clone()
            .or_else(|| self.settings.get("ai.selectedAgentId"));
        self.state.status_text = mochi_i18n::text("agenda.report.collecting").into();
        let job = agenda_report_runtime::spawn(
            &root,
            self.settings.clone(),
            provider,
            selected,
            period,
            date,
            // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
            move || unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    platform::WM_APP_AI_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
        );
        self.sched.reports.jobs.push(job);
        self.invalidate_main();
    }

    pub(super) fn agenda_open_existing_report(&mut self, path: PathBuf) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        if !path.is_file() || !mochi_core::paths::path_is_within(&root, &path) {
            self.agenda_report_error(mochi_i18n::text("agenda.report.file_missing").into());
            return;
        }
        self.shell.refresh_tree();
        let library = self.shell.workspace().and_then(|ws| {
            ws.libraries
                .iter()
                .position(|lib| path.starts_with(&lib.path))
        });
        if let Some(index) = library {
            self.shell.select_library(index);
        }
        if self.open_file_from_ui(&path) {
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            self.sync_state();
        }
        self.invalidate_main();
    }

    pub(crate) fn agenda_poll_reports(&mut self) {
        let root = self.shell.workspace().map(|ws| ws.root.clone());
        let mut events = vec![];
        self.sched.reports.jobs.retain(|job| {
            if root.as_deref() != Some(job.root.as_path()) {
                return false;
            }
            let mut finished = false;
            loop {
                match job.rx.try_recv() {
                    Ok(event) => {
                        finished |=
                            matches!(event, ReportEvent::Done { .. } | ReportEvent::Failed(_));
                        events.push(event);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if !finished {
                            events.push(ReportEvent::Failed(
                                mochi_i18n::text("agenda.report.worker_ended").into(),
                            ));
                        }
                        finished = true;
                        break;
                    }
                }
            }
            !finished
        });
        for event in events {
            match event {
                ReportEvent::Status(status) => self.state.status_text = status,
                ReportEvent::Done { path } => {
                    if let Some(ws) = self.shell.workspace() {
                        let _ = ws.index.index_single_file(&path);
                    }
                    self.home_dirty = true;
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::Assistant,
                        mochi_i18n::text("agenda.report.saved"),
                    );
                    self.agenda_open_existing_report(path);
                }
                ReportEvent::Failed(error) => self.agenda_report_error(error),
            }
            self.invalidate_main();
        }
    }

    fn agenda_report_error(&mut self, error: String) {
        self.state.status_text = error.clone();
        self.sched.view.error = error.clone();
        self.show_global_error_in(crate::ui::notifications::Category::Assistant, error);
        self.invalidate_main();
    }
}
