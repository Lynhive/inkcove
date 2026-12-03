#[test]
fn extended_geometry_and_appearance_limits_roundtrip_and_reject_overflow() {
    let mut config = super::DesktopConfig {
        cards: vec![super::Card::new("geometry", super::Module::Clock)],
        ..Default::default()
    };
    for (x, y, w, h, opacity, font) in [
        (
            -1920,
            -1080,
            super::MIN_CARD_WIDTH,
            super::MIN_CARD_HEIGHT,
            super::MIN_CARD_OPACITY,
            super::MIN_CARD_FONT_SIZE,
        ),
        (
            2560,
            0,
            super::MAX_CARD_WIDTH,
            super::MAX_CARD_HEIGHT,
            super::MAX_CARD_OPACITY,
            super::MAX_CARD_FONT_SIZE,
        ),
    ] {
        let card = &mut config.cards[0];
        (card.x, card.y, card.width, card.height) = (x, y, w, h);
        card.appearance.opacity = opacity;
        card.appearance.font_size = font;
        config.validate().unwrap();
        let parsed: super::DesktopConfig =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(parsed, config);
    }
    for (x, width, font) in [
        (i32::MAX, 480, 18),
        (24, super::MAX_CARD_WIDTH + 1, 18),
        (24, 480, super::MAX_CARD_FONT_SIZE + 1),
    ] {
        let card = &mut config.cards[0];
        card.x = x;
        card.width = width;
        card.appearance.font_size = font;
        assert!(config.validate().is_err());
    }
}

#[test]
fn appearance_defaults_and_customization_roundtrip() {
    let old: super::Appearance =
        serde_json::from_str(r#"{"opacity":85,"fontSize":16,"fontColor":null}"#).unwrap();
    assert_eq!(old.font_size, 16);
    assert_eq!(old.background_color, Some(super::GLASS_BACKGROUND));
    let explicit: super::Appearance = serde_json::from_str(r#"{"backgroundColor":null}"#).unwrap();
    assert_eq!(explicit.background_color, None);
    assert!(!old.show_border);
    let mut config = super::DesktopConfig::default();
    let mut card = super::Card::new("test", super::Module::Inbox);
    card.appearance.background_color = Some(0x152c42);
    card.appearance.spacing = 2;
    card.appearance.show_details = true;
    config.cards.push(card);
    for size in MIN_CARD_FONT_SIZE..=MAX_CARD_FONT_SIZE {
        config.cards[0].appearance.font_size = size;
        config.validate().unwrap();
    }
    let json = serde_json::to_string(&config).unwrap();
    assert_eq!(
        serde_json::from_str::<super::DesktopConfig>(&json).unwrap(),
        config
    );
    config.cards[0].appearance.background_color = Some(0x1000000);
    assert!(config.validate().is_err());
    config.cards[0].appearance.background_color = None;
    config.cards[0].appearance.spacing = 3;
    assert!(config.validate().is_err());
}

use super::*;

fn workspace(tag: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::tagged("mochi-desktop-cards", tag)
}

#[test]
fn config_round_trips_and_missing_is_empty() {
    let root = workspace("roundtrip");
    let mut config = DesktopConfig::new();
    let mut card = Card::new("今日", Module::Schedule);
    card.pages.push(Page::new(Module::Inbox));
    card.active_page = card.pages[1].id.clone();
    config.cards.push(card);
    config.save(&root).unwrap();
    let loaded = DesktopConfig::load(&root).unwrap();
    assert_eq!(config, loaded);
}

#[test]
fn corrupt_file_is_preserved_as_an_error() {
    let root = workspace("corrupt");
    let path = DesktopConfig::path(&root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{broken").unwrap();
    assert!(DesktopConfig::load(&root).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "{broken");
}

#[test]
fn import_disables_cards_and_regenerates_ids_on_merge() {
    let mut source = DesktopConfig::new();
    source.cards.push(Card::new("源卡片", Module::Home));
    let text = source.export_json().unwrap();
    let imported = DesktopConfig::import_json(&text).unwrap();
    assert!(!imported.cards[0].enabled);
    let old_id = source.cards[0].id.clone();
    let mut target = DesktopConfig::new();
    let ids = target.merge_import(&text).unwrap();
    assert_eq!(ids.len(), 1);
    assert_ne!(ids[0], old_id);
    assert!(!target.cards[0].enabled);
}

#[test]
fn retired_pages_are_skipped_when_loading_or_importing_cards() {
    let search = super::Card::new("Search", Module::Search);
    let mut retained = serde_json::to_value(&search).unwrap();
    retained["pages"][0]["utility"] =
        serde_json::json!({"query":"notes", "location":"", "mediaSource":""});
    retained["pages"]
        .as_array_mut()
        .unwrap()
        .insert(0, serde_json::json!({"id":"old-music","module":"music"}));
    retained["activePage"] = serde_json::json!("old-music");
    let mut retired = retained.clone();
    retired["pages"] = serde_json::json!([
        {"id":"old-weather","module":"weather"},
        {"id":"old-english","module":"english"}
    ]);
    let text =
        serde_json::json!({"version": super::DESKTOP_CARDS_VERSION, "cards":[retired, retained]})
            .to_string();

    let loaded: DesktopConfig = serde_json::from_str(&text).unwrap();
    loaded.validate().unwrap();
    assert_eq!(loaded.cards.len(), 1);
    assert_eq!(loaded.cards[0].id, search.id);
    assert_eq!(loaded.cards[0].pages.len(), 1);
    let active = loaded.cards[0].active_page().unwrap();
    assert_eq!(active.id, search.active_page);
    assert_eq!(active.utility.query, "notes");
    let imported = DesktopConfig::import_json(&text).unwrap();
    assert_eq!(imported.cards.len(), 1);
    assert!(!imported.cards[0].enabled);
    assert!(DesktopConfig::import_json(&text.replace("\"search\"", "\"unknown\"")).is_err());
}

#[test]
fn import_rejects_path_traversal_and_unsupported_versions() {
    let bad_path = serde_json::json!({
        "version": 1,
        "cards": [{
            "id": "card-a", "title": "a", "enabled": true, "locked": false,
            "x": 0, "y": 0, "width": 320, "height": 220,
            "activePage": "page-a",
            "pages": [{"id":"page-a","title":"a","module":"home","options":["today"],"source":"../outside","limit":8}]
        }]
    });
    assert!(DesktopConfig::import_json(&bad_path.to_string()).is_err());
    let bad_version = serde_json::json!({"version": 99, "cards": []});
    assert!(DesktopConfig::import_json(&bad_version.to_string()).is_err());
}

#[test]
fn action_round_trip_keeps_idempotent_task_state() {
    let action = Action::ToggleTask {
        id: "task-1".into(),
        checked: true,
    };
    let json = serde_json::to_string(&action).unwrap();
    assert_eq!(
        json,
        r#"{"type":"toggleTask","value":{"id":"task-1","checked":true}}"#
    );
    let decoded: Action = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, action);
}
