use super::*;
#[test]
fn desktop_import_preserves_cross_page_events_with_new_ids() {
    let mut cfg = DesktopConfig::default();
    let mut card = Card::new("联动", Module::Custom);
    let other = Page::new(Module::Clock);
    let mut n = studio::Node::new(studio::Kind::Button);
    n.events = vec![studio::Binding {
        action: studio::Action::SwitchPage,
        target: other.id.clone(),
        ..Default::default()
    }];
    card.pages[0].studio.nodes.push(n);
    card.pages.push(other);
    cfg.cards.push(card);
    let mut imported = DesktopConfig::default();
    imported
        .merge_import(&serde_json::to_string(&cfg).unwrap())
        .unwrap();
    let c = &imported.cards[0];
    assert_ne!(c.pages[1].id, cfg.cards[0].pages[1].id);
    assert_eq!(c.pages[0].studio.nodes[0].events[0].target, c.pages[1].id);
    assert!(!c.enabled);
}
#[test]
fn desktop_document_templates_include_nested_files_and_data_components() {
    let root = crate::test_support::TempWorkspace::new("mochi-desktop-docs-");
    std::fs::create_dir_all(root.join("知识库/个人/项目/资料")).unwrap();
    for ext in ["mcb", "mcanvas", "exam"] {
        std::fs::write(
            root.join(format!("知识库/个人/项目/资料/示例.{ext}")),
            "document placeholder",
        )
        .unwrap();
    }
    let mut cfg = DesktopConfig::default();
    for module in [Module::Base, Module::Canvas, Module::Exam] {
        cfg.cards.push(Card::new(module.label(), module));
    }
    let mut custom = Card::new("列表", Module::Custom);
    let mut node = studio::Node::new(studio::Kind::Data);
    node.target = "exam".into();
    custom.pages[0].studio.nodes.push(node.clone());
    cfg.cards.push(custom);
    let snap = SnapshotBuilder::new(&root).build(&cfg).unwrap();
    for c in cfg.cards.iter().take(3) {
        let page = &c.pages[0];
        let rows = &snap.pages[&page_key(&c.id, &page.id)].rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "示例");
        assert!(
            matches!(&rows[0].action,Some(Action::OpenFile(path)) if path.contains("项目/资料"))
        );
    }
    let c = &cfg.cards[3];
    assert_eq!(
        snap.pages[&format!("{}:node:{}", page_key(&c.id, &c.pages[0].id), node.id)]
            .rows
            .len(),
        1
    );
}
#[test]
fn desktop_shortcut_auto_layout_scrolls_without_stacking() {
    let mut s = studio::Studio::default();
    s.add_shortcuts(
        &(0..40)
            .map(|i| format!("C:/Desktop/{i}.lnk"))
            .collect::<Vec<_>>(),
    );
    s.arrange_shortcuts();
    assert_eq!(s.height, 250);
    let mut positions = std::collections::HashSet::new();
    assert!(s.nodes.iter().all(|n| positions.insert((n.x, n.y))));
    s.validate().unwrap();
}

#[test]
fn capsule_preserves_edge_dock_memory_and_quick_task_persists() {
    let mut a = Appearance::default();
    assert_eq!(a.corner_radius, DEFAULT_CARD_CORNER_RADIUS);
    a.edge_dock = true;
    a.set_capsule(true);
    assert!(a.capsule);
    assert!(!a.edge_dock);
    assert!(a.pre_capsule_edge_dock);
    a.set_capsule(false);
    assert!(!a.capsule);
    assert!(a.edge_dock);
    assert!(!a.pre_capsule_edge_dock);

    let mut cfg = DesktopConfig::default();
    let mut card = Card::new("圆角校验", Module::Schedule);
    card.appearance.corner_radius = 99;
    cfg.cards.push(card);
    assert!(cfg.validate().is_err());
    cfg.cards[0].appearance.corner_radius = MAX_CARD_CORNER_RADIUS;
    assert!(cfg.validate().is_ok());

    let root = crate::test_support::TempWorkspace::new("mochi-desktop-quick-task-");
    let task_id = mutations::create_quick_task(&root, "桌面原位新建待办").unwrap();
    assert!(!task_id.is_empty());
    let snap = SnapshotBuilder::new(&root).build(&cfg).unwrap();
    let page_rows = &snap.pages[&page_key(&cfg.cards[0].id, &cfg.cards[0].pages[0].id)].rows;
    assert!(page_rows.iter().any(|r| r.title == "桌面原位新建待办"));
}

#[test]
fn display_topology_profiles_restore_secondary_monitor_layout_after_reconnect() {
    let dual = "2:0,0,1920x1080|1920,0,2560x1440";
    let single = "1:0,0,1920x1080";

    let mut cfg = DesktopConfig::default();
    let mut card = Card::new("副屏看板", Module::Schedule);
    card.x = 2120;
    card.y = 88;
    card.width = 520;
    card.height = 640;
    card.remember_topology(dual);

    // 拔掉外接屏切到单屏会议室，甚至在单屏上手动挪动位置并落盘：
    card.apply_topology(dual, single);
    card.x = 120;
    card.y = 60;
    card.remember_topology(single);
    cfg.cards.push(card);

    let encoded = cfg.export_json().unwrap();
    let mut restored: DesktopConfig = serde_json::from_str(&encoded).unwrap();
    restored.validate().unwrap();

    // 重新接入副屏后，恢复双屏拓扑下的原副屏坐标。
    assert!(restored.cards[0].apply_topology(single, dual));
    assert_eq!(restored.cards[0].x, 2120);
    assert_eq!(restored.cards[0].y, 88);
    assert_eq!(restored.cards[0].width, 520);
    assert_eq!(restored.cards[0].height, 640);
}
