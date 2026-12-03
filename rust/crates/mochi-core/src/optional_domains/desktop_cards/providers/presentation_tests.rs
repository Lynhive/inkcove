use super::*;
fn workspace(tag: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::tagged("mochi-desktop", tag)
}
#[test]
fn desktop_new_templates_and_unlimited_documents_have_real_metadata() {
    let root = workspace("presentation");
    fs::create_dir_all(root.join(".mochi")).unwrap();
    fs::create_dir_all(root.join("知识库/A/目录")).unwrap();
    fs::write(root.join("知识库/A/目录/文件.md"), "text").unwrap();
    let files: Vec<_> = (0..30)
        .map(|i| {
            let path = format!("doc-{i}.md");
            fs::write(root.join(&path), "content").unwrap();
            serde_json::json!({"path":path,"title":format!("doc-{i}.md")})
        })
        .collect();
    fs::write(
        root.join(".mochi/recent.json"),
        serde_json::to_vec(&files).unwrap(),
    )
    .unwrap();
    fs::write(
        root.join(".mochi/libraries.json"),
        r#"[{"id":"a","name":"库 A","type":"knowledge","path":"知识库/A","icon":"BookOpen"}]"#,
    )
    .unwrap();
    let builder = SnapshotBuilder::new(&root);
    let home = builder.build_page(&Page::new(Module::Home));
    assert_eq!(home.rows.len(), 14);
    assert!(home
        .rows
        .iter()
        .all(|row| matches!(row.action, Some(Action::OpenModule(_))) && row.detail.is_empty()));
    let mut page = Page::new(Module::Recent);
    let recent = builder.build_page(&page);
    assert_eq!(recent.rows.len(), 30);
    assert!(recent.rows.iter().all(|row| !row.title.ends_with(".md")
        && row.meta.always_detail
        && !row.detail.is_empty()));
    page.limit = 1;
    page.presentation.show_extensions = true;
    let limited = builder.build_page(&page);
    assert_eq!(limited.rows.len(), 1);
    assert!(limited.rows[0].title.ends_with(".md"));
    let mut library = Page::new(Module::Knowledge);
    assert_eq!(builder.build_page(&library).rows.len(), 1);
    library.presentation.expand_libraries = true;
    let tree = builder.build_page(&library);
    assert_eq!(
        tree.rows.len(),
        1,
        "snapshot must not enumerate collapsed descendants"
    );
    assert_eq!(tree.rows[0].meta.icon, "BookOpen");
}

#[test]
fn completed_behavior_persists_and_follows_schedule_toggles() {
    use super::super::CompletedBehavior::{Hide, Keep, Strike};
    let root = workspace("completed-behavior");
    let today = crate::agenda::time::date_key(crate::agenda::time::today());
    let task = crate::agenda::AgendaStore::new(&root)
        .mutate(crate::agenda::Source::User, |ed| {
            let task = ed.create_task(crate::agenda::TaskDraft {
                title: "任务".into(),
                ..Default::default()
            })?;
            let entry = ed.create_entry(crate::agenda::EntryDraft {
                title: "事件".into(),
                start: format!("{today}T00:00"),
                end: format!("{today}T00:30"),
                ..Default::default()
            })?;
            ed.set_entry_status(&entry, crate::agenda::EntryStatus::Done, None)?;
            Ok(task)
        })
        .unwrap()
        .0;
    let builder = SnapshotBuilder::new(&root);
    let mut page = Page::new(Module::Schedule);
    assert_eq!(builder.build_page(&page).rows.len(), 1);
    page.options.push("completed".into());
    assert_eq!(page.completed_behavior(), Keep);
    assert_eq!(builder.build_page(&page).rows.len(), 2);
    for behavior in [Hide, Strike, Keep] {
        page.presentation.completed_behavior = Some(behavior);
        let saved = serde_json::to_string(&page).unwrap();
        let restored: Page = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.completed_behavior(), behavior);
        super::super::toggle_schedule_item(&root, &task, true).unwrap();
        let rows = SnapshotBuilder::new(&root).build_page(&restored).rows;
        assert_eq!(rows.len(), if behavior == Hide { 0 } else { 2 });
        assert!(rows.iter().all(|r| r.checked == Some(true)));
        super::super::toggle_schedule_item(&root, &task, false).unwrap();
        let rows = SnapshotBuilder::new(&root).build_page(&restored).rows;
        assert!(rows
            .iter()
            .any(|r| r.title == "任务" && r.checked == Some(false)));
    }
}

#[test]
fn daily_life_rows_have_no_checkbox_or_completion_action() {
    struct TempDir(crate::test_support::TempWorkspace);

    let root = TempDir(crate::test_support::TempWorkspace::new(
        "mochi-daily-life-card-",
    ));
    let store = crate::agenda::AgendaStore::new(&root.0);
    let today = crate::agenda::time::date_key(crate::agenda::time::today());
    let (id, _) = store
        .mutate(crate::agenda::Source::User, |editor| {
            editor.create_entry(crate::agenda::EntryDraft {
                title: "放空".into(),
                start: format!("{today}T13:00"),
                end: format!("{today}T13:30"),
                schedule_type: crate::agenda::ScheduleType::DailyLife,
                ..Default::default()
            })
        })
        .unwrap();
    let page = Page::new(Module::Schedule);
    let result = SnapshotBuilder::new(&root.0).build_page(&page);
    let row = result.rows.iter().find(|row| row.title == "放空").unwrap();
    assert_eq!(row.checked, None);
    assert!(row.detail.contains("日常作息"));
    assert_eq!(row.action, Some(Action::OpenModule("schedule".into())));
    let before = store.load().unwrap();
    assert!(!super::super::toggle_schedule_item(&root.0, &id, true).unwrap());
    assert_eq!(store.load().unwrap(), before);
}

#[test]
fn desktop_schedule_dates_and_overlapping_custom_groups() {
    let root = workspace("schedule-presentation");
    crate::agenda::AgendaStore::new(&root)
        .mutate(crate::agenda::Source::User, |ed| {
            ed.create_task(crate::agenda::TaskDraft {
                title: "整理".into(),
                priority: Some(crate::agenda::Priority::Urgent),
                due: Some("2026-09-20T10:00".into()),
                ..Default::default()
            })?;
            let done = ed.create_task(crate::agenda::TaskDraft {
                title: "完成".into(),
                ..Default::default()
            })?;
            ed.set_task_status(&done, crate::agenda::TaskStatus::Done)?;
            Ok(())
        })
        .unwrap();
    let builder = SnapshotBuilder::new(&root);
    let mut page = Page::new(Module::Schedule);
    let list = builder.build_page(&page);
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].meta.date, "2026-09-20");
    assert!(!list.rows[0].detail.contains("2026-09-20"));
    page.presentation.schedule_view = 2;
    page.presentation.groups = vec![
        super::super::ScheduleGroup {
            name: "紧急".into(),
            rule: "优先级=紧急".into(),
        },
        super::super::ScheduleGroup {
            name: "本周".into(),
            rule: "日期<2026-09-21".into(),
        },
    ];
    let list = builder.build_page(&page);
    assert_eq!(list.rows.len(), 2);
    assert_ne!(list.rows[0].id, list.rows[1].id);
    assert_eq!(list.rows[0].meta.group, "紧急");
    assert_eq!(list.rows[1].meta.group, "本周");
}
