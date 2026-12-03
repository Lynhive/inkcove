//! 基于与编辑器一致的模块默认参数构建的可调整桌面卡片布局模板。
use crate::desktop_cards::{self as model, Card, Module};
use serde_json::{json, Value};

pub(super) fn catalog() -> Value {
    json!({
        "templates":Module::ALL.iter().map(|m|json!({
            "module":m,"label":m.label(),"card":Card::new(m.label(),*m),
            "page":m.default_page(),"options":m.options().iter().map(|o|
                json!({"key":o.key,"label":o.label,"description":o.description})
            ).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "presets":presets(),
        "displayContext":model::display::layout_context(),
        "geometry":{
            "positionUnit":"physicalPixels","sizeUnit":"DIP",
            "positionRange":[model::MIN_CARD_POSITION,model::MAX_CARD_POSITION],
            "widthRange":[model::MIN_CARD_WIDTH,model::MAX_CARD_WIDTH],
            "heightRange":[model::MIN_CARD_HEIGHT,model::MAX_CARD_HEIGHT],
            "sampleScale":1.0,"marginDip":24,"gapDip":24,
            "note":mochi_i18n::text("desktop.agent.layout_note")
        },
        "appearance":{
            "opacityRange":[model::MIN_CARD_OPACITY,model::MAX_CARD_OPACITY],
            "fontSizeRange":[model::MIN_CARD_FONT_SIZE,model::MAX_CARD_FONT_SIZE],
            "recommendedOpacity":92,"recommendedFontSize":16,"recommendedRowPadding":6
        }
    })
}

fn styled(module: Module, title_key: &str, rect: (i32, i32, u32, u32), dark: bool) -> Card {
    let mut card = Card::new(mochi_i18n::text(title_key), module);
    (card.x, card.y, card.width, card.height) = rect;
    card.appearance.opacity = 92;
    card.appearance.font_size = 16;
    card.appearance.row_padding = 6;
    card.appearance.font_color = Some(if dark { 0xf4f4f5 } else { 0x172334 });
    card.appearance.background_color = Some(if dark { 0x202733 } else { 0xe9edf1 });
    card.appearance.show_single_page_name = false;
    card.appearance.show_separators = false;
    card
}

fn preset(
    id: &str,
    title_key: &str,
    description_key: &str,
    cards: Vec<Card>,
    inputs: Value,
) -> Value {
    json!({"id":id,"title":mochi_i18n::text(title_key),
        "description":mochi_i18n::text(description_key),"cards":cards,"requiredInputs":inputs,
        "placement":"sampleOffsetsAt96Dpi","gapDip":24,"marginDip":24})
}

pub(super) fn presets() -> Vec<Value> {
    let mut folder = styled(
        Module::Folder,
        "desktop.agent.preset.organizer",
        (24, 24, 640, 520),
        false,
    );
    folder.enabled = false;
    folder.pages[0].folder.group_by_type = true;
    folder.pages[0].folder.auto_organize = false;
    folder.pages[0].presentation.grid = true;
    folder.pages[0].presentation.columns = 4;
    folder.pages[0].presentation.grid_height = 88;
    folder.pages[0].presentation.show_names = true;
    folder.pages[0].presentation.show_extensions = false;
    folder.pages[0].presentation.show_groups = true;

    let mut schedule = styled(
        Module::Schedule,
        "desktop.agent.preset.focus",
        (24, 24, 480, 600),
        false,
    );
    schedule.pages[0].presentation.schedule_view = 0;
    schedule.pages[0].presentation.show_checks = true;
    schedule.pages[0].presentation.heading_size = 13;
    let timer = styled(
        Module::Pomodoro,
        "desktop.agent.preset.timer",
        (528, 24, 320, 260),
        false,
    );
    let focus_clock = styled(
        Module::Clock,
        "desktop.agent.preset.clock",
        (528, 308, 320, 220),
        false,
    );

    let home = styled(
        Module::Home,
        "desktop.agent.preset.workspace",
        (24, 24, 560, 380),
        false,
    );
    let mut recent = styled(
        Module::Recent,
        "desktop.agent.preset.recent",
        (608, 24, 380, 520),
        false,
    );
    recent.pages[0].presentation.show_modified = true;
    recent.pages[0].limit = 8;

    let mut shortcuts = styled(
        Module::Shortcuts,
        "desktop.agent.preset.shortcuts",
        (24, 24, 480, 360),
        true,
    );
    shortcuts.pages[0].presentation.columns = 4;
    shortcuts.pages[0].presentation.grid_height = 88;
    shortcuts.pages[0].presentation.show_names = true;

    vec![
        preset(
            "folder-organizer",
            "desktop.agent.preset.organizer",
            "desktop.agent.preset.organizer_hint",
            vec![folder],
            json!(["folder.path"]),
        ),
        preset(
            "focus-agenda",
            "desktop.agent.preset.focus",
            "desktop.agent.preset.focus_hint",
            vec![schedule, timer, focus_clock],
            json!([]),
        ),
        preset(
            "workspace-hub",
            "desktop.agent.preset.workspace",
            "desktop.agent.preset.workspace_hint",
            vec![home, recent],
            json!([]),
        ),
        preset(
            "shortcut-organizer",
            "desktop.agent.preset.shortcuts",
            "desktop.agent.preset.shortcuts_hint",
            vec![shortcuts],
            json!(["shortcuts.studio.nodes"]),
        ),
    ]
}

pub(super) fn geometry_schema() -> Value {
    json!({"type":"object","properties":{
        "x":{"type":"integer","minimum":model::MIN_CARD_POSITION,"maximum":model::MAX_CARD_POSITION,"description":mochi_i18n::text("desktop.agent.x")},
        "y":{"type":"integer","minimum":model::MIN_CARD_POSITION,"maximum":model::MAX_CARD_POSITION,"description":mochi_i18n::text("desktop.agent.y")},
        "width":{"type":"integer","minimum":model::MIN_CARD_WIDTH,"maximum":model::MAX_CARD_WIDTH,"description":mochi_i18n::text("desktop.agent.width")},
        "height":{"type":"integer","minimum":model::MIN_CARD_HEIGHT,"maximum":model::MAX_CARD_HEIGHT,"description":mochi_i18n::text("desktop.agent.height")}
    }})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_use_supported_modules_and_valid_unique_cards() {
        let presets = presets();
        assert_eq!(presets.len(), 4);
        let mut ids = std::collections::HashSet::new();
        for preset in presets {
            let cards: Vec<Card> = serde_json::from_value(preset["cards"].clone()).unwrap();
            let config = model::DesktopConfig {
                cards,
                ..Default::default()
            };
            config.validate().unwrap();
            for card in config.cards {
                assert!(ids.insert(card.id));
                for page in card.pages {
                    assert!(Module::ALL.contains(&page.module));
                    assert!(ids.insert(page.id));
                    assert!(!page.folder.auto_organize);
                    if page.module == Module::Folder {
                        assert!(!card.enabled, "source-dependent sample requires user input");
                    }
                }
            }
        }
    }
}
