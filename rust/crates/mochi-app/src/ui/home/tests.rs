use super::*;
use crate::ui::draw::DrawCmd;
use chrono::TimeZone;

const AREA: Rect = Rect {
    left: 240.0,
    top: 68.0,
    right: 1440.0,
    bottom: 860.0,
};

const NARROW: Rect = Rect {
    left: 0.0,
    top: 40.0,
    right: 640.0,
    bottom: 800.0,
};

/// 2026-08-30 是星期日：本周七天都已过完，便于检查周视图。
fn now() -> chrono::DateTime<chrono::Local> {
    chrono::Local
        .with_ymd_and_hms(2026, 8, 30, 20, 0, 0)
        .unwrap()
}

fn empty() -> HomeAnalytics {
    mochi_core::analytics::empty_snapshot(365, now())
}

#[test]
fn home_pomodoro_entry_follows_its_plugin_without_hiding_mainline_ai() {
    use mochi_core::official_packs::{InstalledPacks, OfficialPackId};
    crate::ui::settings_values::set_installed_packs(InstalledPacks::EMPTY);
    let destinations = || {
        actions(&page(None, &Dashboard::default(), AREA))
            .into_iter()
            .map(|(action, _)| action)
            .collect::<Vec<_>>()
    };
    assert!(destinations().contains(&Action::OpenAi));
    assert!(!destinations().contains(&Action::OpenPomodoro));
    let mut packs = InstalledPacks::EMPTY;
    packs.insert(OfficialPackId::Pomodoro);
    crate::ui::settings_values::set_installed_packs(packs);
    assert!(destinations().contains(&Action::OpenPomodoro));
    crate::ui::settings_values::reset();
}

/// 有一年活动、三十天写作和一周作息的样例；数值只服务于几何与文案断言。
fn active() -> HomeAnalytics {
    use chrono::Duration;
    let mut a = empty();
    let today = now().date_naive();
    a.activity.contributions = (0..365)
        .rev()
        .map(|ago| DailyActivityPoint {
            date: (today - Duration::days(ago)).format("%Y-%m-%d").to_string(),
            count: if ago % 5 == 0 { 0 } else { (ago * 7 % 31) + 1 },
            weight: 1,
        })
        .collect();
    a.writing.day = (0..30)
        .rev()
        .map(|ago| {
            let words = if ago % 4 == 0 {
                0
            } else {
                (ago * 97 % 1300) + 40
            };
            WritingTrendPoint {
                key: (today - Duration::days(ago)).format("%Y-%m-%d").to_string(),
                label: String::new(),
                words_added: words,
                words_removed: 0,
                net_words: words,
                save_count: 1,
                note_count: 2,
            }
        })
        .collect();
    a.activity.hourly = (0..7)
        .flat_map(|day| {
            (0..24).map(move |hour| HourlyActivityPoint {
                day,
                hour,
                count: ((hour * 3 + day) % 7) as i64,
                weight: ((hour * 3 + day) % 7) as i64,
            })
        })
        .collect();
    a.today.day.words_added = 512;
    a.today.day.notes_edited = 3;
    a.today.previous.notes_edited = 1;
    a.today.baseline.days = 5;
    a.today.baseline.words_added = 400;
    a.streak.current = 4;
    a.streak.longest = 12;
    a.streak.active_days_in_range = 292;
    a.streak.active_days_this_week = 6;
    a.streak.this_week_words = 3_200;
    a.streak.last_week_words = 2_800;
    a.persona.peak_hour = Some(10);
    a.persona.busiest_weekday = Some(3);
    a.persona.time_of_day_shares.morning = 0.5;
    a.persona.time_of_day_shares.afternoon = 0.3;
    a.persona.time_of_day_shares.night = 0.2;
    a.files.total_notes = 80;
    a.files.total_words = 42_000;
    a.graph.local_link_count = 30;
    a.graph.isolated_note_count = 4;
    a
}

fn dashboard_with_entries() -> Dashboard {
    let doc = |name: &str, title: &str| DashboardDocument {
        path: PathBuf::from(format!("C:/workspace/{name}.md")),
        title: title.into(),
        subtitle: "知识库".into(),
        mtime_ms: 1,
        favorite: false,
    };
    Dashboard {
        recent_documents: vec![
            doc("recent", "最近的一篇笔记"),
            doc("second", "第二篇笔记"),
            doc("third", "第三篇笔记"),
        ],
        favorite_documents: vec![DashboardDocument {
            favorite: true,
            ..doc("favorite", "收藏的一篇笔记")
        }],
        inbox_items: vec![DashboardInboxItem {
            id: "capture-1".into(),
            content: "记下一个待整理的想法".into(),
            created_at_ms: 1,
        }],
        libraries: vec![DashboardLibrary {
            id: "library-1".into(),
            name: "知识库".into(),
            type_name: "本地".into(),
        }],
        ai_sessions: vec![DashboardSession {
            id: "session-1".into(),
            title: "整理会议记录".into(),
            updated_at_ms: 1,
            message_count: 3,
            pinned: true,
        }],
        schedule_items: vec![
            DashboardScheduleItem {
                id: "task-1".into(),
                title: "完成首页验收".into(),
                time_label: "14:00".into(),
                status: "todo".into(),
                kind: "task".into(),
                priority: "high".into(),
            },
            DashboardScheduleItem {
                id: "done-1".into(),
                title: "晨间复盘".into(),
                time_label: "09:00".into(),
                status: "done".into(),
                kind: "event".into(),
                priority: "normal".into(),
            },
        ],
        schedule_conflict_count: 1,
        schedule_risk: "high".into(),
        journal: DashboardJournal {
            path: PathBuf::from("C:/workspace/日记/2026-08-30.md"),
            date: "2026-08-30".into(),
            exists: true,
            words: 42,
            excerpt: "今天完成了首页的第一轮整理。".into(),
        },
        graph: DashboardGraph {
            local_link_count: 2,
            nodes: vec![DashboardGraphNode {
                path: PathBuf::from("C:/workspace/graph.md"),
                title: "首页设计".into(),
                link_count: 2,
            }],
        },
    }
}

fn page(analytics: Option<&HomeAnalytics>, dashboard: &Dashboard, area: Rect) -> Layout {
    geometry::layout_at(analytics, dashboard, area, now())
}

fn actions(page: &Layout) -> Vec<(Action, Rect)> {
    page.blocks
        .iter()
        .filter_map(|b| Some((block_action(b)?, block_rect(b))))
        .collect()
}

fn painted(page: &Layout, area: Rect, dark: bool, scroll: f32) -> DrawList {
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(dark);
    paint(&mut list, area, page, scroll, &p);
    assert!(list.finish().is_ok(), "首页裁剪栈没配平");
    list
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn every_destination_on_the_home_page_is_reachable() {
    let dashboard = dashboard_with_entries();
    let a = active();
    for area in [AREA, NARROW] {
        let page = page(Some(&a), &dashboard, area);
        let found: Vec<Action> = actions(&page).into_iter().map(|(a, _)| a).collect();
        for expected in [
            Action::NewNote,
            Action::Capture,
            Action::OpenAi,
            Action::ImportFile,
            Action::OpenRecentView,
            Action::OpenRecent(0),
            Action::OpenRecent(1),
            Action::OpenRecent(2),
            Action::OpenAiSession("session-1".into()),
            Action::OpenInbox,
            Action::OpenFavoritesView,
            Action::OpenFavorite(0),
            Action::OpenSchedule,
            Action::OpenScheduleItem("task-1".into()),
            Action::OpenScheduleItem("done-1".into()),
            Action::OpenJournal,
            Action::OpenGraphNode(0),
            Action::OpenLibrary(0),
            Action::OpenTemplates,
        ] {
            assert!(
                found.contains(&expected),
                "{expected:?} 不在首页上（{area:?}）"
            );
        }
    }
}

#[test]
fn loading_statistics_does_not_move_the_first_screen() {
    let dashboard = dashboard_with_entries();
    let a = active();
    let before = page(None, &dashboard, AREA);
    let after = page(Some(&a), &dashboard, AREA);
    let first_screen = |page: &Layout| -> Vec<(Action, Rect)> {
        actions(page)
            .into_iter()
            .filter(|(_, r)| r.bottom < AREA.bottom)
            .collect()
    };
    let before = first_screen(&before);
    assert!(before.len() >= 10, "首屏应有快捷操作、继续与今天的入口");
    for (action, rect) in before {
        let moved = first_screen(&after)
            .into_iter()
            .find(|(a, _)| *a == action)
            .map(|(_, r)| r);
        assert_eq!(moved, Some(rect), "{action:?} 在统计加载后移动了");
    }
}

#[test]
fn targets_do_not_overlap_and_stay_inside_the_page() {
    let dashboard = dashboard_with_entries();
    let a = active();
    for area in [AREA, NARROW, Rect::new(0.0, 0.0, 380.0, 700.0)] {
        for analytics in [None, Some(&a)] {
            let page = page(analytics, &dashboard, area);
            let targets = actions(&page);
            for (i, (action, r)) in targets.iter().enumerate() {
                assert!(
                    r.left >= area.left && r.right <= area.right + 0.5,
                    "{action:?} 超出页面 {r:?}"
                );
                assert!(r.height() >= 24.0, "{action:?} 命中区过小");
                for (other, o) in &targets[i + 1..] {
                    let overlap = r.intersect(o);
                    assert!(
                        overlap.is_empty() || overlap.width() * overlap.height() < 1.0,
                        "{action:?} 与 {other:?} 重叠"
                    );
                }
            }
            let bottom = page
                .blocks
                .iter()
                .map(|b| block_rect(b).bottom)
                .fold(0.0, f32::max);
            assert!(page.height >= bottom - area.top, "页面高度没有覆盖最后一块");
        }
    }
}

#[test]
fn card_contents_stay_inside_their_cards() {
    let dashboard = dashboard_with_entries();
    let a = active();
    for area in [AREA, NARROW] {
        let page = page(Some(&a), &dashboard, area);
        let cards: Vec<Rect> = page
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Card { rect } => Some(*rect),
                _ => None,
            })
            .collect();
        for block in &page.blocks {
            let inner = matches!(
                block,
                Block::Fact { .. }
                    | Block::YearHeatmap { .. }
                    | Block::ColumnChart { .. }
                    | Block::Rhythm { .. }
                    | Block::Hub { .. }
                    | Block::TimelineRow { .. }
                    | Block::Insight { .. }
                    | Block::Kpi { .. }
            );
            if !inner {
                continue;
            }
            let r = block_rect(block);
            assert!(
                cards.iter().any(|c| c.left <= r.left + 0.5
                    && c.right >= r.right - 0.5
                    && c.top <= r.top + 0.5
                    && c.bottom >= r.bottom - 0.5),
                "块越出卡片：{r:?}"
            );
        }
    }
}

#[test]
fn keyboard_order_reads_the_continue_column_before_today() {
    let dashboard = dashboard_with_entries();
    let page = page(Some(&active()), &dashboard, AREA);
    let mut order = Vec::new();
    let mut current = None;
    for _ in 0..actions(&page).len() {
        current = page.next_action(current, false);
        order.push(page.action(current.unwrap()).unwrap());
    }
    assert_eq!(order[0], Action::NewNote, "焦点从主操作开始");
    let position = |a: &Action| order.iter().position(|o| o == a).unwrap();
    assert!(
        position(&Action::OpenFavorite(0)) < position(&Action::OpenScheduleItem("task-1".into()))
    );
    assert!(position(&Action::OpenJournal) < position(&Action::OpenGraphNode(0)));
    assert_eq!(page.next_action(None, true), current, "反向从最后一个开始");
}

#[test]
fn the_timeline_is_chronological_and_marks_state() {
    let dashboard = dashboard_with_entries();
    let page = page(None, &dashboard, AREA);
    let rows: Vec<(String, ItemState)> = page
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::TimelineRow { time, state, .. } => Some((time.clone(), *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("09:00".into(), ItemState::Done),
            ("14:00".into(), ItemState::Upcoming)
        ]
    );
    let notices = page
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Notice { .. }))
        .count();
    assert_eq!(notices, 2, "冲突与高负载各一条提醒");
}

#[test]
fn pending_statistics_keep_placeholders_and_skip_charts() {
    let page = page(None, &Dashboard::default(), AREA);
    let kpis: Vec<&str> = page
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Kpi { value, .. } | Block::Streak { value, .. } => Some(value.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(kpis, vec!["—"; 4]);
    assert!(!page.blocks.iter().any(|b| matches!(
        b,
        Block::YearHeatmap { .. } | Block::ColumnChart { .. } | Block::Rhythm { .. }
    )));
    let list = painted(&page, AREA, false, 0.0);
    assert!(texts(&list).iter().any(|t| t == tr("ui.home.pending")));
}

#[test]
fn an_empty_workspace_is_honest_and_still_offers_a_way_in() {
    let page = page(Some(&empty()), &Dashboard::default(), AREA);
    let found: Vec<Action> = actions(&page).into_iter().map(|(a, _)| a).collect();
    assert!(found.contains(&Action::NewNote));
    // 没有用过 AI 也没有收件箱时，探索优先推荐这两项。
    assert!(found.contains(&Action::OpenAi) && found.contains(&Action::Capture));
    for block in &page.blocks {
        if let Block::ColumnChart { chart, .. } = block {
            assert!(chart.values.iter().all(|v| *v == 0) && chart.max == 0.0);
        }
    }
    let max = max_scroll(&page, AREA);
    for scroll in [0.0, max * 0.5, max] {
        for dark in [false, true] {
            painted(&page, AREA, dark, scroll);
        }
    }
}

#[test]
fn the_year_grid_is_monday_first_and_ends_today() {
    let a = active();
    let grid = charts::year_grid(&a.activity.contributions, 0.0, 1000.0, 0.0);
    assert_eq!(grid.cells.len(), 365);
    // 2026-08-30 是周日：最后一格在第 7 行。
    assert_eq!(grid.today, Some((grid.weeks - 1, 6)));
    assert!(grid
        .cells
        .iter()
        .all(|(c, r, ..)| *c < grid.weeks && *r < 7));
    assert!(grid.cells.iter().filter(|c| c.3 == 0).all(|c| c.2 == 0));
    assert_eq!(grid.months.len(), 12, "一年里每个月都有一个标签");
    assert!(grid.months.windows(2).all(|w| w[1].0 >= w[0].0 + 3));

    // 窄卡片只显示放得下的最近几周，格子不会小到看不清。
    let narrow = charts::year_grid(&a.activity.contributions, 0.0, 300.0, 0.0);
    assert!(narrow.step >= 9.0 && narrow.weeks < grid.weeks);
    assert_eq!(narrow.today, Some((narrow.weeks - 1, 6)));
    assert!(narrow.origin.0 + narrow.weeks as f32 * narrow.step <= 300.5);
}

#[test]
fn quantile_levels_resist_a_single_spike() {
    let mut values = vec![1, 2, 3, 4, 5, 6, 7, 8];
    values.push(10_000);
    let level = charts::quantile_levels(values.iter().copied());
    assert_eq!(level(0), 0);
    assert_eq!(level(1), 1);
    assert!(level(5) >= 2, "尖峰不应把普通日子压成最浅一档");
    assert_eq!(level(10_000), 4);
    let none = charts::quantile_levels([0, 0].into_iter());
    assert_eq!(none(0), 0);
}

#[test]
fn chart_axes_use_round_ceilings() {
    assert_eq!(charts::nice_ceiling(0), 0.0);
    assert_eq!(charts::nice_ceiling(7), 10.0);
    assert_eq!(charts::nice_ceiling(1_680), 2_000.0);
    assert_eq!(charts::nice_ceiling(2_300), 2_500.0);
    assert_eq!(charts::nice_ceiling(4_100), 5_000.0);
}

#[test]
fn the_week_chart_leaves_future_days_empty() {
    let a = active();
    // 把“今天”挪到周三：只有周一到周三有柱，其余是未到的槽位。
    let days = &a.writing.day[..a.writing.day.len() - 4];
    let chart = charts::week_columns(days, 0.0, 700.0, 0.0, 80.0);
    assert_eq!(chart.slots, 7);
    assert_eq!(chart.values.len(), 3);
    assert_eq!(chart.axis.len(), 7);
}

#[test]
fn inspecting_charts_explains_the_mark_under_the_pointer() {
    let dashboard = dashboard_with_entries();
    let a = active();
    let page = page(Some(&a), &dashboard, AREA);
    let (index, grid) = page
        .blocks
        .iter()
        .enumerate()
        .find_map(|(i, b)| match b {
            Block::YearHeatmap { grid, .. } => Some((i, grid.clone())),
            _ => None,
        })
        .unwrap();
    let (c, r, _, count, date) = grid
        .cells
        .iter()
        .rev()
        .find(|cell| cell.3 > 0)
        .unwrap()
        .clone();
    let cell = grid.cell_rect(c, r);
    let scroll = 200.0;
    let inspect = page
        .inspect(cell.left + 2.0, cell.top + 2.0 - scroll, scroll)
        .unwrap();
    assert_eq!(inspect.block, index);
    assert_eq!(inspect.title, long_date(&date));
    assert!(inspect.detail.contains(&count.to_string()));

    let chart = page
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::ColumnChart { chart, .. } if chart.slots == 30 => Some(chart.clone()),
            _ => None,
        })
        .unwrap();
    let slot = chart.slot_rect(29);
    let bar = page
        .inspect(slot.left + 1.0, slot.bottom - 1.0, 0.0)
        .unwrap();
    assert_eq!(bar.item, 29);
    assert!(page.inspect(AREA.left + 1.0, AREA.top + 1.0, 0.0).is_none());

    // 悬停说明画在视口内。
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(true);
    paint_interactive(
        &mut list,
        AREA,
        &page,
        scroll,
        &p,
        None,
        None,
        Some(&inspect),
    );
    assert!(list.finish().is_ok());
    assert!(texts(&list).contains(&inspect.title));
}

#[test]
fn today_metrics_use_live_values_and_honest_deltas() {
    let a = active();
    let cells = sections::kpi_cells(Some(&a));
    let sections::KpiCell::Metric {
        value,
        spark,
        delta,
        ..
    } = &cells[0]
    else {
        panic!("第一格是今日字数");
    };
    assert_eq!(value, "512");
    assert_eq!(spark.last(), Some(&512), "趋势最后一格就是今天");
    assert!(delta.as_ref().is_some_and(|d| d.up));
    let sections::KpiCell::Metric { delta, .. } = &cells[2] else {
        panic!("第三格是 AI 对话");
    };
    assert!(delta.is_none(), "与昨日相同不显示对比");
    let sections::KpiCell::Streak { week, .. } = &cells[3] else {
        panic!("第四格是连续记录");
    };
    assert_eq!(week.len(), 7);
    assert!(
        week.iter().all(|(_, active)| active.is_some()),
        "周日时整周都已过去"
    );
}

#[test]
fn the_visible_slice_is_painted_and_scrolling_is_bounded() {
    let dashboard = dashboard_with_entries();
    let a = active();
    let page = page(Some(&a), &dashboard, AREA);
    let max = max_scroll(&page, AREA);
    assert!(max > 0.0);
    let top = painted(&page, AREA, false, 0.0);
    let bottom = painted(&page, AREA, false, max);
    let top_texts = texts(&top);
    assert!(top_texts.iter().any(|t| t == tr("ui.home.band.continue")));
    assert!(!top_texts.iter().any(|t| t == tr("ui.home.band.discover")));
    assert!(texts(&bottom)
        .iter()
        .any(|t| t == tr("ui.home.band.discover")));
    assert!(painted(&page, Rect::ZERO, false, 0.0).is_empty());
}

#[test]
fn wrapping_respects_width_and_line_budget() {
    let text = "把日程和常用文件夹放到桌面卡片上，不开窗口也能看到。";
    let width = 120.0;
    let lines = wrap(text, TextStyle::Caption, width, 2);
    assert_eq!(lines.len(), 2);
    assert!(lines
        .iter()
        .all(|l| text::measure(l, TextStyle::Caption) <= width + 0.5));
    assert!(lines[1].ends_with('…'));
    let all = wrap(text, TextStyle::Caption, width, 10);
    assert!(
        !all.iter()
            .any(|l| l.starts_with('。') || l.starts_with('，')),
        "避头标点"
    );
    assert_eq!(all.concat(), text);
    let latin = wrap(
        "Chain repetitive steps into a workflow",
        TextStyle::Caption,
        120.0,
        10,
    );
    assert!(latin
        .iter()
        .all(|l| !l.starts_with(' ') && !l.ends_with(' ')));
    assert!(wrap("", TextStyle::Caption, 100.0, 2).is_empty());
}

#[test]
fn formatting_helpers() {
    assert_eq!(grouped(48_200), "48,200");
    assert_eq!(grouped(-1_234_567), "-1,234,567");
    assert_eq!(grouped(12), "12");
    assert_eq!(short_date("2026-10-03"), "10/03");
    assert_eq!(weekday_of("2026-08-30"), Some(0));
    assert_eq!(weekday_of("2026-08-31"), Some(1));
    assert_eq!(signed(3), "+3");
    assert_eq!(signed(-3), "-3");
    assert_eq!(footprint::next_milestone(42_000), Some(50_000));
    assert_eq!(footprint::next_milestone(0), Some(1_000));
    assert_eq!(footprint::next_milestone(10_000_000), None);
}

#[test]
fn timeline_checkbox_and_year_heatmap_cells_emit_direct_actions() {
    let dashboard = dashboard_with_entries();
    let a = active();
    let page = page(Some(&a), &dashboard, AREA);

    let row_rect = page
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::TimelineRow {
                rect,
                action: Action::OpenScheduleItem(id),
                ..
            } if id == "task-1" => Some(*rect),
            _ => None,
        })
        .expect("task-1 timeline row");

    // 左侧复选框区域原位勾选完成；右侧标题区域跳转日程详情。
    let row_cy = (row_rect.top + row_rect.bottom) * 0.5;
    assert_eq!(
        page.hit(row_rect.left + 64.0, row_cy, 0.0),
        Some(Action::ToggleScheduleItem("task-1".into()))
    );
    assert_eq!(
        page.hit(row_rect.left + 120.0, row_cy, 0.0),
        Some(Action::OpenScheduleItem("task-1".into()))
    );

    // 年度热力图任意格子支持点击穿透打开当日日记。
    let grid = page
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::YearHeatmap { grid, .. } => Some(grid.clone()),
            _ => None,
        })
        .expect("year heatmap");
    let (col, row, _, _, date) = grid.cells.last().unwrap().clone();
    let cell = grid.cell_rect(col, row);
    let cell_cx = (cell.left + cell.right) * 0.5;
    let cell_cy = (cell.top + cell.bottom) * 0.5;
    assert_eq!(
        page.hit(cell_cx, cell_cy - 200.0, 200.0),
        Some(Action::OpenDailyNote(date))
    );
}

#[test]
fn home_cards_buttons_and_checkboxes_never_bleed_wallpaper_holes() {
    use mochi_core::app_settings::SettingValue;
    let dashboard = dashboard_with_entries();
    let a = active();
    let page = page(Some(&a), &dashboard, AREA);
    let max = max_scroll(&page, AREA);
    let inspect = Inspect {
        block: 0,
        item: 0,
        anchor: Rect::from_size(AREA.left + 80.0, AREA.top + 80.0, 16.0, 16.0),
        title: "2026-08-30".into(),
        detail: "512 字".into(),
    };
    for dark in [false, true] {
        crate::ui::settings_values::reset();
        crate::ui::settings_values::override_for_preview(&[
            ("background.enabled", SettingValue::Bool(true)),
            ("background.imageOpacity", SettingValue::Number(35.0)),
        ]);
        let p = theme::tokens().palette(dark);
        for scroll in [0.0, max * 0.5, max] {
            let mut list = DrawList::new();
            paint_background(&mut list, AREA, p, None);
            paint_interactive(
                &mut list,
                AREA,
                &page,
                scroll,
                p,
                Some(0),
                Some(0),
                Some(&inspect),
            );
            crate::ui::background::apply(&mut list, "wallpaper.png", (1920, 1080), AREA, p);
            assert!(list.finish().is_ok());
            let wallpaper_surfaces: Vec<Rect> = list
                .cmds()
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
                    _ => None,
                })
                .collect();
            assert_eq!(
                wallpaper_surfaces,
                vec![AREA],
                "dark={dark} scroll={scroll}: child blocks must not punch wallpaper holes: {wallpaper_surfaces:?}"
            );
        }
    }
    crate::ui::settings_values::reset();
}
