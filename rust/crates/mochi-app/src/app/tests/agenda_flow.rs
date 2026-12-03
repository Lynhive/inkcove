//! 日程待办的快照场景与端到端行为测试。
use super::*;
use crate::ui::agenda::View;
use mochi_core::agenda::{
    time as at, AgendaStore, EntryDraft, GoalDraft, Kind, ProjectDraft, RoutineDraft, Source,
    TaskDraft, WishDraft,
};

/// 在工作区写入一套示例数据，返回 `(数学作业任务, 今天的独立日程)`。
pub(super) fn seed_agenda(store: &AgendaStore) -> anyhow::Result<(String, String)> {
    let today = at::today();
    let day = |offset: i64, hm: &str| format!("{}T{hm}", at::date_key(at::add_days(today, offset)));
    let (result, _) = store.mutate(Source::System, |ed| {
        let project = ed.create_project(ProjectDraft {
            name: "期末冲刺".into(),
            color: Some("#8B5CF6".into()),
            ..Default::default()
        })?;
        let wish = ed.create_wish(WishDraft {
            title: "成为能独立做项目的开发者".into(),
            note: "不是为了分数，是想做出自己真正会用的东西。".into(),
            ..Default::default()
        })?;
        let math = ed.create_goal(GoalDraft {
            title: "本学期拿下高数 A".into(),
            wish_id: Some(wish.clone()),
            project_id: Some(project.clone()),
            criteria: vec!["期末 ≥ 90 分".into(), "每周做完两套卷".into()],
            target_date: Some(at::date_key(at::add_days(today, 60))),
            ..Default::default()
        })?;
        let books = ed.create_goal(GoalDraft {
            title: "三个月读完 6 本书".into(),
            wish_id: Some(wish),
            ..Default::default()
        })?;
        let homework = ed.create_task(TaskDraft {
            title: "数学作业：第三章习题".into(),
            goal_id: Some(math.clone()),
            project_id: Some(project.clone()),
            priority: Some(mochi_core::agenda::Priority::High),
            due: Some(day(1, "18:00")),
            estimate_minutes: Some(120),
            source: "周二课上布置".into(),
            steps: vec![
                "3.1 节 1–10 题".into(),
                "3.2 节 1–8 题".into(),
                "对答案订正".into(),
            ],
            ..Default::default()
        })?;
        let first_step = ed
            .data
            .task(&homework)
            .map(|t| t.steps[0].id.clone())
            .unwrap_or_default();
        ed.toggle_step(&homework, &first_step)?;
        ed.create_task(TaskDraft {
            title: "整理错题本".into(),
            goal_id: Some(math.clone()),
            due: Some(at::date_key(today)),
            estimate_minutes: Some(45),
            ..Default::default()
        })?;
        ed.create_task(TaskDraft {
            title: "读《原则》第 4 章".into(),
            goal_id: Some(books.clone()),
            planned_for: Some(at::date_key(today)),
            estimate_minutes: Some(60),
            ..Default::default()
        })?;
        ed.create_task(TaskDraft {
            title: "交物理实验报告".into(),
            priority: Some(mochi_core::agenda::Priority::Urgent),
            due: Some(day(-1, "23:59")),
            ..Default::default()
        })?;
        ed.create_task(TaskDraft {
            title: "给导师回邮件".into(),
            ..Default::default()
        })?;
        let past = ed.schedule_task(&homework, &day(0, "08:00"), &day(0, "09:30"))?;
        ed.set_entry_status(&past, mochi_core::agenda::EntryStatus::Done, None)?;
        ed.schedule_task(&homework, &day(1, "19:00"), &day(1, "20:00"))?;
        let meeting = ed.create_entry(EntryDraft {
            title: "组会".into(),
            start: day(0, "14:00"),
            end: day(0, "15:00"),
            location: "B305".into(),
            project_id: Some(project),
            ..Default::default()
        })?;
        ed.create_entry(EntryDraft {
            title: "健身房".into(),
            start: day(0, "18:30"),
            end: day(0, "19:30"),
            color: Some("#10B981".into()),
            ..Default::default()
        })?;
        ed.create_entry(EntryDraft {
            title: "妈妈生日".into(),
            start: at::date_key(today),
            end: at::date_key(today),
            all_day: true,
            ..Default::default()
        })?;
        ed.create_routine(RoutineDraft {
            title: "晨跑 3 公里".into(),
            rule: "FREQ=DAILY".into(),
            start_date: Some(at::date_key(at::add_days(today, -10))),
            time: Some("07:00".into()),
            duration_minutes: Some(30),
            reminders: vec![10],
            ..Default::default()
        })?;
        ed.create_routine(RoutineDraft {
            title: "背单词".into(),
            rule: "FREQ=DAILY".into(),
            start_date: Some(at::date_key(at::add_days(today, -10))),
            time: Some("21:30".into()),
            duration_minutes: Some(20),
            goal_id: Some(math),
            ..Default::default()
        })?;
        ed.create_routine(RoutineDraft {
            title: "写周报".into(),
            rule: "FREQ=WEEKLY;BYDAY=FR".into(),
            start_date: Some(at::date_key(at::add_days(today, -30))),
            time: Some("17:00".into()),
            duration_minutes: Some(30),
            ..Default::default()
        })?;
        Ok((homework, meeting))
    })?;
    Ok(result)
}

use crate::ui::agenda::{self, panel};
use mochi_core::agenda::{EntryStatus, TaskStatus};

struct TestApp {
    app: App,
    _root: tempfile::TempDir,
}

impl std::ops::Deref for TestApp {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl std::ops::DerefMut for TestApp {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

fn test_app(tag: &str) -> (TestApp, PathBuf) {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::Builder::new()
        .prefix(&format!("mochi-agenda-{tag}-"))
        .tempdir()
        .unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".mochi")).unwrap();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.state.view = WorkspaceView::Schedule;
    app.reload_schedule();
    (
        TestApp {
            app,
            _root: root_dir,
        },
        root,
    )
}

fn layout(app: &mut App) {
    let palette = crate::ui::theme::configured_palette(false);
    let mut list = DrawList::default();
    app.sched.layout = agenda::paint(
        &mut list,
        Rect::new(0.0, 0.0, 1400.0, 900.0),
        &mut app.sched.view,
        None,
        &palette,
    );
}

fn center(r: Rect) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

fn read_popup_control(app: &mut App, hit: panel::Hit) -> Rect {
    assert!(app.agenda_read_popup_active());
    let hit = agenda::Hit::Panel(hit);
    for _ in 0..16 {
        app.paint(HWND::default()).unwrap();
        if let Some(rect) = app.sched.inspector_layout.rect_of(&hit) {
            return rect;
        }
        let before = app.sched.view.panel.as_ref().unwrap().scroll;
        app.agenda_read_popup_scroll(-120.0);
        assert!(
            app.sched.view.panel.as_ref().unwrap().scroll > before,
            "popup control {hit:?} must be reachable by scrolling"
        );
    }
    panic!("popup control {hit:?} was not painted");
}

fn paint_schedule_layout(app: &mut App) {
    let mut list = DrawList::default();
    let palette = crate::ui::theme::configured_palette(false);
    let focused = app.agenda_focused();
    app.sched.layout = agenda::paint(
        &mut list,
        app.editor_area,
        &mut app.sched.view,
        focused,
        &palette,
    );
    // Paint the real popup without refreshing the deliberately stale wiki
    // overlay; this helper exercises dismissal during the following click.
    app.paint_agenda_read_popup(&palette);
}

fn compatibility_data(future: bool) -> serde_json::Value {
    let mut value = serde_json::json!({
        "version": mochi_core::agenda::DATA_VERSION,
        "tasks": [
            {"id": "task-known", "title": "Known original task", "status": "todo", "priority": "normal"},
            {"id": "task-other", "title": "Other original task", "status": "todo", "priority": "normal"}
        ]
    });
    if future {
        value["version"] = serde_json::json!(mochi_core::agenda::DATA_VERSION + 1);
        value["future_setting"] = serde_json::json!("whole-file-original-marker");
        value["tasks"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "task-future", "title": "Future original task",
                "status": "future-status", "priority": "normal",
                "future_payload": "record-original-marker"
            }));
    }
    value
}

fn write_compatibility_data(app: &App, value: &serde_json::Value) -> Vec<u8> {
    let store = app.agenda_store().unwrap();
    std::fs::create_dir_all(store.dir()).unwrap();
    let bytes = format!(" \r\n{}\r\n", serde_json::to_string_pretty(value).unwrap()).into_bytes();
    std::fs::write(store.data_path(), &bytes).unwrap();
    bytes
}

fn compatibility_text(app: &mut App) -> String {
    let palette = crate::ui::theme::configured_palette(false);
    let mut list = DrawList::default();
    app.sched.layout = agenda::paint(
        &mut list,
        Rect::new(0.0, 0.0, 1400.0, 4000.0),
        &mut app.sched.view,
        None,
        &palette,
    );
    assert!(list.finish().is_ok());
    list.cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn open_dirty_compatibility_panel(app: &mut App) {
    write_compatibility_data(app, &compatibility_data(false));
    app.reload_schedule();
    app.agenda_open_in_place("task-known");
    app.sched.view.panel_docked = false;
    app.sched.view.write_mode = true;
    app.sched.view.quick.set_text("Preserved quick draft");
    let panel = app.sched.view.panel.as_mut().unwrap();
    panel
        .field_mut(panel::Field::Title)
        .unwrap()
        .set_text("Preserved unsaved title");
    panel.focus = Some(panel::Field::Title);
    panel.scroll = 87.0;
    app.focus = Focus::ScheduleForm;
    assert!(panel.dirty());
}

#[test]
fn future_file_load_is_read_only_with_original_records_and_unchanged_bytes() {
    let (mut app, _root) = test_app("compatibility-future-display");
    app.sched.view.quick.set_text("Preserved quick draft");
    app.focus = Focus::ScheduleQuick;
    let original = write_compatibility_data(&app, &compatibility_data(true));
    app.reload_schedule();
    assert!(app.sched.view.is_read_only());
    assert_ne!(app.focus, Focus::ScheduleQuick);
    assert_eq!(app.sched.view.data.as_ref().unwrap().tasks.len(), 2);
    assert_eq!(app.sched.view.unsupported_records.len(), 1);
    assert_eq!(
        app.sched.view.unsupported_records[0].raw["status"],
        "future-status"
    );
    assert_eq!(
        app.sched.view.compatibility_raw_document.as_ref().unwrap()["future_setting"],
        "whole-file-original-marker"
    );
    app.submit_quick_add();
    assert_eq!(app.sched.view.quick.text(), "Preserved quick draft");
    assert!(app.sched.view.panel.is_none());
    layout(&mut app);
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::CompatibilityDetails)
            .unwrap(),
    );
    app.on_schedule_click(x, y);
    assert!(app.sched.view.compatibility_details);
    let text = compatibility_text(&mut app);
    assert!(text.contains("Future original task"));
    assert!(text.contains("future-status"));
    assert!(text.contains("record-original-marker"));
    assert!(text.contains("whole-file-original-marker"));
    app.agenda_open_in_place("task-known");
    let (title, raw) = app.sched.view.compatibility_record.as_ref().unwrap();
    assert_eq!(title, "Known original task");
    assert_eq!(raw["id"], "task-known");
    assert_eq!(raw["status"], "todo");
    assert_eq!(
        std::fs::read(app.agenda_store().unwrap().data_path()).unwrap(),
        original
    );
    drop(app);
}

#[test]
fn compatible_reload_clears_read_only_projection_and_old_error() {
    let (mut app, _root) = test_app("compatibility-recovery");
    write_compatibility_data(&app, &compatibility_data(true));
    app.reload_schedule();
    app.sched.view.error = "An earlier action failed".into();
    app.sched.view.compatibility_details = true;
    app.agenda_open_in_place("task-known");
    assert!(app.sched.view.compatibility_record.is_some());
    let original = write_compatibility_data(&app, &compatibility_data(false));
    app.reload_schedule();
    assert!(!app.sched.view.is_read_only());
    assert!(app.sched.view.error.is_empty());
    assert!(app.sched.view.unsupported_records.is_empty());
    assert!(app.sched.view.compatibility_raw_document.is_none());
    assert!(app.sched.view.compatibility_record.is_none());
    assert!(!app.sched.view.compatibility_details);
    assert_eq!(app.sched.view.data.as_ref().unwrap().tasks.len(), 2);
    app.agenda_new(Kind::Task, None, None);
    assert!(app.sched.view.panel.as_ref().unwrap().is_new());
    assert_eq!(
        std::fs::read(app.agenda_store().unwrap().data_path()).unwrap(),
        original
    );
    drop(app);
}

#[test]
fn corrupt_reload_discards_stale_supported_and_raw_data() {
    let (mut app, _root) = test_app("compatibility-corrupt-reload");
    write_compatibility_data(&app, &compatibility_data(true));
    app.reload_schedule();
    app.agenda_open_in_place("task-known");
    assert!(app.sched.view.data.is_some());
    assert!(app.sched.view.compatibility_record.is_some());
    let path = app.agenda_store().unwrap().data_path();
    let corrupt = b"{\"version\":2,\"tasks\":";
    std::fs::write(&path, corrupt).unwrap();
    app.reload_schedule();
    assert!(app.sched.view.data.is_none());
    assert!(!app.sched.view.error.is_empty());
    assert!(app.sched.view.unsupported_records.is_empty());
    assert!(app.sched.view.compatibility_raw_document.is_none());
    assert!(app.sched.view.compatibility_record.is_none());
    assert!(!app.sched.view.compatibility_details);
    assert!(app.sched.view.drag.is_none());
    assert!(app.sched.view.plan.is_none());
    assert!(app.sched.inspector_layout.entries.is_empty());
    assert_eq!(std::fs::read(path).unwrap(), corrupt);
    drop(app);
}

#[test]
fn external_future_replacement_blocks_stale_open_and_new_without_losing_drafts() {
    for hit in [
        agenda::Hit::Open("task-other".into()),
        agenda::Hit::New(Kind::Task),
    ] {
        let tag = if matches!(&hit, agenda::Hit::Open(_)) {
            "open"
        } else {
            "new"
        };
        let (mut app, _root) = test_app(&format!("compatibility-stale-{tag}"));
        open_dirty_compatibility_panel(&mut app);
        assert!(!app.sched.view.is_read_only());
        // Keep the last compatible frame's action while the file is replaced externally.
        let control = Rect::new(20.0, 20.0, 120.0, 60.0);
        app.sched.layout.entries.push((control, hit));
        let original = write_compatibility_data(&app, &compatibility_data(true));
        let (x, y) = center(control);
        app.on_schedule_click(x, y);
        assert!(
            app.sched.view.is_read_only(),
            "stale {tag} must reload compatibility"
        );
        let panel = app.sched.view.panel.as_ref().unwrap();
        assert_eq!(panel.record_id(), Some("task-known"));
        assert!(panel.dirty());
        assert_eq!(
            panel.field(panel::Field::Title).unwrap().text(),
            "Preserved unsaved title"
        );
        assert_eq!(app.sched.view.quick.text(), "Preserved quick draft");
        assert_eq!(
            std::fs::read(app.agenda_store().unwrap().data_path()).unwrap(),
            original
        );
        let palette = crate::ui::theme::configured_palette(false);
        app.paint_schedule(Rect::new(0.0, 0.0, 1400.0, 900.0), &palette);
        assert_eq!(app.sched.view.panel.as_ref().unwrap().scroll, 87.0);
        assert_eq!(
            std::fs::read(app.agenda_store().unwrap().data_path()).unwrap(),
            original
        );
        drop(app);
    }
}

#[test]
fn read_only_ime_field_access_blocks_quick_and_form_but_keeps_query() {
    let (mut app, _root) = test_app("compatibility-ime-fields");
    open_dirty_compatibility_panel(&mut app);
    let original = write_compatibility_data(&app, &compatibility_data(true));
    app.reload_schedule();
    // A delayed native callback can still carry the old focus and field identity.
    app.sched.view.panel.as_mut().unwrap().focus = Some(panel::Field::Title);
    assert!(app
        .focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleQuick)
        .is_none());
    assert!(app
        .focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleForm)
        .is_none());
    app.focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleQuery)
        .unwrap()
        .set_text("Search remains editable");
    assert_eq!(app.sched.view.query.text(), "Search remains editable");
    assert_eq!(app.sched.view.quick.text(), "Preserved quick draft");
    assert_eq!(
        app.sched
            .view
            .panel
            .as_ref()
            .unwrap()
            .field(panel::Field::Title)
            .unwrap()
            .text(),
        "Preserved unsaved title"
    );
    assert_eq!(
        std::fs::read(app.agenda_store().unwrap().data_path()).unwrap(),
        original
    );
    write_compatibility_data(&app, &compatibility_data(false));
    app.reload_schedule();
    assert!(app
        .focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleQuick)
        .is_some());
    assert!(app
        .focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleForm)
        .is_some());
    assert!(app
        .focused_field_for_target_mut(TextTarget::Focused, Focus::ScheduleQuery)
        .is_some());
    drop(app);
}

#[test]
fn control_bar_default_and_manual_placement_survive_record_switches() {
    let (mut app, _root) = test_app("control-placement");
    let store = app.agenda_store().unwrap();
    let ((first, second), _) = store
        .mutate(Source::User, |ed| {
            Ok((
                ed.create_task(TaskDraft {
                    title: "第一项".into(),
                    ..Default::default()
                })?,
                ed.create_task(TaskDraft {
                    title: "第二项".into(),
                    ..Default::default()
                })?,
            ))
        })
        .unwrap();
    let descriptor = mochi_core::app_settings::descriptors()
        .iter()
        .find(|descriptor| descriptor.key == "schedule.panelPlacement")
        .unwrap();
    app.app_settings.write(
        descriptor,
        &mochi_core::app_settings::SettingValue::Text("sidebar".into()),
    );
    app.apply_setting_side_effects(&descriptor.key);
    assert!(app.agenda_open(&first));
    assert!(app.sched.view.panel_docked);
    app.agenda_toggle_panel_docked();
    assert!(!app.sched.view.panel_docked);
    app.agenda_open_in_place(&second);
    assert!(!app.sched.view.panel_docked);
    assert!(app.agenda_open(&first));
    assert!(!app.sched.view.panel_docked);

    app.app_settings.write(
        descriptor,
        &mochi_core::app_settings::SettingValue::Text("inline".into()),
    );
    app.apply_setting_side_effects(&descriptor.key);
    app.sched.view.panel = None;
    app.state.ai_panel_open = true;
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    let chrome = app.build_chrome();
    let rect = chrome
        .toolbar_button_rect(&app.state, RightPanel::AgendaInspector)
        .unwrap();
    let (x, y) = center(rect);
    app.on_click(x, y);
    assert_eq!(app.sched.view.panel_placement_override, Some(true));
    app.agenda_open_in_place(&second);
    assert!(app.sched.view.panel_docked);
    assert_eq!(
        app.sched.view.panel.as_ref().unwrap().record_id(),
        Some(second.as_str())
    );
}

#[test]
fn docked_control_bar_hides_off_schedule_and_restores_its_draft_on_return() {
    let (mut app, _root) = test_app("docked-controls");
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.agenda_new(Kind::Task, None, None);
    let pn = app.sched.view.panel.as_mut().unwrap();
    pn.field_mut(panel::Field::Title)
        .unwrap()
        .set_text("尚未保存的草稿");
    pn.error = "保留这条输入提示".into();
    app.agenda_focus_field(panel::Field::Note);
    app.paint(HWND::default()).unwrap();
    let dock = app
        .sched
        .inspector_layout
        .rect_of(&agenda::Hit::Panel(panel::Hit::ToggleDocked))
        .unwrap();
    let (x, y) = center(dock);
    app.on_click(x, y);
    assert!(app.sched.view.panel_docked);
    assert_eq!(app.state.right_panel, RightPanel::AgendaInspector);
    assert_eq!(app.focus, Focus::ScheduleForm);
    app.paint(HWND::default()).unwrap();
    assert!(app.sched.layout.panel_rect.is_empty());
    let pn = app.sched.view.panel.as_ref().unwrap();
    assert_eq!(
        pn.field(panel::Field::Title).unwrap().text(),
        "尚未保存的草稿"
    );
    assert_eq!(pn.error, "保留这条输入提示");
    assert_eq!(pn.focus, Some(panel::Field::Note));

    app.state.view = WorkspaceView::Home;
    app.paint(HWND::default()).unwrap();
    assert!(app.sched.inspector_layout.panel_rect.is_empty());
    assert!(!app.state.agenda_panel_docked);
    assert!(app.state.right_sidebar_visible());
    assert_ne!(app.focus, Focus::ScheduleForm);
    assert!(!app.panels.today_layout.viewport.is_empty());
    let pn = app.sched.view.panel.as_ref().unwrap();
    assert_eq!(
        pn.field(panel::Field::Title).unwrap().text(),
        "尚未保存的草稿"
    );
    assert_eq!(pn.error, "保留这条输入提示");
    assert_eq!(pn.focus, None);

    app.state.view = WorkspaceView::Schedule;
    app.paint(HWND::default()).unwrap();
    let field = app
        .sched
        .inspector_layout
        .field(panel::Field::Title)
        .unwrap();
    let (x, y) = center(field);
    app.on_mouse_move(x, y);
    assert_eq!(
        app.cursor_for(x, y),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
    );
    app.on_click(x, y);
    assert_eq!(app.focus, Focus::ScheduleForm);
    app.agenda_focus_field(panel::Field::Title);
    assert!(app.on_char('文'));
    app.on_ime_start();
    app.on_ime_composition("本", 1);
    app.on_ime_commit("本");
    assert_eq!(
        app.sched
            .view
            .panel
            .as_ref()
            .unwrap()
            .field(panel::Field::Title)
            .unwrap()
            .text(),
        "文本"
    );
    app.paint(HWND::default()).unwrap();
    let back = app
        .sched
        .inspector_layout
        .rect_of(&agenda::Hit::Panel(panel::Hit::ToggleDocked))
        .unwrap();
    let (x, y) = center(back);
    app.on_click(x, y);
    assert!(!app.sched.view.panel_docked);
    assert_eq!(app.state.view, WorkspaceView::Schedule);
    app.paint(HWND::default()).unwrap();
    assert!(app.agenda_read_popup_active());
    assert!(!app.sched.inspector_layout.panel_rect.is_empty());
    assert!(app.sched.layout.panel_rect.is_empty());
    assert_eq!(
        app.sched
            .view
            .panel
            .as_ref()
            .unwrap()
            .field(panel::Field::Title)
            .unwrap()
            .text(),
        "文本"
    );
    assert_eq!(app.focus, Focus::ScheduleForm);
}

#[test]
fn clicking_a_schedule_field_adopts_focus_for_characters_and_ime() {
    let (mut app, _root) = test_app("field-focus");
    app.agenda_new(Kind::Wish, None, None);
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();

    assert!(app.agenda_read_popup_frontmost());
    let rect = app
        .sched
        .inspector_layout
        .field(panel::Field::Note)
        .unwrap();
    let (x, y) = center(rect);
    app.on_click(x, y);
    assert_eq!(app.focus, Focus::ScheduleForm);
    assert_eq!(
        app.sched.view.panel.as_ref().and_then(|panel| panel.focus),
        Some(panel::Field::Note)
    );
    assert!(app.on_schedule_pointer_up());
    assert!(!app.on_schedule_pointer_up());

    app.on_key_down(HWND::default(), b'X' as u16, false, false, false);
    assert!(app.on_char('x'));
    app.on_ime_start();
    app.on_ime_composition("拼", 3);
    app.on_ime_commit("拼音");
    assert_eq!(
        app.sched
            .view
            .panel
            .as_ref()
            .and_then(|panel| panel.field(panel::Field::Note))
            .unwrap()
            .text(),
        "x拼音"
    );

    drop(app);
}

#[test]
fn dismissing_wiki_suggestion_does_not_restore_stale_focus_over_schedule_click() {
    let (mut app, root) = test_app("wiki-field-focus");
    let path = root.join("wiki-focus.md");
    let source = "[[unindexed-schedule-target";
    std::fs::write(&path, source).unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.editor_engaged = true;
    app.focus = Focus::Main;
    app.shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(source.len(), false);
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    assert!(app.wiki_suggestions.suggestion.is_some());
    // Capture Main as the overlay's parent before navigating to the form.
    app.sync_input_scopes();

    // Keep the click outside the overlay so it dismisses and continues to
    // the schedule form, matching a user clicking through the stale scope.
    app.wiki_suggestions.suggestion.as_mut().unwrap().menu.rect = Rect::new(0.0, 0.0, 1.0, 1.0);
    app.state.view = WorkspaceView::Schedule;
    app.reload_schedule();
    app.agenda_new(Kind::Wish, None, None);
    paint_schedule_layout(&mut app);

    assert!(app.agenda_read_popup_active());
    let rect = app
        .sched
        .inspector_layout
        .field(panel::Field::Note)
        .unwrap();
    let (x, y) = center(rect);
    app.on_click(x, y);
    assert!(app.wiki_suggestions.suggestion.is_none());
    app.sync_input_scopes(); // The next paint reconciles the retired overlay scope.
    assert_eq!(app.focus, Focus::ScheduleForm);
    assert_eq!(
        app.sched.view.panel.as_ref().and_then(|panel| panel.focus),
        Some(panel::Field::Note)
    );

    app.on_key_down(HWND::default(), b'X' as u16, false, false, false);
    assert!(app.on_char('x'));
    assert_eq!(
        app.sched
            .view
            .panel
            .as_ref()
            .and_then(|panel| panel.field(panel::Field::Note))
            .unwrap()
            .text(),
        "x"
    );

    drop(app);
}

#[test]
fn dragging_a_block_moves_it_on_disk_and_undo_restores_it() {
    let (mut app, _root) = test_app("drag");
    let date = at::add_days(at::today(), 1);
    let start = date.and_hms_opt(10, 0, 0).unwrap();
    let id = app
        .agenda_mutate(None, |ed| {
            ed.create_entry(EntryDraft {
                title: "拖拽验证".into(),
                start: at::stamp(start),
                end: at::stamp(start + chrono::Duration::hours(1)),
                ..Default::default()
            })
        })
        .unwrap();
    app.sched.view.goto_day(date);
    app.sched.view.scroll = 8.0 * agenda::day::HOUR_H;
    layout(&mut app);
    let block = app
        .sched
        .layout
        .rect_of(&agenda::Hit::Slot(id.clone()))
        .unwrap();
    let (x, _) = center(block);
    let y = block.top + 12.0;
    app.on_schedule_click(x, y);
    assert!(app.sched.view.drag.is_some());
    app.schedule_drag_to(x, y + agenda::day::HOUR_H);
    app.finish_schedule_drag();
    let store = app.agenda_store().unwrap();
    let moved = store.load().unwrap().entry(&id).unwrap().start.clone();
    assert_eq!(
        at::parse_stamp(&moved),
        Some(start + chrono::Duration::hours(1))
    );
    app.schedule_undo();
    let restored = store.load().unwrap().entry(&id).unwrap().start.clone();
    assert_eq!(at::parse_stamp(&restored), Some(start));
    drop(app);
}

#[test]
fn resizing_a_short_block_uses_its_real_end_beyond_the_minimum_card_height() {
    let (mut app, _root) = test_app("short-resize");
    let date = at::add_days(at::today(), 1);
    let start = date.and_hms_opt(9, 0, 0).unwrap();
    let id = app
        .agenda_mutate(None, |ed| {
            ed.create_entry(EntryDraft {
                title: "短日程".into(),
                start: at::stamp(start),
                end: at::stamp(start + chrono::Duration::minutes(15)),
                ..Default::default()
            })
        })
        .unwrap();
    app.sched.view.goto_day(date);
    app.sched.view.scroll = 8.0 * agenda::day::HOUR_H;
    layout(&mut app);
    let handle = app
        .sched
        .layout
        .rect_of(&agenda::Hit::SlotResize(id.clone()))
        .unwrap();
    let geo = app.sched.layout.geo.clone().unwrap();
    let (x, y) = center(handle);
    assert!(geo.minute_at(y) > 9 * 60 + 15);
    app.on_schedule_click(x, y);
    assert!(matches!(
        app.sched.view.drag.as_ref().map(|drag| &drag.kind),
        Some(agenda::DragKind::Resize { .. })
    ));
    app.schedule_drag_to(x, y + geo.hour_h / 4.0);
    app.finish_schedule_drag();
    let data = app.agenda_store().unwrap().load().unwrap();
    let entry = data.entry(&id).unwrap();
    assert_eq!(at::parse_stamp(&entry.start), Some(start));
    assert_eq!(
        at::parse_stamp(&entry.end),
        Some(start + chrono::Duration::minutes(30))
    );
}

#[test]
fn dragging_a_late_short_block_from_below_midnight_keeps_its_real_start() {
    let (mut app, _root) = test_app("late-short-move");
    let date = at::add_days(at::today(), 1);
    let start = date.and_hms_opt(23, 45, 0).unwrap();
    let end = start + chrono::Duration::minutes(15);
    let id = app
        .agenda_mutate(None, |ed| {
            ed.create_entry(EntryDraft {
                title: "午夜前短日程".into(),
                start: at::stamp(start),
                end: at::stamp(end),
                ..Default::default()
            })
        })
        .unwrap();
    app.sched.view.goto_day(date);
    layout(&mut app);
    app.sched.view.scroll = app.sched.layout.max_scroll();
    layout(&mut app);
    let geo = app.sched.layout.geo.clone().unwrap();
    let card = app
        .sched
        .layout
        .rect_of(&agenda::Hit::Slot(id.clone()))
        .unwrap();
    assert!((card.top - geo.y_of(23 * 60 + 45) - 1.0).abs() < 0.01);
    let x = (card.left + card.right) / 2.0;
    let y = geo.y_of(24 * 60 + 10);
    assert_eq!(
        app.sched.layout.hit(x, y),
        Some(agenda::Hit::Slot(id.clone()))
    );
    app.on_schedule_click(x, y);
    let drag = app.sched.view.drag.as_ref().unwrap();
    assert_eq!((drag.start, drag.end), (23 * 60 + 45, 24 * 60));
    assert!(drag.grab_min > 15);
    app.schedule_drag_to(x, y - geo.hour_h / 4.0);
    app.finish_schedule_drag();
    let data = app.agenda_store().unwrap().load().unwrap();
    let entry = data.entry(&id).unwrap();
    assert_eq!(
        at::parse_stamp(&entry.start),
        Some(start - chrono::Duration::minutes(15))
    );
    assert_eq!(
        at::parse_stamp(&entry.end),
        Some(end - chrono::Duration::minutes(15))
    );
}

#[test]
fn resizing_a_late_short_block_from_below_midnight_keeps_the_grab_offset() {
    let (mut app, _root) = test_app("late-short-resize");
    let date = at::add_days(at::today(), 1);
    let start = date.and_hms_opt(23, 30, 0).unwrap();
    let end = start + chrono::Duration::minutes(30);
    let id = app
        .agenda_mutate(None, |ed| {
            ed.create_entry(EntryDraft {
                title: "午夜前调整时长".into(),
                start: at::stamp(start),
                end: at::stamp(end),
                ..Default::default()
            })
        })
        .unwrap();
    app.sched.view.goto_day(date);
    layout(&mut app);
    app.sched.view.scroll = app.sched.layout.max_scroll();
    layout(&mut app);
    let geo = app.sched.layout.geo.clone().unwrap();
    let handle = app
        .sched
        .layout
        .rect_of(&agenda::Hit::SlotResize(id.clone()))
        .unwrap();
    let (x, y) = center(handle);
    assert!(geo.pointer_minute(y) > 24 * 60 + 15);
    app.on_schedule_click(x, y);
    assert!(app.sched.view.drag.as_ref().unwrap().grab_min > 15);
    app.schedule_drag_to(x, y - geo.hour_h / 4.0);
    app.finish_schedule_drag();
    let data = app.agenda_store().unwrap().load().unwrap();
    let entry = data.entry(&id).unwrap();
    assert_eq!(at::parse_stamp(&entry.start), Some(start));
    assert_eq!(
        at::parse_stamp(&entry.end),
        Some(end - chrono::Duration::minutes(15))
    );
}

#[test]
fn dragging_a_todo_into_the_timeline_only_adds_a_block() {
    let (mut app, _root) = test_app("todo-drag");
    let today = at::today();
    let task = app
        .agenda_mutate(None, |ed| {
            ed.create_task(TaskDraft {
                title: "数学作业".into(),
                due: Some(at::date_key(today)),
                estimate_minutes: Some(60),
                ..Default::default()
            })
        })
        .unwrap();
    app.sched.view.scroll = 8.0 * agenda::day::HOUR_H;
    layout(&mut app);
    let card = app
        .sched
        .layout
        .rect_of(&agenda::Hit::Todo(task.clone()))
        .unwrap();
    let geo = app.sched.layout.geo.clone().unwrap();
    let (x, y) = center(card);
    app.on_schedule_click(x, y);
    let target_x = (geo.days[0].1 + geo.days[0].2) / 2.0;
    app.schedule_drag_to(target_x, geo.y_of(15 * 60));
    app.finish_schedule_drag();
    let data = app.agenda_store().unwrap().load().unwrap();
    let blocks = mochi_core::agenda::query::task_blocks(&data, &task);
    assert_eq!(blocks.len(), 1);
    let t = data.task(&task).unwrap();
    assert_eq!(t.status, TaskStatus::Todo, "排时间不改任务状态");
    assert_eq!(
        t.due.as_deref(),
        Some(at::date_key(today).as_str()),
        "排时间不改截止"
    );
    drop(app);
}

#[test]
fn completing_a_task_asks_about_future_blocks_and_keeps_them_by_default() {
    let (mut app, _root) = test_app("complete");
    let tomorrow = at::add_days(at::today(), 1);
    let s = tomorrow.and_hms_opt(19, 0, 0).unwrap();
    let task = app
        .agenda_mutate(None, |ed| {
            let t = ed.create_task(TaskDraft {
                title: "数学作业".into(),
                ..Default::default()
            })?;
            ed.schedule_task(
                &t,
                &at::stamp(s),
                &at::stamp(s + chrono::Duration::hours(1)),
            )?;
            Ok(t)
        })
        .unwrap();
    app.agenda_toggle_task(&task);
    let prompt = app
        .sched
        .view
        .panel
        .as_ref()
        .and_then(|p| p.prompt.clone())
        .expect("应该询问");
    assert_eq!(prompt.entry_ids.len(), 1);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert_eq!(
        data.entry(&prompt.entry_ids[0]).unwrap().status,
        EntryStatus::Planned,
        "默认保留"
    );
    app.agenda_panel_hit(panel::Hit::CancelFuture, 0.0, 0.0);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert_eq!(
        data.entry(&prompt.entry_ids[0]).unwrap().status,
        EntryStatus::Cancelled
    );
    // 重新打开任务不会恢复已取消的块。
    app.agenda_toggle_task(&task);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert!(data.task(&task).unwrap().status.is_open());
    assert_eq!(
        data.entry(&prompt.entry_ids[0]).unwrap().status,
        EntryStatus::Cancelled
    );
    drop(app);
}

#[test]
fn confirming_a_block_does_not_complete_its_task() {
    let (mut app, _root) = test_app("confirm");
    let s = at::now() - chrono::Duration::hours(3);
    let (task, entry) = app
        .agenda_mutate(None, |ed| {
            let t = ed.create_task(TaskDraft {
                title: "写报告".into(),
                ..Default::default()
            })?;
            let e = ed.schedule_task(
                &t,
                &at::stamp(s),
                &at::stamp(s + chrono::Duration::hours(1)),
            )?;
            Ok((t, e))
        })
        .unwrap();
    app.agenda_confirm(&entry, EntryStatus::Done);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert_eq!(data.entry(&entry).unwrap().status, EntryStatus::Done);
    assert!(data.task(&task).unwrap().status.is_open());
    app.agenda_complete_block_and_task(&entry);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert_eq!(data.task(&task).unwrap().status, TaskStatus::Done);
    drop(app);
}

#[test]
fn deleting_a_task_keeps_its_blocks_and_asks_about_future_ones() {
    let (mut app, _root) = test_app("delete");
    let s = at::add_days(at::today(), 2).and_hms_opt(9, 0, 0).unwrap();
    let (task, entry) = app
        .agenda_mutate(None, |ed| {
            let t = ed.create_task(TaskDraft {
                title: "旧任务".into(),
                ..Default::default()
            })?;
            let e = ed.schedule_task(
                &t,
                &at::stamp(s),
                &at::stamp(s + chrono::Duration::hours(1)),
            )?;
            Ok((t, e))
        })
        .unwrap();
    app.agenda_delete(&task);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert!(
        data.task(&task).unwrap().deleted_at.is_some(),
        "删除保留可追溯记录"
    );
    assert_eq!(data.entry(&entry).unwrap().status, EntryStatus::Planned);
    assert!(data.entry_task_deleted(data.entry(&entry).unwrap()));
    assert!(app
        .sched
        .view
        .panel
        .as_ref()
        .and_then(|p| p.prompt.as_ref())
        .is_some());
    app.agenda_panel_hit(panel::Hit::KeepFuture, 0.0, 0.0);
    let data = app.agenda_store().unwrap().load().unwrap();
    assert_eq!(data.entry(&entry).unwrap().status, EntryStatus::Planned);
    drop(app);
}

#[test]
fn quick_add_understands_entries_and_tasks() {
    let (mut app, _root) = test_app("quick");
    app.sched.view.quick.set_text("明天 9 点 写周报 1h #工作");
    app.submit_quick_add();
    app.sched.view.quick.set_text("任务：读完第三章 周五");
    app.submit_quick_add();
    let data = app.agenda_store().unwrap().load().unwrap();
    let entry = data
        .entries
        .iter()
        .find(|e| e.title == "写周报")
        .expect("日程");
    let tomorrow = at::add_days(at::today(), 1);
    assert_eq!(entry.start, format!("{}T09:00", at::date_key(tomorrow)));
    assert_eq!(entry.end, format!("{}T10:00", at::date_key(tomorrow)));
    let task = data
        .tasks
        .iter()
        .find(|t| t.title == "读完第三章")
        .expect("任务");
    assert!(task.due.is_some());
    assert!(app.sched.view.quick.is_empty());
    drop(app);
}

#[test]
fn failed_undo_reports_the_conflict_without_overwriting() {
    let (mut app, _root) = test_app("undo-conflict");
    let id = app
        .agenda_mutate(None, |ed| {
            ed.create_wish(WishDraft {
                title: "最初标题".into(),
                ..Default::default()
            })
        })
        .unwrap();
    let store = app.agenda_store().unwrap();
    store
        .mutate(Source::Ai, |ed| {
            let mut patch = serde_json::Map::new();
            patch.insert("title".into(), serde_json::json!("外部修改"));
            ed.update(&id, &patch)
        })
        .unwrap();
    app.schedule_undo();
    assert!(!app.sched.view.error.is_empty());
    assert_eq!(store.load().unwrap().wish(&id).unwrap().title, "外部修改");
    drop(app);
}

#[test]
fn panel_edits_save_only_changed_fields() {
    let (mut app, _root) = test_app("panel");
    let (homework, _) = seed_agenda(&app.agenda_store().unwrap()).unwrap();
    app.reload_schedule();
    app.agenda_open_in_place(&homework);
    {
        let pn = app.sched.view.panel.as_mut().unwrap();
        pn.field_mut(panel::Field::Title)
            .unwrap()
            .set_text("数学作业：第三、四章");
    }
    app.agenda_commit_panel();
    let data = app.agenda_store().unwrap().load().unwrap();
    let t = data.task(&homework).unwrap();
    assert_eq!(t.title, "数学作业：第三、四章");
    assert_eq!(t.estimate_minutes, Some(120));
    assert!(!app.sched.view.panel.as_ref().unwrap().dirty());
    drop(app);
}

#[test]
fn weekly_plan_creates_on_selected_day_and_confirms_only_one_occurrence() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    let root = settings.file_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(root.join(".mochi")).unwrap();
    let mut app = App::with_settings(settings).unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.state.view = WorkspaceView::Schedule;
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.reload_schedule();
    let selected = at::add_days(at::week_start(at::today()), 16);
    app.sched.view.set_view(View::WeekPlan);
    app.sched.view.select_week_day(selected);
    layout(&mut app);
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::WeekNew(selected))
            .unwrap(),
    );
    app.on_schedule_click(x, y);
    let pn = app.sched.view.panel.as_mut().unwrap();
    pn.field_mut(panel::Field::Title)
        .unwrap()
        .set_text("周计划新建验证");
    let (x, y) = center(read_popup_control(&mut app, panel::Hit::Create));
    app.on_click(x, y);
    let store = app.agenda_store().unwrap();
    let data = store.load().unwrap();
    let entry = data
        .entries
        .iter()
        .find(|entry| entry.title == "周计划新建验证")
        .unwrap();
    assert_eq!(at::parse_stamp(&entry.start).unwrap().date(), selected);
    assert_eq!(app.sched.view.view, View::WeekPlan);
    app.sched.view.panel = None;
    app.sched.view.quick.set_text("15点阅读 30min");
    app.submit_quick_add();
    let data = store.load().unwrap();
    let entry = data
        .entries
        .iter()
        .find(|entry| entry.title == "阅读")
        .unwrap();
    assert_eq!(entry.start, format!("{}T15:00", at::date_key(selected)));
    assert_eq!(entry.end, format!("{}T15:30", at::date_key(selected)));
    assert_eq!(app.sched.view.view, View::WeekPlan);

    app.sched.view.quick.set_text("待办：整理笔记");
    app.submit_quick_add();
    let data = store.load().unwrap();
    let task = data
        .tasks
        .iter()
        .find(|task| task.title == "整理笔记")
        .unwrap();
    assert_eq!(task.planned_for, Some(at::date_key(selected)));
    assert_eq!(task.due, None, "选中的计划日期不应变成截止日期");

    let routine = app
        .agenda_mutate(None, |ed| {
            ed.create_routine(RoutineDraft {
                title: "每日阅读".into(),
                rule: "FREQ=DAILY".into(),
                start_date: Some(at::date_key(selected)),
                time: Some("19:00".into()),
                duration_minutes: Some(30),
                ..Default::default()
            })
        })
        .unwrap();
    let key = format!("{routine}@{}", at::date_key(selected));
    layout(&mut app);
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::Open(key.clone()))
            .unwrap(),
    );
    app.on_schedule_click(x, y);
    assert_eq!(app.sched.view.view, View::WeekPlan);
    assert_eq!(
        app.sched.view.panel.as_ref().unwrap().record_id(),
        Some(key.as_str())
    );
    app.sched.view.panel = None;
    layout(&mut app);
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::Confirm(key.clone(), EntryStatus::Done))
            .unwrap(),
    );
    app.on_schedule_click(x, y);
    let data = store.load().unwrap();
    assert_eq!(
        mochi_core::agenda::query::slot_by_key(&data, &key, app.sched.view.now)
            .unwrap()
            .status,
        EntryStatus::Done
    );
    let next_key = format!("{routine}@{}", at::date_key(at::add_days(selected, 1)));
    assert_eq!(
        mochi_core::agenda::query::slot_by_key(&data, &next_key, app.sched.view.now)
            .unwrap()
            .status,
        EntryStatus::Planned
    );
    assert_eq!(app.sched.view.view, View::WeekPlan);
    app.sched.view.panel = None;
    app.schedule_key(0x27, false);
    assert_eq!(app.sched.view.date, at::add_days(selected, 7));
    app.schedule_key(0x54, false);
    assert_eq!(app.sched.view.date, app.sched.view.today());
    assert_eq!(app.sched.view.view, View::WeekPlan);
    drop(app);
}

#[test]
fn goal_and_vision_pages_manage_completion_without_completing_children() {
    use mochi_core::agenda::{GoalStatus, WishStatus};
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    let root = settings.file_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(root.join(".mochi")).unwrap();
    let mut app = App::with_settings(settings).unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.state.view = WorkspaceView::Schedule;
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    let store = app.agenda_store().unwrap();
    let ((wish, goal, task), _) = store
        .mutate(Source::User, |ed| {
            let wish = ed.create_wish(WishDraft {
                title: "成为独立开发者".into(),
                ..Default::default()
            })?;
            let goal = ed.create_goal(GoalDraft {
                title: "掌握算法".into(),
                wish_id: Some(wish.clone()),
                ..Default::default()
            })?;
            let task = ed.create_task(TaskDraft {
                title: "练习哈希表".into(),
                goal_id: Some(goal.clone()),
                ..Default::default()
            })?;
            Ok((wish, goal, task))
        })
        .unwrap();
    assert!(app.agenda_open(&wish));
    assert_eq!(app.sched.view.view, View::Wishes);
    let (x, y) = center(read_popup_control(&mut app, panel::Hit::Close));
    app.on_click(x, y);
    assert!(app.sched.view.panel.is_none());
    app.paint(HWND::default()).unwrap();
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::Open(goal.clone()))
            .unwrap(),
    );
    app.on_click(x, y);
    assert_eq!(app.sched.view.view, View::Wishes);
    assert_eq!(
        app.sched.view.panel.as_ref().unwrap().record_id(),
        Some(goal.as_str())
    );
    let (x, y) = center(read_popup_control(
        &mut app,
        panel::Hit::GoalStatus(GoalStatus::Achieved),
    ));
    app.on_click(x, y);
    let data = store.load().unwrap();
    assert_eq!(data.goal(&goal).unwrap().status, GoalStatus::Achieved);
    assert_eq!(data.task(&task).unwrap().status, TaskStatus::Todo);
    assert_eq!(data.wish(&wish).unwrap().status, WishStatus::Open);
    assert!(app.agenda_open(&goal));
    assert_eq!(app.sched.view.view, View::Goals);
    assert!(app.sched.view.completed_only);
    let (x, y) = center(read_popup_control(&mut app, panel::Hit::Close));
    app.on_click(x, y);
    assert!(app.sched.view.panel.is_none());
    app.paint(HWND::default()).unwrap();
    let (x, y) = center(
        app.sched
            .layout
            .rect_of(&agenda::Hit::SetCompletion(false))
            .unwrap(),
    );
    app.on_click(x, y);
    assert!(!app.sched.view.completed_only);
    assert!(app.schedule_undo());
    assert_eq!(
        store.load().unwrap().goal(&goal).unwrap().status,
        GoalStatus::Active
    );

    assert!(app.agenda_open(&wish));
    let (x, y) = center(read_popup_control(
        &mut app,
        panel::Hit::WishStatus(WishStatus::Realized),
    ));
    app.on_click(x, y);
    assert_eq!(
        store.load().unwrap().goal(&goal).unwrap().status,
        GoalStatus::Active
    );
    assert!(app.agenda_open(&wish));
    assert!(app.sched.view.completed_only);
    app.sched.view.quick.set_text("明年成为更好的开发者");
    app.submit_quick_add();
    assert_eq!(app.sched.view.view, View::Wishes);
    assert!(!app.sched.view.completed_only);
    let saved = store.load().unwrap();
    assert!(saved
        .wishes
        .iter()
        .any(|wish| wish.title == "明年成为更好的开发者"));
    assert_eq!(saved.tasks.len(), 1);
    drop(app);
}
