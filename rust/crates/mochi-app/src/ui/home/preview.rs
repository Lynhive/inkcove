//! 基于内存样例数据的首页仪表板隔离快照。

use crate::ui::interaction::ScrollState;
use std::path::{Path, PathBuf};

use chrono::{Duration, Local};
use mochi_core::analytics::{
    AiTrendPoint, DailyActivityPoint, FileTypeStat, HourlyActivityPoint, TokenTrendPoint,
    TrendPoint, WritingTrendPoint,
};
use windows::core::Error;
use windows::Win32::Foundation::{E_FAIL, HWND};

use super::{
    layout_with_dashboard, max_scroll, paint, Dashboard, DashboardDocument, DashboardGraph,
    DashboardGraphNode, DashboardInboxItem, DashboardJournal, DashboardLibrary,
    DashboardScheduleItem, DashboardSession,
};
use crate::gfx::Renderer;
use crate::ui::chrome::{Chrome, ChromeState, WorkspaceView};
use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::layout::Rect;
use crate::ui::{settings_values, theme};
use crate::view::HomePane;
use mochi_core::app_settings::SettingValue;

fn dashboard_fixture(now_ms: i64) -> Dashboard {
    Dashboard {
        recent_documents: vec![
            DashboardDocument {
                path: "C:/workspace/产品/首页信息架构.md".into(),
                title: "首页信息架构与模块顺序".into(),
                subtitle: "产品设计 / 工作台".into(),
                mtime_ms: now_ms - 18 * 60_000,
                favorite: false,
            },
            DashboardDocument {
                path: "C:/workspace/研发/视图状态边界.md".into(),
                title: "视图状态与数据边界".into(),
                subtitle: "研发记录".into(),
                mtime_ms: now_ms - 4 * 3_600_000,
                favorite: false,
            },
            DashboardDocument {
                path: "C:/workspace/设计/交互原则.md".into(),
                title: "轻量交互原则".into(),
                subtitle: "设计手册".into(),
                mtime_ms: now_ms - 26 * 3_600_000,
                favorite: true,
            },
            DashboardDocument {
                path: "C:/workspace/阅读/十月书单.md".into(),
                title: "十月阅读清单：设计、写作与系统思考".into(),
                subtitle: "生活 / 阅读".into(),
                mtime_ms: now_ms - 3 * 86_400_000,
                favorite: false,
            },
        ],
        favorite_documents: vec![DashboardDocument {
            path: "C:/workspace/设计/交互原则.md".into(),
            title: "轻量交互原则".into(),
            subtitle: "设计手册".into(),
            mtime_ms: now_ms - 2 * 86_400_000,
            favorite: true,
        }],
        inbox_items: vec![DashboardInboxItem {
            id: "capture-1".into(),
            content: "把日程、入口与长期统计的层级再检查一遍".into(),
            created_at_ms: now_ms - 35 * 60_000,
        }],
        libraries: vec![DashboardLibrary {
            id: "library-product".into(),
            name: "产品与设计".into(),
            type_name: "本地知识库".into(),
        }],
        ai_sessions: vec![DashboardSession {
            id: "session-home-review".into(),
            title: "整理首页验收清单".into(),
            updated_at_ms: now_ms - 52 * 60_000,
            message_count: 8,
            pinned: true,
        }],
        schedule_items: vec![
            DashboardScheduleItem {
                id: "schedule-active-sync".into(),
                title: "上午产品同步".into(),
                time_label: "10:00".into(),
                status: "in_progress".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
            DashboardScheduleItem {
                id: "schedule-todo-design".into(),
                title: "评审首页布局与交互细节".into(),
                time_label: "14:00".into(),
                status: "todo".into(),
                kind: "task".into(),
                priority: "high".into(),
            },
            DashboardScheduleItem {
                id: "schedule-user-interview".into(),
                title: "回顾用户访谈要点".into(),
                time_label: "16:00".into(),
                status: "todo".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
            // The `kind` field marks this sample as a repeating schedule item.
            DashboardScheduleItem {
                id: "schedule-repeat-algorithms".into(),
                title: "算法练习 · 每周三次".into(),
                time_label: "19:30".into(),
                status: "todo".into(),
                kind: "重复安排".into(),
                priority: "normal".into(),
            },
            DashboardScheduleItem {
                id: "schedule-done-review".into(),
                title: "晨间复盘：确认今日重点".into(),
                time_label: "09:00".into(),
                status: "done".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
        ],
        schedule_conflict_count: 0,
        schedule_risk: "medium".into(),
        journal: DashboardJournal {
            path: "C:/workspace/日记/today.md".into(),
            date: Local::now().format("%Y-%m-%d").to_string(),
            exists: true,
            words: 286,
            excerpt: "先把最重要的三件事做好，再留一点时间记录今天的发现。".into(),
        },
        graph: DashboardGraph {
            local_link_count: 18,
            nodes: vec![
                DashboardGraphNode {
                    path: "C:/workspace/产品/工作台.md".into(),
                    title: "工作台".into(),
                    link_count: 14,
                },
                DashboardGraphNode {
                    path: "C:/workspace/设计/交互原则.md".into(),
                    title: "轻量交互原则".into(),
                    link_count: 9,
                },
                DashboardGraphNode {
                    path: "C:/workspace/研发/视图状态边界.md".into(),
                    title: "视图状态与数据边界".into(),
                    link_count: 5,
                },
            ],
        },
    }
}

/// Sample trend data for the home preview.
fn analytics_fixture() -> mochi_core::analytics::HomeAnalytics {
    let now = Local::now();
    let today_key = now.format("%Y-%m-%d").to_string();
    let mut analytics = mochi_core::analytics::empty_snapshot(365, now);

    analytics.today.day.date = today_key.clone();
    analytics.today.day.words_added = 1_420;
    analytics.today.day.words_removed = 210;
    analytics.today.day.net_words = 1_210;
    analytics.today.day.save_count = 16;
    analytics.today.day.notes_edited = 3;
    analytics.today.day.notes_created = 1;
    analytics.today.day.ai_messages = 8;
    analytics.today.day.focus_minutes = 54;
    analytics.today.day.active_minutes = 86;
    analytics.today.day.event_count = 27;
    analytics.today.previous.net_words = 760;
    analytics.today.previous.notes_edited = 2;
    analytics.today.previous.ai_messages = 5;
    analytics.today.previous.active_minutes = 63;

    analytics.files.total_notes = 126;
    analytics.files.total_files = 173;
    analytics.files.total_size = 8_428_912;
    analytics.files.total_words = 58_430;
    analytics.files.file_types = vec![
        FileTypeStat {
            extension: ".md".into(),
            count: 126,
            size: 5_230_112,
        },
        FileTypeStat {
            extension: ".png".into(),
            count: 31,
            size: 2_640_000,
        },
        FileTypeStat {
            extension: ".json".into(),
            count: 16,
            size: 558_800,
        },
    ];
    analytics.graph.note_count = 126;
    analytics.graph.local_link_count = 284;
    analytics.graph.isolated_note_count = 19;
    analytics.graph.untagged_note_ratio = 0.17;
    analytics.ai.total_sessions = 24;
    analytics.ai.total_messages = 318;
    analytics.ai.total_tokens = 184_600;
    analytics.ai.estimated_tokens = 12_200;
    analytics.writing.total_words_added = 26_800;

    analytics.writing.day = (0..30)
        .rev()
        .map(|days_ago| {
            let date = now.date_naive() - Duration::days(days_ago);
            let words_added = [0, 380, 920, 1_240, 640, 1_680, 280][days_ago as usize % 7];
            let words_removed = [0, 40, 120, 80, 190][days_ago as usize % 5];
            WritingTrendPoint {
                key: date.format("%Y-%m-%d").to_string(),
                label: date.format("%m/%d").to_string(),
                words_added,
                words_removed,
                net_words: words_added - words_removed,
                save_count: (days_ago * 3 + 7) % 23,
                note_count: (days_ago as usize % 4) + 1,
            }
        })
        .collect();
    analytics.note_trends.day = (0..30)
        .rev()
        .map(|days_ago| {
            let date = now.date_naive() - Duration::days(days_ago);
            let created_count = (30 - days_ago as usize) / 8;
            TrendPoint {
                key: date.format("%Y-%m-%d").to_string(),
                label: date.format("%m/%d").to_string(),
                created_count,
                updated_count: (days_ago as usize % 4) + 1,
                total_count: 118 + created_count,
            }
        })
        .collect();
    analytics.ai.day = (0..30)
        .rev()
        .map(|days_ago| {
            let date = now.date_naive() - Duration::days(days_ago);
            let conversations = [0, 1, 2, 4, 3, 5, 1][days_ago as usize % 7];
            AiTrendPoint {
                key: date.format("%Y-%m-%d").to_string(),
                label: date.format("%m/%d").to_string(),
                conversation_count: conversations,
                user_message_count: conversations * 2,
                assistant_message_count: conversations * 3,
                active_session_count: conversations as usize,
            }
        })
        .collect();
    analytics.ai.tokens.day = (0..30)
        .rev()
        .map(|days_ago| {
            let date = now.date_naive() - Duration::days(days_ago);
            let prompt_tokens = 1_800 + ((days_ago * 317) % 4_200);
            let completion_tokens = 1_200 + ((days_ago * 211) % 3_300);
            TokenTrendPoint {
                key: date.format("%Y-%m-%d").to_string(),
                label: date.format("%m/%d").to_string(),
                prompt_tokens,
                completion_tokens,
                total_tokens: prompt_tokens + completion_tokens,
                estimated_tokens: 0,
            }
        })
        .collect();
    analytics.activity.contributions = (0..365)
        .rev()
        .map(|days_ago| {
            let date = now.date_naive() - Duration::days(days_ago);
            let count = if days_ago % 9 == 0 {
                0
            } else {
                (days_ago * 7 + 13) % 42
            };
            DailyActivityPoint {
                date: date.format("%Y-%m-%d").to_string(),
                count,
                weight: count * 2,
            }
        })
        .collect();
    if let Some(today) = analytics.activity.contributions.last_mut() {
        today.count = 27;
        today.weight = 54;
    }
    analytics.activity.hourly = (0..7)
        .flat_map(|day| {
            (0..24).map(move |hour| {
                let weight = if (8..=11).contains(&hour) || (14..=18).contains(&hour) {
                    ((hour * 5 + day * 7) % 21) as i64
                } else {
                    ((hour + day * 3) % 6) as i64
                };
                HourlyActivityPoint {
                    day,
                    hour,
                    count: weight / 2,
                    weight,
                }
            })
        })
        .collect();

    // 今天的一格与今日摘要一致；连续记录与作息画像用核心库的同一套算法从样例数据推出。
    if let Some(today) = analytics.writing.day.last_mut() {
        today.words_added = analytics.today.day.words_added;
        today.words_removed = analytics.today.day.words_removed;
        today.net_words = analytics.today.day.net_words;
        today.note_count = analytics.today.day.notes_edited;
    }
    let summaries: std::collections::BTreeMap<String, mochi_core::analytics::DaySummary> =
        analytics
            .writing
            .day
            .iter()
            .map(|point| {
                let mut day = mochi_core::analytics::DaySummary::empty(&point.key);
                day.words_added = point.words_added;
                (point.key.clone(), day)
            })
            .collect();
    analytics.streak = mochi_core::analytics::summary::streak_summary(
        &analytics.activity.contributions,
        &summaries,
        now,
    );
    analytics.persona =
        mochi_core::analytics::summary::persona(&[], &summaries, &analytics.activity.hourly);
    analytics.persona.average_active_minutes = 74;
    analytics.today.top_notes = vec![mochi_core::analytics::TouchedNoteStat {
        path: "产品/首页信息架构.md".into(),
        title: "首页信息架构与模块顺序".into(),
        save_count: 9,
        net_words: 640,
        last_touched_at: String::new(),
    }];
    analytics
}

fn spike_fixture(analytics: &mut mochi_core::analytics::HomeAnalytics) {
    if let Some(point) = analytics.writing.day.last_mut() {
        point.words_added = 59_000;
        point.words_removed = 0;
        point.net_words = 59_000;
    }
    if let Some(point) = analytics.note_trends.day.last_mut() {
        point.created_count = 600;
        point.updated_count = 600;
        point.total_count = point.total_count.saturating_add(600);
    }
    analytics.writing.total_words_added = analytics
        .writing
        .day
        .iter()
        .map(|point| point.words_added.max(0))
        .sum();
}

/// Keep the dates and labels, and set all chart values to zero.
fn zero_trends(analytics: &mut mochi_core::analytics::HomeAnalytics) {
    for point in analytics
        .writing
        .day
        .iter_mut()
        .chain(&mut analytics.writing.week)
        .chain(&mut analytics.writing.month)
    {
        point.words_added = 0;
        point.words_removed = 0;
        point.net_words = 0;
        point.save_count = 0;
        point.note_count = 0;
    }
    for point in analytics
        .note_trends
        .day
        .iter_mut()
        .chain(&mut analytics.note_trends.week)
        .chain(&mut analytics.note_trends.month)
    {
        point.created_count = 0;
        point.updated_count = 0;
        point.total_count = 0;
    }
    for point in analytics
        .ai
        .day
        .iter_mut()
        .chain(&mut analytics.ai.week)
        .chain(&mut analytics.ai.month)
    {
        point.conversation_count = 0;
        point.user_message_count = 0;
        point.assistant_message_count = 0;
        point.active_session_count = 0;
    }
    for point in analytics
        .ai
        .tokens
        .day
        .iter_mut()
        .chain(&mut analytics.ai.tokens.week)
        .chain(&mut analytics.ai.tokens.month)
    {
        point.prompt_tokens = 0;
        point.completion_tokens = 0;
        point.total_tokens = 0;
        point.estimated_tokens = 0;
    }
    for point in &mut analytics.activity.contributions {
        point.count = 0;
        point.weight = 0;
    }
    for point in &mut analytics.activity.hourly {
        point.count = 0;
        point.weight = 0;
    }
    analytics.writing.total_words_added = 0;
    analytics.ai.total_sessions = 0;
    analytics.ai.total_messages = 0;
    analytics.ai.total_tokens = 0;
    analytics.ai.estimated_tokens = 0;
    analytics.streak.current = 0;
    analytics.streak.longest = 0;
    analytics.streak.active_days_this_week = 0;
    analytics.streak.active_days_in_range = 0;
    analytics.streak.this_week_words = 0;
    analytics.streak.last_week_words = 0;
}

fn wallpaper_fixture(scenario: &str) -> windows::core::Result<Option<(PathBuf, (u32, u32))>> {
    if !scenario.contains("-wallpaper") {
        return Ok(None);
    }
    let path = std::env::var_os("MOCHI_HOME_PREVIEW_WALLPAPER")
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::new(
                E_FAIL,
                "home wallpaper preview requires MOCHI_HOME_PREVIEW_WALLPAPER to point to an absolute image path",
            )
        })?;
    if !path.is_absolute() {
        return Err(Error::new(
            E_FAIL,
            "MOCHI_HOME_PREVIEW_WALLPAPER must be an absolute image path",
        ));
    }
    let dimensions = crate::ui::imginfo::dimensions(&path).ok_or_else(|| {
        Error::new(
            E_FAIL,
            "MOCHI_HOME_PREVIEW_WALLPAPER is unreadable or has an unsupported image format",
        )
    })?;
    Ok(Some((path, dimensions)))
}

fn wallpaper_opacity(scenario: &str) -> windows::core::Result<f64> {
    let value = match std::env::var("MOCHI_HOME_PREVIEW_WALLPAPER_OPACITY") {
        Ok(raw) => raw
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                Error::new(
                    E_FAIL,
                    "MOCHI_HOME_PREVIEW_WALLPAPER_OPACITY must be a number from 0 to 100",
                )
            })?,
        // The raw-wallpaper stress state keeps its historical fully-transparent surfaces unless
        // the caller explicitly provides an opacity override.
        Err(std::env::VarError::NotPresent) if scenario.contains("-raw-wallpaper") => 100.0,
        Err(std::env::VarError::NotPresent) => 30.0,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(Error::new(
                E_FAIL,
                "MOCHI_HOME_PREVIEW_WALLPAPER_OPACITY must be a number from 0 to 100",
            ));
        }
    };
    if !(0.0..=100.0).contains(&value) {
        return Err(Error::new(
            E_FAIL,
            "MOCHI_HOME_PREVIEW_WALLPAPER_OPACITY must be between 0 and 100",
        ));
    }
    Ok(value)
}

/// Render a home dashboard from in-memory fixtures without an App, Shell, or workspace.
/// Scenarios start with `home-priority`; suffixes select dark, narrow, short, empty, busy,
/// analytics, pending, wallpaper, raw-wallpaper, chrome, spike, or zero states. Logical dimensions
/// are 1280×960 / 760×960 for the compact view and 1600×900 / 760×960 with `-chrome`.
/// `-interact` paints hover, keyboard focus and a heatmap tooltip. `-short` uses 720 logical
/// pixels in height; `-full` renders the whole page at 1x in one
/// tall image (ignored with `-chrome`). Suffixes combine.
pub fn snapshot(scenario: &str, output: &Path) -> windows::core::Result<()> {
    if !scenario.starts_with("home-priority") {
        return Err(Error::new(
            E_FAIL,
            "home preview scenario must start with home-priority",
        ));
    }
    crate::ui::settings_values::reset();
    let wallpaper = wallpaper_fixture(scenario)?;
    if wallpaper.is_some() {
        let opacity = wallpaper_opacity(scenario)?;
        settings_values::override_for_preview(&[
            ("background.enabled", SettingValue::Bool(true)),
            ("background.imageOpacity", SettingValue::Number(opacity)),
        ]);
    }
    let narrow = scenario.contains("-narrow");
    let short = scenario.contains("-short");
    let dark = scenario.contains("-dark");
    let show_chrome = scenario.contains("-chrome");
    let empty_schedule = scenario.contains("-empty");
    let busy_schedule = scenario.contains("-busy");
    let show_analytics = scenario.contains("-analytics");
    let pending = scenario.contains("-pending");
    let width = if narrow {
        760.0
    } else if show_chrome {
        1600.0
    } else {
        1280.0
    };
    let full = scenario.contains("-full") && !show_chrome;
    let mut height = if short {
        720.0
    } else if show_chrome && !narrow {
        900.0
    } else {
        960.0
    };
    // 整页长图用 1x，避免图片过高。
    let dpi = if full { 96.0 } else { 144.0 };
    let pixel_width = (width * dpi / 96.0) as u32;
    let mut pixel_height = (height * dpi / 96.0) as u32;
    let mut viewport = Rect::new(0.0, 0.0, width, height);
    let chrome_state = ChromeState {
        dark,
        view: WorkspaceView::Home,
        ..ChromeState::default()
    };
    let chrome = show_chrome.then(|| Chrome::build(&chrome_state, viewport));
    let mut area = chrome
        .as_ref()
        .map(|chrome| chrome.tree.rect(chrome.editor))
        .unwrap_or(viewport);
    let now_ms = mochi_core::jstime::now_millis();
    let mut dashboard = dashboard_fixture(now_ms);
    if busy_schedule {
        dashboard.schedule_items = vec![
            DashboardScheduleItem {
                id: "schedule-busy-active".into(),
                title: "上午产品同步与方案确认".into(),
                time_label: "10:00".into(),
                status: "in_progress".into(),
                kind: "event".into(),
                priority: "high".into(),
            },
            DashboardScheduleItem {
                id: "schedule-busy-design".into(),
                title: "评审首页布局与交互细节".into(),
                time_label: "14:00".into(),
                status: "todo".into(),
                kind: "task".into(),
                priority: "high".into(),
            },
            DashboardScheduleItem {
                id: "schedule-busy-interview".into(),
                title: "回顾用户访谈要点".into(),
                time_label: "16:00".into(),
                status: "todo".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
            DashboardScheduleItem {
                id: "schedule-busy-routine".into(),
                title: "算法练习 · 每周三次".into(),
                time_label: "19:30".into(),
                status: "todo".into(),
                kind: "重复安排".into(),
                priority: "normal".into(),
            },
            DashboardScheduleItem {
                id: "schedule-busy-done-event".into(),
                title: "晨间复盘：确认今日重点".into(),
                time_label: "09:00".into(),
                status: "done".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
            // 第六项用于验证日程预览最多显示五项。
            DashboardScheduleItem {
                id: "schedule-busy-done-task".into(),
                title: "第六项完成任务（列表外）".into(),
                time_label: "11:00".into(),
                status: "done".into(),
                kind: "task".into(),
                priority: "low".into(),
            },
        ];
    }
    if empty_schedule {
        dashboard.schedule_items.clear();
        dashboard.schedule_conflict_count = 0;
        dashboard.schedule_risk.clear();
    }
    let analytics = if pending {
        None
    } else {
        let mut analytics = analytics_fixture();
        if scenario.contains("-spike") {
            spike_fixture(&mut analytics);
        }
        // When both stress suffixes are supplied, the all-zero chart fixture wins.
        if scenario.contains("-zero") {
            zero_trends(&mut analytics);
        }
        Some(analytics)
    };
    let mut page = layout_with_dashboard(analytics.as_ref(), &dashboard, area);
    if full {
        height = page.height.max(height).ceil();
        pixel_height = (height * dpi / 96.0) as u32;
        viewport = Rect::new(0.0, 0.0, width, height);
        area = viewport;
        page = layout_with_dashboard(analytics.as_ref(), &dashboard, area);
    }
    let scroll = if show_analytics && !pending {
        let chart_top = page.blocks.iter().find_map(|block| match block {
            super::Block::BandTitle { rect, title, .. }
                if title == super::tr("ui.home.band.footprint") =>
            {
                Some(rect.top)
            }
            _ => None,
        });
        chart_top
            .map(|top| ScrollState::from_max(max_scroll(&page, area)).clamp(top - area.top - 20.0))
            .unwrap_or(0.0)
    } else {
        0.0
    };

    let mut renderer = Renderer::new()?;
    let target = renderer.prepare_snapshot(pixel_width, pixel_height, dpi)?;
    let palette = theme::configured_palette(dark);
    let mut list = DrawList::new();
    let wallpaper_background = wallpaper
        .as_ref()
        .filter(|_| settings_values::boolean("background.enabled", false))
        .map(|(path, size)| (path.to_string_lossy().into_owned(), *size, viewport));
    let wallpaper_background = wallpaper_background
        .as_ref()
        .map(|(src, size, full_viewport)| (src.as_str(), *size, *full_viewport));

    if let Some(chrome) = &chrome {
        chrome.paint(&chrome_state, &mut list);
        let mut pane = HomePane::default();
        pane.set_dashboard(dashboard);
        if let Some(analytics) = analytics {
            pane.set_analytics(analytics);
        }
        pane.ensure(area);
        if scroll > 0.0 {
            pane.scroll_by(area, -scroll);
        }
        pane.paint_with_wallpaper(&mut list, area, &palette, wallpaper_background);
    } else {
        // Keep the compact fixture free of the shell while sharing the same background-layer
        // implementation and block painter used by the real HomePane.
        list.rect(viewport, palette.background);
        super::paint_background(&mut list, area, &palette, wallpaper_background);
        if scenario.contains("-interact") {
            // 交互态样例：悬停“上次编辑”卡片、键盘焦点在首个快捷操作、热力图上停着一格说明。
            let hover = page
                .blocks
                .iter()
                .position(|b| matches!(b, super::Block::Resume { .. }));
            let focus = page.next_action(None, false);
            let inspect = page.blocks.iter().find_map(|b| match b {
                super::Block::YearHeatmap { grid, .. } => {
                    let (c, r, ..) = grid.cells.get(grid.cells.len().saturating_sub(40))?;
                    let cell = grid.cell_rect(*c, *r);
                    page.inspect(cell.left + 1.0, cell.top + 1.0 - scroll, scroll)
                }
                _ => None,
            });
            super::paint_interactive(
                &mut list,
                area,
                &page,
                scroll,
                &palette,
                hover,
                focus,
                inspect.as_ref(),
            );
        } else {
            paint(&mut list, area, &page, scroll, &palette);
        }
    }
    if let Some((src, size, _)) = wallpaper_background {
        // Match Frame::paint: the global pass supplies the window-aligned image beneath Chrome
        // and applies the same material opacity to the shell and home content.
        crate::ui::background::apply(&mut list, src, size, viewport, &palette);
    }
    if !pending {
        list.text_aligned(
            Rect::new(width * 0.5 - 100.0, 7.0, width * 0.5 + 100.0, 25.0),
            "Fixture · 样例趋势数据",
            TextStyle::Tiny,
            palette.muted,
            Align::Center,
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
