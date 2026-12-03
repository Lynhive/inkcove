use super::*;
use crate::desktop_cards::{Card, DesktopConfig, Interaction};

#[test]
fn every_card_at_the_product_limit_gets_a_source_budget() {
    let root = workspace("maximum-sources");
    fs::write(root.join("note.md"), "# 每张卡片都应显示\n").unwrap();
    let mut config = DesktopConfig::default();
    for i in 0..super::super::MAX_CARDS {
        let mut card = Card::new(format!("卡片 {i}"), Module::Document);
        card.pages[0].source = Some("note.md".into());
        card.pages[0].options = vec!["title".into()];
        config.cards.push(card);
    }
    let snapshot = build_snapshot(&root, &config).unwrap();
    assert_eq!(snapshot.pages.len(), super::super::MAX_CARDS);
    assert!(
        snapshot.pages.values().all(|p| !p.rows.is_empty()),
        "{snapshot:?}"
    );
    fs::create_dir_all(root.join("library")).unwrap();
    fs::write(root.join("library/note.md"), "# 内容\n").unwrap();
    for card in &mut config.cards {
        card.pages[0].module = Module::Knowledge;
        card.pages[0].source = Some("library".into());
        card.pages[0].options = vec!["recent".into()];
    }
    let snapshot = build_snapshot(&root, &config).unwrap();
    assert!(
        snapshot.pages.values().all(|p| !p.rows.is_empty()),
        "{snapshot:?}"
    );
}

/// 写入几条今天截止的待办任务。
pub(super) fn seed_tasks(root: &Path, titles: &[&str]) -> Vec<String> {
    let today = crate::agenda::time::date_key(crate::agenda::time::today());
    crate::agenda::AgendaStore::new(root)
        .mutate(crate::agenda::Source::User, |ed| {
            titles
                .iter()
                .map(|title| {
                    ed.create_task(crate::agenda::TaskDraft {
                        title: (*title).into(),
                        due: Some(today.clone()),
                        ..Default::default()
                    })
                })
                .collect()
        })
        .unwrap()
        .0
}

fn workspace(tag: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::tagged("mochi-desktop-provider", tag)
}

#[test]
fn empty_inbox_provider_is_bounded_and_empty() {
    let root = workspace("empty");
    let mut config = DesktopConfig::new();
    config.cards.push(Card::new("收件箱", Module::Inbox));
    let snapshot = build_snapshot(&root, &config).unwrap();
    assert_eq!(snapshot.pages.len(), 1);
    assert!(snapshot.pages.values().next().unwrap().rows.is_empty());
}

#[test]
fn schedule_and_inbox_use_real_workspace_files() {
    let root = workspace("fixtures");
    seed_tasks(&root, &["读书"]);
    fs::create_dir_all(root.join("收件箱")).unwrap();
    fs::write(
        root.join("收件箱/items.json"),
        r#"{"version":1,"items":[{"id":"cap-1","content":"收集资料","createdAt":1,"updatedAt":2,"source":"app","status":"inbox","archivedPath":null,"archivedAt":null}]}"#,
    )
    .unwrap();
    let mut config = DesktopConfig::new();
    config.cards.push(Card::new("日程", Module::Schedule));
    config.cards.push(Card::new("收件箱", Module::Inbox));
    let snapshot = build_snapshot(&root, &config).unwrap();
    let schedule = snapshot
        .pages
        .values()
        .find(|page| page.title.starts_with("日程"))
        .unwrap();
    assert_eq!(schedule.rows[0].title, "读书");
    assert!(matches!(
        &schedule.rows[0].action,
        Some(Action::ToggleTask { id, checked: true }) if id.starts_with("task-")
    ));
    let inbox = snapshot
        .pages
        .values()
        .find(|page| page.title == "收件箱")
        .unwrap();
    assert_eq!(inbox.rows[0].title, "收集资料");
}

#[test]
fn page_interaction_can_force_open_only_and_limits_are_hard() {
    let root = workspace("caps");
    let ids = seed_tasks(&root, &["一", "二"]);
    let mut config = DesktopConfig::new();
    let mut card = Card::new("日程", Module::Schedule);
    card.pages[0].interaction = Interaction::OpenOnly;
    config.cards.push(card);
    config.cards.push(Card::new("收件箱", Module::Inbox));
    let snapshot = build_snapshot_with_limits(
        &root,
        &config,
        SnapshotLimits {
            max_cards: 1,
            max_rows: 1,
            max_read_bytes: 1024,
            max_dir_entries: 8,
        },
    )
    .unwrap();
    assert_eq!(snapshot.pages.len(), 1);
    let page = snapshot.pages.values().next().unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(matches!(
        &page.rows[0].action,
        Some(Action::ToggleTask { id, checked: true }) if ids.contains(id)
    ));
}

#[test]
fn source_rows_are_metadata_only_and_path_traversal_is_rejected() {
    let root = workspace("source");
    fs::write(root.join("linked.md"), "very large note body is not read").unwrap();
    let mut config = DesktopConfig::new();
    let mut card = Card::new("来源", Module::Document);
    card.pages[0].source = Some("linked.md".into());
    config.cards.push(card);
    let snapshot = build_snapshot(&root, &config).unwrap();
    let row = &snapshot.pages.values().next().unwrap().rows[0];
    assert_eq!(row.action, Some(Action::OpenFile("linked.md".into())));
    assert!(crate::desktop_cards::safe_source_path(&root, "../outside").is_err());
}
