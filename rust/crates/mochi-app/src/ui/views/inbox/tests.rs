use super::*;
use crate::ui::draw::DrawCmd;

const AREA: Rect = Rect {
    left: 220.0,
    top: 32.0,
    right: 1200.0,
    bottom: 800.0,
};

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn capture(id: &str, content: &str, status: &str, created: i64) -> CaptureItem {
    CaptureItem {
        id: id.into(),
        content: content.into(),
        created_at: created,
        updated_at: created,
        source: "quick-capture".into(),
        status: status.into(),
        archived_path: None,
        archived_at: None,
        web_clip: None,
    }
}

#[test]
fn inbox_tab_renders_quick_note_and_diverse_destination_actions() {
    let mut s = State::default();
    s.items = vec![
        capture("a", "早的", "inbox", 1),
        capture("b", "晚的\n第二行", "inbox", 2),
        capture("c", "归档了", "archived", 3),
    ];
    s.libraries = vec![(
        "计算机通识".into(),
        PathBuf::from("D:/ws/知识库/计算机通识"),
    )];
    assert_eq!(
        s.visible()
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        vec!["b", "a"]
    );
    let lay = layout(&s, AREA);
    assert_eq!(lay.rows.len(), 2);
    for h in [
        Hit::AiTriage,
        Hit::QuickInput,
        Hit::QuickSubmit,
        Hit::TargetLibrary,
        Hit::PickTargetSubfolder,
        Hit::Archive(0),
        Hit::ArchiveSubfolder(0),
        Hit::AppendJournal(0),
        Hit::ArchiveBase(0),
        Hit::ToTask(0),
        Hit::Edit(0),
        Hit::Delete(0),
    ] {
        assert!(lay.rect_of(h).is_some(), "{h:?}");
    }

    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &mut s,
        &lay,
        false,
        10_000,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.contains(&"收件箱".to_owned()) && t.contains(&"晚的".to_owned()));
    assert!(t.contains(&"第二行".to_owned()) && t.contains(&"计算机通识".to_owned()));
    assert!(t.contains(&"存入".to_owned()) && t.contains(&"今日日记".to_owned()));
    assert!(t.contains(&"写入多维表…".to_owned()));
    assert!(list.finish().is_ok());

    s.tab = Tab::Archived;
    let lay = layout(&s, AREA);
    assert_eq!(lay.rows.len(), 1);
    assert!(lay.rect_of(Hit::QuickInput).is_none());
    assert!(lay.rect_of(Hit::Archive(0)).is_none());
    assert!(lay.rect_of(Hit::Delete(0)).is_some());
}

#[test]
fn editing_replaces_row_content_with_field_and_swaps_buttons() {
    let mut s = State::default();
    s.items = vec![capture("a", "原文", "inbox", 1)];
    s.start_edit(&s.items[0].clone());
    let lay = layout(&s, AREA);
    assert!(lay.rect_of(Hit::EditField).is_some());
    assert!(lay.rect_of(Hit::SaveEdit(0)).is_some() && lay.rect_of(Hit::CancelEdit(0)).is_some());
    assert!(lay.rect_of(Hit::Edit(0)).is_none());
    assert_eq!(s.editing.as_ref().unwrap().1.text(), "原文");
}

#[test]
fn empty_inbox_differs_per_tab() {
    let mut s = State::default();
    let pal = theme::tokens().palette(false);
    for (tab, expected) in [
        (Tab::Inbox, "收件箱已清空"),
        (Tab::Archived, "还没有归档过的条目"),
    ] {
        s.tab = tab;
        let lay = layout(&s, AREA);
        let mut list = DrawList::new();
        paint(&mut list, AREA, &mut s, &lay, false, 0, pal);
        assert!(texts(&list).contains(&expected.to_owned()));
    }
}

#[test]
fn ai_triage_banner_and_card_strips_never_overlap_down_to_320px() {
    let mut s = State::default();
    s.items = vec![
        capture("1", "准备周五季度复盘提纲", "inbox", 20),
        capture("2", "今天下午散步想到的灵感片段", "inbox", 10),
    ];
    s.libraries = vec![(
        "一个非常非常长的默认知识库名字".into(),
        PathBuf::from("D:/ws/kb"),
    )];
    s.target_subfolder = Some((
        "知识库/深度阅读/论文笔记".into(),
        PathBuf::from("D:/ws/kb/sub"),
    ));
    s.triage_suggestions = vec![
        TriageSuggestion {
            item_id: "1".into(),
            target: TriageTarget::ScheduleTask {
                date: "2026-11-20".into(),
                title: "准备周五季度复盘提纲".into(),
            },
            reason: "包含明确截止时间与待办动作".into(),
            selected: true,
        },
        TriageSuggestion {
            item_id: "2".into(),
            target: TriageTarget::AppendJournal,
            reason: "日常随感片段".into(),
            selected: false,
        },
    ];

    for width in [320.0, 420.0, 600.0, 1100.0] {
        let area = Rect::from_size(0.0, 0.0, width, 1100.0);
        let lay = layout(&s, area);
        for h in [
            Hit::ApplyAllTriage,
            Hit::DismissTriage,
            Hit::ToggleTriage(0),
            Hit::ApplyOneTriage(0),
            Hit::ClearTargetSubfolder,
        ] {
            assert!(lay.rect_of(h).is_some(), "w={width} {h:?}");
        }
        for (idx, (r, h)) in lay.entries.iter().enumerate() {
            for (other, oh) in lay.entries.iter().skip(idx + 1) {
                assert!(
                    r.intersect(other).is_empty(),
                    "overlap at width={width}: {h:?} ({r:?}) vs {oh:?} ({other:?})"
                );
            }
        }
        let mut list = DrawList::new();
        paint(
            &mut list,
            area,
            &mut s,
            &lay,
            true,
            20_000,
            theme::tokens().palette(false),
        );
        assert!(list.finish().is_ok());
    }
}

#[test]
fn inbox_controls_and_cards_never_bleed_wallpaper_holes() {
    use mochi_core::app_settings::SettingValue;
    let viewport = Rect::from_size(0.0, 0.0, 1440.0, 900.0);
    for dark in [false, true] {
        crate::ui::settings_values::reset();
        crate::ui::settings_values::override_for_preview(&[
            ("background.enabled", SettingValue::Bool(true)),
            ("background.imageOpacity", SettingValue::Number(40.0)),
        ]);
        let p = theme::tokens().palette(dark);

        // 1. Populated + Triage + Subfolder + Error + Inline Editing
        let mut s = State::default();
        s.items = vec![
            capture("1", "准备周五季度复盘提纲", "inbox", 20),
            capture("2", "今天下午散步想到的灵感片段", "inbox", 10),
            capture("3", "已归档条目", "archived", 5),
        ];
        s.libraries = vec![("默认库".into(), PathBuf::from("D:/ws/kb"))];
        s.target_subfolder = Some(("子目录".into(), PathBuf::from("D:/ws/kb/sub")));
        s.error = "同步失败提示".into();
        s.triage_suggestions = vec![TriageSuggestion {
            item_id: "1".into(),
            target: TriageTarget::AppendJournal,
            reason: "测试分拣".into(),
            selected: true,
        }];
        let lay = layout(&s, AREA);
        let mut list = DrawList::new();
        list.rect(viewport, p.background);
        paint(&mut list, AREA, &mut s, &lay, true, 20_000, p);
        crate::ui::background::apply(&mut list, "wallpaper.png", (1920, 1080), viewport, p);
        assert!(list.finish().is_ok());
        let surfaces: Vec<Rect> = list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert!(
            surfaces.len() <= 1 && surfaces.iter().all(|r| *r == AREA),
            "dark={dark} populated inbox leaked child wallpaper surfaces: {surfaces:?}"
        );

        // 2. Editing state + Empty state
        s.start_edit(&s.items[1].clone());
        let edit_lay = layout(&s, AREA);
        let mut edit_list = DrawList::new();
        list_with_wallpaper_check(&mut edit_list, viewport, AREA, &mut s, &edit_lay, p, dark);

        let mut empty_state = State::default();
        let empty_lay = layout(&empty_state, AREA);
        let mut empty_list = DrawList::new();
        list_with_wallpaper_check(
            &mut empty_list,
            viewport,
            AREA,
            &mut empty_state,
            &empty_lay,
            p,
            dark,
        );
    }
    crate::ui::settings_values::reset();
}

fn list_with_wallpaper_check(
    list: &mut DrawList,
    viewport: Rect,
    area: Rect,
    s: &mut State,
    lay: &Layout,
    p: &Palette,
    dark: bool,
) {
    list.rect(viewport, p.background);
    paint(list, area, s, lay, true, 20_000, p);
    crate::ui::background::apply(list, "wallpaper.png", (1920, 1080), viewport, p);
    assert!(list.finish().is_ok());
    let surfaces: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert!(
        surfaces.len() <= 1 && surfaces.iter().all(|r| *r == area),
        "dark={dark} leaked child wallpaper surfaces: {surfaces:?}"
    );
}
