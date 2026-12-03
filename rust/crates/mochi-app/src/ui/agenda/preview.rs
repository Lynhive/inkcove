//! 基于内存数据的隔离日程页面快照渲染。

use std::path::Path;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use mochi_core::agenda::{
    self as core, time as at, AgendaData, Clock, Editor, EntryDraft, EntryStatus, GoalDraft,
    GoalStatus, RoutineDraft, TaskDraft, TaskStatus, WishDraft, WishStatus,
};
use windows::core::Error;
use windows::Win32::Foundation::{E_FAIL, HWND};

use super::{day, panel, side, State, View};
use crate::gfx::Renderer;
use crate::ui::{draw::DrawList, layout::Rect, theme};

const SIDEBAR_WIDTH: f32 = 220.0;

/// Sample data is shared with agenda UI tests that need realistic goal and wish records.
pub(super) struct Fixture {
    pub data: AgendaData,
    pub active_goal_id: String,
    pub completed_goal_id: String,
    pub active_wish_id: String,
    pub completed_wish_id: String,
}

pub(super) fn fixture(now: NaiveDateTime) -> anyhow::Result<Fixture> {
    let today = now.date();
    let mut data = AgendaData::default();
    // The preview's `now` is local wall time. `Clock::fixed` appends `Z` to it,
    // which shifts parsed created dates into the next local day in UTC+ timezones.
    let clock = Clock {
        now,
        utc: at::stamp(now),
    };
    let mut editor = Editor::new(&mut data, clock);

    let growth = editor.create_wish(WishDraft {
        title: "成为能独立完成产品的开发者".into(),
        note: "持续积累扎实的工程能力，把想法做成真正有人使用的产品。".into(),
        tags: vec!["成长".into(), "长期".into()],
        ..Default::default()
    })?;
    let creativity = editor.create_wish(WishDraft {
        title: "建立稳定的个人创作方式".into(),
        note: "为自主创作留出固定时间，并完整记录每个项目的思考过程。".into(),
        tags: vec!["创作".into()],
        ..Default::default()
    })?;
    let movement = editor.create_wish(WishDraft {
        title: "养成长期运动的习惯".into(),
        note: "已经形成稳定节奏，接下来保持轻松、规律的训练。".into(),
        ..Default::default()
    })?;
    editor.set_wish_status(&movement, WishStatus::Realized)?;

    let algorithms = editor.create_goal(GoalDraft {
        title: "掌握常见算法与数据结构".into(),
        note: "能解释常见结构的取舍，并独立实现核心算法。重点练习复杂度分析、边界处理和测试。"
            .into(),
        criteria: vec![
            "独立实现排序、查找与图遍历算法".into(),
            "为常见数据结构补齐边界测试".into(),
        ],
        wish_id: Some(growth.clone()),
        start_date: Some(at::date_key(at::add_days(today, -42))),
        target_date: Some(at::date_key(at::add_days(today, 28))),
        ..Default::default()
    })?;
    let algorithm_criterion = editor
        .data
        .goal(&algorithms)
        .and_then(|goal| goal.criteria.first())
        .map(|criterion| criterion.id.clone())
        .expect("the algorithm goal has a completion criterion");
    editor.toggle_step(&algorithms, &algorithm_criterion)?;
    let reading = editor.create_goal(GoalDraft {
        title: "建立每周阅读节奏".into(),
        note: "每周稳定阅读技术书籍，并留下可以复用的摘要与例子。".into(),
        criteria: vec!["连续十周完成阅读记录".into()],
        wish_id: Some(growth.clone()),
        start_date: Some(at::date_key(at::add_days(today, -14))),
        target_date: Some(at::date_key(at::add_days(today, 70))),
        ..Default::default()
    })?;
    let portfolio = editor.create_goal(GoalDraft {
        title: "完成个人作品集".into(),
        note: "挑选最能代表能力的项目，说明背景、技术选择、遇到的问题和最终结果。".into(),
        criteria: vec![
            "整理三个有代表性的项目案例".into(),
            "发布一个可以直接访问的作品集页面".into(),
        ],
        wish_id: Some(creativity),
        start_date: Some(at::date_key(today)),
        target_date: Some(at::date_key(at::add_days(today, 60))),
        ..Default::default()
    })?;
    let movement_goal = editor.create_goal(GoalDraft {
        title: "连续十二周完成力量训练".into(),
        note: "按适合自己的节奏训练，逐步建立可以长期保持的习惯。".into(),
        criteria: vec!["每周完成两次训练".into()],
        wish_id: Some(movement.clone()),
        start_date: Some(at::date_key(at::add_days(today, -90))),
        target_date: Some(at::date_key(at::add_days(today, -6))),
        ..Default::default()
    })?;
    let movement_criterion = editor
        .data
        .goal(&movement_goal)
        .and_then(|goal| goal.criteria.first())
        .map(|criterion| criterion.id.clone())
        .expect("the movement goal has a completion criterion");
    editor.toggle_step(&movement_goal, &movement_criterion)?;

    let finished_algorithm_task = editor.create_task(TaskDraft {
        title: "实现 LRU 缓存并补齐边界测试".into(),
        note: "用哈希表保存索引、用双向链表维护最近使用顺序；确认容量为一、覆盖已有键和淘汰最久未使用项时行为正确。".into(),
        goal_id: Some(algorithms.clone()),
        estimate_minutes: Some(120),
        ..Default::default()
    })?;
    editor.set_task_status(&finished_algorithm_task, TaskStatus::Done)?;
    editor.create_task(TaskDraft {
        title: "完成排序与二分查找练习".into(),
        note: "比较快速排序与归并排序的复杂度；为二分查找补上空数组、重复值和边界索引的测试。"
            .into(),
        goal_id: Some(algorithms.clone()),
        estimate_minutes: Some(90),
        due: Some(at::date_key(at::add_days(today, 4))),
        ..Default::default()
    })?;
    editor.create_task(TaskDraft {
        title: "整理本周读过的章节与可复用示例".into(),
        note: "选出最值得留下的两个例子，写清适用场景，并把代码整理成能再次运行的小片段。".into(),
        goal_id: Some(reading.clone()),
        estimate_minutes: Some(45),
        ..Default::default()
    })?;
    editor.create_task(TaskDraft {
        title: "整理三个有代表性的项目案例".into(),
        note:
            "每个案例都说明目标用户、方案取舍、关键实现和可以验证的结果；最后统一截图与项目链接。"
                .into(),
        goal_id: Some(portfolio.clone()),
        estimate_minutes: Some(150),
        ..Default::default()
    })?;
    let finished_movement_task = editor.create_task(TaskDraft {
        title: "完成阶段训练并记录感受".into(),
        note: "记录训练内容和恢复情况，确认计划可以轻松地继续保持。".into(),
        goal_id: Some(movement_goal.clone()),
        estimate_minutes: Some(60),
        ..Default::default()
    })?;
    editor.set_task_status(&finished_movement_task, TaskStatus::Done)?;
    editor.set_goal_status(
        &movement_goal,
        GoalStatus::Achieved,
        Some("连续十二周完成训练，已形成稳定节奏。"),
    )?;

    let algorithm_routine = editor.create_routine(RoutineDraft {
        title: "每周三次算法练习".into(),
        note: "每次完成一到两道题，先写出思路，再分析复杂度并补充边界测试。".into(),
        rule: "FREQ=WEEKLY;BYDAY=MO,WE,FR".into(),
        start_date: Some(at::date_key(at::add_days(today, -35))),
        time: Some("19:30".into()),
        duration_minutes: Some(45),
        goal_id: Some(algorithms.clone()),
        ..Default::default()
    })?;
    // Real completed and skipped occurrences make the recent history visible in the preview.
    for days_ago in (1..=14).rev() {
        let day = at::add_days(today, -days_ago);
        if !matches!(day.weekday().num_days_from_monday(), 0 | 2 | 4) {
            continue;
        }
        let key = format!("{}@{}", algorithm_routine, at::date_key(day));
        let status = if days_ago % 2 == 0 {
            EntryStatus::Done
        } else {
            EntryStatus::Skipped
        };
        editor.confirm(&key, status)?;
    }
    editor.create_routine(RoutineDraft {
        title: "睡前阅读二十分钟".into(),
        note: "读完一个小节后，用几句话总结观点，并记下一个想尝试的例子。".into(),
        rule: "FREQ=DAILY".into(),
        start_date: Some(at::date_key(at::add_days(today, -14))),
        time: Some("21:30".into()),
        duration_minutes: Some(20),
        goal_id: Some(reading),
        ..Default::default()
    })?;

    Ok(Fixture {
        data,
        active_goal_id: algorithms,
        completed_goal_id: movement_goal,
        active_wish_id: growth,
        completed_wish_id: movement,
    })
}

fn week_plan_fixture(now: NaiveDateTime) -> anyhow::Result<(AgendaData, String)> {
    let mut data = AgendaData::default();
    let clock = Clock {
        now,
        utc: at::stamp(now),
    };
    let monday = at::week_start(now.date());
    let day = |offset| at::add_days(monday, offset);
    let stamp = |date: NaiveDate, hour, minute| {
        at::stamp(
            date.and_time(NaiveTime::from_hms_opt(hour, minute, 0).expect("valid preview time")),
        )
    };
    let mut editor = Editor::new(&mut data, clock);

    let morning_review = editor.create_entry(EntryDraft {
        title: "晨间复盘：找回本周重点".into(),
        start: stamp(day(2), 8, 0),
        end: stamp(day(2), 8, 45),
        ..Default::default()
    })?;
    editor.set_entry_status(&morning_review, EntryStatus::Done, Some(38))?;
    editor.create_entry(EntryDraft {
        title: "周中产品同步".into(),
        start: stamp(day(2), 10, 30),
        end: stamp(day(2), 11, 15),
        location: "会议室 A · 线上同步".into(),
        ..Default::default()
    })?;
    for (date, title, start_hour, end_hour) in [
        (day(0), "设计评审与交互走查", 9, 10),
        (day(0), "整理服务边界与 API 草案", 13, 14),
        (day(1), "数据流方案讨论", 10, 11),
        (day(3), "访谈回顾与需求归纳", 14, 15),
        (day(4), "检查交付清单", 10, 11),
        (day(5), "社区技术分享", 15, 16),
    ] {
        let id = editor.create_entry(EntryDraft {
            title: title.into(),
            start: stamp(date, start_hour, 0),
            end: stamp(date, end_hour, 0),
            ..Default::default()
        })?;
        if date < now.date() {
            editor.set_entry_status(&id, EntryStatus::Done, None)?;
        }
    }

    editor.create_task(TaskDraft {
        title: "准备用户访谈提纲".into(),
        due: Some(at::date_key(day(3))),
        estimate_minutes: Some(45),
        ..Default::default()
    })?;
    editor.create_task(TaskDraft {
        title: "整理本周复盘结论".into(),
        due: Some(at::date_key(day(4))),
        estimate_minutes: Some(30),
        ..Default::default()
    })?;
    editor.create_task(TaskDraft {
        title: "为周末分享补齐示例代码".into(),
        due: Some(at::date_key(day(5))),
        estimate_minutes: Some(60),
        ..Default::default()
    })?;
    editor.create_routine(RoutineDraft {
        title: "算法练习 · 每周三次".into(),
        note: "先写思路，再分析复杂度并检查边界。".into(),
        rule: "FREQ=WEEKLY;BYDAY=MO,WE,FR".into(),
        start_date: Some(at::date_key(day(0))),
        time: Some("19:30".into()),
        duration_minutes: Some(45),
        ..Default::default()
    })?;

    Ok((data, morning_review))
}

fn density_fixture(now: NaiveDateTime) -> AgendaData {
    let today = at::date_key(now.date());
    let yesterday = at::date_key(at::add_days(now.date(), -1));
    AgendaData {
        tasks: vec![core::Task {
            id: "tsk-density-reading".into(),
            title: "阅读科技资讯".into(),
            ..Default::default()
        }],
        entries: vec![
            core::Entry {
                id: "ent-density-long".into(),
                title: "强网杯 CTF".into(),
                start: format!("{yesterday}T09:00"),
                end: format!("{today}T12:00"),
                status: EntryStatus::Done,
                ..Default::default()
            },
            core::Entry {
                id: "ent-density-reading".into(),
                title: "阅读科技资讯".into(),
                task_id: Some("tsk-density-reading".into()),
                start: format!("{today}T09:00"),
                end: format!("{today}T09:15"),
                ..Default::default()
            },
            core::Entry {
                id: "ent-density-followup".into(),
                title: "整理阅读笔记".into(),
                start: format!("{today}T09:30"),
                end: format!("{today}T09:45"),
                ..Default::default()
            },
            core::Entry {
                id: "ent-density-end-of-day".into(),
                title: "睡前记录".into(),
                start: format!("{today}T23:45"),
                end: format!("{}T00:00", at::date_key(at::add_days(now.date(), 1))),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

/// Render a full agenda page without constructing an App, Shell, or workspace.
pub fn snapshot(scenario: &str, output: &Path) -> windows::core::Result<()> {
    crate::ui::settings_values::reset();
    let wallpaper = if scenario.contains("wallpaper") {
        let path = std::env::var_os("MOCHI_AGENDA_PREVIEW_WALLPAPER")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                Error::new(
                    E_FAIL,
                    "MOCHI_AGENDA_PREVIEW_WALLPAPER must be an absolute image path",
                )
            })?;
        let size = crate::ui::imginfo::dimensions(&path)
            .ok_or_else(|| Error::new(E_FAIL, "agenda preview wallpaper could not be decoded"))?;
        crate::ui::settings_values::override_for_preview(&[(
            "background.imageOpacity",
            mochi_core::app_settings::SettingValue::Number(65.0),
        )]);
        Some((path, size))
    } else {
        None
    };
    let week_plan = scenario.starts_with("week-plan") || scenario.starts_with("agenda-week-plan");
    let daily_life = scenario.contains("daily-life");
    let density = scenario.contains("density");
    let now = if density {
        NaiveDate::from_ymd_opt(2026, 10, 9)
            .and_then(|date| date.and_hms_opt(12, 30, 0))
            .expect("valid fixed density preview time")
    } else if week_plan || daily_life {
        NaiveDate::from_ymd_opt(2026, 10, 7)
            .and_then(|date| date.and_hms_opt(9, 0, 0))
            .expect("valid fixed week-plan preview time")
    } else {
        at::now()
    };
    let (mut data, week_plan_detail_id, goal_wish_detail_ids) = if density {
        (density_fixture(now), None, None)
    } else if week_plan {
        if scenario.contains("empty") {
            (AgendaData::default(), None, None)
        } else {
            let (data, detail_id) =
                week_plan_fixture(now).map_err(|error| Error::new(E_FAIL, error.to_string()))?;
            (data, Some(detail_id), None)
        }
    } else {
        let fixture = fixture(now).map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        let detail_ids = (
            fixture.active_goal_id,
            fixture.completed_goal_id,
            fixture.active_wish_id,
            fixture.completed_wish_id,
        );
        (fixture.data, None, Some(detail_ids))
    };
    let daily_life_id = if daily_life {
        let mut editor = Editor::new(&mut data, Clock::fixed(now));
        let id = editor
            .create_entry(EntryDraft {
                title: "休息".into(),
                start: format!("{}T13:00", at::date_key(now.date())),
                end: format!("{}T13:30", at::date_key(now.date())),
                schedule_type: core::ScheduleType::DailyLife,
                ..Default::default()
            })
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        editor
            .create_routine(RoutineDraft {
                title: "睡觉".into(),
                start_date: Some(at::date_key(at::add_days(now.date(), -1))),
                time: Some("23:00".into()),
                duration_minutes: Some(480),
                rule: "FREQ=DAILY".into(),
                schedule_type: core::ScheduleType::DailyLife,
                ..Default::default()
            })
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        editor
            .create_entry(EntryDraft {
                title: "听播客".into(),
                start: format!("{}T17:00", at::date_key(now.date())),
                end: format!("{}T17:45", at::date_key(now.date())),
                schedule_type: core::ScheduleType::DailyLife,
                ..Default::default()
            })
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        Some(id)
    } else {
        None
    };
    let wishes = scenario.contains("wishes");
    let todos = scenario.starts_with("agenda-todos");
    let projects = scenario.starts_with("agenda-projects");
    if todos || projects {
        let mut editor = Editor::new(&mut data, Clock::fixed(now));
        for (name, note, color) in [
            ("产品开发", "让日程与知识库的协作更加顺手。", "#8B5CF6"),
            ("学习计划", "每周保持阅读、练习与复盘。", "#0891B2"),
            ("个人创作", "记录灵感，完成能分享的作品。", "#EA580C"),
        ] {
            let project = editor
                .create_project(core::ProjectDraft {
                    name: name.into(),
                    note: note.into(),
                    color: Some(color.into()),
                })
                .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
            let task = editor
                .create_task(TaskDraft {
                    title: format!("{name} · 整理本周进展"),
                    project_id: Some(project),
                    planned_for: Some(at::date_key(now.date())),
                    due: Some(at::date_key(at::add_days(now.date(), 2))),
                    ..Default::default()
                })
                .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
            editor
                .schedule_task(
                    &task,
                    &format!("{}T14:00", at::date_key(at::add_days(now.date(), 1))),
                    &format!("{}T15:00", at::date_key(at::add_days(now.date(), 1))),
                )
                .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        }
    }
    let month_view = scenario.starts_with("agenda-month");
    let day_view = scenario.starts_with("agenda-day");
    let completed = scenario.contains("completed");
    let narrow = scenario.contains("narrow");
    let dark = scenario.contains("dark");
    let (width, height) = if narrow {
        (900.0, 900.0)
    } else {
        (1520.0, 980.0)
    };
    let dpi = 144.0;
    let pixel_width = (width * dpi / 96.0) as u32;
    let pixel_height = (height * dpi / 96.0) as u32;

    let mut renderer = Renderer::new()?;
    let target = renderer.prepare_snapshot(pixel_width, pixel_height, dpi)?;
    let palette = *theme::tokens().palette(dark);
    let selected_date = if scenario.contains("selected") {
        if now.date().day() > 1 {
            at::add_days(now.date(), -1)
        } else {
            at::add_days(now.date(), 1)
        }
    } else {
        now.date()
    };
    let mut state = State {
        data: Some(data),
        view: if week_plan {
            View::WeekPlan
        } else if todos {
            View::Todos
        } else if projects {
            View::Projects
        } else if month_view {
            View::Month
        } else if day_view {
            View::Day
        } else if wishes {
            View::Wishes
        } else {
            View::Goals
        },
        completed_only: completed,
        todo_month: todos,
        now,
        date: selected_date,
        month: now.date(),
        week: density && scenario.contains("week"),
        ..Default::default()
    };
    if day_view {
        // Keep the evening routine and the current part of the day visible in the timeline.
        state.scroll = 8.0 * day::HOUR_H;
    }
    if density && scenario.contains("midnight") {
        state.scroll = 0.0;
    } else if density && scenario.contains("late") {
        state.scroll = 15.0 * day::HOUR_H;
    }

    if daily_life && scenario.contains("new") {
        let mut panel = panel::Panel::new_record(core::Kind::Entry, now.date(), None, None);
        panel.schedule_type = core::ScheduleType::DailyLife;
        state.panel = Some(panel);
    } else if daily_life && scenario.contains("detail") {
        let id = daily_life_id.as_deref().expect("daily-life fixture");
        state.panel = panel::Panel::open(state.data.as_ref().unwrap(), id);
        state.selected = Some(id.to_owned());
    } else if week_plan && scenario.contains("detail") {
        let id = week_plan_detail_id
            .as_deref()
            .expect("the week-plan detail fixture has a selected entry");
        let data = state.data.as_ref().expect("preview fixture is present");
        if let Some(panel) = panel::Panel::open(data, id) {
            state.selected = Some(id.to_owned());
            state.panel = Some(panel);
        }
    } else if scenario.contains("detail") && !month_view && !day_view {
        let (active_goal, completed_goal, active_wish, completed_wish) = goal_wish_detail_ids
            .as_ref()
            .expect("goal and wish preview fixture is present");
        let id = match (wishes, completed) {
            (true, true) => completed_wish,
            (true, false) => active_wish,
            (false, true) => completed_goal,
            (false, false) => active_goal,
        };
        let data = state.data.as_ref().expect("preview fixture is present");
        if let Some(panel) = panel::Panel::open(data, id) {
            state.selected = Some(id.to_owned());
            state.panel = Some(panel);
        }
    }

    if density && scenario.contains("late") {
        let mut measure = DrawList::new();
        let layout = super::paint(
            &mut measure,
            Rect::new(SIDEBAR_WIDTH, 0.0, width, height),
            &mut state,
            None,
            &palette,
        );
        state.scroll = layout.max_scroll();
    }

    let mut list = DrawList::new();
    list.rect(Rect::new(0.0, 0.0, width, height), palette.background);
    side::paint(
        &mut list,
        Rect::new(0.0, 0.0, SIDEBAR_WIDTH, height),
        &state,
        &palette,
    );
    super::paint(
        &mut list,
        Rect::new(SIDEBAR_WIDTH, 0.0, width, height),
        &mut state,
        None,
        &palette,
    );
    if let Some((path, size)) = wallpaper {
        crate::ui::background::apply(
            &mut list,
            &path.to_string_lossy(),
            size,
            Rect::new(0.0, 0.0, width, height),
            &palette,
        );
    }
    list.clear_carets();

    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| Error::new(E_FAIL, error.to_string()))?;
    }
    renderer.present(HWND::default(), palette.background, &list)?;
    renderer.save_snapshot(&target, output)
}
