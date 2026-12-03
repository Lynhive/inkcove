use super::*;
use chrono::{Local, TimeZone};

fn fixtures() -> (State, Vec<AiSessionMeta>) {
    let state = State {
        projects: vec![
            AiProject {
                id: "mochi".into(),
                name: "mochi".into(),
                order: 0,
                ..Default::default()
            },
            AiProject {
                id: "learning".into(),
                name: "学习与计划".into(),
                order: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let now = Local::now().timestamp_millis();
    let sessions = [
        ("修复 Codex CLI 订阅时转写卡死", Some("mochi"), 0),
        ("修复背景不可见问题", Some("mochi"), 0),
        ("梳理墨池 AI 产品能力缺口", Some("mochi"), 1),
        ("算法实现思路汇总", Some("learning"), 1),
        ("英语词汇搭配与情景练习", Some("learning"), 2),
        ("查看工作区全局工作流", None, 4),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (title, project, days))| AiSessionMeta {
        id: i.to_string(),
        title: title.into(),
        project_id: project.map(str::to_owned),
        updated_at: now - days * 86_400_000,
        message_count: 4,
        ..Default::default()
    })
    .collect();
    (state, sessions)
}

#[test]
fn project_view_groups_by_identity_and_search_opens_collapsed_matches() {
    let (mut state, mut sessions) = fixtures();
    state.view_mode = ViewMode::Project;
    sessions.push(AiSessionMeta {
        id: "orphan".into(),
        title: "项目已删除的会话".into(),
        project_id: Some("missing".into()),
        ..Default::default()
    });
    let area = Rect::from_size(0.0, 0.0, 320.0, 620.0);
    let lay = layout(&state, &sessions, area);
    assert_eq!(
        lay.groups
            .iter()
            .map(|(_, group)| group.id.as_str())
            .collect::<Vec<_>>(),
        ["project:mochi", "project:learning", "unassigned"]
    );
    assert_eq!(lay.rows.len(), sessions.len());
    state.collapsed_groups.insert("project:mochi".into());
    let collapsed = layout(&state, &sessions, area);
    assert_eq!(collapsed.rows.len(), 4);
    assert_eq!(
        collapsed.hit(30.0, collapsed.groups[0].0.top + 10.0),
        Some(Hit::ToggleGroup("project:mochi".into()))
    );
    state.query.set_text("mochi");
    let filtered = layout(&state, &sessions, area);
    assert_eq!(filtered.groups.len(), 1);
    assert_eq!(filtered.rows.len(), 3);
    assert!(!filtered.groups[0].1.collapsed);
}

#[test]
fn date_view_uses_day_headers_with_pinned_section_and_compact_rows() {
    let (state, mut sessions) = fixtures();
    let same_day = Local
        .with_ymd_and_hms(2026, 10, 17, 14, 0, 0)
        .unwrap()
        .timestamp_millis();
    for session in &mut sessions {
        session.updated_at = same_day;
    }
    sessions[0].pinned = true;
    let lay = layout(&state, &sessions, Rect::from_size(0.0, 0.0, 320.0, 620.0));
    assert_eq!(lay.groups.len(), 2);
    assert_eq!(lay.groups[0].1.id, "pinned");
    assert_eq!(lay.rows[0].1.id, "0");
    assert!(lay.rows.iter().all(|(rect, _)| rect.height() == 34.0));
    let view_hits: Vec<_> = lay
        .entries
        .iter()
        .filter(|(_, hit)| matches!(hit, Hit::View(_)))
        .collect();
    assert_eq!(view_hits.len(), 1);
    let toggle_btn = view_hits[0].0;
    assert_eq!(
        lay.hit(toggle_btn.left + 8.0, toggle_btn.top + 8.0),
        Some(Hit::View(ViewMode::Project))
    );
    assert_eq!(
        lay.hit(lay.groups[1].0.left + 8.0, lay.groups[1].0.top + 8.0),
        None
    );
}

#[test]
fn folder_menu_hit_does_not_toggle_the_folder() {
    let (mut state, sessions) = fixtures();
    state.view_mode = ViewMode::Project;
    let layout = layout(&state, &sessions, Rect::from_size(0.0, 0.0, 320.0, 620.0));
    let folder = layout.groups[0].0;
    assert_eq!(
        layout.hit(folder.right - 12.0, folder.top + 14.0),
        Some(Hit::ProjectMenu(Some("mochi".into())))
    );
    let unassigned = layout.groups.last().unwrap().0;
    assert_eq!(
        layout.hit(unassigned.right - 12.0, unassigned.top + 14.0),
        Some(Hit::ProjectMenu(None))
    );
    assert_eq!(
        layout.hit(folder.left + 12.0, folder.top + 14.0),
        Some(Hit::ToggleGroup("project:mochi".into()))
    );
}

#[test]
fn grouped_sidebar_render_preview() {
    crate::ui::settings_values::reset();
    let (mut state, sessions) = fixtures();
    for dark in [false, true] {
        for mode in [ViewMode::Date, ViewMode::Project] {
            state.view_mode = mode;
            let area = Rect::from_size(0.0, 0.0, 320.0, 620.0);
            let lay = layout(&state, &sessions, area);
            let palette = super::super::theme::tokens().palette(dark);
            let mut list = DrawList::new();
            paint(
                &mut list,
                area,
                &mut state,
                &lay,
                Some("0"),
                false,
                false,
                palette,
            );
            assert!(list.finish().is_ok());
            if let Some(output) = std::env::var_os("MOCHI_SIDEBAR_PREVIEW_DIR") {
                // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
                let _com = mochi_platform::com::ComGuard::sta().ok();
                let mut renderer = crate::gfx::Renderer::new().unwrap();
                let snapshot = renderer.prepare_snapshot(320, 620, 96.0).unwrap();
                renderer
                    .present(
                        windows::Win32::Foundation::HWND::default(),
                        palette.background,
                        &list,
                    )
                    .unwrap();
                let output = std::path::PathBuf::from(output);
                std::fs::create_dir_all(&output).unwrap();
                renderer
                    .save_snapshot(
                        &snapshot,
                        &output.join(format!(
                            "{}-{}.png",
                            mode.setting(),
                            if dark { "dark" } else { "light" }
                        )),
                    )
                    .unwrap();
            }
        }
    }
}
