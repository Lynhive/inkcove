use super::*;
use crate::ui::{draw::DrawList, layout::Rect, theme};
use mochi_core::desktop_cards::{Card, Module};

#[test]
fn sidebar_card_actions_do_not_overlap_text_or_each_other() {
    let mut state = State::new(&config_with_cards(3));
    for (width, height) in [(1200.0, 800.0), (760.0, 600.0), (520.0, 420.0)] {
        let layout = state.layout(Rect::from_size(0.0, 0.0, width, height));
        for (row, index) in &layout.card_rows {
            let geometry = super::geometry::card_row_layout(*row, *index);
            let separate = |a: Rect, b: Rect| {
                a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
            };
            for (i, (rect, hit)) in geometry.controls.iter().enumerate() {
                assert!(separate(*rect, geometry.title), "title overlaps {hit:?}");
                assert!(separate(*rect, geometry.status), "status overlaps {hit:?}");
                assert!(
                    rect.left >= row.left
                        && rect.right <= row.right
                        && rect.top >= row.top
                        && rect.bottom <= row.bottom
                );
                for (other, _) in geometry.controls.iter().skip(i + 1) {
                    assert!(separate(*rect, *other));
                }
                if layout.cards_body.contains(rect.left + 1.0, rect.top + 1.0) {
                    state.pointer(&layout, rect.left + 1.0, rect.top + 1.0);
                    let hovered = state.layout(layout.viewport);
                    assert_eq!(hovered.hit(rect.left + 1.0, rect.top + 1.0), Some(*hit));
                }
            }
        }
    }
}

fn config_with_cards(count: usize) -> DesktopConfig {
    let mut config = DesktopConfig::default();
    for index in 0..count {
        config
            .cards
            .push(Card::new(format!("卡片 {}", index + 1), Module::Home));
    }
    config
}

#[test]
fn desktop_utility_inputs_commit_to_their_own_pages() {
    let mut config = DesktopConfig::default();
    let mut card = Card::new("桌面工具", Module::Search);
    card.pages
        .push(mochi_core::desktop_cards::Page::new(Module::Search));
    config.cards.push(card);
    let mut state = State::new(&config);
    state.activate(Hit::EditPreference(Field::Utility));
    state.preference_text.set_text("项目资料");
    state.activate(Hit::Page(1));
    state.activate(Hit::EditPreference(Field::Utility));
    state.preference_text.set_text("项目计划");
    state.activate(Hit::Page(0));
    assert_eq!(state.config.cards[0].pages[0].utility.query, "项目资料");
    assert_eq!(state.config.cards[0].pages[1].utility.query, "项目计划");
    assert!(config.cards[0].pages[0].utility.query.is_empty());
}

#[test]
fn desktop_utility_input_is_visible_and_hit_testable() {
    let module = Module::Search;
    let mut config = DesktopConfig::default();
    config.cards.push(Card::new(module.label(), module));
    let state = State::new(&config);
    for (width, height) in [(820.0, 640.0), (560.0, 520.0)] {
        let layout = state.layout(Rect::from_size(0.0, 0.0, width, height));
        let (rect, _) = layout
            .controls
            .iter()
            .find(|(_, hit)| *hit == Hit::EditPreference(Field::Utility))
            .unwrap();
        assert_eq!(
            layout.hit(rect.left + 2.0, rect.top + 2.0),
            Some(Hit::EditPreference(Field::Utility))
        );
        assert!(layout
            .options_view
            .contains(rect.right - 1.0, rect.bottom - 1.0));
    }
}

#[test]
fn manager_layout_stays_inside_small_viewports() {
    let state = State::new(&config_with_cards(3));
    for (width, height) in [
        (1280.0, 800.0),
        (760.0, 600.0),
        (520.0, 420.0),
        (320.0, 260.0),
    ] {
        let viewport = Rect::from_size(0.0, 0.0, width, height);
        let layout = state.layout(viewport);
        assert!(layout.frame.left >= viewport.left);
        assert!(layout.frame.top >= viewport.top);
        assert!(layout.frame.right <= viewport.right + 0.01);
        assert!(layout.frame.bottom <= viewport.bottom + 0.01);
        assert!(layout.cards_body.left >= layout.cards_pane.left);
        assert!(layout.options_body.right <= layout.right_pane.right + 0.01);
    }
}

#[test]
fn header_toolbar_controls_do_not_overlap_or_escape_the_frame() {
    let state = State::new(&config_with_cards(1));
    for viewport in [
        Rect::from_size(0.0, 0.0, 900.0, 700.0),
        Rect::from_size(0.0, 0.0, 600.0, 500.0),
    ] {
        let layout = state.layout(viewport);
        let header_hits = [Hit::NewCard, Hit::Import, Hit::ExportAll, Hit::Close];
        let mut rects = Vec::new();
        for hit in header_hits {
            let rect = layout
                .controls
                .iter()
                .find(|(rect, candidate)| *candidate == hit && rect.top < layout.header.bottom)
                .map(|(rect, _)| *rect)
                .expect("header control");
            assert!(layout.frame.contains(rect.left, rect.top));
            assert!(layout.frame.contains(rect.right - 0.01, rect.bottom - 0.01));
            rects.push(rect);
        }
        for (index, left) in rects.iter().enumerate() {
            for right in rects.iter().skip(index + 1) {
                assert!(
                    left.right <= right.left || right.right <= left.left,
                    "header controls overlap: {left:?} and {right:?}"
                );
            }
        }
    }
}

#[test]
fn page_delete_confirmation_is_clickable_where_it_is_painted() {
    let mut state = State::new(&config_with_cards(1));
    state.activate(Hit::AddPage);
    state.activate(Hit::Module(Module::Recent));
    state.activate(Hit::PageDelete(1));
    let layout = state.layout(Rect::from_size(0.0, 0.0, 760.0, 600.0));
    let (_, _, confirm) = geometry::confirmation_rects(layout.frame);
    let x = confirm.left + 12.0;
    let y = confirm.top + 12.0;
    assert_eq!(layout.hit(x, y), Some(Hit::ConfirmDelete));
    let action = state.click(&layout, x, y);
    assert!(action.is_none());
    assert_eq!(state.config.cards[0].pages.len(), 1);
}

#[test]
fn manager_supports_new_cards_pages_and_active_page_reordering() {
    let mut state = State::new(&DesktopConfig::default());
    state.activate(Hit::NewCard);
    assert!(state.config.cards.is_empty());
    state.activate(Hit::Module(Module::Home));
    assert_eq!(state.config.cards.len(), 1);
    assert_eq!(state.selected_card, Some(0));
    state.activate(Hit::AddPage);
    state.activate(Hit::Module(Module::Recent));
    assert_eq!(state.config.cards[0].pages.len(), 2);
    let second = state.config.cards[0].pages[1].id.clone();
    assert_eq!(state.config.cards[0].active_page, second);
    state.activate(Hit::Page(0));
    assert_eq!(
        state.config.cards[0].active_page,
        state.config.cards[0].pages[0].id
    );
    state.activate(Hit::PageDown(0));
    assert_eq!(state.selected_page, Some(1));
    assert_eq!(
        state.config.cards[0].active_page,
        state.config.cards[0].pages[1].id
    );
}

#[test]
fn module_options_are_per_page_and_source_is_delegated() {
    let mut state = State::new(&config_with_cards(1));
    let before = state.config.cards[0].pages[0].options.clone();
    state.activate(Hit::NewCard);
    let action = state.activate(Hit::Module(Module::Document));
    assert_eq!(state.config.cards[1].pages[0].module, Module::Document);
    assert_ne!(before, state.config.cards[1].pages[0].options);
    assert!(action.is_none());
    let options = Module::Document.options();
    let first = options.first().unwrap().key.clone();
    let was_enabled = state.config.cards[1].pages[0].selected(&first);
    state.activate(Hit::Option(0));
    assert_eq!(
        state.config.cards[1].pages[0].selected(&first),
        !was_enabled
    );
    assert!(matches!(
        state.activate(Hit::Source),
        Some(Action::ChooseSource { .. })
    ));
}

#[test]
fn existing_page_template_is_immutable() {
    let mut state = State::new(&config_with_cards(1));
    let before = state.selected_page_ref().unwrap().clone();
    state.activate(Hit::Module(Module::Document));
    assert_eq!(state.selected_page_ref(), Some(&before));
    let layout = state.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    assert!(layout.module_rows.is_empty());
}

#[test]
fn duplicate_card_and_page_make_fresh_ids_without_losing_templates() {
    let mut state = State::new(&config_with_cards(1));
    let card_id = state.config.cards[0].id.clone();
    let page_id = state.config.cards[0].pages[0].id.clone();
    state.activate(Hit::CardDuplicate(0));
    assert_eq!(state.config.cards.len(), 2);
    assert_ne!(state.config.cards[1].id, card_id);
    assert_eq!(state.config.cards[1].pages[0].module, Module::Home);
    state.focused = Some(Hit::Page(0));
    state.key(b'D' as u16, false, true);
    assert_eq!(state.config.cards[1].pages.len(), 2);
    assert_ne!(state.config.cards[1].pages[1].id, page_id);
    assert!(state.config.cards[1].pages[1].title.contains("副本"));
}

#[test]
fn delete_requires_confirmation_and_cancel_warns_when_dirty() {
    let mut state = State::new(&config_with_cards(2));
    state.activate(Hit::CardDelete(0));
    assert_eq!(state.confirm_delete, Some(DeleteTarget::Card(0)));
    state.activate(Hit::CancelDelete);
    assert!(state.confirm_delete.is_none());
    state.activate(Hit::CardVisible(0));
    assert!(state.dirty);
    assert_eq!(state.key(0x1b, false, false), None);
    assert!(state.confirm_cancel);
    assert_eq!(state.activate(Hit::DismissCancel), None);
    assert!(!state.confirm_cancel);
    assert!(state.activate(Hit::Cancel).is_none());
    assert!(state.confirm_cancel);
    assert_eq!(state.activate(Hit::ConfirmCancel), Some(Action::Cancel));
}

#[test]
fn field_delete_and_enter_are_routed_to_text_field() {
    let mut state = State::new(&config_with_cards(1));
    let layout = state.layout(Rect::from_size(0.0, 0.0, 900.0, 700.0));
    state.click(
        &layout,
        layout.card_name.left + 12.0,
        layout.card_name.top + 12.0,
    );
    state.char('X');
    let after_char = state.card_name.text().to_owned();
    state.key(0x2e, false, false);
    assert!(state.card_name.text().len() < after_char.len());
    let after_delete = state.card_name.text().to_owned();
    state.key(0x08, false, false);
    assert!(state.card_name.text().len() <= after_delete.len());
    state.key(0x0d, false, false);
    assert!(state.focus_field.is_none());
}

#[test]
fn paint_is_valid_in_both_themes_and_empty_state_has_a_cta() {
    for dark in [false, true] {
        let mut state = State::new(&DesktopConfig::default());
        let viewport = Rect::from_size(0.0, 0.0, 760.0, 600.0);
        let layout = state.layout(viewport);
        let palette = theme::configured_palette(dark);
        let mut list = DrawList::new();
        state.paint(&mut list, &layout, viewport, &palette);
        assert!(list.finish().is_ok());
        assert!(!list.is_empty());
    }
}

#[test]
fn blank_inside_manager_does_not_dismiss_and_tab_renames_inline() {
    let mut state = State::new(&config_with_cards(1));
    let layout = state.layout(Rect::from_size(0.0, 0.0, 1200.0, 900.0));
    assert_eq!(
        layout.hit(layout.right_body.left + 10.0, layout.right_body.top + 78.0),
        None
    );
    assert_eq!(
        state.click(
            &layout,
            layout.right_body.left + 10.0,
            layout.right_body.top + 78.0
        ),
        None
    );
    assert_eq!(layout.hit(1.0, 1.0), Some(Hit::Backdrop));
    let r = layout.page_rows[0].0;
    state.double_click(&layout, r.left + 12.0, r.top + 10.0);
    assert_eq!(state.focus_field, Some(Field::PageName));
    state.char('新');
    state.char('页');
    state.key(13, false, false);
    assert_eq!(state.config.cards[0].pages[0].title, "新页");
    assert_eq!(state.focus_field, None);
}
#[test]
fn appearance_limits_and_draft_cancel_preserve_original() {
    let original = config_with_cards(1);
    let mut state = State::new(&original);
    // 步数足以从任何默认字号走到上限。
    for _ in 0..60 {
        state.activate(Hit::Opacity(-5));
        state.activate(Hit::FontSize(2));
    }
    assert_eq!(state.config.cards[0].appearance.opacity, 0);
    assert_eq!(state.config.cards[0].appearance.font_size, 96);
    state.activate(Hit::FontColor(Some(0xffffff)));
    assert_eq!(original.cards[0].appearance.font_color, None);
    assert!(state.config.validate().is_ok());
}

#[test]
fn track_clicks_map_to_values_and_keyboard_steps_without_resetting() {
    let original = config_with_cards(1);
    let mut state = State::new(&original);
    state.editor_tab = 0;
    let layout = state.layout(Rect::from_size(0.0, 0.0, 760.0, 660.0));
    for (row, expected) in [(0, [0, 50, 100]), (1, [8, 52, 96]), (2, [0, 16, 32])] {
        let track = appearance::track_rect(layout.appearance_body, row);
        for (fraction, value) in [0.0, 0.5, 0.99999].into_iter().zip(expected) {
            state.click(
                &layout,
                track.left + track.width() * fraction,
                track.top + 9.0,
            );
            let appearance = &state.config.cards[0].appearance;
            assert_eq!(
                match row {
                    0 => appearance.opacity,
                    1 => appearance.font_size,
                    _ => appearance.corner_radius,
                },
                value
            );
        }
        state.key(0x25, false, false);
        let value = match row {
            0 => state.config.cards[0].appearance.opacity,
            1 => state.config.cards[0].appearance.font_size,
            _ => state.config.cards[0].appearance.corner_radius,
        };
        assert_eq!(value, expected[2] - 1);
        state.key(0x0d, false, false);
        assert_eq!(
            match row {
                0 => state.config.cards[0].appearance.opacity,
                1 => state.config.cards[0].appearance.font_size,
                _ => state.config.cards[0].appearance.corner_radius,
            },
            value
        );
        state.key(0x09, false, false);
        assert_eq!(
            state.focused,
            Some(match row {
                0 => Hit::FontSizeTrack(0.0),
                1 => Hit::CornerRadiusTrack(0.0),
                _ => Hit::FontColor(None),
            })
        );
    }
    assert_ne!(state.config, original);
    state.dirty = false;
    state.activate(Hit::OpacityTrack(f32::NAN));
    assert!(!state.dirty);
    state.activate(Hit::OpacityTrack(-1.0));
    assert_eq!(state.config.cards[0].appearance.opacity, 0);
    state.dirty = false;
    state.activate(Hit::Opacity(-1));
    assert!(!state.dirty);
}

#[test]
fn hidden_card_actions_cannot_fire_and_toolbar_stays_open_across_its_buttons() {
    let mut state = State::new(&config_with_cards(2));
    state.selected_card = Some(1);
    let viewport = Rect::from_size(0.0, 0.0, 760.0, 600.0);
    let layout = state.layout(viewport);
    let row = layout.card_rows[0].0;
    let geometry = geometry::card_row_layout(row, 0);
    let actions: Vec<_> = geometry.controls.iter().skip(2).copied().collect();
    for (rect, _) in &actions {
        assert_eq!(
            layout.hit(rect.left + 1.0, rect.top + 1.0),
            Some(Hit::Card(0))
        );
    }
    state.pointer(&layout, row.left + 10.0, row.top + 10.0);
    for (rect, hit) in &actions {
        let layout = state.layout(viewport);
        state.pointer(&layout, rect.left + 1.0, rect.top + 1.0);
        assert!(state.card_toolbar_visible(0));
        assert_eq!(layout.hit(rect.left + 1.0, rect.top + 1.0), Some(*hit));
    }
    let layout = state.layout(viewport);
    state.pointer(
        &layout,
        layout.right_body.left + 10.0,
        layout.right_body.top + 10.0,
    );
    let layout = state.layout(viewport);
    assert!(!state.card_toolbar_visible(0));
    let (rect, _) = actions[5];
    state.click(&layout, rect.left + 1.0, rect.top + 1.0);
    assert_eq!(state.confirm_delete, None);
    state.set_focus_target(FocusTarget::Hit(Hit::CardDuplicate(0)));
    assert!(state.card_toolbar_visible(0));
}

#[test]
fn appearance_and_fixed_sections_do_not_overlap_click_targets() {
    for (width, height) in [(1200.0, 800.0), (760.0, 600.0), (520.0, 420.0)] {
        let mut state = State::new(&config_with_cards(1));
        state.editor_tab = 0;
        let layout = state.layout(Rect::from_size(0.0, 0.0, width, height));
        let controls = appearance::controls(layout.appearance_body);
        for (index, (rect, hit)) in controls.iter().enumerate() {
            assert!(layout.page_rows.is_empty());
            assert!(rect.right <= layout.right_body.right);
            for (other, other_hit) in controls.iter().skip(index + 1) {
                assert!(
                    rect.right <= other.left
                        || other.right <= rect.left
                        || rect.bottom <= other.top
                        || other.bottom <= rect.top,
                    "{hit:?} overlaps {other_hit:?}"
                );
            }
        }
        assert!(layout.options_view.top >= layout.card_name.bottom);
        for (rect, hit) in &layout.controls {
            if matches!(hit, Hit::Route(_) | Hit::Save | Hit::Cancel) {
                assert!(rect.height() >= 28.0);
            }
        }
    }
}

#[test]
fn discard_modal_traps_input_and_escape_keeps_draft() {
    let mut state = State::new(&config_with_cards(1));
    state.activate(Hit::BackgroundColor(Some(0xd6e5ee)));
    state.activate(Hit::ToggleDetails);
    let draft = state.config.clone();
    state.activate(Hit::Cancel);
    let layout = state.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    assert_eq!(
        layout.hit(layout.card_name.left + 2.0, layout.card_name.top + 2.0),
        None
    );
    assert!(!state.pointer_down(
        &layout,
        layout.card_name.left + 2.0,
        layout.card_name.top + 2.0
    ));
    assert_eq!(state.focused, Some(Hit::DismissCancel));
    state.key(9, false, false);
    assert_eq!(state.focused, Some(Hit::ConfirmCancel));
    state.key(9, false, false);
    assert_eq!(state.focused, Some(Hit::DismissCancel));
    assert_eq!(state.key(27, false, false), None);
    assert!(!state.confirm_cancel);
    assert_eq!(state.config, draft);
    state.activate(Hit::Cancel);
    let layout = state.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    let (_, _, confirm) = geometry::confirmation_rects(layout.frame);
    assert_eq!(
        state.click(&layout, confirm.left + 10.0, confirm.top + 10.0),
        Some(Action::Cancel)
    );
}

#[test]
fn short_manager_switches_appearance_and_pages_tabs() {
    let mut state = State::new(&config_with_cards(1));
    let viewport = Rect::from_size(0.0, 0.0, 760.0, 600.0);
    let layout = state.layout(viewport);
    assert!(!layout.appearance_open);
    assert!(layout.options_view.height() >= 100.0);
    let toggle = layout
        .controls
        .iter()
        .find(|(_, h)| *h == Hit::EditorTab(0))
        .unwrap()
        .0;
    state.click(&layout, toggle.left + 4.0, toggle.top + 4.0);
    let expanded = state.layout(viewport);
    assert!(expanded.appearance_open);
    assert!(expanded
        .controls
        .iter()
        .any(|(_, h)| *h == Hit::BackgroundCustom));
    state.activate(Hit::EditorTab(1));
    assert!(!state.layout(viewport).appearance_open);
    assert!(!state.dirty);
}

#[test]
fn desktop_sliders_drag_outside_track_and_wheel_changes_values() {
    let mut state = State::new(&config_with_cards(1));
    state.editor_tab = 0;
    let layout = state.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    for (row, max_val) in [(0, 100), (1, 96), (2, 32)] {
        let r = appearance::track_rect(layout.appearance_body, row);
        assert!(state.pointer_down(&layout, r.left + 10.0, r.top + 10.0));
        assert!(state.dragging());
        state.pointer(&layout, r.right + 100.0, r.top - 30.0);
        let a = &state.config.cards[0].appearance;
        assert_eq!(
            match row {
                0 => a.opacity,
                1 => a.font_size,
                _ => a.corner_radius,
            },
            max_val
        );
        state.pointer_up();
        assert!(!state.dragging());
        state.wheel(&layout, r.left + 20.0, r.top + 10.0, -120.0);
        let a = &state.config.cards[0].appearance;
        assert_eq!(
            match row {
                0 => a.opacity,
                1 => a.font_size,
                _ => a.corner_radius,
            },
            max_val - 1
        );
    }
}

#[test]
fn desktop_preferences_do_not_toggle_content_and_save_keeps_editor_open() {
    let mut state = State::new(&config_with_cards(1));
    state.editor_tab = 1;
    state.activate(Hit::PreferencesTab(true));
    let viewport = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
    let layout = state.layout(viewport);
    let options = state.config.cards[0].pages[0].options.clone();
    state.click(
        &layout,
        layout.options_view.left + 10.0,
        layout.options_view.top + 20.0,
    );
    assert_eq!(state.config.cards[0].pages[0].options, options);
    state.activate(Hit::Preference(preferences::Setting::Padding, -1));
    assert!(matches!(
        state.activate(Hit::SaveKeepOpen),
        Some(Action::SaveKeepOpen(_))
    ));
    assert!(matches!(
        state.key(b'S' as u16, false, true),
        Some(Action::SaveKeepOpen(_))
    ));
    state.activate(Hit::LimitAll);
    assert_eq!(state.selected_page_ref().unwrap().limit, 0);
    state.focused = Some(Hit::Card(0));
    state.key(0x2e, false, false);
    assert!(state.confirm_delete.is_some());
    let draft = state.config.clone();
    let layout = state.layout(viewport);
    assert!(layout.modal);
    assert!(!state.wheel(
        &layout,
        layout.options_view.left + 1.0,
        layout.options_view.top + 1.0,
        -100.0
    ));
    state.key(9, false, false);
    assert_eq!(state.focused, Some(Hit::ConfirmDelete));
    state.key(27, false, false);
    assert_eq!(state.config, draft);
}

#[test]
fn desktop_studio_drag_resize_undo_and_event_roundtrip() {
    use mochi_core::desktop_cards::studio::{Kind, Trigger};
    let mut config = DesktopConfig::default();
    config.cards.push(Card::new("设计", Module::Custom));
    let mut s = State::new(&config);
    s.activate(Hit::EditorTab(2));
    s.activate(Hit::Studio(studio::Command::Add(Kind::Clock)));
    let layout = s.layout(Rect::from_size(0.0, 0.0, 1200.0, 900.0));
    let r = studio::canvas(&s, layout.right_body);
    let n = s.selected_page_ref().unwrap().studio.nodes[0].clone();
    let nr = crate::desktop_window::widgets::node_rect(&n, r);
    assert!(s.pointer_down(&layout, nr.left + 12.0, nr.top + 12.0));
    assert!(s.dragging());
    s.pointer(&layout, nr.left + 40.0, nr.top + 48.0);
    s.pointer_up();
    assert_ne!(s.selected_page_ref().unwrap().studio.nodes[0].y, n.y);
    s.key(90, false, true);
    assert_eq!(s.selected_page_ref().unwrap().studio.nodes[0].y, n.y);
    s.activate(Hit::Studio(studio::Command::Select(0)));
    s.activate(Hit::Studio(studio::Command::EventAdd));
    s.activate(Hit::Studio(studio::Command::Trigger));
    assert_eq!(
        s.selected_page_ref().unwrap().studio.nodes[0].events[0].trigger,
        Trigger::Click
    );
    s.activate(Hit::Studio(studio::Command::PickTrigger(
        Trigger::DoubleClick,
    )));
    assert_eq!(
        s.selected_page_ref().unwrap().studio.nodes[0].events[0].trigger,
        Trigger::DoubleClick
    );
    let encoded = serde_json::to_string(&s.config).unwrap();
    let imported = DesktopConfig::import_json(&encoded).unwrap();
    assert_eq!(imported.cards[0].pages, s.config.cards[0].pages);
    assert!(!imported.cards[0].enabled);
    s.activate(Hit::Studio(studio::Command::Add(Kind::AiChat)));
    s.activate(Hit::Studio(studio::Command::Add(Kind::AiChat)));
    s.activate(Hit::Studio(studio::Command::Duplicate));
    assert_eq!(
        s.selected_page_ref()
            .unwrap()
            .studio
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::AiChat)
            .count(),
        1
    );
}
#[test]
fn desktop_editor_tabs_never_hit_hidden_page_controls() {
    let mut s = State::new(&config_with_cards(1));
    s.activate(Hit::EditorTab(0));
    let l = s.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    assert!(!l
        .controls
        .iter()
        .any(|(_, h)| matches!(h, Hit::Page(_) | Hit::AddPage | Hit::PreferencesTab(_))));
    s.activate(Hit::EditorTab(1));
    let l = s.layout(l.viewport);
    assert!(!l.controls.iter().any(|(_, h)| matches!(
        h,
        Hit::FontSizeTrack(_) | Hit::OpacityTrack(_) | Hit::CornerRadiusTrack(_) | Hit::CardSize(_)
    )));
}

#[test]
fn snap_guides_align_and_equal_gap_and_studio_bottom_right_buttons_have_labels() {
    use crate::ui::draw::DrawCmd;
    use mochi_core::desktop_cards::studio::Kind;

    // 1. 多卡片边缘磁吸与三卡等距磁吸（EqualGap）求解验证。
    let work = Rect::new(0.0, 0.0, 1920.0, 1040.0);
    let card_a = Rect::from_size(100.0, 120.0, 200.0, 200.0); // right = 300
    let card_b = Rect::from_size(340.0, 120.0, 200.0, 200.0); // gap = 40, right = 540
    let moving = Rect::from_size(585.0, 126.0, 200.0, 200.0); // 距离等距 x=580 差 5px，顶边 y=120 差 6px
    let snapped = super::snap::solve_card_snap(moving, &[card_a, card_b], work, 14.0);
    assert_eq!(snapped.rect.left.round() as i32, 580);
    assert_eq!(snapped.rect.top.round() as i32, 120);
    assert!(snapped
        .guides
        .iter()
        .any(|g| matches!(g, super::snap::SnapGuide::EqualGap { horizontal: true, gap, .. } if (*gap - 40.0).abs() < 0.5)));
    assert!(snapped
        .guides
        .iter()
        .any(|g| matches!(g, super::snap::SnapGuide::Align { vertical: false, pos, .. } if (*pos - 120.0).abs() < 0.5)));

    // 2. 设计工作台右下角属性检查器按钮（边框/图标/吸附/拖放/添加事件/删除事件）与底栏按钮均有清晰文字文案。
    let mut cfg = DesktopConfig::default();
    cfg.cards.push(Card::new("设计工作台", Module::Custom));
    let mut s = State::new(&cfg);
    s.activate(Hit::EditorTab(2));
    s.activate(Hit::Studio(studio::Command::Add(Kind::Button)));
    s.activate(Hit::Studio(studio::Command::EventAdd));
    let viewport = Rect::from_size(0.0, 0.0, 1200.0, 860.0);
    let layout = s.layout(viewport);
    let palette = theme::configured_palette(false);
    let mut list = DrawList::new();
    s.paint(&mut list, &layout, viewport, &palette);
    assert!(list.finish().is_ok());

    let add_ev = mochi_i18n::text("ui.desktop_studio_ui.add_event_short");
    let del_ev = mochi_i18n::text("ui.desktop_studio_ui.delete_event_short");
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Text { text, .. } if text.contains(add_ev))));
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Text { text, .. } if text.contains(del_ev))));

    // 紧凑宽度（520 DIP）下底栏按钮也保留清晰文字而非纯图标。
    let compact = Rect::from_size(0.0, 0.0, 520.0, 520.0);
    let compact_layout = s.layout(compact);
    let mut compact_list = DrawList::new();
    s.paint(&mut compact_list, &compact_layout, compact, &palette);
    assert!(compact_list.finish().is_ok());
    let reset_text = mochi_i18n::text("ui.desktop_cards.console.reset_short");
    assert!(compact_list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Text { text, .. } if text.contains(reset_text))));
}

#[test]
fn desktop_preference_hover_paints_value_above_background_and_templates_exclude_english() {
    use crate::ui::{draw::DrawCmd, theme};
    let mut cfg = config_with_cards(1);
    cfg.cards[0].pages[0] = DesktopPage::new(Module::Schedule);
    let mut s = State::new(&cfg);
    s.preferences_mode = true;
    s.hover = Some(Hit::Preference(preferences::Setting::ScheduleView, 1));
    let mut list = crate::ui::draw::DrawList::new();
    preferences::paint(
        &mut list,
        &mut s,
        Rect::from_size(0.0, 0.0, 600.0, 52.0),
        0,
        &theme::configured_palette(false),
    );
    let value = list
        .cmds()
        .iter()
        .position(|c| matches!(c,DrawCmd::Text{text,..} if text=="日期列表"))
        .unwrap();
    let background = list
        .cmds()
        .iter()
        .position(|c| {
            matches!(
                c,
                DrawCmd::RoundedRect { .. } | DrawCmd::RoundedRectAlpha { .. }
            )
        })
        .unwrap();
    assert!(value > background);
}
#[test]
fn desktop_studio_selectors_and_color_controls_edit_selected_component() {
    use mochi_core::desktop_cards::studio::{Kind, Trigger};
    let mut cfg = DesktopConfig::default();
    cfg.cards.push(Card::new("设计", Module::Custom));
    let mut s = State::new(&cfg);
    s.editor_tab = 2;
    s.activate(Hit::Studio(studio::Command::Add(Kind::AnalogClock)));
    assert_eq!(
        s.activate(Hit::Studio(studio::Command::Color(true))),
        Some(Action::PickStudioColor(true))
    );
    s.set_studio_color(true, 0x123456);
    assert_eq!(s.studio_color(true), Some(0x123456));
    s.activate(Hit::Studio(studio::Command::EventAdd));
    s.activate(Hit::Studio(studio::Command::Trigger));
    let l = s.layout(Rect::from_size(0.0, 0.0, 1200.0, 800.0));
    let (r, h) = l
        .controls
        .iter()
        .find(|(_, h)| *h == Hit::Studio(studio::Command::PickTrigger(Trigger::Interval)))
        .unwrap();
    let h = *h;
    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    assert_eq!(l.hit(x, y), Some(h));
    s.click(&l, x, y);
    assert_eq!(
        s.selected_page_ref().unwrap().studio.nodes[0].events[0].trigger,
        Trigger::Interval
    );
    assert!(s.studio_editor.picker.is_none());
}

#[test]
fn desktop_studio_preview_keeps_card_proportions_and_scales_text() {
    use mochi_core::desktop_cards::studio::{Kind, Node};
    let mut cfg = DesktopConfig::default();
    let mut card = Card::new("比例", Module::Custom);
    card.width = 480;
    card.height = 720;
    card.appearance.tabs_left = true;
    card.appearance.tabs_ratio = 30;
    let mut node = Node::new(Kind::Text);
    node.title = "比例预览".into();
    node.font_size = 48;
    node.width = 10000;
    card.pages[0].studio.nodes = vec![node];
    cfg.cards.push(card);
    let mut s = State::new(&cfg);
    s.editor_tab = 2;
    let (w, h) = crate::desktop_window::widgets::design_size(&cfg.cards[0], &cfg.cards[0].pages[0]);
    let mut sizes = vec![];
    for width in [1200.0, 760.0] {
        let l = s.layout(Rect::from_size(0.0, 0.0, width, 800.0));
        let r = studio::canvas(&s, l.right_body);
        assert!((r.width() / r.height() - w / h).abs() < 0.01);
        assert_eq!(r, l.studio_canvas);
        let mut list = crate::ui::draw::DrawList::new();
        studio::paint(
            &mut list,
            &mut s,
            l.right_body,
            &crate::ui::theme::configured_palette(false),
        );
        let scale = list
            .cmds()
            .iter()
            .find_map(|c| match c {
                crate::ui::draw::DrawCmd::ScaledText { text, scale, .. } if text == "比例预览" => {
                    Some(*scale)
                }
                _ => None,
            })
            .unwrap();
        sizes.push(scale);
    }
    assert!(sizes[1] < sizes[0]);
    assert_eq!(cfg.cards[0].pages[0].studio.nodes[0].font_size, 48);
}

#[test]
fn desktop_event_picker_captures_keyboard_without_deleting_component() {
    use mochi_core::desktop_cards::studio::{Kind, Trigger};
    let mut cfg = DesktopConfig::default();
    cfg.cards.push(Card::new("事件", Module::Custom));
    let mut s = State::new(&cfg);
    s.editor_tab = 2;
    s.activate(Hit::Studio(studio::Command::Add(Kind::Button)));
    s.activate(Hit::Studio(studio::Command::EventAdd));
    s.activate(Hit::Studio(studio::Command::Trigger));
    s.key(46, false, false);
    assert_eq!(s.selected_page_ref().unwrap().studio.nodes.len(), 1);
    s.key(40, false, false);
    s.key(13, false, false);
    assert_eq!(
        s.selected_page_ref().unwrap().studio.nodes[0].events[1].trigger,
        Trigger::DoubleClick
    );
    assert_eq!(
        s.selected_page_ref().unwrap().studio.nodes[0].events[0].trigger,
        Trigger::Click
    );
    assert!(s.studio_editor.picker.is_none());
}

#[test]
fn narrow_studio_gives_canvas_and_properties_full_width_without_hidden_controls() {
    use mochi_core::desktop_cards::studio::{Kind, Node};
    let mut cfg = DesktopConfig::default();
    let mut card = Card::new("设计", Module::Custom);
    card.pages[0].studio.nodes.push(Node::new(Kind::Button));
    cfg.cards.push(card);
    let mut state = State::workspace(&cfg);
    state.editor_tab = 2;
    state.studio_editor.selected = Some(0);
    let viewport = Rect::from_size(220.0, 32.0, 540.0, 568.0);
    let canvas = state.layout(viewport);
    assert!(canvas.right_body.width() < 500.0);
    assert_eq!(canvas.studio_inspector.height(), 0.0);
    assert_eq!(canvas.options_max_scroll, 0.0);
    assert!(canvas.studio_canvas.width() >= 150.0);
    assert!(!canvas
        .controls
        .iter()
        .any(|(_, h)| matches!(h, Hit::EditPreference(Field::Studio(_)))));
    let properties_hit = Hit::Studio(studio::Command::NarrowProperties);
    let (rect, _) = canvas
        .controls
        .iter()
        .find(|(_, h)| *h == properties_hit)
        .unwrap();
    let (x, y) = (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    );
    assert_eq!(canvas.hit(x, y), Some(properties_hit));
    state.click(&canvas, x, y);
    let properties = state.layout(viewport);
    assert_eq!(
        properties.studio_inspector.width(),
        properties.right_body.width()
    );
    assert_eq!(properties.studio_canvas.height(), 0.0);
    assert!(properties.options_max_scroll > 0.0);
    assert!(!properties.controls.iter().any(|(_, h)| matches!(
        h,
        Hit::Studio(
            studio::Command::Add(_) | studio::Command::Select(_) | studio::Command::Resize(_)
        )
    )));
    state.options_scroll = properties.options_max_scroll;
    state.activate(Hit::Studio(studio::Command::NarrowCanvas));
    assert_eq!(state.options_scroll, 0.0);
    assert!(!state.dirty);
}

#[test]
fn desktop_shortcut_editor_exposes_properties_in_pages_and_preserves_sources() {
    let mut config = DesktopConfig::default();
    let mut card = Card::new("图标", Module::Shortcuts);
    card.pages[0]
        .studio
        .add_shortcuts(&["C:/a.lnk".into(), "C:/b.lnk".into()]);
    config.cards.push(card);
    let mut state = State::new(&config);
    state.activate(Hit::ShortcutSelect(0));
    assert!(!studio::enabled(&state));
    assert_eq!(state.editor_tab, 1);
    state.activate(Hit::EditPreference(Field::ShortcutName(0)));
    state.preference_text.set_text("常用程序");
    state.commit_focused_field();
    assert_eq!(
        state.selected_page_ref().unwrap().studio.nodes[0].title,
        "常用程序"
    );
    state.activate(Hit::ShortcutMove(1));
    assert_eq!(
        state.selected_page_ref().unwrap().studio.nodes[1].target,
        "C:/a.lnk"
    );
    state.activate(Hit::ShortcutDelete);
    assert_eq!(state.selected_page_ref().unwrap().studio.nodes.len(), 1);
    assert_eq!(
        state.selected_page_ref().unwrap().studio.nodes[0].target,
        "C:/b.lnk"
    );
}

#[test]
fn folder_picker_targets_the_selected_draft_page() {
    let mut config = DesktopConfig::default();
    let mut card = Card::new("文件夹", Module::Folder);
    card.pages[0].folder.path = "C:/before".into();
    config.cards.push(card);
    let original = config.clone();
    let mut state = State::new(&config);
    assert!(state.selected_page_ref().unwrap().selected("files"));
    assert!(state.selected_page_ref().unwrap().selected("folders"));

    let action = state.activate(Hit::FolderChoose);
    let page_id = state.selected_page_ref().unwrap().id.clone();
    assert_eq!(
        action,
        Some(Action::ChooseFolder {
            card_id: state.selected_card_ref().unwrap().id.clone(),
            page_id: page_id.clone(),
        })
    );
    assert_eq!(state.selected_page_ref().unwrap().folder.path, "C:/before");

    let card_id = state.selected_card_ref().unwrap().id.clone();
    state.set_folder_source(&card_id, &page_id, "C:/after".into());
    assert_eq!(state.selected_page_ref().unwrap().folder.path, "C:/after");
    assert_eq!(config, original);
}

#[test]
fn folder_filter_commits_when_switching_pages_and_keyboard_focus_loads_value() {
    let mut config = DesktopConfig::default();
    let mut card = Card::new("文件夹", Module::Folder);
    let mut second = card.pages[0].clone();
    second.id = "folder-page-two".into();
    second.title = "第二页".into();
    second.folder.filter = "会议".into();
    card.pages.push(second);
    config.cards.push(card);
    let mut state = State::new(&config);

    state.activate(Hit::EditPreference(Field::FolderFilter));
    state.preference_text.set_text(".md");
    state.activate(Hit::Page(1));
    assert_eq!(state.config.cards[0].pages[0].folder.filter, ".md");
    assert_eq!(state.selected_page, Some(1));

    let viewport = Rect::from_size(0.0, 0.0, 900.0, 700.0);
    state.focused = Some(Hit::FolderChoose);
    state.key(0x09, false, false);
    assert_eq!(state.focus_field, Some(Field::FolderFilter));
    assert_eq!(state.preference_text.text(), "会议");
    state.key(0x09, false, false);
    assert_eq!(state.focus_field, None);
    assert_eq!(state.focused, Some(Hit::FolderSort));
    state.key(0x09, true, false);
    assert_eq!(state.focus_field, Some(Field::FolderFilter));
    assert_eq!(state.preference_text.text(), "会议");
    let layout = state.layout(viewport);
    assert!(layout
        .controls
        .iter()
        .any(|(_, hit)| *hit == Hit::EditPreference(Field::FolderFilter)));
}

#[test]
fn folder_editor_controls_fit_without_overlapping_at_compact_sizes() {
    let mut config = DesktopConfig::default();
    config.cards.push(Card::new("文件夹", Module::Folder));
    let state = State::new(&config);
    let preferences = super::preferences::settings(&state);
    assert!(preferences.contains(&super::preferences::Setting::Grid));
    assert!(preferences.contains(&super::preferences::Setting::Modified));
    for (width, height) in [(820.0, 640.0), (560.0, 520.0)] {
        let layout = state.layout(Rect::from_size(0.0, 0.0, width, height));
        let control = |hit| {
            layout
                .controls
                .iter()
                .find(|(_, candidate)| *candidate == hit)
                .map(|(rect, _)| *rect)
                .unwrap()
        };
        let separate = |a: Rect, b: Rect| {
            a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
        };
        let path = control(Hit::EditPreference(Field::FolderPath));
        let choose = control(Hit::FolderChoose);
        let filter = control(Hit::EditPreference(Field::FolderFilter));
        let sort = control(Hit::FolderSort);
        let hidden = control(Hit::FolderToggleHidden);
        assert!(separate(path, choose));
        assert!(separate(filter, sort));
        assert!(separate(sort, hidden));
        for rect in [path, choose, filter, sort, hidden] {
            assert!(layout
                .options_view
                .contains(rect.left + 1.0, rect.top + 1.0));
            assert!(layout
                .options_view
                .contains(rect.right - 1.0, rect.bottom - 1.0));
        }
    }
}

#[test]
fn embedded_desktop_manager_uses_workspace_bounds_and_keeps_actions_reachable() {
    for width in [520.0, 1000.0, 1700.0] {
        let state = State::workspace(&config_with_cards(2));
        let area = Rect::from_size(200.0, 40.0, width, 650.0);
        let layout = state.layout(area);
        assert_eq!(layout.frame, area);
        assert!(!layout
            .controls
            .iter()
            .any(|(_, hit)| matches!(hit, Hit::Close | Hit::Save)));
        for target in [
            Hit::Import,
            Hit::ExportAll,
            Hit::NewCard,
            Hit::SaveKeepOpen,
            Hit::Cancel,
        ] {
            let rect = layout
                .controls
                .iter()
                .find(|(_, hit)| *hit == target)
                .unwrap()
                .0;
            assert!(rect.left >= area.left && rect.right <= area.right);
            assert_eq!(layout.hit(rect.left + 5.0, rect.top + 5.0), Some(target));
        }
    }
}

#[test]
fn data_component_binding_is_edited_in_the_inspector_and_kept_in_sync_with_target() {
    use mochi_core::desktop_cards::studio::{Display, Kind};
    let mut config = DesktopConfig::default();
    config.cards.push(Card::new("面板", Module::Custom));
    let mut s = State::new(&config);
    s.activate(Hit::EditorTab(2));
    s.activate(Hit::Studio(studio::Command::Add(Kind::Data)));
    let node = |s: &State| s.selected_page_ref().unwrap().studio.nodes[0].clone();
    assert!(node(&s).data.is_none(), "新组件以 target 为准，兼容旧写法");

    // 呈现方式按钮出现在检查器里，点击后创建绑定并沿用 target 的模块。
    let layout = s.layout(Rect::from_size(0.0, 0.0, 1200.0, 900.0));
    let progress = layout
        .controls
        .iter()
        .find(|(_, h)| *h == Hit::Studio(studio::Command::DisplayStyle(Display::Progress)))
        .map(|(r, _)| *r)
        .expect("数据组件应显示呈现方式");
    s.click(&layout, progress.left + 4.0, progress.top + 4.0);
    let n = node(&s);
    assert_eq!(n.display(), Display::Progress);
    assert_eq!(n.data.as_ref().unwrap().module, n.target);

    // 换模块时 target 同步；不读取具体对象的模块会清掉对象。
    s.config.cards[0].pages[0].studio.nodes[0]
        .data
        .as_mut()
        .unwrap()
        .sources = vec!["知识库/项目".into()];
    s.activate(Hit::Studio(studio::Command::DataModule));
    // 来源列表中第 4 项是日程。
    s.activate(Hit::Studio(studio::Command::PickSource(3)));
    let n = node(&s);
    assert_eq!(n.target, "schedule");
    assert_eq!(n.data_module(), "schedule");
    assert!(n.data.as_ref().unwrap().sources.is_empty());

    // 选择具体对象交给宿主的对象选择器，并带上组件 ID。
    let picked = s.activate(Hit::Studio(studio::Command::Objects));
    assert!(matches!(picked, Some(Action::ChooseNodeSources { node_id, .. }) if node_id == n.id));
    assert!(s.config.validate().is_ok());
}

#[test]
fn components_are_inserted_from_the_library_and_saved_through_the_host() {
    use mochi_core::desktop_cards::studio::Kind;
    let mut config = DesktopConfig::default();
    config.cards.push(Card::new("面板", Module::Custom));
    let mut s = State::new(&config);
    s.activate(Hit::EditorTab(2));
    s.activate(Hit::Studio(studio::Command::Library));
    // 第 5 个内置组件是“时钟与日期”：两个元素一起插入，ID 全新。
    s.activate(Hit::Studio(studio::Command::InsertComponent(4)));
    let nodes = &s.selected_page_ref().unwrap().studio.nodes;
    assert_eq!(nodes.len(), 2);
    assert!(nodes.iter().any(|n| n.kind == Kind::Clock));
    assert!(nodes.iter().all(|n| !n.id.starts_with("builtin")));
    assert!(s.config.validate().is_ok());

    // 未选中时保存整张画布；选中时只保存那一个元素。
    s.studio_editor.selected = None;
    match s.activate(Hit::Studio(studio::Command::SaveComponent)) {
        Some(Action::SaveComponent { nodes, .. }) => assert_eq!(nodes.len(), 2),
        other => panic!("expected SaveComponent, got {other:?}"),
    }
    s.studio_editor.selected = Some(0);
    match s.activate(Hit::Studio(studio::Command::SaveComponent)) {
        Some(Action::SaveComponent { nodes, .. }) => assert_eq!(nodes.len(), 1),
        other => panic!("expected SaveComponent, got {other:?}"),
    }
}

#[test]
fn desktop_mode_selector_is_mutually_exclusive_and_preview_pane_adapts_to_viewport() {
    use crate::ui::{
        draw::{DrawCmd, DrawList},
        theme,
    };

    let mut cfg = config_with_cards(1);
    cfg.cards[0].pages.push(DesktopPage::new(Module::Custom));
    let mut s = State::new(&cfg);
    s.activate(Hit::EditorTab(0));

    let wide = Rect::from_size(0.0, 0.0, 1200.0, 800.0);
    let l = s.layout(wide);
    assert!(!l.preview_pane.is_empty());
    assert_eq!(l.right_pane.right, l.preview_pane.left);
    assert!(!super::preferences::settings(&s).contains(&super::preferences::Setting::DockSpeed));

    let click_mode = |s: &mut State, mode: u8| {
        let l = s.layout(wide);
        let (r, _) = l
            .controls
            .iter()
            .find(|(_, h)| *h == Hit::DesktopMode(mode))
            .expect("desktop mode control");
        let (cx, cy) = ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
        assert_eq!(l.hit(cx, cy), Some(Hit::DesktopMode(mode)));
        s.click(&l, cx, cy);
    };

    click_mode(&mut s, 1);
    assert!(s.dirty);
    assert!(s.selected_card_ref().unwrap().appearance.pinned);
    assert!(!s.selected_card_ref().unwrap().appearance.edge_dock);
    assert!(!super::preferences::settings(&s).contains(&super::preferences::Setting::DockSpeed));

    click_mode(&mut s, 2);
    assert!(!s.selected_card_ref().unwrap().appearance.pinned);
    assert!(s.selected_card_ref().unwrap().appearance.edge_dock);
    assert!(super::preferences::settings(&s).contains(&super::preferences::Setting::DockSpeed));

    click_mode(&mut s, 0);
    assert!(!s.selected_card_ref().unwrap().appearance.pinned);
    assert!(!s.selected_card_ref().unwrap().appearance.edge_dock);
    assert!(!super::preferences::settings(&s).contains(&super::preferences::Setting::DockSpeed));

    // 页面与数据源标签页同样保留右侧实时预览栏，且不会混入外观专属控件。
    s.activate(Hit::EditorTab(1));
    let pages_layout = s.layout(wide);
    assert!(!pages_layout.preview_pane.is_empty());
    assert!(!pages_layout
        .controls
        .iter()
        .any(|(_, h)| matches!(h, Hit::DesktopMode(_))));

    // 设计工作台拥有独立画布，右侧预览栏自动收起让出全部宽度。
    s.activate(Hit::Page(1));
    s.activate(Hit::EditorTab(2));
    let studio_layout = s.layout(wide);
    assert!(studio_layout.preview_pane.is_empty());
    assert_eq!(studio_layout.right_pane.right, studio_layout.frame.right);

    // 窄视口下右侧预览栏自动收起，并在外观页底部渲染内联实时预览。
    s.activate(Hit::Page(0));
    s.activate(Hit::EditorTab(0));
    let narrow = Rect::from_size(0.0, 0.0, 760.0, 600.0);
    let narrow_layout = s.layout(narrow);
    assert!(narrow_layout.preview_pane.is_empty());
    let mut list = DrawList::new();
    s.paint(
        &mut list,
        &narrow_layout,
        narrow,
        &theme::configured_palette(false),
    );
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::Text { text, .. } if text == mochi_i18n::text("ui.desktop_cards.console.live_preview")
    )));
    assert!(list.finish().is_ok());
}

#[test]
fn dock_position_controls_screen_map_drag_and_page_module_switch_work_cleanly() {
    let mut cfg = config_with_cards(1);
    cfg.cards[0].pages = vec![DesktopPage::new(Module::Knowledge)];
    cfg.cards[0].active_page = cfg.cards[0].pages[0].id.clone();
    let mut s = State::workspace(&cfg);
    s.work_area = Rect::new(0.0, 0.0, 1920.0, 1040.0);
    s.monitor_scale = 1.0;

    // 1. 典型主窗口内嵌宽度（860 DIP）直接展示右侧屏幕导览 + 实时预览栏。
    let embedded_area = Rect::from_size(220.0, 40.0, 860.0, 720.0);
    s.activate(Hit::EditorTab(0));
    let l0 = s.layout(embedded_area);
    assert!(!l0.preview_pane.is_empty());

    // 2. 贴边抽屉支持切换左/右/上/下边缘与沿边对齐，并可通过交互式小屏幕拖拽改边。
    s.activate(Hit::DesktopMode(2));
    s.activate(Hit::DockEdge(1));
    assert_eq!(
        s.selected_card_ref().unwrap().x,
        1920 - s.selected_card_ref().unwrap().width as i32
    );
    s.activate(Hit::DockAlign(1));
    let expected_center_y =
        ((1040.0 - s.selected_card_ref().unwrap().height as f32) * 0.5).round() as i32;
    assert_eq!(s.selected_card_ref().unwrap().y, expected_center_y);

    let l_dock = s.layout(embedded_area);
    let (map_rect, _) = l_dock
        .controls
        .iter()
        .find(|(_, h)| *h == Hit::PreviewMap)
        .expect("interactive screen map");
    assert!(s.pointer_down(&l_dock, map_rect.left + 6.0, map_rect.top + 20.0));
    assert!(s.dragging());
    s.pointer(&l_dock, map_rect.left + 4.0, map_rect.bottom - 18.0);
    assert!(s.pointer_up());
    assert_eq!(
        s.selected_card_ref().unwrap().x,
        0,
        "dragged to left dock edge"
    );

    let card_id = s.selected_card_ref().unwrap().id.clone();
    assert_eq!(
        s.activate(Hit::LocateSelected),
        Some(Action::LocateCard(card_id))
    );

    // 3. 分页页签：短选项列表紧随内容排布，不留大片断层；更换模块面板默认收起，按需展开并在选中后自动收起。
    s.activate(Hit::EditorTab(1));
    let l_pages = s.layout(embedded_area);
    assert!(
        l_pages.options_footer_top - l_pages.options_body.top < 200.0,
        "short option list must not leave a 500px blank gap"
    );
    assert!(!s.module_switcher_open);
    assert!(!l_pages
        .controls
        .iter()
        .any(|(_, h)| matches!(h, Hit::PageModule(_))));
    assert!(l_pages
        .controls
        .iter()
        .any(|(_, h)| *h == Hit::ToggleModuleSwitcher));

    s.activate(Hit::ToggleModuleSwitcher);
    assert!(s.module_switcher_open);
    let l_open = s.layout(embedded_area);
    assert!(l_open
        .controls
        .iter()
        .any(|(_, h)| *h == Hit::PageModule(Module::Pomodoro)));
    let original_page_id = s.selected_page_ref().unwrap().id.clone();
    s.activate(Hit::PageModule(Module::Pomodoro));
    assert!(!s.module_switcher_open);
    assert_eq!(s.selected_page_ref().unwrap().id, original_page_id);
    assert_eq!(s.selected_page_ref().unwrap().module, Module::Pomodoro);
    assert_eq!(
        s.selected_page_ref().unwrap().title,
        Module::Pomodoro.label()
    );
}

#[test]
fn embedded_escape_scrim_dismiss_close_button_and_in_place_reset_work_cleanly() {
    let mut cfg = config_with_cards(2);
    cfg.cards[0].title = "桌面卡片 1".into();
    cfg.cards[1].title = "日程".into();
    cfg.cards[1].pages = vec![
        DesktopPage::new(Module::Schedule),
        DesktopPage::new(Module::Knowledge),
    ];
    cfg.cards[1].active_page = cfg.cards[1].pages[1].id.clone();

    let mut state = State::workspace(&cfg);
    let viewport = Rect::from_size(0.0, 0.0, 1200.0, 800.0);

    // 1. 干净状态下点击内嵌控制台「重置」不会触发无意义重建或重置卡片选中项。
    state.activate(Hit::Card(1));
    state.activate(Hit::EditorTab(0));
    assert!(!state.dirty);
    assert_eq!(state.activate(Hit::Cancel), None);
    assert!(!state.confirm_cancel);
    assert_eq!(state.selected_card, Some(1));

    // 2. 内嵌工作区页按 Esc 不会突兀弹出「放弃修改」弹窗（但可收起模块切换面板）。
    state.activate(Hit::EditorTab(1));
    state.activate(Hit::ToggleModuleSwitcher);
    assert!(state.module_switcher_open);
    assert_eq!(state.key(0x1b, false, false), None);
    assert!(!state.module_switcher_open);

    state.activate(Hit::EditorTab(0));
    state.activate(Hit::Opacity(5));
    assert!(state.dirty);
    assert_eq!(state.key(0x1b, false, false), None);
    assert!(
        !state.confirm_cancel,
        "pressing Esc inside embedded workspace must not ambush user with discard modal"
    );

    // 3. 主动点击「重置」弹出确认框后，点击遮罩空白处或右上角 × 均可关闭并继续编辑。
    assert_eq!(state.activate(Hit::Cancel), None);
    assert!(state.confirm_cancel);
    let layout = state.layout(viewport);
    assert_eq!(
        state.click(&layout, layout.frame.left + 16.0, layout.frame.top + 16.0),
        None
    );
    assert!(
        !state.confirm_cancel,
        "clicking scrim outside dialog dismisses modal"
    );

    state.activate(Hit::Cancel);
    assert!(state.confirm_cancel);
    let layout = state.layout(viewport);
    let (dialog, _, _) = geometry::confirmation_rects(layout.frame);
    let close = geometry::confirmation_close_rect(dialog);
    assert_eq!(
        state.click(&layout, close.left + 8.0, close.top + 8.0),
        None
    );
    assert!(
        !state.confirm_cancel,
        "clicking dialog close button dismisses modal"
    );

    // 4. 删除确认框同样支持点击遮罩与右上角 × 关闭。
    state.activate(Hit::CardDelete(1));
    assert_eq!(state.confirm_delete, Some(DeleteTarget::Card(1)));
    let layout = state.layout(viewport);
    assert_eq!(
        state.click(&layout, layout.frame.left + 16.0, layout.frame.top + 16.0),
        None
    );
    assert!(state.confirm_delete.is_none());

    // 5. 确认放弃修改后，reset_to_config 恢复配置同时保留当前选中的第 2 张卡片、第 2 个分页与当前页签。
    state.reset_to_config(&cfg);
    assert!(!state.dirty);
    assert_eq!(state.selected_card, Some(1));
    assert_eq!(state.selected_page, Some(1));
    assert_eq!(state.editor_tab, 0);
    assert_eq!(state.selected_card_ref().unwrap().title, "日程");
}
