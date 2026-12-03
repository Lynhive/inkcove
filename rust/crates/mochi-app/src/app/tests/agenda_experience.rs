//! 日程读写模式切换与总结报告入口的原生宿主验收。
use super::*;
use crate::ui::agenda::panel;
use crate::ui::agenda::{Hit, View};
use mochi_core::agenda::{time as at, AgendaStore, RoutineDraft, Source, TaskDraft};

fn fixture() -> anyhow::Result<(tempfile::TempDir, App, String)> {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".mochi"))?;
    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    settings.set("schedule.writeMode", "false");
    let mut app = App::with_settings(settings)?;
    app.shell.open_workspace(&root, || {})?;
    let today = at::date_key(at::today());
    let (task, _) = AgendaStore::new(&root).mutate(Source::System, |ed| {
        let task = ed.create_task(TaskDraft {
            title: "学习 20 个英语单词".into(),
            start: Some(format!("{today}T00:00")),
            due: Some(format!("{today}T23:59")),
            note: "系统截止时间与日程安排分别保存。\n完成后可标记状态，并关联今天的学习文档。"
                .into(),
            ..Default::default()
        })?;
        ed.create_routine(RoutineDraft {
            title: "每日阅读一篇英语文章".into(),
            start_date: Some(at::date_key(at::add_days(at::today(), -1))),
            rule: "FREQ=DAILY".into(),
            ..Default::default()
        })?;
        Ok(task)
    })?;
    app.state.view = WorkspaceView::Schedule;
    app.reload_schedule();
    app.sync_state();
    Ok((root_dir, app, task))
}

#[test]
fn read_popup_owns_input_and_survives_scroll_then_switches_to_sidebar() {
    let (_temp_dir, mut app, id) = fixture().unwrap();
    app.renderer.prepare_snapshot(1400, 980, 96.0).unwrap();
    assert!(app.agenda_open(&id));
    app.sync_input_scopes();
    app.paint(HWND::default()).unwrap();
    assert!(app.agenda_read_popup_frontmost());
    assert!(app.has_modal_input_scope());
    app.on_right_click(20.0, 80.0);
    assert!(
        app.overlays.menu.is_none(),
        "a read modal must block background context menus"
    );
    let title = app
        .sched
        .inspector_layout
        .field(panel::Field::Title)
        .unwrap();
    app.on_click(title.left + 20.0, title.top + 12.0);
    assert_eq!(app.focus, Focus::ScheduleForm);
    app.agenda_field_mut().unwrap().select_all();
    assert!(app.on_char('A'));
    assert_eq!(app.agenda_field_mut().unwrap().text(), "A");
    app.agenda_read_popup_scroll(-120.0);
    let scroll = app.sched.view.panel.as_ref().unwrap().scroll;
    assert!(scroll > 0.0);
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.sched.view.panel.as_ref().unwrap().scroll, scroll);
    // Clicking the backdrop commits the edit and closes the dialog.
    app.on_click(20.0, 80.0);
    assert!(!app.agenda_read_popup_active());
    assert!(app.agenda_open(&id));
    assert!(app.agenda_read_popup_active());
    app.agenda_set_write_mode(true);
    app.paint(HWND::default()).unwrap();
    assert!(!app.agenda_read_popup_active());
    assert!(app.sched.view.panel_docked);
    assert_eq!(app.state.right_panel, RightPanel::AgendaInspector);
    assert_eq!(
        app.settings.get("schedule.writeMode").as_deref(),
        Some("true")
    );
    app.agenda_panel_hit(panel::Hit::Close, 0.0, 0.0);
    assert!(
        app.sched.view.write_mode,
        "closing an inspector must preserve the mode"
    );
    assert!(app.agenda_open(&id));
    assert!(app.sched.view.panel_docked);
    assert_eq!(
        app.agenda_store()
            .unwrap()
            .load()
            .unwrap()
            .task(&id)
            .unwrap()
            .title,
        "A"
    );
}

#[test]
fn every_agenda_view_has_mode_and_calendar_views_have_summary() {
    let (_temp_dir, mut app, _) = fixture().unwrap();
    app.renderer.prepare_snapshot(1400, 980, 96.0).unwrap();
    for view in [
        View::Projects,
        View::Wishes,
        View::Goals,
        View::Routines,
        View::Todos,
        View::Day,
        View::Month,
        View::WeekPlan,
        View::Countdowns,
    ] {
        app.sched.view.set_view(view);
        app.paint(HWND::default()).unwrap();
        assert!(
            app.sched.layout.rect_of(&Hit::ToggleWriteMode).is_some(),
            "{view:?}"
        );
        if matches!(view, View::Day | View::Month | View::WeekPlan) {
            assert!(
                app.sched.layout.rect_of(&Hit::Summarize).is_some(),
                "{view:?}"
            );
        }
    }
    app.sched.view.toast = Some(crate::ui::agenda::Toast {
        message: "SHOULD_NOT_SHOW_UNDO".into(),
        undo: true,
    });
    app.paint(HWND::default()).unwrap();
    assert!(app.sched.layout.rect_of(&Hit::Undo).is_none());
}

#[test]
fn existing_report_prompts_without_starting_a_model_or_overwriting() {
    use mochi_core::agenda::{
        documents::AgendaDocumentService,
        reports::{ReportPeriod, ReportRange},
    };
    let (_temp_dir, mut app, _) = fixture().unwrap();
    let root = app.shell.workspace().unwrap().root.clone();
    let range = ReportRange::for_period(ReportPeriod::Day, app.sched.view.date);
    let path = AgendaDocumentService::new(&root)
        .create_document("日报", "日报", range.start, "# 已有日报\n\n保留内容")
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    app.agenda_request_report(ReportPeriod::Day);
    assert!(app.sched.reports.jobs.is_empty());
    let dialog = app.overlays.dialog.as_ref().unwrap();
    assert!(dialog.buttons.iter().any(
        |button| matches!(&button.action, DialogAction::AgendaReportOpen { path: p } if *p == path)
    ));
    assert!(dialog
        .buttons
        .iter()
        .any(|button| matches!(button.action, DialogAction::AgendaReportRegenerate { .. })));
    app.overlays.dialog = None;
    app.agenda_open_existing_report(path.clone());
    assert_eq!(app.active_file_path().as_ref(), Some(&path));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn countdown_module_supports_quick_add_pin_undo_day_summary_month_and_trash() {
    use mochi_core::agenda::CountdownRepeat;

    let (_temp_dir, mut app, _) = fixture().unwrap();
    app.renderer.prepare_snapshot(1400, 980, 96.0).unwrap();
    app.sched.view.set_view(View::Countdowns);
    app.sched
        .view
        .quick
        .set_text("2026-12-25 圣诞节 每年 #节日");
    app.submit_quick_add();

    let store = app.agenda_store().unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded.countdowns.len(), 1);
    let id = loaded.countdowns[0].id.clone();
    assert_eq!(loaded.countdowns[0].title, "圣诞节");
    assert_eq!(loaded.countdowns[0].target_date, "2026-12-25");
    assert_eq!(loaded.countdowns[0].repeat, CountdownRepeat::Yearly);
    assert_eq!(loaded.countdowns[0].tags, vec!["节日"]);
    assert!(!loaded.countdowns[0].pinned);

    // 倒数日主视图可绘制，且置顶按钮可点击并支持撤销。
    app.paint(HWND::default()).unwrap();
    let pin_rect = app
        .sched
        .layout
        .rect_of(&Hit::CountdownPin(id.clone()))
        .expect("pin hit region");
    app.on_schedule_click(
        (pin_rect.left + pin_rect.right) / 2.0,
        (pin_rect.top + pin_rect.bottom) / 2.0,
    );
    assert!(store.load().unwrap().countdown(&id).unwrap().pinned);
    assert!(app.schedule_undo());
    assert!(!store.load().unwrap().countdown(&id).unwrap().pinned);

    // 今日日程概览条展示倒数日卡片，可一键切回倒数日视图。
    app.sched.view.set_view(View::Day);
    app.paint(HWND::default()).unwrap();
    assert!(app
        .sched
        .layout
        .rect_of(&Hit::ViewSwitch(View::Countdowns))
        .is_some());

    // 月历视图在目标日期格子里展示该倒数日。
    app.sched.view.set_view(View::Month);
    app.sched.view.month = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    app.paint(HWND::default()).unwrap();
    assert!(app.sched.layout.rect_of(&Hit::Open(id.clone())).is_some());

    // 删除进入回收站并可恢复。
    app.agenda_delete(&id);
    assert!(store
        .load()
        .unwrap()
        .countdown(&id)
        .unwrap()
        .deleted_at
        .is_some());
    app.sched.view.set_view(View::Trash);
    app.paint(HWND::default()).unwrap();
    let restore_rect = app
        .sched
        .layout
        .rect_of(&Hit::Restore(id.clone()))
        .expect("restore button in trash");
    app.on_schedule_click(
        (restore_rect.left + restore_rect.right) / 2.0,
        (restore_rect.top + restore_rect.bottom) / 2.0,
    );
    assert!(store
        .load()
        .unwrap()
        .countdown(&id)
        .unwrap()
        .deleted_at
        .is_none());
}
